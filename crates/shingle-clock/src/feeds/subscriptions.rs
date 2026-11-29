//! The subscriptions file, `$XDG_CONFIG_HOME/shingle/calendars.yaml`: a
//! list of calendars to fetch by URL, kept apart from Shingle's config
//! because the URLs are secrets (Google's "secret address in iCal
//! format" and Outlook's published ICS links let anyone read the
//! calendar).
//!
//! ```yaml
//! - name: Personal
//!   url: https://calendar.google.com/calendar/ical/.../basic.ics
//!   color: "#4285F4"
//! - name: Work
//!   url: https://outlook.office365.com/owa/calendar/.../calendar.ics
//!   color: [0.2, 0.6, 1.0, 1.0]
//!   enabled: false
//! ```
//!
//! The file is read only when it is a regular file owned by the user
//! with no permissions for group or others (mode 0600 or stricter); else
//! it is refused with a message saying how to fix it. URLs are never
//! printed: [`redact`] keeps their scheme and host.

use std::{
  fmt,
  fs::File,
  io::Read,
  os::unix::fs::MetadataExt,
  path::{Path, PathBuf},
};

use serde::Deserialize;

/// The largest subscriptions file read.
const MAX_FILE: u64 = 1 << 20;

/// One calendar to fetch.
#[derive(Clone, PartialEq)]
pub struct Subscription {
  /// Its name, for logs.
  pub name: String,
  /// The URL fetched, with `webcal://` turned into `https://`.
  pub url: String,
  /// The colour of its dots, `[r, g, b, a]` in 0 to 1; `None` for the
  /// widget's text colour.
  pub color: Option<[f64; 4]>,
}

impl fmt::Debug for Subscription {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("Subscription")
      .field("name", &self.name)
      .field("url", &redact(&self.url))
      .field("color", &self.color)
      .finish()
  }
}

/// A colour as the file may write it.
#[derive(Deserialize)]
#[serde(untagged)]
enum Colour {
  Text(String),
  List(Vec<f64>),
}

/// One entry as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
  name: String,
  url: String,
  #[serde(default, alias = "colour")]
  color: Option<Colour>,
  #[serde(default = "enabled")]
  enabled: bool,
}

fn enabled() -> bool {
  true
}

/// The file: a list, or a mapping with the list under `subscriptions`.
#[derive(Deserialize)]
#[serde(untagged)]
enum Document {
  List(Vec<Entry>),
  Mapping { subscriptions: Vec<Entry> },
}

/// The default path, `$XDG_CONFIG_HOME/shingle/calendars.yaml`.
pub fn default_path() -> Option<PathBuf> {
  let config = std::env::var_os("XDG_CONFIG_HOME")
    .filter(|value| !value.is_empty())
    .map(PathBuf::from)
    .or_else(|| {
      std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config"))
    })?;
  Some(config.join("shingle/calendars.yaml"))
}

/// The scheme and host of `url`, such as `https://calendar.google.com`,
/// with a `…` for the rest: what logs may show of a subscription.
pub fn redact(url: &str) -> String {
  let Some((scheme, rest)) = url.trim().split_once("://") else {
    return "(a URL)".into();
  };
  let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
  // Credentials before an @ are secret too.
  let host = authority.rsplit('@').next().unwrap_or("");
  let valid = |text: &str| {
    !text.is_empty()
      && text
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
  };
  let host_valid = !host.is_empty()
    && host
      .chars()
      .all(|c| c.is_ascii_alphanumeric() || "-.:[]".contains(c));
  if !valid(scheme) || !host_valid {
    return "(a URL)".into();
  }
  format!("{}://{host}/…", scheme.to_ascii_lowercase())
}

/// `text` with every one of `secrets` replaced by its redacted form, for
/// messages that might quote a URL.
pub fn scrub(text: &str, secrets: &[&str]) -> String {
  let mut text = text.to_owned();
  for secret in secrets.iter().filter(|secret| secret.len() > 8) {
    text = text.replace(secret, &redact(secret));
    // A server or library may quote only the path.
    if let Some((_, rest)) = secret.split_once("://")
      && let Some(slash) = rest.find('/')
      && rest.len() - slash > 8
    {
      text = text.replace(&rest[slash..], "/…");
    }
  }
  text
}

/// Whether `host` is the loopback interface.
pub fn is_loopback(host: &str) -> bool {
  let host = host.trim_start_matches('[').trim_end_matches(']');
  host == "localhost"
    || host
      .parse::<std::net::IpAddr>()
      .is_ok_and(|address| address.is_loopback())
}

/// The host of `url`, without port or credentials.
pub fn host(url: &str) -> Option<&str> {
  let (_, rest) = url.split_once("://")?;
  let authority = rest.split(['/', '?', '#']).next()?;
  let host = authority.rsplit('@').next()?;
  let host = if host.starts_with('[') {
    &host[..=host.find(']')?]
  } else {
    host.split(':').next()?
  };
  (!host.is_empty()).then_some(host)
}

/// `url` as it is fetched: `webcal://` and `webcals://` as `https://`;
/// `Err` says why it is not fetched, without the URL. `http://` is
/// allowed only to the loopback interface and only with
/// `allow_loopback_http`, for tests.
pub fn fetch_url(
  url: &str,
  allow_loopback_http: bool,
) -> Result<String, String> {
  let url = url.trim();
  let (scheme, rest) = url
    .split_once("://")
    .ok_or_else(|| "it is not a URL".to_owned())?;
  let url = match scheme.to_ascii_lowercase().as_str() {
    "https" => format!("https://{rest}"),
    "webcal" | "webcals" => format!("https://{rest}"),
    "http" => {
      let local = host(url).is_some_and(is_loopback);
      if !(local && allow_loopback_http) {
        return Err(
          "it is plain http; only https:// and webcal:// are fetched".into(),
        );
      }
      format!("http://{rest}")
    }
    other => return Err(format!("its scheme {other:?} is not https")),
  };
  if host(&url).is_none() {
    return Err("it has no host".into());
  }
  Ok(url)
}

fn colour(value: Colour) -> Result<[f64; 4], String> {
  let colour = match value {
    Colour::Text(text) => {
      shingle_config::parse_color(&text).map_err(|error| error.to_string())?
    }
    Colour::List(list) => match list[..] {
      [r, g, b] => [r, g, b, 1.0],
      [r, g, b, a] => [r, g, b, a],
      _ => return Err("a colour takes three or four numbers".into()),
    },
  };
  if colour
    .iter()
    .any(|c| !c.is_finite() || !(0.0..=1.0).contains(c))
  {
    return Err("colour components must be between 0 and 1".into());
  }
  Ok(colour)
}

/// What a subscriptions file held.
#[derive(Debug, Default, PartialEq)]
pub struct Loaded {
  /// The enabled subscriptions, in the file's order.
  pub subscriptions: Vec<Subscription>,
  /// What was wrong with single entries, which are skipped.
  pub problems: Vec<String>,
}

/// Reads subscriptions from `text`.
pub fn parse(text: &str, allow_loopback_http: bool) -> Result<Loaded, String> {
  if text.trim().is_empty() {
    return Ok(Loaded::default());
  }
  // serde_yaml's errors quote no values, only positions.
  let file: Document = serde_yaml::from_str(text).map_err(|error| {
    let place = error
      .location()
      .map(|at| format!(" at line {}", at.line()))
      .unwrap_or_default();
    format!("it is not a list of {{name, url, color, enabled}} entries{place}")
  })?;
  let entries = match file {
    Document::List(entries)
    | Document::Mapping {
      subscriptions: entries,
    } => entries,
  };
  let mut loaded = Loaded::default();
  for (index, entry) in entries.into_iter().enumerate() {
    let name = if entry.name.trim().is_empty() {
      format!("#{}", index + 1)
    } else {
      entry.name.trim().to_owned()
    };
    if !entry.enabled {
      continue;
    }
    let url = match fetch_url(&entry.url, allow_loopback_http) {
      Ok(url) => url,
      Err(why) => {
        loaded.problems.push(format!(
          "calendar {name:?} ({}) is skipped: {why}",
          redact(&entry.url)
        ));
        continue;
      }
    };
    let color = match entry.color.map(colour).transpose() {
      Ok(color) => color,
      Err(why) => {
        loaded
          .problems
          .push(format!("calendar {name:?}: {why}; using the text colour"));
        None
      }
    };
    loaded.subscriptions.push(Subscription { name, url, color });
  }
  Ok(loaded)
}

/// Why the file's mode or owner refuse it; `None` when it may be read.
pub fn refusal(
  path: &Path,
  is_file: bool,
  owner: u32,
  mode: u32,
  user: u32,
) -> Option<String> {
  let shown = path.display();
  if !is_file {
    return Some(format!("{shown} is not a regular file; it is not read"));
  }
  if owner != user {
    return Some(format!(
      "{shown} belongs to user {owner}, not to you ({user}); it is not \
       read. Its calendar URLs are secrets: `chown {user} {shown}` and \
       `chmod 600 {shown}`"
    ));
  }
  if mode & 0o077 != 0 {
    return Some(format!(
      "{shown} can be read by others (mode {:04o}); it is not read. Its \
       calendar URLs are secrets: run `chmod 600 {shown}`",
      mode & 0o7777
    ));
  }
  None
}

/// Reads the file at `path`: no subscriptions when it is missing, `Err`
/// when it is refused or unreadable (the message has no URL).
pub fn load(path: &Path, allow_loopback_http: bool) -> Result<Loaded, String> {
  let mut file = match File::open(path) {
    Ok(file) => file,
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
      return Ok(Loaded::default());
    }
    Err(error) => {
      return Err(format!("cannot open {}: {error}", path.display()));
    }
  };
  // The checks are of the file opened, not of the path, so that a
  // rename in between cannot swap another in.
  let metadata = file
    .metadata()
    .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
  let user = rustix::process::getuid().as_raw();
  if let Some(why) = refusal(
    path,
    metadata.is_file(),
    metadata.uid(),
    metadata.mode(),
    user,
  ) {
    return Err(why);
  }
  if metadata.len() > MAX_FILE {
    return Err(format!("{} is larger than 1 MiB", path.display()));
  }
  let mut text = String::new();
  file
    .read_to_string(&mut text)
    .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
  parse(&text, allow_loopback_http)
    .map_err(|why| format!("{}: {why}", path.display()))
}

#[cfg(test)]
mod tests {
  use std::os::unix::fs::PermissionsExt;

  use super::*;

  const SECRET: &str = "https://calendar.google.com/calendar/ical/\
                        someone%40gmail.com/private-0123456789abcdef/basic.ics";

  #[test]
  fn entries_parse_with_colours_and_webcal() {
    let text = format!(
      "- name: Personal\n  url: {SECRET}\n  color: \"#FF0000\"\n\
       - name: Work\n  url: webcal://outlook.office365.com/owa/calendar/\
       abc/def/reachcalendar.ics\n  color: [0, 0.5, 1]\n\
       - name: Off\n  url: https://example.org/off.ics\n  enabled: false\n"
    );
    let loaded = parse(&text, false).unwrap();
    assert!(loaded.problems.is_empty(), "{:?}", loaded.problems);
    assert_eq!(loaded.subscriptions.len(), 2);
    let [personal, work] = &loaded.subscriptions[..] else {
      unreachable!()
    };
    assert_eq!(personal.name, "Personal");
    assert_eq!(personal.url, SECRET);
    assert_eq!(personal.color, Some([1.0, 0.0, 0.0, 1.0]));
    assert!(work.url.starts_with("https://outlook.office365.com/owa/"));
    assert_eq!(work.color, Some([0.0, 0.5, 1.0, 1.0]));
    // The mapping form reads the same.
    let mapping = format!("subscriptions:\n  - name: A\n    url: {SECRET}\n");
    assert_eq!(parse(&mapping, false).unwrap().subscriptions.len(), 1);
    assert_eq!(parse("", false).unwrap(), Loaded::default());
  }

  #[test]
  fn bad_entries_are_skipped_without_their_urls() {
    let text = "- name: Plain\n  url: http://calendar.example.org/s3cr3t.ics\n\
                - name: Ftp\n  url: ftp://example.org/s3cr3t.ics\n\
                - name: Odd colour\n  url: https://example.org/s3cr3t.ics\n  \
                color: [2, 0, 0]\n\
                - name: Local\n  url: http://127.0.0.1:8080/s3cr3t.ics\n";
    let loaded = parse(text, false).unwrap();
    assert_eq!(loaded.subscriptions.len(), 1);
    assert_eq!(loaded.subscriptions[0].color, None);
    assert_eq!(loaded.problems.len(), 4, "{:?}", loaded.problems);
    for problem in &loaded.problems {
      assert!(!problem.contains("s3cr3t"), "{problem}");
    }
    assert!(loaded.problems[0].contains("http://calendar.example.org/…"));
    // Loopback http only with the test flag.
    let loaded = parse(text, true).unwrap();
    assert_eq!(loaded.subscriptions.len(), 2);
    assert_eq!(
      loaded.subscriptions[1].url,
      "http://127.0.0.1:8080/s3cr3t.ics"
    );
    // A broken file says where, not what.
    let broken = format!("- name: x\n  url: {SECRET}\n  colour: [1\n");
    let error = parse(&broken, false).unwrap_err();
    assert!(!error.contains("private"), "{error}");
    assert!(parse("- name: x\n  link: y\n", false).is_err());
  }

  #[test]
  fn urls_are_redacted_to_scheme_and_host() {
    assert_eq!(redact(SECRET), "https://calendar.google.com/…");
    assert_eq!(
      redact("https://user:password@example.org:8443/a?b"),
      "https://example.org:8443/…"
    );
    assert_eq!(redact("webcal://[::1]:80/x"), "webcal://[::1]:80/…");
    assert_eq!(redact("not a url"), "(a URL)");
    assert_eq!(redact("https://exa mple.org/x"), "(a URL)");
    assert!(!format!("{:?}", parse_one()).contains("private"));
    let message = format!("GET {SECRET} failed; path {}", &SECRET[27..]);
    let scrubbed = scrub(&message, &[SECRET]);
    assert!(!scrubbed.contains("private"), "{scrubbed}");
    assert!(scrubbed.contains("https://calendar.google.com/…"));
  }

  fn parse_one() -> Subscription {
    parse(&format!("- name: a\n  url: {SECRET}\n"), false)
      .unwrap()
      .subscriptions
      .remove(0)
  }

  #[test]
  fn hosts_and_loopback() {
    assert_eq!(host("https://a.example.org:8443/x"), Some("a.example.org"));
    assert_eq!(host("http://[::1]:8080/x"), Some("[::1]"));
    assert_eq!(host("https://u:p@h/x"), Some("h"));
    assert_eq!(host("https:///x"), None);
    assert!(is_loopback("127.0.0.1") && is_loopback("[::1]"));
    assert!(is_loopback("localhost") && !is_loopback("example.org"));
    assert!(!is_loopback("10.0.0.1"));
  }

  #[test]
  fn modes_and_owners_are_checked() {
    let path = Path::new("/home/u/.config/shingle/calendars.yaml");
    assert_eq!(refusal(path, true, 7, 0o100600, 7), None);
    assert_eq!(refusal(path, true, 7, 0o100400, 7), None);
    let open = refusal(path, true, 7, 0o100644, 7).unwrap();
    assert!(open.contains("mode 0644"), "{open}");
    assert!(open.contains(&format!("chmod 600 {}", path.display())));
    assert!(refusal(path, true, 7, 0o100660, 7).is_some());
    let other = refusal(path, true, 0, 0o100600, 7).unwrap();
    assert!(other.contains("chown 7"), "{other}");
    assert!(refusal(path, false, 7, 0o040700, 7).is_some());
  }

  #[test]
  fn the_file_is_refused_until_it_is_private() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("calendars.yaml");
    assert_eq!(load(&path, false).unwrap(), Loaded::default());
    std::fs::write(&path, format!("- name: a\n  url: {SECRET}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))
      .unwrap();
    let error = load(&path, false).unwrap_err();
    assert!(error.contains("chmod 600"), "{error}");
    assert!(!error.contains("private"), "{error}");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
      .unwrap();
    assert_eq!(load(&path, false).unwrap().subscriptions.len(), 1);
    // A directory in its place is refused too.
    let directory_path = directory.path().join("dir.yaml");
    std::fs::create_dir(&directory_path).unwrap();
    assert!(load(&directory_path, false).is_err());
  }
}
