//! Fetching a subscription over HTTPS: a conditional `GET` with the
//! cached `ETag` and `Last-Modified`, gzip, redirects followed here (at
//! most [`MAX_REDIRECTS`], each checked as the subscription's own URL
//! is, so that no redirect leads to plain http), a timeout and a size
//! cap. The transport is ureq with rustls and webpki's roots; tests use
//! their own [`Transport`]. No message names a URL: errors are
//! described from their kind only and scrubbed of the URLs involved.

use std::time::Duration;

use super::subscriptions::{fetch_url, scrub};

/// The most redirects followed.
pub const MAX_REDIRECTS: usize = 5;
/// The largest calendar read, after decompression: a Google export of
/// many years is a few MiB.
pub const MAX_BYTES: u64 = 32 << 20;
/// The time a whole request may take.
pub const TIMEOUT: Duration = Duration::from_secs(60);

/// What the transport returns.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Response {
  /// The status code.
  pub status: u16,
  /// `Location`, `ETag`, `Last-Modified` and `Retry-After`, as served.
  pub location: Option<String>,
  /// The `ETag`.
  pub etag: Option<String>,
  /// The `Last-Modified`.
  pub last_modified: Option<String>,
  /// The `Retry-After` in seconds, when given as a number.
  pub retry_after: Option<u64>,
  /// The body, decompressed; empty for redirects and errors.
  pub body: Vec<u8>,
}

/// A failed fetch.
#[derive(Clone, Debug, PartialEq)]
pub struct Error {
  /// What went wrong, without any URL.
  pub message: String,
  /// How long the server asked to wait, in seconds.
  pub retry_after: Option<u64>,
}

impl Error {
  fn new(message: impl Into<String>) -> Self {
    Self {
      message: message.into(),
      retry_after: None,
    }
  }
}

/// Sends one `GET`, without following redirects.
pub trait Transport: Send {
  /// `GET url` with the conditional headers given.
  fn get(
    &self,
    url: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
  ) -> Result<Response, Error>;
}

/// What a fetch found.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
  /// A new copy.
  Fetched {
    /// The calendar.
    body: Vec<u8>,
    /// Its `ETag`.
    etag: Option<String>,
    /// Its `Last-Modified`.
    last_modified: Option<String>,
  },
  /// The cached copy is current (`304 Not Modified`).
  NotModified,
}

/// Where a `Location` leads from `base`.
pub fn resolve(base: &str, location: &str) -> Option<String> {
  let location = location.trim();
  let (scheme, rest) = base.split_once("://")?;
  let origin_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
  let origin = format!("{scheme}://{}", &rest[..origin_end]);
  if location.contains("://") {
    return Some(location.to_owned());
  }
  if let Some(network) = location.strip_prefix("//") {
    return Some(format!("{scheme}://{network}"));
  }
  if location.starts_with('/') {
    return Some(format!("{origin}{location}"));
  }
  if location.is_empty() {
    return None;
  }
  let path = &rest[origin_end..];
  let path = path.split(['?', '#']).next().unwrap_or("");
  let directory = path.rfind('/').map_or("/", |slash| &path[..=slash]);
  Some(format!("{origin}{directory}{location}"))
}

/// Whether `body` starts like an iCalendar file, so that a login page
/// or an error page served with status 200 never replaces the cache.
pub fn looks_like_icalendar(body: &[u8]) -> bool {
  let start = &body[..body.len().min(1024)];
  let text = String::from_utf8_lossy(start);
  let text = text.trim_start_matches('\u{feff}').trim_start();
  text
    .get(..15)
    .is_some_and(|head| head.eq_ignore_ascii_case("BEGIN:VCALENDAR"))
}

/// Fetches subscriptions through a transport.
pub struct Fetcher<T> {
  transport: T,
  allow_loopback_http: bool,
}

impl<T: Transport> Fetcher<T> {
  /// A fetcher over `transport`; `allow_loopback_http` lets redirects
  /// and URLs use plain http to the loopback interface, for tests.
  pub fn new(transport: T, allow_loopback_http: bool) -> Self {
    Self {
      transport,
      allow_loopback_http,
    }
  }

  /// Fetches `url`, conditionally on the validators given.
  pub fn fetch(
    &self,
    url: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
  ) -> Result<Outcome, Error> {
    let mut current = fetch_url(url, self.allow_loopback_http)
      .map_err(|why| Error::new(format!("it is not fetched: {why}")))?;
    let mut seen = vec![url.to_owned()];
    for _ in 0..=MAX_REDIRECTS {
      let response = self
        .transport
        .get(&current, etag, last_modified)
        .map_err(|error| Error {
          message: scrub(
            &error.message,
            &seen.iter().map(String::as_str).collect::<Vec<_>>(),
          ),
          ..error
        })?;
      match response.status {
        200 => {
          if !looks_like_icalendar(&response.body) {
            return Err(Error::new(
              "the server sent something that is not an iCalendar file; \
               the subscription may have been revoked",
            ));
          }
          return Ok(Outcome::Fetched {
            body: response.body,
            etag: response.etag,
            last_modified: response.last_modified,
          });
        }
        304 => return Ok(Outcome::NotModified),
        301 | 302 | 303 | 307 | 308 => {
          let next = response
            .location
            .as_deref()
            .and_then(|location| resolve(&current, location))
            .ok_or_else(|| Error::new("a redirect without a location"))?;
          current =
            fetch_url(&next, self.allow_loopback_http).map_err(|why| {
              Error::new(format!("a redirect is not followed: {why}"))
            })?;
          seen.push(current.clone());
        }
        status => {
          let hint = match status {
            401 | 403 => "; the link may have been revoked",
            404 | 410 => "; the calendar is gone or its link was reset",
            _ => "",
          };
          return Err(Error {
            message: format!("HTTP status {status}{hint}"),
            retry_after: response.retry_after,
          });
        }
      }
    }
    Err(Error::new("too many redirects"))
  }
}

/// The real transport: ureq with rustls.
pub struct Ureq {
  agent: ureq::Agent,
  direct: ureq::Agent,
}

impl Default for Ureq {
  fn default() -> Self {
    Self::new()
  }
}

impl Ureq {
  /// Agents that follow no redirects and treat no status as an error;
  /// the proxy of `HTTPS_PROXY` and the like applies, except to the
  /// loopback interface.
  pub fn new() -> Self {
    let agent = |proxy: Option<ureq::Proxy>| -> ureq::Agent {
      ureq::Agent::config_builder()
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .timeout_global(Some(TIMEOUT))
        .timeout_connect(Some(Duration::from_secs(15)))
        .user_agent(format!("shingle-clock/{}", env!("CARGO_PKG_VERSION")))
        .proxy(proxy)
        .build()
        .into()
    };
    Self {
      agent: agent(ureq::Proxy::try_from_env()),
      direct: agent(None),
    }
  }
}

/// A ureq error described without anything it may quote.
fn describe(error: &ureq::Error) -> String {
  match error {
    ureq::Error::StatusCode(status) => format!("HTTP status {status}"),
    ureq::Error::Timeout(_) => "the request timed out".into(),
    ureq::Error::HostNotFound => "the host was not found".into(),
    ureq::Error::Io(error) => format!("network error ({})", error.kind()),
    ureq::Error::ConnectionFailed => "the connection failed".into(),
    ureq::Error::Tls(what) => format!("TLS failed: {what}"),
    ureq::Error::Rustls(_) => {
      "TLS failed (the certificate may be invalid)".into()
    }
    ureq::Error::BodyExceedsLimit(_) => {
      format!("the calendar is larger than {} MiB", MAX_BYTES >> 20)
    }
    ureq::Error::TooManyRedirects => "too many redirects".into(),
    ureq::Error::Protocol(_) => "the server broke HTTP".into(),
    ureq::Error::BadUri(_) => "the URL is malformed".into(),
    _ => "the request failed".into(),
  }
}

impl Transport for Ureq {
  fn get(
    &self,
    url: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
  ) -> Result<Response, Error> {
    let loopback = super::subscriptions::host(url)
      .is_some_and(super::subscriptions::is_loopback);
    let agent = if loopback { &self.direct } else { &self.agent };
    let mut request = agent.get(url).header("Accept", "text/calendar, */*");
    if let Some(etag) = etag {
      request = request.header("If-None-Match", etag);
    }
    if let Some(last_modified) = last_modified {
      request = request.header("If-Modified-Since", last_modified);
    }
    let mut response = request
      .call()
      .map_err(|error| Error::new(describe(&error)))?;
    let header = |name: &str| {
      response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
    };
    let mut found = Response {
      status: response.status().as_u16(),
      location: header("location"),
      etag: header("etag"),
      last_modified: header("last-modified"),
      retry_after: header("retry-after").and_then(|v| v.trim().parse().ok()),
      body: Vec::new(),
    };
    if found.status == 200 {
      found.body = response
        .body_mut()
        .with_config()
        .limit(MAX_BYTES)
        .read_to_vec()
        .map_err(|error| Error::new(describe(&error)))?;
    }
    Ok(found)
  }
}

#[cfg(test)]
mod tests {
  use std::{collections::HashMap, sync::Mutex};

  use super::*;

  const CALENDAR: &[u8] = b"BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n";

  /// A request: URL, If-None-Match and If-Modified-Since.
  type Request = (String, Option<String>, Option<String>);

  /// Answers from a table by URL and records the requests.
  #[derive(Default)]
  struct Fake {
    answers: HashMap<String, Result<Response, Error>>,
    requests: Mutex<Vec<Request>>,
  }

  impl Fake {
    fn answer(mut self, url: &str, answer: Result<Response, Error>) -> Self {
      self.answers.insert(url.to_owned(), answer);
      self
    }
  }

  impl Transport for Fake {
    fn get(
      &self,
      url: &str,
      etag: Option<&str>,
      last_modified: Option<&str>,
    ) -> Result<Response, Error> {
      self.requests.lock().unwrap().push((
        url.to_owned(),
        etag.map(str::to_owned),
        last_modified.map(str::to_owned),
      ));
      self.answers.get(url).cloned().unwrap_or(Ok(Response {
        status: 404,
        ..Response::default()
      }))
    }
  }

  fn ok(body: &[u8], etag: &str) -> Result<Response, Error> {
    Ok(Response {
      status: 200,
      etag: Some(etag.into()),
      body: body.to_vec(),
      ..Response::default()
    })
  }

  fn redirect(to: &str) -> Result<Response, Error> {
    Ok(Response {
      status: 302,
      location: Some(to.into()),
      ..Response::default()
    })
  }

  #[test]
  fn a_fetch_sends_its_validators_and_reads_304() {
    let fake = Fake::default()
      .answer("https://a.example/cal.ics", ok(CALENDAR, "\"v1\""));
    let fetcher = Fetcher::new(fake, false);
    let outcome = fetcher.fetch("https://a.example/cal.ics", None, None);
    assert_eq!(
      outcome,
      Ok(Outcome::Fetched {
        body: CALENDAR.to_vec(),
        etag: Some("\"v1\"".into()),
        last_modified: None
      })
    );
    let fake = Fake::default().answer(
      "https://a.example/cal.ics",
      Ok(Response {
        status: 304,
        ..Response::default()
      }),
    );
    let fetcher = Fetcher::new(fake, false);
    assert_eq!(
      fetcher.fetch("https://a.example/cal.ics", Some("\"v1\""), Some("x")),
      Ok(Outcome::NotModified)
    );
    let requests = fetcher.transport.requests.lock().unwrap();
    assert_eq!(requests[0].1.as_deref(), Some("\"v1\""));
    assert_eq!(requests[0].2.as_deref(), Some("x"));
  }

  #[test]
  fn redirects_are_followed_and_checked() {
    let fake = Fake::default()
      .answer("https://a.example/x/old.ics", redirect("new.ics"))
      .answer("https://a.example/x/new.ics", redirect("//b.example/c.ics"))
      .answer("https://b.example/c.ics", ok(CALENDAR, "e"));
    let fetcher = Fetcher::new(fake, false);
    assert!(matches!(
      fetcher.fetch("https://a.example/x/old.ics", None, None),
      Ok(Outcome::Fetched { .. })
    ));
    // No redirect may lead to plain http.
    let fake = Fake::default().answer(
      "https://a.example/secret-token.ics",
      redirect("http://evil.example/secret-token.ics"),
    );
    let fetcher = Fetcher::new(fake, true);
    let error = fetcher
      .fetch("https://a.example/secret-token.ics", None, None)
      .unwrap_err();
    assert!(error.message.contains("not followed"), "{error:?}");
    assert!(!error.message.contains("secret-token"), "{error:?}");
    // A loop ends.
    let fake = Fake::default()
      .answer("https://a.example/a", redirect("/b"))
      .answer("https://a.example/b", redirect("/a"));
    let fetcher = Fetcher::new(fake, false);
    assert_eq!(
      fetcher
        .fetch("https://a.example/a", None, None)
        .unwrap_err()
        .message,
      "too many redirects"
    );
  }

  #[test]
  fn errors_carry_hints_and_retry_after_but_no_url() {
    let fake = Fake::default()
      .answer(
        "https://a.example/busy",
        Ok(Response {
          status: 503,
          retry_after: Some(120),
          ..Response::default()
        }),
      )
      .answer(
        "https://a.example/html",
        ok(b"<!DOCTYPE html><html>Sign in</html>", "e"),
      )
      .answer(
        "https://a.example/private-0123456789",
        Err(Error::new(
          "failed: https://a.example/private-0123456789 refused",
        )),
      );
    let fetcher = Fetcher::new(fake, false);
    let busy = fetcher
      .fetch("https://a.example/busy", None, None)
      .unwrap_err();
    assert_eq!(busy.retry_after, Some(120));
    assert_eq!(busy.message, "HTTP status 503");
    let gone = fetcher
      .fetch("https://a.example/gone", None, None)
      .unwrap_err();
    assert!(gone.message.contains("404"), "{gone:?}");
    let html = fetcher
      .fetch("https://a.example/html", None, None)
      .unwrap_err();
    assert!(html.message.contains("not an iCalendar"), "{html:?}");
    let quoted = fetcher
      .fetch("https://a.example/private-0123456789", None, None)
      .unwrap_err();
    assert!(!quoted.message.contains("private"), "{quoted:?}");
  }

  #[test]
  fn locations_resolve_against_their_base() {
    let base = "https://a.example/one/two.ics?x=1";
    assert_eq!(
      resolve(base, "three.ics").as_deref(),
      Some("https://a.example/one/three.ics")
    );
    assert_eq!(
      resolve(base, "/root.ics").as_deref(),
      Some("https://a.example/root.ics")
    );
    assert_eq!(
      resolve(base, "//b.example/c").as_deref(),
      Some("https://b.example/c")
    );
    assert_eq!(
      resolve(base, "https://c.example/d").as_deref(),
      Some("https://c.example/d")
    );
    assert_eq!(
      resolve("https://a.example", "x").as_deref(),
      Some("https://a.example/x")
    );
    assert_eq!(resolve(base, " "), None);
  }

  #[test]
  fn only_icalendar_bodies_count() {
    assert!(looks_like_icalendar(CALENDAR));
    assert!(looks_like_icalendar(
      b"\xef\xbb\xbf\r\n begin:vcalendar\r\n"
    ));
    assert!(!looks_like_icalendar(b"<html>"));
    assert!(!looks_like_icalendar(b""));
  }

  #[test]
  fn the_real_transport_reads_a_local_server() {
    // A one-shot HTTP server on the loopback interface, gzip-free.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
      use std::io::{BufRead, BufReader, Write};
      let mut seen = Vec::new();
      for answer in [
        "HTTP/1.1 302 Found\r\nLocation: /cal.ics\r\nContent-Length: \
         0\r\n\r\n"
          .to_owned(),
        format!(
          "HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nContent-Length: {}\r\n\r\n{}",
          CALENDAR.len(),
          String::from_utf8_lossy(CALENDAR)
        ),
        "HTTP/1.1 304 Not Modified\r\nContent-Length: 0\r\n\r\n".to_owned(),
      ] {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request = String::new();
        loop {
          let mut line = String::new();
          if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
            break;
          }
          request.push_str(&line);
        }
        seen.push(request);
        let mut stream = stream;
        stream.write_all(answer.as_bytes()).unwrap();
        // One request per connection.
        drop(stream);
      }
      seen
    });
    let fetcher = Fetcher::new(Ureq::new(), true);
    let url = format!("http://127.0.0.1:{port}/old.ics");
    let outcome = fetcher.fetch(&url, None, None).unwrap();
    let Outcome::Fetched { body, etag, .. } = outcome else {
      panic!("{outcome:?}");
    };
    assert_eq!(body, CALENDAR);
    assert_eq!(etag.as_deref(), Some("\"v1\""));
    let again = fetcher.fetch(&url, etag.as_deref(), None);
    let seen = server.join().unwrap();
    assert!(seen[0].starts_with("GET /old.ics"), "{seen:?}");
    assert!(seen[1].starts_with("GET /cal.ics"), "{seen:?}");
    // The conditional request got its 304.
    assert_eq!(again.ok(), Some(Outcome::NotModified));
    let lower = seen[2].to_ascii_lowercase();
    assert!(lower.contains("if-none-match: \"v1\""), "{seen:?}");
    assert!(lower.contains("accept-encoding: gzip"), "{seen:?}");
    // Plain http elsewhere is refused before any request.
    let refused = Fetcher::new(Ureq::new(), false).fetch(&url, None, None);
    assert!(refused.is_err());
  }
}
