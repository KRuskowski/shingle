//! The file WCM edits: reading it, writing every change to it at once
//! and reading it again (docs/design/wcm.md, "Live apply" and "Wayfire
//! files").
//!
//! A YAML file is written back to itself. A Wayfire or i3 file is
//! imported and never written: changes go to the YAML destination,
//! Shingle's default file unless `--output` names another
//! (Decision 6). Top-level sections this WCM does not know are kept as
//! they were, so a newer Shingle's options survive an older WCM.

use std::{
  fs, io,
  path::{Path, PathBuf},
};

use serde_yaml::{Mapping, Value};
use shingle_config::{ConfigFormat, ShingleConfig};

use crate::value;

/// The file being edited.
#[derive(Clone, Debug)]
pub struct Document {
  /// The file read at start.
  pub source: PathBuf,
  /// The YAML file every change is written to.
  pub destination: PathBuf,
  /// The format the source was in.
  pub format: ConfigFormat,
  /// The warnings of the import, one line each.
  pub warnings: Vec<String>,
  /// Top-level sections of the YAML that this WCM does not know.
  unknown: Mapping,
}

/// The top-level sections Shingle's YAML has.
fn known_sections() -> Vec<String> {
  let mut names = match value::tree(&ShingleConfig::default()) {
    Value::Mapping(map) => map
      .keys()
      .filter_map(|key| key.as_str().map(str::to_owned))
      .collect(),
    _ => Vec::new(),
  };
  names.push("plugins".into());
  names
}

/// The config in YAML `text`, and the top-level sections set aside
/// because Shingle's YAML has no such section.
///
/// The file is read as written: unlike [`ShingleConfig::parse`], plugins
/// the `plugins` list leaves out keep their options, so that turning one
/// off and on again in WCM loses nothing (docs/design/wcm.md, Decision
/// 21).
pub fn parse_yaml(text: &str) -> Result<(ShingleConfig, Mapping), String> {
  let parsed = serde_yaml::from_str::<Value>(text)
    .map_err(|error| value::clean(&error.to_string()))
    .and_then(|tree| match tree {
      // An empty file is the defaults.
      Value::Null => Ok(ShingleConfig::default()),
      tree => value::from_tree(tree, &ShingleConfig::default()),
    });
  match parsed {
    Ok(config) => Ok((config, Mapping::new())),
    Err(error) => {
      let Ok(Value::Mapping(mut map)) = serde_yaml::from_str::<Value>(text)
      else {
        return Err(error);
      };
      let known = known_sections();
      let mut unknown = Mapping::new();
      for key in map.keys().cloned().collect::<Vec<_>>() {
        let known_name = key
          .as_str()
          .is_some_and(|name| known.iter().any(|k| k == name));
        if !known_name && let Some(section) = map.remove(&key) {
          unknown.insert(key, section);
        }
      }
      if unknown.is_empty() {
        return Err(error);
      }
      let config =
        value::from_tree(Value::Mapping(map), &ShingleConfig::default())?;
      Ok((config, unknown))
    }
  }
}

impl Document {
  /// Reads `source`, whose changes go to `destination`. A missing YAML
  /// source is a new file with the defaults.
  pub fn open(
    source: &Path,
    destination: &Path,
  ) -> Result<(Self, ShingleConfig), String> {
    let yaml = !source.extension().is_some_and(|extension| {
      matches!(extension.to_str(), Some("ini" | "conf" | "i3"))
    });
    let mut document = Self {
      source: source.to_owned(),
      destination: destination.to_owned(),
      format: ConfigFormat::Yaml,
      warnings: Vec::new(),
      unknown: Mapping::new(),
    };
    let config = match fs::read_to_string(source) {
      Err(error) if error.kind() == io::ErrorKind::NotFound && yaml => {
        ShingleConfig::default()
      }
      Err(error) => return Err(format!("{}: {error}", source.display())),
      Ok(text) if yaml && !text.trim_start().starts_with('[') => {
        let (config, unknown) = parse_yaml(&text)
          .map_err(|error| format!("{}: {error}", source.display()))?;
        document.unknown = unknown;
        config
      }
      Ok(_) => {
        let (config, warnings) =
          ShingleConfig::load_with_warnings(Some(source))
            .map_err(|error| value::clean(&error.to_string()))?;
        document.format = config.format;
        document.warnings = warnings.iter().map(ToString::to_string).collect();
        config
      }
    };
    Ok((document, config))
  }

  /// Whether the source is a Wayfire or i3 file that is never written.
  pub fn imported(&self) -> bool {
    self.format != ConfigFormat::Yaml
  }

  /// The YAML text of `config`, with the unknown sections kept.
  pub fn yaml(&self, config: &ShingleConfig) -> Result<String, String> {
    config
      .validate()
      .map_err(|error| value::clean(&error.to_string()))?;
    let mut tree = value::tree(config);
    if let Value::Mapping(map) = &mut tree {
      for (key, section) in &self.unknown {
        map.insert(key.clone(), section.clone());
      }
    }
    serde_yaml::to_string(&tree).map_err(|error| error.to_string())
  }

  /// Writes `config` to the destination at once: to a new file beside
  /// it, synced, then renamed over it, so Shingle's watcher never reads
  /// half a file.
  pub fn save(&self, config: &ShingleConfig) -> Result<(), String> {
    let text = self.yaml(config)?;
    write_atomically(&self.destination, text.as_bytes())
      .map_err(|error| format!("{}: {error}", self.destination.display()))
  }

  /// Reads the destination again, as "Revert to file" does; the source
  /// when nothing was written yet.
  pub fn reread(&mut self) -> Result<ShingleConfig, String> {
    let path = if self.destination.exists() {
      self.destination.clone()
    } else {
      self.source.clone()
    };
    let (document, config) = Self::open(&path, &self.destination)?;
    let source = std::mem::replace(&mut self.source, PathBuf::new());
    *self = Self { source, ..document };
    Ok(config)
  }

  /// Reads the destination as Shingle would, for the status line when
  /// Shingle cannot be asked: `None` when it loads.
  pub fn check_written(&self) -> Option<String> {
    ShingleConfig::load(Some(&self.destination))
      .err()
      .map(|error| value::clean(&error.to_string()))
  }
}

/// Replaces `path` with `bytes` through a synced temporary file and a
/// rename, then syncs the directory.
pub fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
  let parent = path
    .parent()
    .filter(|parent| !parent.as_os_str().is_empty())
    .unwrap_or_else(|| Path::new("."));
  fs::create_dir_all(parent)?;
  let name = path
    .file_name()
    .and_then(|name| name.to_str())
    .ok_or_else(|| io::Error::other("the config path names no file"))?;
  let temporary =
    parent.join(format!(".{name}.wcm-{}.tmp", std::process::id()));
  let result = (|| {
    let mut file = fs::OpenOptions::new()
      .write(true)
      .create(true)
      .truncate(true)
      .open(&temporary)?;
    io::Write::write_all(&mut file, bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, path)?;
    fs::File::open(parent)?.sync_all()
  })();
  if result.is_err() {
    let _ = fs::remove_file(&temporary);
  }
  result
}

#[cfg(test)]
mod tests {
  use super::*;

  fn directory() -> PathBuf {
    crate::test_directory("document")
  }

  #[test]
  fn changes_are_written_atomically_and_read_back() {
    let directory = directory();
    let path = directory.join("shingle.yaml");
    let (document, mut config) = Document::open(&path, &path).unwrap();
    assert!(!document.imported());
    config.tiling.gaps.inner = 17;
    document.save(&config).unwrap();
    let names = fs::read_dir(&directory)
      .unwrap()
      .map(|entry| entry.unwrap().file_name())
      .collect::<Vec<_>>();
    assert_eq!(names, ["shingle.yaml"], "no temporary file is left");
    let loaded = ShingleConfig::load(Some(&path)).unwrap();
    assert_eq!(loaded.tiling.gaps.inner, 17);
    assert_eq!(document.check_written(), None);
    let mut document = document;
    config.tiling.gaps.inner = 3;
    assert_eq!(document.reread().unwrap().tiling.gaps.inner, 17);
    fs::remove_dir_all(directory).unwrap();
  }

  #[test]
  fn unknown_sections_are_kept_and_invalid_configs_never_written() {
    let directory = directory();
    let path = directory.join("shingle.yaml");
    fs::write(
      &path,
      "tiling:\n  minimum_extent: 9\nfuture_plugin:\n  speed: 3\n",
    )
    .unwrap();
    let (document, mut config) = Document::open(&path, &path).unwrap();
    assert_eq!(config.tiling.minimum_extent, 9);
    config.tiling.minimum_extent = 4;
    document.save(&config).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("future_plugin:"), "{text}");
    assert!(text.contains("speed: 3"), "{text}");
    config.focus.highlight.width = 0;
    assert!(document.save(&config).is_err());
    let kept = ShingleConfig::load(Some(&path)).unwrap_err();
    // Unknown sections make Shingle's strict YAML refuse it; read the
    // way WCM does.
    assert!(kept.to_string().contains("future_plugin"), "{kept}");
    let (_, kept) = Document::open(&path, &path).unwrap();
    assert_eq!(kept.focus.highlight.width, 2);
    // A typo inside a known section stays an error.
    fs::write(&path, "tiling:\n  gapz: 1\n").unwrap();
    assert!(Document::open(&path, &path).is_err());
    fs::remove_dir_all(directory).unwrap();
  }

  #[test]
  fn options_of_plugins_turned_off_survive_a_write() {
    let directory = directory();
    let path = directory.join("shingle.yaml");
    fs::write(
      &path,
      "plugins: [command]\nautostart: [waybar]\n\
       animate:\n  open_animation: fire\n",
    )
    .unwrap();
    // Shingle turns them off as it reads the file; WCM keeps them.
    let shingle = ShingleConfig::load(Some(&path)).unwrap();
    assert!(shingle.autostart.is_empty());
    let (document, mut config) = Document::open(&path, &path).unwrap();
    assert_eq!(config.autostart, ["waybar"]);
    config.plugins = None;
    document.save(&config).unwrap();
    let loaded = ShingleConfig::load(Some(&path)).unwrap();
    assert_eq!(loaded.autostart, ["waybar"]);
    assert_eq!(loaded.animate.open_animation, "fire");
    fs::write(&path, "").unwrap();
    assert!(Document::open(&path, &path).is_ok(), "an empty file");
    fs::remove_dir_all(directory).unwrap();
  }

  #[test]
  fn a_wayfire_file_is_imported_and_never_written() {
    let directory = directory();
    let ini = directory.join("wayfire.ini");
    fs::write(
      &ini,
      "[core]\nplugins = simple-tile\n[simple-tile]\ninner_gap_size = 7\n",
    )
    .unwrap();
    let yaml = directory.join("shingle.yaml");
    let (document, config) = Document::open(&ini, &yaml).unwrap();
    assert!(document.imported());
    assert_eq!(config.tiling.gaps.inner, 7);
    document.save(&config).unwrap();
    assert_eq!(
      fs::read_to_string(&ini).unwrap(),
      "[core]\nplugins = simple-tile\n[simple-tile]\ninner_gap_size = 7\n"
    );
    assert_eq!(
      ShingleConfig::load(Some(&yaml)).unwrap().tiling.gaps.inner,
      7
    );
    fs::remove_dir_all(directory).unwrap();
  }
}
