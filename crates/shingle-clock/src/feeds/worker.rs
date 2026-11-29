//! The fetch thread: it reads the subscriptions file, shows the cached
//! copies at once, fetches every subscription right after start, every
//! `refresh_minutes` after that, after a resume from suspend or a set
//! clock (a real-time `timerfd` with `TFD_TIMER_CANCEL_ON_SET`, which
//! the kernel cancels on both) and when the subscriptions file changes
//! (inotify), backing off after failures. Each new set of calendars,
//! parsed on this thread, goes to the drawing thread through a channel
//! and a socket it polls, so that drawing never waits for the network.

use std::{
  collections::HashMap,
  io::{self, Read, Write},
  os::{
    fd::{AsFd, BorrowedFd},
    unix::net::UnixStream,
  },
  path::PathBuf,
  sync::{
    Arc,
    mpsc::{self, Receiver, Sender},
  },
};

use rustix::event::{PollFd, PollFlags, poll};
use serde_json::json;

use super::{
  cache::{Cache, Entry, Validators},
  fetch::{Fetcher, Outcome, Transport, Ureq},
  schedule::Schedule,
  subscriptions::{self, Subscription, redact},
};
use crate::{
  ics::Calendar,
  wake::{FileWatch, Fired, Timer, shifted_now},
};

/// The most warnings of one calendar logged.
const WARNINGS_SHOWN: usize = 3;

/// How the thread runs.
#[derive(Clone, Debug)]
pub struct Options {
  /// The subscriptions file.
  pub path: PathBuf,
  /// The cache, if there is a cache directory.
  pub cache: Option<PathBuf>,
  /// The refresh interval, in seconds.
  pub refresh: i64,
  /// Whether `http://` to the loopback interface is allowed (tests).
  pub allow_loopback_http: bool,
  /// Whether to print `feed` trace lines.
  pub trace: bool,
}

/// One subscription's calendar, for the widget.
#[derive(Clone, Debug)]
pub struct FeedCalendar {
  /// The subscription's name.
  pub name: String,
  /// The colour of its dots; `None` for the text colour.
  pub color: Option<[f64; 4]>,
  /// Its events.
  pub calendar: Arc<Calendar>,
}

/// What the worker knows of one subscription.
struct Feed {
  schedule: Schedule,
  validators: Validators,
  calendar: Option<Arc<Calendar>>,
}

/// The fetch thread's state, apart from its descriptors, so that tests
/// drive it with a fake transport and clock.
pub struct Worker<T> {
  options: Options,
  fetcher: Fetcher<T>,
  cache: Option<Cache>,
  subscriptions: Vec<Subscription>,
  feeds: HashMap<String, Feed>,
  /// The last refusal or error logged for the file, to log each once.
  file_problem: Option<String>,
}

/// Parses a calendar's bytes, logging a few of its warnings.
fn parse(name: &str, body: &[u8]) -> Calendar {
  let text = String::from_utf8_lossy(body);
  let (calendar, warnings) = Calendar::parse(&text);
  for warning in warnings.iter().take(WARNINGS_SHOWN) {
    eprintln!("shingle-clock: calendar {name:?}: {warning}");
  }
  if warnings.len() > WARNINGS_SHOWN {
    eprintln!(
      "shingle-clock: calendar {name:?}: {} more like these",
      warnings.len() - WARNINGS_SHOWN
    );
  }
  calendar
}

/// Minutes or seconds, for logs.
fn wait(seconds: i64) -> String {
  if seconds >= 60 {
    format!("{} min", seconds / 60)
  } else {
    format!("{seconds} s")
  }
}

impl<T: Transport> Worker<T> {
  /// A worker fetching through `transport`.
  pub fn new(options: Options, transport: T) -> Self {
    let fetcher = Fetcher::new(transport, options.allow_loopback_http);
    let cache = options.cache.clone().map(Cache::new);
    Self {
      options,
      fetcher,
      cache,
      subscriptions: Vec::new(),
      feeds: HashMap::new(),
      file_problem: None,
    }
  }

  fn trace(&self, value: serde_json::Value) {
    if self.options.trace {
      println!("{value}");
    }
  }

  /// Reads the subscriptions file again at `now`: new subscriptions
  /// start from their cached copy and are due at once, dropped ones
  /// lose their cache. Returns whether what is shown may have changed.
  pub fn reload(&mut self, now: i64) -> bool {
    let loaded =
      subscriptions::load(&self.options.path, self.options.allow_loopback_http);
    let (subscriptions, problems, refused) = match loaded {
      Ok(loaded) => {
        self.file_problem = None;
        (loaded.subscriptions, loaded.problems, false)
      }
      Err(why) => {
        if self.file_problem.as_ref() != Some(&why) {
          eprintln!("shingle-clock: {why}");
          self.file_problem = Some(why.clone());
        }
        (Vec::new(), Vec::new(), true)
      }
    };
    for problem in &problems {
      eprintln!("shingle-clock: {problem}");
    }
    self.trace(json!({
      "event": "subscriptions",
      "refused": refused,
      "count": subscriptions.len(),
      "names": subscriptions.iter().map(|s| s.name.clone()).collect::<Vec<_>>(),
    }));
    let before = self.snapshot_key();
    self.feeds.retain(|url, _| {
      subscriptions
        .iter()
        .any(|subscription| &subscription.url == url)
    });
    for subscription in &subscriptions {
      if self.feeds.contains_key(&subscription.url) {
        continue;
      }
      let cached = self
        .cache
        .as_ref()
        .and_then(|cache| cache.load(&subscription.url));
      let (validators, calendar) = match cached {
        Some(Entry { body, validators }) => {
          let calendar = Arc::new(parse(&subscription.name, &body));
          self.trace(json!({
            "event": "feed", "name": subscription.name, "result": "cached",
            "host": redact(&subscription.url),
            "events": calendar.events.len(),
          }));
          (validators, Some(calendar))
        }
        None => (Validators::default(), None),
      };
      self.feeds.insert(
        subscription.url.clone(),
        Feed {
          schedule: Schedule::now(now),
          validators,
          calendar,
        },
      );
    }
    // A refused file may be fixed in a moment; its cache stays.
    if !refused && let Some(cache) = &self.cache {
      let keep: Vec<&str> =
        subscriptions.iter().map(|s| s.url.as_str()).collect();
      if let Err(error) = cache.prune(&keep) {
        eprintln!(
          "shingle-clock: cannot tidy {}: {error}",
          cache.directory().display()
        );
      }
    }
    let changed = self.subscriptions != subscriptions;
    self.subscriptions = subscriptions;
    changed || before != self.snapshot_key()
  }

  /// Which calendars are shown, to tell whether a reload changed it.
  fn snapshot_key(&self) -> Vec<(String, usize)> {
    self
      .feeds
      .iter()
      .filter_map(|(url, feed)| {
        feed
          .calendar
          .as_ref()
          .map(|calendar| (url.clone(), Arc::as_ptr(calendar) as usize))
      })
      .collect()
  }

  /// Makes every subscription due at `now`, after a resume or a set
  /// clock.
  pub fn all_due(&mut self, now: i64) {
    for feed in self.feeds.values_mut() {
      feed.schedule.next = feed.schedule.next.min(now);
    }
  }

  /// When the next fetch is due.
  pub fn next_due(&self) -> Option<i64> {
    self.feeds.values().map(|feed| feed.schedule.next).min()
  }

  /// Fetches every subscription due at the time `now` gives (asked
  /// again after each fetch, which may take a while); returns whether a
  /// calendar changed.
  pub fn fetch_due(&mut self, now: &dyn Fn() -> i64) -> bool {
    let mut changed = false;
    let due: Vec<Subscription> = self
      .subscriptions
      .iter()
      .filter(|s| {
        self
          .feeds
          .get(&s.url)
          .is_some_and(|f| f.schedule.due(now()))
      })
      .cloned()
      .collect();
    for subscription in due {
      changed |= self.fetch_one(&subscription, now);
    }
    changed
  }

  fn fetch_one(
    &mut self,
    subscription: &Subscription,
    now: &dyn Fn() -> i64,
  ) -> bool {
    let refresh = self.options.refresh;
    let Some(feed) = self.feeds.get(&subscription.url) else {
      return false;
    };
    let validators = feed.validators.clone();
    let has_copy = feed.calendar.is_some();
    // Without a copy to keep, validators would only bring a 304 with
    // nothing to show.
    let (etag, modified) = if has_copy {
      (
        validators.etag.as_deref(),
        validators.last_modified.as_deref(),
      )
    } else {
      (None, None)
    };
    let outcome = self.fetcher.fetch(&subscription.url, etag, modified);
    let at = now();
    let host = redact(&subscription.url);
    let name = &subscription.name;
    let feed = self.feeds.get_mut(&subscription.url).expect("found above");
    let failures = feed.schedule.failures;
    match outcome {
      Ok(Outcome::NotModified) => {
        feed.schedule.succeeded(at, refresh);
        feed.validators.fetched = at;
        if failures > 0 {
          eprintln!("shingle-clock: calendar {name:?} ({host}) is back");
        }
        if let Some(cache) = &self.cache
          && let Err(error) =
            cache.store_validators(&subscription.url, &feed.validators)
        {
          eprintln!("shingle-clock: cannot cache calendar {name:?}: {error}");
        }
        let events = feed.calendar.as_ref().map_or(0, |c| c.events.len());
        self.trace(json!({
          "event": "feed", "name": name, "result": "not-modified",
          "host": host, "events": events, "next_in": refresh,
        }));
        false
      }
      Ok(Outcome::Fetched {
        body,
        etag,
        last_modified,
      }) => {
        let calendar = Arc::new(parse(name, &body));
        let events = calendar.events.len();
        if failures > 0 || !has_copy {
          eprintln!(
            "shingle-clock: calendar {name:?} ({host}): {events} events"
          );
        }
        let feed = self.feeds.get_mut(&subscription.url).expect("found above");
        feed.schedule.succeeded(at, refresh);
        let same = feed.calendar.as_deref() == Some(&*calendar);
        feed.validators = Validators {
          etag,
          last_modified,
          fetched: at,
        };
        if !same {
          feed.calendar = Some(calendar);
        }
        if let Some(cache) = &self.cache {
          let entry = Entry {
            body,
            validators: feed.validators.clone(),
          };
          if let Err(error) = cache.store(&subscription.url, &entry) {
            eprintln!("shingle-clock: cannot cache calendar {name:?}: {error}");
          }
        }
        self.trace(json!({
          "event": "feed", "name": name, "result": "fetched",
          "host": host, "events": events, "changed": !same,
          "next_in": refresh,
        }));
        !same
      }
      Err(error) => {
        let delay = feed.schedule.failed(at, refresh, error.retry_after);
        let message =
          subscriptions::scrub(&error.message, &[&subscription.url]);
        let kept = if feed.calendar.is_some() {
          "; the cached copy stays"
        } else {
          ""
        };
        eprintln!(
          "shingle-clock: calendar {name:?} ({host}): {message}{kept}; \
           trying again in {}",
          wait(delay)
        );
        self.trace(json!({
          "event": "feed", "name": name, "result": "error", "host": host,
          "error": message, "next_in": delay,
        }));
        false
      }
    }
  }

  /// The calendars to show, in the file's order.
  pub fn snapshot(&self) -> Vec<FeedCalendar> {
    self
      .subscriptions
      .iter()
      .filter_map(|subscription| {
        let feed = self.feeds.get(&subscription.url)?;
        Some(FeedCalendar {
          name: subscription.name.clone(),
          color: subscription.color,
          calendar: feed.calendar.clone()?,
        })
      })
      .collect()
  }
}

/// The cached calendars of the subscriptions file, without fetching:
/// for `--screenshot`.
pub fn cached(options: &Options) -> Vec<FeedCalendar> {
  let mut worker = Worker::new(options.clone(), Ureq::new());
  worker.reload(0);
  worker.snapshot()
}

/// The drawing thread's end.
#[derive(Debug)]
pub struct Feeds {
  receiver: Receiver<Vec<FeedCalendar>>,
  wake: UnixStream,
}

impl Feeds {
  /// Starts the fetch thread, after reading the subscriptions file and
  /// the cache on this thread: their calendars, returned, show in the
  /// first frame.
  pub fn start(options: Options) -> io::Result<(Self, Vec<FeedCalendar>)> {
    let (sender, receiver) = mpsc::channel();
    let (wake, waker) = UnixStream::pair()?;
    wake.set_nonblocking(true)?;
    let timer = Timer::new(0)?;
    let watch = FileWatch::new(&options.path)
      .inspect_err(|error| {
        eprintln!(
          "shingle-clock: cannot watch {}: {error}; changes to it show \
           at the next start",
          options.path.display()
        )
      })
      .ok();
    let mut worker = Worker::new(options, Ureq::new());
    worker.reload(shifted_now(0));
    let cached = worker.snapshot();
    std::thread::Builder::new()
      .name("calendar-feeds".into())
      .spawn(move || run(worker, &timer, watch.as_ref(), &sender, &waker))?;
    Ok((Self { receiver, wake }, cached))
  }

  /// The descriptor that becomes readable when calendars arrive.
  pub fn fd(&self) -> BorrowedFd<'_> {
    self.wake.as_fd()
  }

  /// The latest calendars sent, if any came since the last call.
  pub fn take(&self) -> Option<Vec<FeedCalendar>> {
    let mut buffer = [0_u8; 64];
    while matches!((&self.wake).read(&mut buffer), Ok(read) if read > 0) {}
    self.receiver.try_iter().last()
  }
}

/// The thread's loop, after the first reload; it ends when the drawing
/// thread is gone.
fn run<T: Transport>(
  mut worker: Worker<T>,
  timer: &Timer,
  watch: Option<&FileWatch>,
  sender: &Sender<Vec<FeedCalendar>>,
  mut waker: &UnixStream,
) {
  let now = || shifted_now(0);
  let mut send = |worker: &Worker<T>| {
    sender.send(worker.snapshot()).is_ok() && waker.write_all(&[1]).is_ok()
  };
  loop {
    if worker.fetch_due(&now) && !send(&worker) {
      return;
    }
    // A day without subscriptions; the watch wakes it sooner.
    let next = worker.next_due().unwrap_or(now() + 86_400);
    if let Err(error) = timer.arm(next.max(now() + 1)) {
      eprintln!("shingle-clock: cannot arm the calendar timer: {error}");
      return;
    }
    let (timer_ready, watch_ready) = {
      let mut fds = vec![PollFd::from_borrowed_fd(timer.fd(), PollFlags::IN)];
      if let Some(watch) = watch {
        fds.push(PollFd::from_borrowed_fd(watch.fd(), PollFlags::IN));
      }
      match poll(&mut fds, None) {
        Ok(_) | Err(rustix::io::Errno::INTR) => {}
        Err(error) => {
          eprintln!("shingle-clock: calendar poll: {error}");
          return;
        }
      }
      let ready = |fd: &PollFd| !fd.revents().is_empty();
      (ready(&fds[0]), fds.get(1).is_some_and(ready))
    };
    if timer_ready && timer.read() == Fired::ClockSet {
      worker.trace(json!({"event": "feeds-wake", "reason": "clock set"}));
      worker.all_due(now());
    }
    if watch_ready
      && watch.is_some_and(FileWatch::changed)
      && worker.reload(now())
      && !send(&worker)
    {
      return;
    }
  }
}

#[cfg(test)]
mod tests {
  use std::{
    cell::Cell,
    os::unix::fs::PermissionsExt,
    sync::{Arc, Mutex},
  };

  use super::*;
  use crate::feeds::fetch::{Error, Response};

  const ONE: &str = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\n\
                     DTSTART;VALUE=DATE:20261203\r\nEND:VEVENT\r\n\
                     END:VCALENDAR\r\n";
  const TWO: &str = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:bb\r\n\
                     DTSTART;VALUE=DATE:20261210\r\nEND:VEVENT\r\n\
                     END:VCALENDAR\r\n";

  /// A request: URL and If-None-Match.
  type Request = (String, Option<String>);

  /// Serves what `body` holds, with an ETag naming it, honouring
  /// If-None-Match; `None` fails.
  #[derive(Clone, Default)]
  struct Server {
    body: Arc<Mutex<Option<&'static str>>>,
    requests: Arc<Mutex<Vec<Request>>>,
  }

  impl Transport for Server {
    fn get(
      &self,
      url: &str,
      etag: Option<&str>,
      _: Option<&str>,
    ) -> Result<Response, Error> {
      self
        .requests
        .lock()
        .unwrap()
        .push((url.to_owned(), etag.map(str::to_owned)));
      let body = *self.body.lock().unwrap();
      let Some(body) = body else {
        return Err(Error {
          message: format!("connection refused by {url}"),
          retry_after: None,
        });
      };
      let tag = format!("\"{}\"", body.len());
      if etag == Some(tag.as_str()) {
        return Ok(Response {
          status: 304,
          ..Response::default()
        });
      }
      Ok(Response {
        status: 200,
        etag: Some(tag),
        body: body.as_bytes().to_vec(),
        ..Response::default()
      })
    }
  }

  fn setup(
    directory: &std::path::Path,
    text: &str,
    mode: u32,
  ) -> (Options, Server) {
    let path = directory.join("calendars.yaml");
    std::fs::write(&path, text).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))
      .unwrap();
    let options = Options {
      path,
      cache: Some(directory.join("cache")),
      refresh: 900,
      allow_loopback_http: false,
      trace: false,
    };
    (options, Server::default())
  }

  const FILE: &str = "- name: Personal\n  \
                      url: webcal://cal.example/s3cret.ics\n  \
                      color: '#FF0000'\n";

  fn dates(worker: &Worker<Server>) -> Vec<Vec<u32>> {
    worker
      .snapshot()
      .iter()
      .map(|feed| {
        feed
          .calendar
          .days_with_events(2026, 12, &|epoch| {
            crate::civil::Date::from_days(epoch.div_euclid(86_400))
          })
          .into_iter()
          .collect()
      })
      .collect()
  }

  #[test]
  fn feeds_fetch_refresh_and_fall_back_to_their_cache() {
    let directory = tempfile::tempdir().unwrap();
    let (options, server) = setup(directory.path(), FILE, 0o600);
    *server.body.lock().unwrap() = Some(ONE);
    let mut worker = Worker::new(options.clone(), server.clone());
    let clock = Cell::new(1000_i64);
    let now = || clock.get();
    assert!(worker.reload(now()));
    // Nothing cached yet: due at once.
    assert!(worker.snapshot().is_empty());
    assert_eq!(worker.next_due(), Some(1000));
    assert!(worker.fetch_due(&now));
    assert_eq!(dates(&worker), vec![vec![3]]);
    assert_eq!(worker.snapshot()[0].color, Some([1.0, 0.0, 0.0, 1.0]));
    assert_eq!(worker.next_due(), Some(1900));
    // Not due: no request.
    assert!(!worker.fetch_due(&now));
    assert_eq!(server.requests.lock().unwrap().len(), 1);
    // Due again: a conditional request, 304, nothing changes.
    clock.set(1900);
    assert!(!worker.fetch_due(&now));
    let requests = server.requests.lock().unwrap().clone();
    assert_eq!(requests[1].0, "https://cal.example/s3cret.ics");
    let tag = format!("\"{}\"", ONE.len());
    assert_eq!(requests[1].1.as_deref(), Some(tag.as_str()));
    // The feed changes.
    *server.body.lock().unwrap() = Some(TWO);
    clock.set(2800);
    assert!(worker.fetch_due(&now));
    assert_eq!(dates(&worker), vec![vec![10]]);
    // Offline: back-off, the copy stays.
    *server.body.lock().unwrap() = None;
    clock.set(3700);
    assert!(!worker.fetch_due(&now));
    assert_eq!(worker.next_due(), Some(3760));
    clock.set(3760);
    assert!(!worker.fetch_due(&now));
    assert_eq!(worker.next_due(), Some(3880));
    assert_eq!(dates(&worker), vec![vec![10]]);
    // A resume makes it due at once.
    worker.all_due(3800);
    assert_eq!(worker.next_due(), Some(3800));
    // A new worker, offline, starts from the cache.
    let mut offline = Worker::new(options, server);
    assert!(offline.reload(5000));
    assert_eq!(dates(&offline), vec![vec![10]]);
    // The cache's names have no URL in them.
    for entry in std::fs::read_dir(directory.path().join("cache")).unwrap() {
      let name = entry.unwrap().file_name().into_string().unwrap();
      assert!(!name.contains("s3cret") && !name.contains("example"));
    }
  }

  #[test]
  fn an_open_file_is_refused_and_a_dropped_subscription_forgotten() {
    let directory = tempfile::tempdir().unwrap();
    let (options, server) = setup(directory.path(), FILE, 0o644);
    *server.body.lock().unwrap() = Some(ONE);
    let mut worker = Worker::new(options.clone(), server.clone());
    worker.reload(0);
    assert_eq!(worker.next_due(), None);
    assert!(!worker.fetch_due(&|| 0));
    assert!(server.requests.lock().unwrap().is_empty());
    std::fs::set_permissions(
      &options.path,
      std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    assert!(worker.reload(0));
    assert!(worker.fetch_due(&|| 0));
    assert_eq!(worker.snapshot().len(), 1);
    let cache = directory.path().join("cache");
    assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 2);
    // Taken out of the file, its calendar and cache go.
    std::fs::write(&options.path, "[]\n").unwrap();
    assert!(worker.reload(0));
    assert!(worker.snapshot().is_empty());
    assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 0);
  }

  #[test]
  fn the_drawing_thread_end_drains_its_socket() {
    let (sender, receiver) = mpsc::channel();
    let (wake, mut waker) = UnixStream::pair().unwrap();
    wake.set_nonblocking(true).unwrap();
    let feeds = Feeds { receiver, wake };
    assert!(feeds.take().is_none());
    for _ in 0..3 {
      sender.send(Vec::new()).unwrap();
      waker.write_all(&[1]).unwrap();
    }
    assert_eq!(feeds.take().map(|list| list.len()), Some(0));
    assert!(feeds.take().is_none());
  }
}
