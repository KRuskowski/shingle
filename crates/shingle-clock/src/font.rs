//! The widget's faces, found with fontdb among the fonts fontconfig's
//! directories hold (`~/.fonts` and `~/.local/share/fonts` among them):
//! the configured family at the configured weight for the digits and at
//! the regular weight for the date and the calendar. Without that family
//! the first installed of [`MONOSPACE`], else any monospace family, is
//! used and a warning logged; without any, the Inter that Shingle
//! bundles.

use ab_glyph::FontArc;
use fontdb::{Database, Family, Query, Source, Stretch, Style, Weight};

/// Inter Regular, the font Shingle's frontend bundles: the last resort.
const BUNDLED: &[u8] =
  include_bytes!("../../shingle-frontend/fonts/Inter-Regular.ttf");

/// Monospace families tried, in order, when the configured one is
/// missing.
pub const MONOSPACE: &[&str] = &[
  "DejaVu Sans Mono",
  "Noto Sans Mono",
  "Liberation Mono",
  "Hack",
  "Source Code Pro",
];

/// The regular weight, for the date and the calendar.
const REGULAR: u16 = 400;

/// The widget's faces.
#[derive(Clone)]
pub struct Faces {
  /// The clock's digits.
  pub digits: FontArc,
  /// The date, the month's title and the calendar.
  pub text: FontArc,
  /// Which faces these are, for the log.
  pub description: String,
}

/// The family to use for `requested` among the installed `families`,
/// each with whether it is monospaced, and whether it is a fallback;
/// `None` when no family will do.
pub fn choose_family(
  requested: &str,
  families: &[(String, bool)],
) -> Option<(String, bool)> {
  let installed = |name: &str| {
    families
      .iter()
      .find(|(family, _)| family.eq_ignore_ascii_case(name))
      .map(|(family, _)| family.clone())
  };
  if let Some(family) = installed(requested.trim()) {
    return Some((family, false));
  }
  MONOSPACE
    .iter()
    .find_map(|name| installed(name))
    .or_else(|| {
      let mut monospaced: Vec<&String> = families
        .iter()
        .filter(|(_, monospaced)| *monospaced)
        .map(|(family, _)| family)
        .collect();
      monospaced.sort();
      monospaced.first().map(|family| (*family).clone())
    })
    .map(|family| (family, true))
}

fn face(database: &Database, family: &str, weight: u16) -> Option<FontArc> {
  let id = database.query(&Query {
    families: &[Family::Name(family)],
    weight: Weight(weight),
    stretch: Stretch::Normal,
    style: Style::Normal,
  })?;
  let (data, index) =
    database.with_face_data(id, |data, index| (data.to_vec(), index))?;
  ab_glyph::FontVec::try_from_vec_and_index(data, index)
    .ok()
    .map(FontArc::new)
}

fn face_name(database: &Database, family: &str, weight: u16) -> String {
  let id = database.query(&Query {
    families: &[Family::Name(family)],
    weight: Weight(weight),
    stretch: Stretch::Normal,
    style: Style::Normal,
  });
  let info = id.and_then(|id| database.face(id));
  match info {
    Some(info) => {
      let path = match &info.source {
        Source::File(path) | Source::SharedFile(path, _) => {
          path.display().to_string()
        }
        Source::Binary(_) => "memory".into(),
      };
      format!("{family} {} ({path})", info.weight.0)
    }
    None => format!("{family} {weight}"),
  }
}

/// The faces for `family` at `weight`; logs a fallback on standard
/// error.
pub fn load(family: &str, weight: u16) -> Faces {
  let mut database = Database::new();
  database.load_system_fonts();
  let families: Vec<(String, bool)> = database
    .faces()
    .filter_map(|info| {
      info
        .families
        .first()
        .map(|(name, _)| (name.clone(), info.monospaced))
    })
    .collect();
  let chosen = choose_family(family, &families);
  match &chosen {
    Some((name, true)) => eprintln!(
      "shingle-clock: no font family {family:?}; using the monospace \
       {name:?} instead"
    ),
    None => eprintln!(
      "shingle-clock: no font family {family:?} and no monospace font; \
       using the bundled Inter"
    ),
    Some((_, false)) => {}
  }
  let bundled = || FontArc::try_from_slice(BUNDLED).expect("Inter parses");
  let Some((name, _)) = chosen else {
    return Faces {
      digits: bundled(),
      text: bundled(),
      description: "the bundled Inter".into(),
    };
  };
  let digits = face(&database, &name, weight);
  let text = face(&database, &name, REGULAR);
  if digits.is_none() || text.is_none() {
    eprintln!("shingle-clock: cannot read {name:?}; using the bundled Inter");
  }
  Faces {
    description: format!(
      "digits {}, text {}",
      face_name(&database, &name, weight),
      face_name(&database, &name, REGULAR)
    ),
    digits: digits.unwrap_or_else(bundled),
    text: text.unwrap_or_else(bundled),
  }
}

/// The bundled Inter for both faces, for tests and screenshots that must
/// not depend on installed fonts.
pub fn bundled() -> Faces {
  let font = FontArc::try_from_slice(BUNDLED).expect("Inter parses");
  Faces {
    digits: font.clone(),
    text: font,
    description: "the bundled Inter".into(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn families(names: &[(&str, bool)]) -> Vec<(String, bool)> {
    names
      .iter()
      .map(|(name, monospaced)| ((*name).to_owned(), *monospaced))
      .collect()
  }

  #[test]
  fn the_configured_family_wins_in_any_case() {
    let installed = families(&[
      ("DejaVu Sans Mono", true),
      ("Fira Mono", true),
      ("Inter", false),
    ]);
    assert_eq!(
      choose_family("fira mono", &installed),
      Some(("Fira Mono".into(), false))
    );
    assert_eq!(
      choose_family("Inter", &installed),
      Some(("Inter".into(), false))
    );
  }

  #[test]
  fn a_missing_family_falls_back_to_a_monospace_one() {
    let installed = families(&[
      ("Zed Mono", true),
      ("Noto Sans Mono", true),
      ("Inter", false),
    ]);
    assert_eq!(
      choose_family("Fira Mono", &installed),
      Some(("Noto Sans Mono".into(), true))
    );
    let installed = families(&[("Zed Mono", true), ("Abc Mono", true)]);
    assert_eq!(
      choose_family("Fira Mono", &installed),
      Some(("Abc Mono".into(), true))
    );
    assert_eq!(
      choose_family("Fira Mono", &families(&[("Inter", false)])),
      None
    );
  }

  #[test]
  fn the_bundled_font_parses() {
    use ab_glyph::Font;
    let faces = bundled();
    assert!(faces.digits.glyph_id('0').0 != 0);
  }
}
