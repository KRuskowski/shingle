//! Lucide's outline icons from data/icons/lucide (ISC licence), drawn
//! white and tinted by Gloomy, as the sidebar and the controls use them.

use gloomy_core::{
  GloomyRenderer, svg_loader::load_svg_texture, texture::Texture,
};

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
pub const ICONS: &[(&str, &[u8])] = &[
  lucide!("settings"),
  lucide!("monitor"),
  lucide!("layout-grid"),
  lucide!("layers"),
  lucide!("crosshair"),
  lucide!("grid-3x3"),
  lucide!("sparkles"),
  lucide!("keyboard"),
  lucide!("terminal"),
  lucide!("app-window"),
  lucide!("mouse"),
  lucide!("moon"),
  lucide!("lock"),
  lucide!("rocket"),
  lucide!("camera"),
  lucide!("power"),
  lucide!("clock"),
  lucide!("search"),
  lucide!("undo-2"),
  lucide!("redo-2"),
  lucide!("history"),
  lucide!("rotate-ccw"),
  lucide!("x"),
  lucide!("check"),
  lucide!("circle-check"),
  lucide!("triangle-alert"),
  lucide!("info"),
  lucide!("plus"),
  lucide!("trash-2"),
  lucide!("chevron-right"),
  lucide!("chevron-down"),
  lucide!("chevron-up"),
  lucide!("puzzle"),
  lucide!("scroll-text"),
  lucide!("arrow-up"),
  lucide!("arrow-down"),
  lucide!("grip-vertical"),
  lucide!("refresh-cw"),
  lucide!("play"),
  lucide!("circle"),
];

/// The sizes, in logical pixels, icons are drawn at.
pub const SIZES: [u32; 3] = [14, 16, 18];

/// The texture name of icon `name` at `size` logical pixels.
pub fn texture(name: &str, size: u32) -> String {
  format!("lucide:{name}@{size}")
}

/// `svg` with Lucide's `currentColor` strokes in white, upside down.
///
/// Gloomy's image shader (gloomy-core src/shaders/image.wgsl) puts a
/// texture's last row at the top of the quad, so icons drawn as they are
/// came out upside down; the drawing is turned over first to cancel that
/// (docs/design/wcm.md, Decision 30).
pub fn white_svg(svg: &[u8]) -> Vec<u8> {
  let text = String::from_utf8_lossy(svg).replace("currentColor", "#ffffff");
  let opened = text
    .find("<svg")
    .and_then(|start| text[start..].find('>').map(|end| start + end + 1));
  let closed = text.rfind("</svg>");
  match (opened, closed) {
    (Some(opened), Some(closed)) if opened <= closed => format!(
      "{}<g transform=\"matrix(1 0 0 -1 0 24)\">{}</g>{}",
      &text[..opened],
      &text[opened..closed],
      &text[closed..]
    ),
    _ => text,
  }
  .into_bytes()
}

/// Every icon at every size for `scale` device pixels a logical one,
/// as textures named by [`texture`].
pub fn textures(
  device: &wgpu::Device,
  queue: &wgpu::Queue,
  scale: f32,
) -> Vec<(String, Texture)> {
  let mut textures = Vec::new();
  for (name, svg) in ICONS {
    let svg = white_svg(svg);
    for size in SIZES {
      let pixels = (size as f32 * scale).round().max(1.0) as u32;
      match load_svg_texture(device, queue, &svg, pixels, pixels) {
        Ok(drawn) => textures.push((texture(name, size), drawn)),
        Err(error) => eprintln!("shingle-wcm: icon {name}: {error}"),
      }
    }
  }
  textures
}

/// Hands `textures` to `renderer`.
pub fn register(
  renderer: &mut GloomyRenderer,
  textures: Vec<(String, Texture)>,
) {
  for (name, drawn) in textures {
    renderer.register_texture(name, drawn);
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::schema::Page;

  #[test]
  fn every_page_icon_is_embedded_and_white() {
    for page in Page::ALL {
      assert!(
        ICONS.iter().any(|(name, _)| *name == page.icon()),
        "{}",
        page.icon()
      );
    }
    for (name, svg) in ICONS {
      let white = String::from_utf8(white_svg(svg)).unwrap();
      assert!(!white.contains("currentColor"), "{name}");
      assert!(white.contains("#ffffff"), "{name}");
      assert!(
        white.contains("<g transform=\"matrix(1 0 0 -1 0 24)\">")
          && white.trim_end().ends_with("</g></svg>"),
        "{name} is turned over inside the svg element"
      );
    }
    assert_eq!(texture("x", 16), "lucide:x@16");
  }
}
