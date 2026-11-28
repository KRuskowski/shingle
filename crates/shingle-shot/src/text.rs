//! Text, in the Inter that Shingle bundles, measured and drawn into
//! tiny-skia pixmaps with ab_glyph.

use ab_glyph::{Font as _, FontArc, PxScale, ScaleFont, point};
use tiny_skia::Pixmap;

use crate::{annotation::Measure, render::Paint};

/// Inter Regular, the font Shingle's frontend and shingle-lock bundle.
const BUNDLED: &[u8] =
  include_bytes!("../../shingle-frontend/fonts/Inter-Regular.ttf");

/// The labels' and the toolbar's font.
#[derive(Clone)]
pub struct Font {
  font: FontArc,
}

impl Default for Font {
  fn default() -> Self {
    Self::bundled()
  }
}

impl Font {
  /// The bundled Inter.
  pub fn bundled() -> Self {
    Self {
      font: FontArc::try_from_slice(BUNDLED).expect("the bundled font parses"),
    }
  }

  /// The ascent at `size` pixels: from a line's top to its baseline.
  pub fn ascent(&self, size: f32) -> f32 {
    self.font.as_scaled(PxScale::from(size)).ascent()
  }

  /// Draws `text` at `size` pixels in `paint` with its line's top left
  /// corner at (`x`, `y`) of `pixmap`, which starts at `origin`.
  pub fn draw(
    &self,
    pixmap: &mut Pixmap,
    origin: (i32, i32),
    (x, y): (f32, f32),
    text: &str,
    size: f32,
    paint: Paint,
  ) {
    let scaled = self.font.as_scaled(PxScale::from(size));
    let baseline = y + scaled.ascent() - origin.1 as f32;
    let mut caret = x - origin.0 as f32;
    let mut previous = None;
    let width = pixmap.width() as i32;
    let height = pixmap.height() as i32;
    let data = pixmap.data_mut();
    for character in text.chars() {
      let id = scaled.glyph_id(character);
      if let Some(previous) = previous {
        caret += scaled.kern(previous, id);
      }
      previous = Some(id);
      let glyph =
        id.with_scale_and_position(PxScale::from(size), point(caret, baseline));
      caret += scaled.h_advance(id);
      let Some(outlined) = self.font.outline_glyph(glyph) else {
        continue;
      };
      let bounds = outlined.px_bounds();
      let left = bounds.min.x as i32;
      let top = bounds.min.y as i32;
      outlined.draw(|gx, gy, coverage| {
        let px = left + gx as i32;
        let py = top + gy as i32;
        if px < 0 || py < 0 || px >= width || py >= height {
          return;
        }
        let index = (py as usize * width as usize + px as usize) * 4;
        blend(&mut data[index..index + 4], paint, coverage);
      });
    }
  }
}

/// Blends `paint` at `coverage` over one premultiplied pixel.
fn blend(pixel: &mut [u8], paint: Paint, coverage: f32) {
  let alpha = (paint.a as f32 / 255.0) * coverage.clamp(0.0, 1.0);
  if alpha <= 0.0 {
    return;
  }
  let keep = 1.0 - alpha;
  let source = [paint.c0, paint.c1, paint.c2];
  for (channel, value) in pixel.iter_mut().take(3).zip(source) {
    *channel = (f32::from(value) * alpha + f32::from(*channel) * keep)
      .round()
      .min(255.0) as u8;
  }
  pixel[3] = (255.0 * alpha + f32::from(pixel[3]) * keep)
    .round()
    .min(255.0) as u8;
}

impl Measure for Font {
  fn width(&self, text: &str, size: f32) -> f32 {
    let scaled = self.font.as_scaled(PxScale::from(size));
    let mut width = 0.0;
    let mut previous = None;
    for character in text.chars() {
      let id = scaled.glyph_id(character);
      if let Some(previous) = previous {
        width += scaled.kern(previous, id);
      }
      width += scaled.h_advance(id);
      previous = Some(id);
    }
    width
  }

  fn line_height(&self, size: f32) -> f32 {
    let scaled = self.font.as_scaled(PxScale::from(size));
    scaled.ascent() - scaled.descent()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn text_is_measured_and_drawn() {
    let font = Font::bundled();
    let narrow = font.width("ii", 20.0);
    let wide = font.width("WW", 20.0);
    assert!(wide > narrow * 1.5, "{narrow} {wide}");
    assert!(
      (font.width("abc", 40.0) - 2.0 * font.width("abc", 20.0)).abs() < 0.01
    );
    assert!(font.line_height(20.0) > 15.0);
    let mut pixmap = Pixmap::new(60, 30).unwrap();
    pixmap.fill(tiny_skia::Color::BLACK);
    let white = Paint {
      c0: 255,
      c1: 255,
      c2: 255,
      a: 255,
    };
    font.draw(&mut pixmap, (100, 100), (102.0, 102.0), "H", 24.0, white);
    let lit = pixmap
      .data()
      .chunks_exact(4)
      .filter(|pixel| pixel[0] > 200)
      .count();
    assert!(lit > 30, "{lit}");
    // Nothing is drawn left of the text's origin.
    for y in 0..30 {
      let index = (y * 60) * 4;
      assert_eq!(pixmap.data()[index], 0);
    }
  }
}
