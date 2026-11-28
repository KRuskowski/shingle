//! Where Ctrl+S saves: the configured directory, else the XDG pictures
//! directory's `Screenshots`, and a timestamped name that is free.

use std::{
  ffi::OsString,
  path::{Path, PathBuf},
};

/// The directory `$XDG_PICTURES_DIR` names in `user-dirs.dirs` text, with
/// `$HOME` expanded, as xdg-user-dirs writes it.
pub fn pictures_dir(user_dirs: &str, home: &Path) -> Option<PathBuf> {
  for line in user_dirs.lines() {
    let line = line.trim();
    let Some(value) = line.strip_prefix("XDG_PICTURES_DIR=") else {
      continue;
    };
    let value = value.trim().trim_matches('"');
    let path = if let Some(rest) = value.strip_prefix("$HOME") {
      home.join(rest.trim_start_matches('/'))
    } else {
      PathBuf::from(value)
    };
    // xdg-user-dirs sets a disabled directory to $HOME itself.
    if path.is_absolute() && path != home {
      return Some(path);
    }
  }
  None
}

/// The directory screenshots are saved to: `configured` with `~/`
/// expanded, else `$XDG_PICTURES_DIR/Screenshots`, else
/// `~/Pictures/Screenshots`. `var` reads the environment and `read` a
/// file.
pub fn directory(
  configured: &str,
  var: impl Fn(&str) -> Option<OsString>,
  read: impl Fn(&Path) -> Option<String>,
) -> PathBuf {
  let home = var("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
  let configured = configured.trim();
  if !configured.is_empty() {
    return match configured.strip_prefix("~/") {
      Some(rest) => home.join(rest),
      None if configured == "~" => home,
      None => PathBuf::from(configured),
    };
  }
  let config = var("XDG_CONFIG_HOME")
    .map(PathBuf::from)
    .filter(|path| path.is_absolute())
    .unwrap_or_else(|| home.join(".config"));
  let pictures = var("XDG_PICTURES_DIR")
    .map(PathBuf::from)
    .filter(|path| path.is_absolute())
    .or_else(|| {
      read(&config.join("user-dirs.dirs"))
        .and_then(|text| pictures_dir(&text, &home))
    })
    .unwrap_or_else(|| home.join("Pictures"));
  pictures.join("Screenshots")
}

/// A local time, as the name shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
  /// The year.
  pub year: i32,
  /// The month, 1–12.
  pub month: u32,
  /// The day, 1–31.
  pub day: u32,
  /// The hour, 0–23.
  pub hour: u32,
  /// The minute.
  pub minute: u32,
  /// The second.
  pub second: u32,
}

impl Stamp {
  /// The local time now.
  pub fn now() -> Self {
    let mut seconds: libc::time_t = 0;
    // SAFETY: `time` writes the time to the pointer it is given.
    unsafe { libc::time(&mut seconds) };
    // SAFETY: an all-zero `tm` is valid, and localtime_r fills it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the call.
    unsafe { libc::localtime_r(&seconds, &mut tm) };
    Self {
      year: tm.tm_year + 1900,
      month: (tm.tm_mon + 1) as u32,
      day: tm.tm_mday as u32,
      hour: tm.tm_hour as u32,
      minute: tm.tm_min as u32,
      second: tm.tm_sec as u32,
    }
  }

  /// `Screenshot_YYYY-MM-DD_HH-MM-SS`.
  pub fn name(self) -> String {
    format!(
      "Screenshot_{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
      self.year, self.month, self.day, self.hour, self.minute, self.second
    )
  }
}

/// A file in `directory` named after `stamp` that `exists` says is free:
/// `NAME.png`, else `NAME_2.png` and on.
pub fn free_path(
  directory: &Path,
  stamp: Stamp,
  exists: impl Fn(&Path) -> bool,
) -> PathBuf {
  let name = stamp.name();
  let first = directory.join(format!("{name}.png"));
  if !exists(&first) {
    return first;
  }
  (2..)
    .map(|number| directory.join(format!("{name}_{number}.png")))
    .find(|path| !exists(path))
    .expect("an unbounded range finds a free name")
}

/// Where to save for `--path` `requested`: into it when it is a directory
/// (or ends in `/`), else that file; without it into `directory`.
pub fn target(
  requested: Option<&Path>,
  directory: &Path,
  stamp: Stamp,
) -> PathBuf {
  let exists = |path: &Path| path.exists();
  match requested {
    Some(path)
      if path.is_dir() || path.as_os_str().to_string_lossy().ends_with('/') =>
    {
      free_path(path, stamp, exists)
    }
    Some(path) => path.to_owned(),
    None => free_path(directory, stamp, exists),
  }
}

/// Writes `png` to `path`, creating its directory, through a temporary
/// file renamed into place so that no half-written image is ever seen.
pub fn write(path: &Path, png: &[u8]) -> std::io::Result<()> {
  if let Some(parent) = path
    .parent()
    .filter(|parent| !parent.as_os_str().is_empty())
  {
    std::fs::create_dir_all(parent)?;
  }
  let mut partial = path.as_os_str().to_owned();
  partial.push(".part");
  let partial = PathBuf::from(partial);
  std::fs::write(&partial, png)?;
  std::fs::rename(&partial, path)
}

#[cfg(test)]
mod tests {
  use std::collections::HashMap;

  use super::*;

  const STAMP: Stamp = Stamp {
    year: 2026,
    month: 11,
    day: 8,
    hour: 9,
    minute: 5,
    second: 3,
  };

  fn environment(
    pairs: &[(&str, &str)],
  ) -> impl Fn(&str) -> Option<OsString> + use<> {
    let map = pairs
      .iter()
      .map(|(key, value)| (key.to_string(), OsString::from(value)))
      .collect::<HashMap<_, _>>();
    move |key| map.get(key).cloned()
  }

  #[test]
  fn the_pictures_directory_comes_from_user_dirs() {
    let home = Path::new("/home/k");
    let text = "# comment\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\n\
                XDG_PICTURES_DIR=\"$HOME/Bilder\"\n";
    assert_eq!(pictures_dir(text, home), Some("/home/k/Bilder".into()));
    assert_eq!(
      pictures_dir("XDG_PICTURES_DIR=\"/data/pics\"", home),
      Some("/data/pics".into())
    );
    assert_eq!(pictures_dir("XDG_PICTURES_DIR=\"$HOME/\"", home), None);
    assert_eq!(pictures_dir("", home), None);
  }

  #[test]
  fn the_directory_falls_back_to_pictures() {
    let none = |_: &Path| None;
    let var = environment(&[("HOME", "/home/k")]);
    assert_eq!(
      directory("", &var, none),
      PathBuf::from("/home/k/Pictures/Screenshots")
    );
    assert_eq!(
      directory("~/Shots", &var, none),
      PathBuf::from("/home/k/Shots")
    );
    assert_eq!(directory("/srv/x", &var, none), PathBuf::from("/srv/x"));
    let dirs = |path: &Path| {
      (path == Path::new("/cfg/user-dirs.dirs"))
        .then(|| "XDG_PICTURES_DIR=\"$HOME/Bilder\"".to_owned())
    };
    let var = environment(&[("HOME", "/home/k"), ("XDG_CONFIG_HOME", "/cfg")]);
    assert_eq!(
      directory("", &var, dirs),
      PathBuf::from("/home/k/Bilder/Screenshots")
    );
    let var = environment(&[("HOME", "/home/k"), ("XDG_PICTURES_DIR", "/p")]);
    assert_eq!(directory("", &var, dirs), PathBuf::from("/p/Screenshots"));
  }

  #[test]
  fn names_are_timestamped_and_free() {
    assert_eq!(STAMP.name(), "Screenshot_2026-11-08_09-05-03");
    let taken = |path: &Path| {
      let name = path.file_name().unwrap().to_string_lossy().into_owned();
      name == "Screenshot_2026-11-08_09-05-03.png"
        || name == "Screenshot_2026-11-08_09-05-03_2.png"
    };
    assert_eq!(
      free_path(Path::new("/d"), STAMP, taken),
      PathBuf::from("/d/Screenshot_2026-11-08_09-05-03_3.png")
    );
    assert_eq!(
      free_path(Path::new("/d"), STAMP, |_| false),
      PathBuf::from("/d/Screenshot_2026-11-08_09-05-03.png")
    );
    let now = Stamp::now();
    assert!(now.year >= 2024 && (1..=12).contains(&now.month));
  }

  #[test]
  fn files_are_written_whole_into_new_directories() {
    let temporary = tempfile::tempdir().unwrap();
    let directory = temporary.path().join("a/b");
    let path = target(None, &directory, STAMP);
    write(&path, b"png").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"png");
    let second = target(None, &directory, STAMP);
    assert_ne!(second, path);
    let into = target(Some(&directory), Path::new("/unused"), STAMP);
    assert_eq!(into.parent(), Some(directory.as_path()));
    let file = temporary.path().join("exact.png");
    assert_eq!(target(Some(&file), Path::new("/unused"), STAMP), file);
    assert!(
      !directory
        .join(format!("{}.png.part", STAMP.name()))
        .exists()
    );
  }
}
