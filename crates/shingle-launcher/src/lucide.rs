//! Lucide's outline icons vendored in `data/icons/lucide` (ISC licence),
//! embedded for the power menu and the launcher's Session entries, and
//! drawn white (docs/design/power-menu.md, Decision 5).
//!
//! Entries name them `shingle-lucide:NAME`, which no icon theme uses, so
//! that [`crate::icon_cache::resolve`] draws them like any other icon,
//! cached with the rest.

use std::sync::Arc;

use crate::icon_cache::{CachedIcon, IconPixels, decode_svg};

/// The prefix of a built-in icon's name.
pub const PREFIX: &str = "shingle-lucide:";

macro_rules! lucide {
  ($name:literal) => {
    (
      $name,
      include_bytes!(concat!("../../../data/icons/lucide/", $name, ".svg"))
        .as_slice(),
    )
  };
}

/// The embedded icons by Lucide's name.
const ICONS: [(&str, &[u8]); 5] = [
  lucide!("lock"),
  lucide!("log-out"),
  lucide!("moon"),
  lucide!("rotate-ccw"),
  lucide!("power"),
];

/// The name entries give the built-in icon `lucide`, such as
/// `shingle-lucide:power`.
pub fn icon_name(lucide: &str) -> String {
  format!("{PREFIX}{lucide}")
}

/// The SVG of the built-in icon `name` (`shingle-lucide:NAME`); `None` for
/// any other name.
pub fn svg(name: &str) -> Option<&'static [u8]> {
  let lucide = name.strip_prefix(PREFIX)?;
  ICONS
    .iter()
    .find(|(known, _)| *known == lucide)
    .map(|(_, svg)| *svg)
}

/// `svg` drawn white into a square of `side` pixels with strokes of
/// `stroke` units of Lucide's 24: `currentColor`, which Lucide strokes
/// with, becomes white.
pub fn draw(svg: &[u8], side: u32, stroke: f32) -> Result<IconPixels, String> {
  let text = std::str::from_utf8(svg)
    .map_err(|error| error.to_string())?
    .replace("currentColor", "#ffffff")
    .replace("stroke-width=\"2\"", &format!("stroke-width=\"{stroke}\""));
  decode_svg(text.as_bytes(), side)
}

/// The built-in icon `name` at `side` pixels with Lucide's own strokes,
/// as the icon cache keeps it; `None` for any other name.
pub fn resolve(name: &str, side: u32) -> Option<CachedIcon> {
  let svg = svg(name)?;
  let pixels = match draw(svg, side, 2.0) {
    Ok(pixels) => Some(Arc::new(pixels)),
    Err(error) => {
      eprintln!("shingle-launcher: icon {name}: {error}");
      None
    }
  };
  Some(CachedIcon {
    source: Default::default(),
    modified: 0,
    pixels,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_icon_draws_white_and_others_are_not_built_in() {
    for (lucide, _) in ICONS {
      let name = icon_name(lucide);
      let icon = resolve(&name, 40).expect("built in");
      let pixels = icon.pixels.expect("drawn");
      assert_eq!((pixels.width, pixels.height), (40, 40));
      let opaque = pixels
        .rgba
        .chunks_exact(4)
        .filter(|pixel| pixel[3] == 255)
        .collect::<Vec<_>>();
      assert!(opaque.len() > 40, "{lucide}: {}", opaque.len());
      assert!(opaque.iter().all(|pixel| pixel[..3] == [255, 255, 255]));
    }
    assert!(svg("firefox").is_none());
    assert!(svg("shingle-lucide:firefox").is_none());
    assert!(resolve("power", 40).is_none());
  }

  #[test]
  fn thinner_strokes_cover_fewer_pixels() {
    let svg = svg(&icon_name("power")).unwrap();
    let covered = |stroke| {
      draw(svg, 48, stroke)
        .unwrap()
        .rgba
        .chunks_exact(4)
        .filter(|pixel| pixel[3] > 128)
        .count()
    };
    assert!(covered(1.5) < covered(2.0));
  }
}
