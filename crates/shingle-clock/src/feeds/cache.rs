//! The last copy of each subscription, in
//! `$XDG_CACHE_HOME/shingle/calendars/`, so that the dots show at start
//! and offline. Each subscription has two files named by the SHA-256 of
//! its URL (never the URL itself): `<hash>.ics`, the calendar as served,
//! and `<hash>.json`, its `ETag`, `Last-Modified` and when it was
//! fetched. The directory is mode 0700 and the files 0600, written to a
//! temporary file and renamed, so that a reader never sees half a file.

use std::{
  fs::{self, OpenOptions},
  io::{self, Write},
  os::unix::fs::{DirBuilderExt, OpenOptionsExt},
  path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

/// What is kept besides the calendar.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Validators {
  /// The `ETag` served with it.
  #[serde(default)]
  pub etag: Option<String>,
  /// The `Last-Modified` served with it.
  #[serde(default)]
  pub last_modified: Option<String>,
  /// When it was last fetched or found unchanged, in epoch seconds.
  #[serde(default)]
  pub fetched: i64,
}

/// A cached calendar.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
  /// The calendar as served.
  pub body: Vec<u8>,
  /// Its validators.
  pub validators: Validators,
}

/// The cache directory.
#[derive(Clone, Debug)]
pub struct Cache {
  directory: PathBuf,
}

/// The default directory, `$XDG_CACHE_HOME/shingle/calendars`.
pub fn default_directory() -> Option<PathBuf> {
  let cache = std::env::var_os("XDG_CACHE_HOME")
    .filter(|value| !value.is_empty())
    .map(PathBuf::from)
    .or_else(|| {
      std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache"))
    })?;
  Some(cache.join("shingle/calendars"))
}

/// The file name stem of `url`'s files: 32 hex digits of its SHA-256.
pub fn key(url: &str) -> String {
  let digest = ring::digest::digest(&ring::digest::SHA256, url.as_bytes());
  digest.as_ref()[..16]
    .iter()
    .map(|byte| format!("{byte:02x}"))
    .collect()
}

fn is_key(stem: &str) -> bool {
  stem.len() == 32 && stem.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Writes `bytes` to `path` through a temporary file, mode 0600.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
  let temporary = path.with_extension("tmp");
  let mut file = OpenOptions::new()
    .write(true)
    .create(true)
    .truncate(true)
    .mode(0o600)
    .open(&temporary)?;
  file.write_all(bytes)?;
  file.sync_data()?;
  drop(file);
  fs::rename(&temporary, path)
}

impl Cache {
  /// The cache in `directory`.
  pub fn new(directory: PathBuf) -> Self {
    Self { directory }
  }

  /// The directory.
  pub fn directory(&self) -> &Path {
    &self.directory
  }

  fn paths(&self, url: &str) -> (PathBuf, PathBuf) {
    let key = key(url);
    (
      self.directory.join(format!("{key}.ics")),
      self.directory.join(format!("{key}.json")),
    )
  }

  /// The cached copy of `url`, if any.
  pub fn load(&self, url: &str) -> Option<Entry> {
    let (body, meta) = self.paths(url);
    let body = fs::read(body).ok()?;
    let validators = fs::read(meta)
      .ok()
      .and_then(|text| serde_json::from_slice(&text).ok())
      .unwrap_or_default();
    Some(Entry { body, validators })
  }

  fn make_directory(&self) -> io::Result<()> {
    fs::DirBuilder::new()
      .recursive(true)
      .mode(0o700)
      .create(&self.directory)
  }

  /// Keeps `entry` as the copy of `url`.
  pub fn store(&self, url: &str, entry: &Entry) -> io::Result<()> {
    self.make_directory()?;
    let (body, _) = self.paths(url);
    write_private(&body, &entry.body)?;
    self.store_validators(url, &entry.validators)
  }

  /// Replaces the validators of `url`'s copy, after a `304`.
  pub fn store_validators(
    &self,
    url: &str,
    validators: &Validators,
  ) -> io::Result<()> {
    self.make_directory()?;
    let (_, meta) = self.paths(url);
    let text = serde_json::to_vec(validators).map_err(io::Error::other)?;
    write_private(&meta, &text)
  }

  /// Removes the copies of every URL but `keep`'s: a subscription taken
  /// out of the file leaves nothing of its calendar behind. Only files
  /// named as this cache names them are touched.
  pub fn prune(&self, keep: &[&str]) -> io::Result<usize> {
    let kept: Vec<String> = keep.iter().map(|url| key(url)).collect();
    let entries = match fs::read_dir(&self.directory) {
      Ok(entries) => entries,
      Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
      Err(error) => return Err(error),
    };
    let mut removed = 0;
    for entry in entries.flatten() {
      let path = entry.path();
      let (Some(stem), Some(extension)) = (
        path.file_stem().and_then(|stem| stem.to_str()),
        path.extension().and_then(|extension| extension.to_str()),
      ) else {
        continue;
      };
      if is_key(stem)
        && ["ics", "json", "tmp"].contains(&extension)
        && !kept.iter().any(|key| key == stem)
      {
        fs::remove_file(&path)?;
        removed += 1;
      }
    }
    Ok(removed)
  }
}

#[cfg(test)]
mod tests {
  use std::os::unix::fs::PermissionsExt;

  use super::*;

  const URL: &str =
    "https://calendar.google.com/calendar/ical/secret/basic.ics";

  fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
  }

  #[test]
  fn copies_round_trip_privately_under_hashed_names() {
    let directory = tempfile::tempdir().unwrap();
    let cache = Cache::new(directory.path().join("shingle/calendars"));
    assert_eq!(cache.load(URL), None);
    let entry = Entry {
      body: b"BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n".to_vec(),
      validators: Validators {
        etag: Some("\"abc\"".into()),
        last_modified: Some("Sun, 29 Nov 2026 10:00:00 GMT".into()),
        fetched: 1_795_996_800,
      },
    };
    cache.store(URL, &entry).unwrap();
    assert_eq!(cache.load(URL), Some(entry.clone()));
    assert_eq!(mode(cache.directory()), 0o700);
    let names: Vec<String> = fs::read_dir(cache.directory())
      .unwrap()
      .map(|entry| entry.unwrap().file_name().into_string().unwrap())
      .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    for name in &names {
      assert!(!name.contains("secret") && !name.contains("google"));
      assert!(name.starts_with(&key(URL)));
      assert_eq!(mode(&cache.directory().join(name)), 0o600);
    }
    // A 304 updates the validators only.
    let validators = Validators {
      fetched: 1_795_997_000,
      ..entry.validators.clone()
    };
    cache.store_validators(URL, &validators).unwrap();
    assert_eq!(cache.load(URL).unwrap().validators, validators);
    assert_eq!(cache.load(URL).unwrap().body, entry.body);
  }

  #[test]
  fn keys_are_stable_hex_digests() {
    assert_eq!(key(URL), key(URL));
    assert_ne!(key(URL), key("https://example.org/other.ics"));
    assert_eq!(key(URL).len(), 32);
    // SHA-256 of "abc" starts ba7816bf...
    assert_eq!(&key("abc")[..8], "ba7816bf");
  }

  #[test]
  fn pruning_removes_only_dropped_subscriptions() {
    let directory = tempfile::tempdir().unwrap();
    let cache = Cache::new(directory.path().to_owned());
    assert_eq!(cache.prune(&[]).unwrap(), 0);
    let entry = Entry {
      body: b"x".to_vec(),
      validators: Validators::default(),
    };
    let other = "https://example.org/other.ics";
    cache.store(URL, &entry).unwrap();
    cache.store(other, &entry).unwrap();
    fs::write(directory.path().join("notes.txt"), "mine").unwrap();
    assert_eq!(cache.prune(&[URL]).unwrap(), 2);
    assert!(cache.load(URL).is_some());
    assert!(cache.load(other).is_none());
    assert!(directory.path().join("notes.txt").exists());
  }
}
