//! The toolbar's icons: Lucide's outline SVGs vendored in
//! `data/icons/lucide` (ISC licence), embedded, drawn white with resvg
//! and kept once drawn at a size.

use std::{
  collections::HashMap,
  sync::{Mutex, OnceLock},
};

use resvg::usvg::{self, TreeParsing};
use shingle_config::ScreenshotTool;
use tiny_skia::{Pixmap, Transform};

use crate::toolbar::{Button, Mode};

macro_rules! lucide {
  ($name:literal) => {
    (
      $name,
      include_bytes!(concat!("../../../data/icons/lucide/", $name, ".svg"))
        .as_slice(),
    )
  };
}

/// The Lucide icon of `button`, as (name, SVG); `None` for the colour
/// presets and the width, which are drawn as dots.
pub fn lucide(button: Button) -> Option<(&'static str, &'static [u8])> {
  Some(match button {
    Button::Mode(Mode::Region) => lucide!("scan"),
    Button::Mode(Mode::Window) => lucide!("app-window"),
    Button::Mode(Mode::Screen) => lucide!("monitor"),
    Button::Tool(ScreenshotTool::Move) => lucide!("mouse-pointer"),
    Button::Tool(ScreenshotTool::Pen) => lucide!("pencil"),
    Button::Tool(ScreenshotTool::Box) => lucide!("square"),
    Button::Tool(ScreenshotTool::Arrow) => lucide!("move-up-right"),
    Button::Tool(ScreenshotTool::Text) => lucide!("type"),
    Button::Tool(ScreenshotTool::Highlighter) => lucide!("highlighter"),
    Button::Tool(ScreenshotTool::Pixelate) => lucide!("grid-3x3"),
    Button::Undo => lucide!("undo-2"),
    Button::Redo => lucide!("redo-2"),
    Button::Copy => lucide!("copy"),
    Button::Save => lucide!("save"),
    Button::Colour(_) | Button::Width => return None,
  })
}

/// `svg` drawn white into a square of `side` pixels; `None` when it does
/// not parse. `currentColor`, which Lucide strokes with, becomes white.
pub fn rasterize(svg: &[u8], side: u32) -> Option<Pixmap> {
  let text = std::str::from_utf8(svg)
    .ok()?
    .replace("currentColor", "#ffffff");
  let tree =
    usvg::Tree::from_data(text.as_bytes(), &usvg::Options::default()).ok()?;
  let mut pixmap = Pixmap::new(side, side)?;
  let size = tree.size;
  let scale = (side as f32 / size.width()).min(side as f32 / size.height());
  let transform = Transform::from_scale(scale, scale);
  resvg::Tree::from_usvg(&tree).render(transform, &mut pixmap.as_mut());
  Some(pixmap)
}

/// The icon of `button` at `side` pixels, drawn once and then kept.
pub fn icon(button: Button, side: u32) -> Option<Pixmap> {
  static CACHE: OnceLock<Mutex<HashMap<(&'static str, u32), Pixmap>>> =
    OnceLock::new();
  let (name, svg) = lucide(button)?;
  let cache = CACHE.get_or_init(Default::default);
  let mut cache = cache.lock().unwrap_or_else(|error| error.into_inner());
  if let Some(pixmap) = cache.get(&(name, side)) {
    return Some(pixmap.clone());
  }
  let pixmap = rasterize(svg, side)?;
  cache.insert((name, side), pixmap.clone());
  Some(pixmap)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_icon_parses_and_draws_white() {
    let buttons = ScreenshotTool::ALL
      .into_iter()
      .map(Button::Tool)
      .chain(Mode::ALL.into_iter().map(Button::Mode))
      .chain([Button::Undo, Button::Redo, Button::Copy, Button::Save]);
    for button in buttons {
      let pixmap = icon(button, 24).unwrap_or_else(|| panic!("{button:?}"));
      let opaque = pixmap
        .pixels()
        .iter()
        .filter(|pixel| pixel.alpha() == 255)
        .collect::<Vec<_>>();
      assert!(opaque.len() > 20, "{button:?}: {}", opaque.len());
      assert!(
        opaque
          .iter()
          .all(|pixel| (pixel.red(), pixel.green(), pixel.blue())
            == (255, 255, 255)),
        "{button:?}"
      );
    }
    assert!(lucide(Button::Width).is_none());
    assert!(rasterize(b"not svg", 24).is_none());
  }
}
