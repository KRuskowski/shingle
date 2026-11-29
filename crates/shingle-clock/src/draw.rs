//! Draws a [`Layout`] into premultiplied pixels at a device scale, with
//! tiny-skia for the panel, today's highlight and the dots and ab_glyph's
//! coverage for the text. Baselines and pens land on whole device pixels,
//! so that the digits' flat edges are sharp at any scale.

use ab_glyph::{Font, FontArc, PxScale, point};
use tiny_skia::{
  Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform,
};

use crate::layout::{Face, Layout, Rect, Role};

/// How strong the dimmer texts are: weekday names and week numbers.
const DIM: f32 = 0.55;
/// How strong today's highlight is.
const HIGHLIGHT: f32 = 0.16;
/// How strong the event dots are.
const DOT: f32 = 0.85;

/// `colour` with its alpha multiplied by `strength`.
fn faded(colour: [f64; 4], strength: f32) -> [f32; 4] {
  [
    colour[0] as f32,
    colour[1] as f32,
    colour[2] as f32,
    colour[3] as f32 * strength,
  ]
}

fn paint(colour: [f32; 4]) -> Paint<'static> {
  let mut paint = Paint::default();
  paint.set_color(
    Color::from_rgba(colour[0], colour[1], colour[2], colour[3])
      .unwrap_or(Color::WHITE),
  );
  paint.anti_alias = true;
  paint
}

fn rounded(rect: Rect, scale: f32) -> Option<tiny_skia::Path> {
  let (x, y) = (rect.x * scale, rect.y * scale);
  let (width, height) = (rect.width * scale, rect.height * scale);
  let radius = (rect.radius * scale).min(width / 2.0).min(height / 2.0);
  let mut path = PathBuilder::new();
  path.move_to(x + radius, y);
  path.line_to(x + width - radius, y);
  path.quad_to(x + width, y, x + width, y + radius);
  path.line_to(x + width, y + height - radius);
  path.quad_to(x + width, y + height, x + width - radius, y + height);
  path.line_to(x + radius, y + height);
  path.quad_to(x, y + height, x, y + height - radius);
  path.line_to(x, y + radius);
  path.quad_to(x, y, x + radius, y);
  path.close();
  path.finish()
}

/// Blends `colour` (straight alpha) at `coverage` over the premultiplied
/// RGBA pixel at `index`.
fn blend(data: &mut [u8], index: usize, colour: [f32; 4], coverage: f32) {
  let alpha = colour[3] * coverage.clamp(0.0, 1.0);
  if alpha <= 0.0 {
    return;
  }
  let pixel = &mut data[index..index + 4];
  for channel in 0..3 {
    let source = colour[channel] * alpha * 255.0;
    let value = source + f32::from(pixel[channel]) * (1.0 - alpha);
    pixel[channel] = value.round().clamp(0.0, 255.0) as u8;
  }
  let value = alpha * 255.0 + f32::from(pixel[3]) * (1.0 - alpha);
  pixel[3] = value.round().clamp(0.0, 255.0) as u8;
}

/// Draws `layout` at `scale` device pixels per logical pixel in
/// `colour`, over `background` (premultiplied RGBA, transparent for the
/// live widget). Returns `None` for an empty size.
pub fn draw(
  layout: &Layout,
  digits: &FontArc,
  text_face: &FontArc,
  colour: [f64; 4],
  scale: f32,
  background: [f32; 4],
) -> Option<Pixmap> {
  draw_with(layout, digits, text_face, colour, colour, scale, background)
}

/// [`draw`] with the clock's digits, AM or PM and the date above them
/// in `clock_colour`.
pub fn draw_with(
  layout: &Layout,
  digits: &FontArc,
  text_face: &FontArc,
  colour: [f64; 4],
  clock_colour: [f64; 4],
  scale: f32,
  background: [f32; 4],
) -> Option<Pixmap> {
  let width = (layout.width as f32 * scale).round() as u32;
  let height = (layout.height as f32 * scale).round() as u32;
  let mut pixmap = Pixmap::new(width, height)?;
  if background[3] > 0.0 {
    pixmap.fill(
      Color::from_rgba(background[0], background[1], background[2], 1.0)
        .unwrap_or(Color::BLACK),
    );
  }
  if let Some(panel) = layout.panel
    && let Some(path) = rounded(panel, scale)
  {
    pixmap.fill_path(
      &path,
      &paint([0.0, 0.0, 0.0, 0.28]),
      FillRule::Winding,
      Transform::identity(),
      None,
    );
    let stroke = Stroke {
      width: scale.max(1.0),
      ..Stroke::default()
    };
    pixmap.stroke_path(
      &path,
      &paint([1.0, 1.0, 1.0, 0.12]),
      &stroke,
      Transform::identity(),
      None,
    );
  }
  for today in layout.today.iter().chain(&layout.highlights) {
    let Some(path) = rounded(*today, scale) else {
      continue;
    };
    pixmap.fill_path(
      &path,
      &paint(faded(colour, HIGHLIGHT)),
      FillRule::Winding,
      Transform::identity(),
      None,
    );
  }
  for dot in &layout.dots {
    if let Some(path) =
      PathBuilder::from_circle(dot.x * scale, dot.y * scale, dot.radius * scale)
    {
      pixmap.fill_path(
        &path,
        &paint(faded(dot.color.unwrap_or(colour), DOT)),
        FillRule::Winding,
        Transform::identity(),
        None,
      );
    }
  }
  let stride = width as usize * 4;
  let data = pixmap.data_mut();
  for text in &layout.texts {
    let font = match text.face {
      Face::Digits => digits,
      Face::Text => text_face,
    };
    let strength = match text.role {
      Role::Header | Role::Week => DIM,
      _ => 1.0,
    };
    let base = match text.role {
      Role::Digits | Role::Meridiem | Role::Date => clock_colour,
      _ => colour,
    };
    let colour = faded(base, strength);
    let px = text.px * scale;
    let unit = px / font.height_unscaled();
    let baseline = (text.baseline * scale).round();
    let mut pen = (text.x * scale).round();
    for c in text.text.chars() {
      let id = font.glyph_id(c);
      let glyph =
        id.with_scale_and_position(PxScale::from(px), point(pen, baseline));
      pen += font.h_advance_unscaled(id) * unit;
      let Some(outlined) = font.outline_glyph(glyph) else {
        continue;
      };
      let bounds = outlined.px_bounds();
      outlined.draw(|x, y, coverage| {
        let x = bounds.min.x as i64 + i64::from(x);
        let y = bounds.min.y as i64 + i64::from(y);
        if x < 0 || y < 0 || x >= i64::from(width) || y >= i64::from(height) {
          return;
        }
        let index = y as usize * stride + x as usize * 4;
        blend(data, index, colour, coverage);
      });
    }
  }
  Some(pixmap)
}

/// Copies premultiplied RGBA pixels into `ARGB8888` (`B, G, R, A` in
/// memory), the `wl_shm` format every compositor has.
pub fn to_argb8888(rgba: &[u8], argb: &mut [u8]) {
  for (source, target) in rgba.chunks_exact(4).zip(argb.chunks_exact_mut(4)) {
    target[0] = source[2];
    target[1] = source[1];
    target[2] = source[0];
    target[3] = source[3];
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{
    civil::month_grid,
    layout::{Content, layout},
  };

  fn sample(panel: bool) -> (Layout, crate::font::Faces) {
    let faces = crate::font::bundled();
    let content = Content {
      digits: "10:40".into(),
      meridiem: None,
      date: "2026-11-29".into(),
      title: "November 2026".into(),
      weekdays: ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].map(str::to_owned),
      grid: month_grid(2026, 11, 1),
      today: Some(29),
      events: [(3, None), (12, Some([1.0, 0.0, 0.0, 1.0]))]
        .into_iter()
        .collect(),
      week_numbers: false,
      year: None,
    };
    let laid = layout(&content, &faces.digits, &faces.text, 96.0, panel);
    (laid, faces)
  }

  /// The rows whose pixels in `columns` have alpha above `threshold`.
  fn inked_rows(
    pixmap: &Pixmap,
    columns: std::ops::Range<u32>,
    threshold: u8,
  ) -> Option<(u32, u32)> {
    let rows: Vec<u32> = (0..pixmap.height())
      .filter(|&y| {
        columns.clone().any(|x| {
          pixmap
            .pixel(x, y)
            .is_some_and(|pixel| pixel.alpha() > threshold)
        })
      })
      .collect();
    Some((*rows.first()?, *rows.last()?))
  }

  #[test]
  fn the_drawn_digits_and_grid_are_equally_tall() {
    let (laid, faces) = sample(false);
    for scale in [1.0, 1.25, 1.5, 2.0] {
      let pixmap =
        draw(&laid, &faces.digits, &faces.text, [1.0; 4], scale, [0.0; 4])
          .unwrap();
      assert_eq!(pixmap.width(), (laid.width as f32 * scale).round() as u32);
      let digits_right = (laid.grid_span.0 * scale * 0.9) as u32;
      let grid =
        (laid.grid_span.0 * scale) as u32..(laid.grid_span.1 * scale) as u32;
      let digits_top = (laid.digits_ink.0 * scale) as u32;
      // Only rows from the digits' top: the date sits above.
      let (top, bottom) = inked_rows(&pixmap, 0..digits_right, 128)
        .map(|(_, bottom)| (digits_top, bottom))
        .unwrap();
      // The highlight is fainter than the threshold, and the dot is in
      // the first week; the weekday names are dimmed.
      let (grid_top, grid_bottom) = inked_rows(&pixmap, grid, 100)
        .map(|(_, bottom)| {
          let first = (digits_top..bottom)
            .find(|&y| {
              (grid_start(&laid, scale)..grid_end(&laid, scale)).any(|x| {
                pixmap.pixel(x, y).is_some_and(|pixel| pixel.alpha() > 100)
              })
            })
            .unwrap();
          (first, bottom)
        })
        .unwrap();
      assert!(grid_top.abs_diff(top) <= 2, "{scale}: {grid_top} {top}");
      // Round digits overshoot the baseline by up to 3 % of their
      // height, differently in `10:40` and `30`.
      let overshoot = (0.03 * 96.0 * scale).ceil() as u32;
      assert!(
        grid_bottom.abs_diff(bottom) <= overshoot,
        "{scale}: {grid_bottom} {bottom}"
      );
    }
  }

  fn grid_start(laid: &Layout, scale: f32) -> u32 {
    (laid.grid_span.0 * scale) as u32
  }

  fn grid_end(laid: &Layout, scale: f32) -> u32 {
    (laid.grid_span.1 * scale) as u32
  }

  #[test]
  fn the_background_shows_only_where_nothing_is_drawn() {
    let (laid, faces) = sample(true);
    let pixmap =
      draw(&laid, &faces.digits, &faces.text, [1.0; 4], 1.0, [0.0; 4]).unwrap();
    // The corner is outside the rounded panel; its middle is the panel.
    assert_eq!(pixmap.pixel(0, 0).unwrap().alpha(), 0);
    let middle = pixmap.pixel(3, pixmap.height() / 2).unwrap();
    assert!(middle.alpha() > 50, "{}", middle.alpha());
    let opaque = draw(
      &laid,
      &faces.digits,
      &faces.text,
      [1.0; 4],
      1.0,
      [0.1, 0.1, 0.1, 1.0],
    )
    .unwrap();
    assert_eq!(opaque.pixel(0, 0).unwrap().alpha(), 255);
  }

  #[test]
  fn dots_take_their_subscription_colour() {
    let (laid, faces) = sample(false);
    let pixmap =
      draw(&laid, &faces.digits, &faces.text, [1.0; 4], 2.0, [0.0; 4]).unwrap();
    let centre = |day: u32| {
      let dot = laid.dots.iter().find(|dot| dot.day == day).unwrap();
      let pixel = pixmap
        .pixel((dot.x * 2.0) as u32, (dot.y * 2.0) as u32)
        .unwrap()
        .demultiply();
      (pixel.red(), pixel.green(), pixel.blue(), pixel.alpha())
    };
    let (red, green, blue, alpha) = centre(3);
    assert!(red > 240 && green > 240 && blue > 240 && alpha > 200);
    let (red, green, blue, alpha) = centre(12);
    assert!(red > 240 && green < 10 && blue < 10 && alpha > 200);
  }

  #[test]
  fn the_digits_can_have_a_colour_of_their_own() {
    let (laid, faces) = sample(false);
    let green = [0.0, 1.0, 0.0, 1.0];
    let pixmap = draw_with(
      &laid,
      &faces.digits,
      &faces.text,
      [1.0; 4],
      green,
      1.0,
      [0.0; 4],
    )
    .unwrap();
    // Count saturated pixels of each colour in the clock's and the
    // calendar's columns.
    let count = |columns: std::ops::Range<u32>,
                 want: fn(u8, u8, u8) -> bool| {
      let mut found = 0;
      for y in 0..pixmap.height() {
        for x in columns.clone() {
          let pixel = pixmap.pixel(x, y).unwrap().demultiply();
          if pixel.alpha() > 200
            && want(pixel.red(), pixel.green(), pixel.blue())
          {
            found += 1;
          }
        }
      }
      found
    };
    let is_green = |r: u8, g: u8, b: u8| g > 200 && r < 40 && b < 40;
    let is_white = |r: u8, g: u8, b: u8| r > 200 && g > 200 && b > 200;
    let clock = 0..laid.grid_span.0 as u32 - 20;
    let calendar = laid.grid_span.0 as u32..pixmap.width();
    assert!(count(clock.clone(), is_green) > 500);
    assert_eq!(count(clock, is_white), 0);
    assert!(count(calendar.clone(), is_white) > 200);
    assert_eq!(count(calendar, is_green), 0);
  }

  #[test]
  fn pixels_are_swizzled_for_wl_shm() {
    let mut argb = [0_u8; 8];
    to_argb8888(&[1, 2, 3, 4, 5, 6, 7, 8], &mut argb);
    assert_eq!(argb, [3, 2, 1, 4, 7, 6, 5, 8]);
  }
}
