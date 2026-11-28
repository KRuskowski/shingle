//! Drawing with tiny-skia: the frozen capture, dimmed outside the region,
//! the annotations, the region's outline, the loupe, the hints and the
//! frosted toolbar, one damaged rectangle at a time; and the exported
//! image (docs/design/screenshot.md, section 5).
//!
//! Every pixmap here holds the capture's own byte order, B, G, R, A,
//! which is `wl_shm`'s ARGB8888 in memory: tiny-skia blends its first
//! three channels alike, so colours are handed to it with red and blue
//! swapped ([`Paint`]) and nothing is converted until the PNG.

use std::hash::{DefaultHasher, Hash, Hasher};

use shingle_config::ScreenshotTool;
use tiny_skia::{
  BlendMode, Color, FillRule, FilterQuality, LineCap, LineJoin, Mask,
  Paint as SkiaPaint, PathBuilder, Pattern, Pixmap, PixmapPaint,
  Rect as SkiaRect, SpreadMode, Stroke, StrokeDash, Transform,
};

use crate::{
  annotation::{
    Annotation, Colour, Measure, Shape, arrow_head, highlighter_width,
    text_padding,
  },
  geometry::{Handle, Point, Rect, Scale},
  icons,
  model::{Model, TextEdit},
  text::Font,
  toolbar::{Button, MODE_TOP, Mode, ModeBar, Toolbar, logical_height},
};

/// How many source pixels the loupe shows across.
const LOUPE_PIXELS: i32 = 15;
/// Its side in logical pixels.
const LOUPE_SIZE: f64 = 120.0;
/// Its distance from the pointer.
const LOUPE_OFFSET: f64 = 24.0;
/// The toolbar's corner radius.
const BAR_RADIUS: f32 = 10.0;
/// The darkening of the toolbar's blurred capture.
const BAR_DARKEN: f32 = 0.55;
/// The blur radius behind the toolbar, in logical pixels.
const BAR_BLUR: f64 = 14.0;
/// Points of a stroke being drawn per damage item, so that a growing
/// stroke damages only its end.
const STROKE_CHUNK: usize = 24;
/// The hint shown while choosing in `mode`: that the screen is frozen,
/// what a click or drag does, and the keys.
pub fn hint(mode: Mode) -> String {
  let action = match mode {
    Mode::Region => "Drag a region",
    Mode::Window => "Click a window",
    Mode::Screen => "Click a screen",
  };
  format!(
    "Frozen  \u{b7}  {action}  \u{b7}  R region, W window, S screen  \u{b7}  \
     Esc to cancel"
  )
}

/// A colour in the pixmaps' byte order: B, G, R and straight alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Paint {
  /// The first byte, blue.
  pub c0: u8,
  /// The second, green.
  pub c1: u8,
  /// The third, red.
  pub c2: u8,
  /// Alpha.
  pub a: u8,
}

impl From<Colour> for Paint {
  fn from(colour: Colour) -> Self {
    Self {
      c0: colour.b,
      c1: colour.g,
      c2: colour.r,
      a: colour.a,
    }
  }
}

impl Paint {
  fn skia(self) -> SkiaPaint<'static> {
    let mut paint = SkiaPaint::default();
    paint.set_color(Color::from_rgba8(self.c0, self.c1, self.c2, self.a));
    paint.anti_alias = true;
    paint
  }
}

/// White at `alpha`.
fn white(alpha: f32) -> Paint {
  Colour::WHITE.with_alpha(alpha).into()
}

/// Black at `alpha`.
fn black(alpha: f32) -> Paint {
  Colour::BLACK.with_alpha(alpha).into()
}

/// One output's capture.
#[derive(Clone, Copy)]
pub struct Frozen<'a> {
  /// B, G, R, A rows from the top, alpha 255.
  pub bgra: &'a [u8],
  /// Width in pixels.
  pub width: u32,
  /// Height in pixels.
  pub height: u32,
}

impl Frozen<'_> {
  /// All of it.
  pub fn bounds(&self) -> Rect {
    Rect::new(0, 0, self.width as i32, self.height as i32)
  }

  /// The pixel at (`x`, `y`), black outside.
  pub fn pixel(&self, x: i32, y: i32) -> [u8; 4] {
    if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
      return [0, 0, 0, 255];
    }
    let index = (y as usize * self.width as usize + x as usize) * 4;
    let pixel = &self.bgra[index..index + 4];
    [pixel[0], pixel[1], pixel[2], 255]
  }
}

/// Darkens a byte by `keep` (0–256 of 256).
fn darken(byte: u8, keep: u32) -> u8 {
  ((u32::from(byte) * keep) >> 8) as u8
}

/// A pixmap of `area` holding the capture, darkened by `dim` outside
/// `clear`.
pub fn base(
  frozen: &Frozen,
  area: Rect,
  clear: Option<Rect>,
  dim: f32,
) -> Pixmap {
  let mut pixmap =
    Pixmap::new(area.width.max(1) as u32, area.height.max(1) as u32)
      .expect("a non-empty area");
  let keep = ((1.0 - dim.clamp(0.0, 1.0)) * 256.0).round() as u32;
  let stride = area.width as usize * 4;
  let bounds = frozen.bounds();
  let data = pixmap.data_mut();
  for row in 0..area.height {
    let y = area.y + row;
    let line = &mut data[row as usize * stride..(row as usize + 1) * stride];
    if y < 0 || y >= bounds.height {
      for pixel in line.chunks_exact_mut(4) {
        pixel.copy_from_slice(&[0, 0, 0, 255]);
      }
      continue;
    }
    let source_row = y as usize * frozen.width as usize * 4;
    let (clear_left, clear_right) = match clear {
      Some(clear) if y >= clear.y && y < clear.bottom() => {
        (clear.x, clear.right())
      }
      _ => (i32::MAX, i32::MAX),
    };
    for (column, pixel) in line.chunks_exact_mut(4).enumerate() {
      let x = area.x + column as i32;
      if x < 0 || x >= bounds.width {
        pixel.copy_from_slice(&[0, 0, 0, 255]);
        continue;
      }
      let index = source_row + x as usize * 4;
      let source = &frozen.bgra[index..index + 3];
      if x >= clear_left && x < clear_right {
        pixel.copy_from_slice(&[source[0], source[1], source[2], 255]);
      } else {
        pixel.copy_from_slice(&[
          darken(source[0], keep),
          darken(source[1], keep),
          darken(source[2], keep),
          255,
        ]);
      }
    }
  }
  pixmap
}

/// A smooth path through `points`, moved by `-origin`: quadratic curves
/// through the midpoints, as pens draw.
fn smooth_path(
  points: &[Point],
  origin: (i32, i32),
) -> Option<tiny_skia::Path> {
  let shift =
    |point: Point| (point.x - origin.0 as f32, point.y - origin.1 as f32);
  let mut path = PathBuilder::new();
  let (x, y) = shift(*points.first()?);
  path.move_to(x, y);
  match points.len() {
    1 => path.line_to(x + 0.01, y),
    2 => {
      let (x, y) = shift(points[1]);
      path.line_to(x, y);
    }
    _ => {
      for pair in points.windows(2).skip(1) {
        let (cx, cy) = shift(pair[0]);
        let (nx, ny) = shift(pair[1]);
        path.quad_to(cx, cy, (cx + nx) / 2.0, (cy + ny) / 2.0);
      }
      let (x, y) = shift(*points.last()?);
      path.line_to(x, y);
    }
  }
  path.finish()
}

/// A rounded rectangle's path.
fn rounded(
  x: f32,
  y: f32,
  width: f32,
  height: f32,
  radius: f32,
) -> Option<tiny_skia::Path> {
  let radius = radius.min(width / 2.0).min(height / 2.0).max(0.0);
  // The circle's control point distance for a quarter.
  let k = radius * 0.552_284_8;
  let mut path = PathBuilder::new();
  path.move_to(x + radius, y);
  path.line_to(x + width - radius, y);
  path.cubic_to(
    x + width - radius + k,
    y,
    x + width,
    y + radius - k,
    x + width,
    y + radius,
  );
  path.line_to(x + width, y + height - radius);
  path.cubic_to(
    x + width,
    y + height - radius + k,
    x + width - radius + k,
    y + height,
    x + width - radius,
    y + height,
  );
  path.line_to(x + radius, y + height);
  path.cubic_to(
    x + radius - k,
    y + height,
    x,
    y + height - radius + k,
    x,
    y + height - radius,
  );
  path.line_to(x, y + radius);
  path.cubic_to(x, y + radius - k, x + radius - k, y, x + radius, y);
  path.close();
  path.finish()
}

fn stroke(width: f32, cap: LineCap, join: LineJoin) -> Stroke {
  Stroke {
    width,
    line_cap: cap,
    line_join: join,
    ..Stroke::default()
  }
}

/// The average colour of `block` of the capture.
fn average(frozen: &Frozen, block: Rect) -> Paint {
  let block = block.intersect(frozen.bounds());
  let mut sums = [0_u64; 3];
  let mut count = 0_u64;
  for y in block.y..block.bottom() {
    for x in block.x..block.right() {
      let pixel = frozen.pixel(x, y);
      for (sum, value) in sums.iter_mut().zip(pixel) {
        *sum += u64::from(value);
      }
      count += 1;
    }
  }
  let mean = |sum: u64| sum.checked_div(count).unwrap_or(0) as u8;
  Paint {
    c0: mean(sums[0]),
    c1: mean(sums[1]),
    c2: mean(sums[2]),
    a: 255,
  }
}

/// The block side of a pixelated box for a stroke width.
pub fn pixel_block(width: f32) -> i32 {
  (width * 3.0).round().max(8.0) as i32
}

/// Draws `annotations` into `pixmap`, which starts at `origin` in the
/// output's pixels, cut to `clip` (the region) when given; pixelated
/// boxes read `frozen`.
pub fn draw_annotations(
  pixmap: &mut Pixmap,
  origin: (i32, i32),
  annotations: &[Annotation],
  clip: Option<Rect>,
  frozen: &Frozen,
  font: &Font,
) {
  let area = Rect::new(
    origin.0,
    origin.1,
    pixmap.width() as i32,
    pixmap.height() as i32,
  );
  let mask = clip.and_then(|clip| {
    let clip = clip.translate(-origin.0, -origin.1);
    let whole = Rect::new(0, 0, area.width, area.height);
    if clip.intersect(whole) == whole {
      return None;
    }
    let mut mask = Mask::new(pixmap.width(), pixmap.height())?;
    let rect = SkiaRect::from_xywh(
      clip.x as f32,
      clip.y as f32,
      clip.width.max(0) as f32,
      clip.height.max(0) as f32,
    )?;
    mask.fill_path(
      &PathBuilder::from_rect(rect),
      FillRule::Winding,
      false,
      Transform::identity(),
    );
    Some(mask)
  });
  let mask = mask.as_ref();
  let clip_area = clip.map_or(area, |clip| clip.intersect(area));
  if clip_area.is_empty() {
    return;
  }
  for annotation in annotations {
    if annotation.bounds(font).intersect(clip_area).is_empty() {
      continue;
    }
    draw_annotation(pixmap, origin, annotation, mask, clip_area, frozen, font);
  }
}

fn draw_annotation(
  pixmap: &mut Pixmap,
  origin: (i32, i32),
  annotation: &Annotation,
  mask: Option<&Mask>,
  area: Rect,
  frozen: &Frozen,
  font: &Font,
) {
  let paint = Paint::from(annotation.colour).skia();
  let shift =
    |point: Point| (point.x - origin.0 as f32, point.y - origin.1 as f32);
  let width = annotation.width.max(1.0);
  let identity = Transform::identity();
  match &annotation.shape {
    Shape::Pen(points) => {
      if let Some(path) = smooth_path(points, origin) {
        let stroke = stroke(width, LineCap::Round, LineJoin::Round);
        pixmap.stroke_path(&path, &paint, &stroke, identity, mask);
      }
    }
    Shape::Highlighter(points) => {
      if let Some(path) = smooth_path(points, origin) {
        let mut paint = Paint::from(annotation.colour.with_alpha(0.55)).skia();
        paint.blend_mode = BlendMode::Multiply;
        let stroke =
          stroke(highlighter_width(width), LineCap::Round, LineJoin::Round);
        pixmap.stroke_path(&path, &paint, &stroke, identity, mask);
      }
    }
    Shape::Box(a, b) => {
      let (x0, y0) = shift(*a);
      let (x1, y1) = shift(*b);
      if let Some(rect) =
        SkiaRect::from_ltrb(x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1))
      {
        let stroke = stroke(width, LineCap::Square, LineJoin::Miter);
        pixmap.stroke_path(
          &PathBuilder::from_rect(rect),
          &paint,
          &stroke,
          identity,
          mask,
        );
      }
    }
    Shape::Arrow(a, b) => {
      let (x0, y0) = shift(*a);
      let (x1, y1) = shift(*b);
      let (dx, dy) = (x1 - x0, y1 - y0);
      let length = dx.hypot(dy);
      if length < 1.0 {
        return;
      }
      let (ux, uy) = (dx / length, dy / length);
      let head = arrow_head(width).min(length * 0.8);
      let half = head * 0.55;
      let (bx, by) = (x1 - ux * head, y1 - uy * head);
      let mut shaft = PathBuilder::new();
      shaft.move_to(x0, y0);
      // Into the head a little, so that no seam shows.
      shaft.line_to(bx + ux * head * 0.3, by + uy * head * 0.3);
      if let Some(path) = shaft.finish() {
        let stroke = stroke(width, LineCap::Round, LineJoin::Round);
        pixmap.stroke_path(&path, &paint, &stroke, identity, mask);
      }
      let mut tip = PathBuilder::new();
      tip.move_to(x1, y1);
      tip.line_to(bx - uy * half, by + ux * half);
      tip.line_to(bx + uy * half, by - ux * half);
      tip.close();
      if let Some(path) = tip.finish() {
        pixmap.fill_path(&path, &paint, FillRule::Winding, identity, mask);
        let edge = stroke(width * 0.5, LineCap::Round, LineJoin::Round);
        pixmap.stroke_path(&path, &paint, &edge, identity, mask);
      }
    }
    Shape::Text { text, size, .. } => {
      let (x, y, box_width, box_height) = annotation.text_box(font);
      let (x, y) = shift(Point::new(x, y));
      let dark_text = annotation.colour.luminance() < 0.25;
      let pill = if dark_text { white(0.82) } else { black(0.62) };
      if let Some(path) = rounded(x, y, box_width, box_height, box_height / 2.0)
      {
        pixmap.fill_path(
          &path,
          &pill.skia(),
          FillRule::Winding,
          identity,
          mask,
        );
      }
      let (pad_x, pad_y) = text_padding(*size);
      font.draw(
        pixmap,
        (0, 0),
        (x + pad_x, y + pad_y),
        text,
        *size,
        annotation.colour.into(),
      );
    }
    Shape::Pixelate(a, b) => {
      let rect = Rect::from_corners(*a, *b).intersect(frozen.bounds());
      let block = pixel_block(width);
      let visible = rect.intersect(area);
      if visible.is_empty() {
        return;
      }
      let first_x = rect.x + (visible.x - rect.x) / block * block;
      let first_y = rect.y + (visible.y - rect.y) / block * block;
      let mut y = first_y;
      while y < visible.bottom() {
        let mut x = first_x;
        while x < visible.right() {
          let cell = Rect::new(x, y, block, block).intersect(rect);
          let shown = cell.intersect(visible).translate(-origin.0, -origin.1);
          if let Some(skia) = SkiaRect::from_xywh(
            shown.x as f32,
            shown.y as f32,
            shown.width as f32,
            shown.height as f32,
          ) {
            let mut paint = average(frozen, cell).skia();
            paint.anti_alias = false;
            pixmap.fill_rect(skia, &paint, identity, mask);
          }
          x += block;
        }
        y += block;
      }
    }
  }
}

/// The region exported: the capture of the region with the annotations.
pub fn export(
  frozen: &Frozen,
  region: Rect,
  annotations: &[Annotation],
  font: &Font,
) -> Pixmap {
  let region = region.intersect(frozen.bounds());
  let mut pixmap = base(frozen, region, Some(region), 0.0);
  draw_annotations(
    &mut pixmap,
    (region.x, region.y),
    annotations,
    Some(region),
    frozen,
    font,
  );
  pixmap
}

/// `pixmap` (B, G, R, A) as a PNG.
pub fn encode_png(pixmap: &Pixmap) -> Result<Vec<u8>, String> {
  let mut rgba = Vec::with_capacity(pixmap.data().len());
  for pixel in pixmap.data().chunks_exact(4) {
    rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
  }
  let mut bytes = Vec::new();
  {
    let mut encoder =
      png::Encoder::new(&mut bytes, pixmap.width(), pixmap.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder.set_filter(png::FilterType::Paeth);
    let mut writer = encoder
      .write_header()
      .map_err(|error| format!("PNG: {error}"))?;
    writer
      .write_image_data(&rgba)
      .map_err(|error| format!("PNG: {error}"))?;
  }
  Ok(bytes)
}

/// A box blur of `radius` over `width` × `height` B, G, R, A pixels,
/// three passes each way, which is close to a Gaussian.
pub fn box_blur(pixels: &mut [u8], width: usize, height: usize, radius: usize) {
  if radius == 0 || width == 0 || height == 0 {
    return;
  }
  let mut scratch = vec![0_u8; pixels.len()];
  for _ in 0..3 {
    blur_pass(pixels, &mut scratch, width, height, radius, true);
    blur_pass(&scratch, pixels, width, height, radius, false);
  }
}

/// One pass of [`box_blur`]: from `source` into `target`, along rows
/// when `horizontal`, else down columns; edges repeat.
fn blur_pass(
  source: &[u8],
  target: &mut [u8],
  width: usize,
  height: usize,
  radius: usize,
  horizontal: bool,
) {
  let (lines, length) = if horizontal {
    (height, width)
  } else {
    (width, height)
  };
  let index = |line: usize, position: usize| {
    if horizontal {
      (line * width + position) * 4
    } else {
      (position * width + line) * 4
    }
  };
  let span = (2 * radius + 1) as u32;
  for line in 0..lines {
    let mut sums = [0_u32; 4];
    let at = |position: isize| {
      index(line, position.clamp(0, length as isize - 1) as usize)
    };
    for offset in -(radius as isize)..=radius as isize {
      let start = at(offset);
      for (sum, value) in sums.iter_mut().zip(&source[start..start + 4]) {
        *sum += u32::from(*value);
      }
    }
    for position in 0..length {
      let out = index(line, position);
      for channel in 0..4 {
        target[out + channel] = (sums[channel] / span) as u8;
      }
      let leaving = at(position as isize - radius as isize);
      let entering = at(position as isize + radius as isize + 1);
      for channel in 0..4 {
        sums[channel] = sums[channel] + u32::from(source[entering + channel])
          - u32::from(source[leaving + channel]);
      }
    }
  }
}

/// The blurred, darkened capture behind a toolbar, kept while the bar
/// stays in place.
pub struct BarBackdrop {
  /// The output and bar it was made for.
  pub key: (usize, Rect),
  /// The bar's pixels.
  pub pixmap: Pixmap,
}

impl BarBackdrop {
  /// The backdrop of `bar` on output `output` of `frozen` at `scale`.
  pub fn new(output: usize, bar: Rect, frozen: &Frozen, scale: Scale) -> Self {
    let radius = (BAR_BLUR * scale.x).round().max(1.0) as i32;
    let outer = bar.inflate(radius * 2);
    let mut pixmap = base(frozen, outer, Some(outer), 0.0);
    let (width, height) = (pixmap.width() as usize, pixmap.height() as usize);
    box_blur(pixmap.data_mut(), width, height, radius as usize / 2);
    let keep = ((1.0 - BAR_DARKEN) * 256.0) as u32;
    let mut inner =
      Pixmap::new(bar.width.max(1) as u32, bar.height.max(1) as u32)
        .expect("a non-empty bar");
    let stride = width * 4;
    let inner_stride = bar.width as usize * 4;
    for row in 0..bar.height as usize {
      let source =
        (row + 2 * radius as usize) * stride + 2 * radius as usize * 4;
      let line = &pixmap.data()[source..source + inner_stride];
      let target =
        &mut inner.data_mut()[row * inner_stride..(row + 1) * inner_stride];
      for (out, pixel) in target.chunks_exact_mut(4).zip(line.chunks_exact(4)) {
        out.copy_from_slice(&[
          darken(pixel[0], keep),
          darken(pixel[1], keep),
          darken(pixel[2], keep),
          255,
        ]);
      }
    }
    Self {
      key: (output, bar),
      pixmap: inner,
    }
  }
}

/// What one frame of an output shows, as items with their bounds, so that
/// only the items that changed are drawn again.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Items(pub Vec<(u64, Rect)>);

fn hashed(value: impl Hash) -> u64 {
  let mut hasher = DefaultHasher::new();
  value.hash(&mut hasher);
  hasher.finish()
}

fn hashed_debug(value: &impl std::fmt::Debug) -> u64 {
  hashed(format!("{value:?}"))
}

impl Items {
  /// The rectangles that differ from `previous`: those of items that
  /// came, went or changed, merged where they overlap.
  pub fn damage(&self, previous: &Items) -> Vec<Rect> {
    let mut rects = Vec::new();
    for item in &self.0 {
      if !previous.0.contains(item) {
        rects.push(item.1);
      }
    }
    for item in &previous.0 {
      if !self.0.contains(item) {
        rects.push(item.1);
      }
    }
    merge(rects)
  }
}

/// `rects` with every overlapping pair joined, empty ones dropped.
pub fn merge(rects: Vec<Rect>) -> Vec<Rect> {
  let mut merged: Vec<Rect> = Vec::new();
  for rect in rects.into_iter().filter(|rect| !rect.is_empty()) {
    let mut rect = rect;
    loop {
      let Some(index) = merged
        .iter()
        .position(|other| !other.inflate(1).intersect(rect).is_empty())
      else {
        break;
      };
      rect = rect.union(merged.swap_remove(index));
    }
    merged.push(rect);
  }
  merged
}

/// What the scene of one output needs besides the model.
pub struct Scene<'a> {
  /// The model.
  pub model: &'a Model,
  /// The output, by index.
  pub output: usize,
  /// Its capture.
  pub frozen: Frozen<'a>,
  /// Its scale.
  pub scale: Scale,
  /// The font.
  pub font: &'a Font,
  /// How much is darkened outside the region.
  pub dim: f32,
}

/// The pill of the hint while choosing, as (x, y, width, height).
fn hint_box(scene: &Scene) -> (f32, f32, f32, f32) {
  let size = scene.scale.length(13.0);
  let (pad_x, pad_y) = (scene.scale.length(14.0), scene.scale.length(7.0));
  let width = scene.font.width(&hint(scene.model.mode), size) + 2.0 * pad_x;
  let height = scene.font.line_height(size) + 2.0 * pad_y;
  let x = (scene.frozen.width as f32 - width) / 2.0;
  // Below the mode bar.
  let top = scene
    .scale
    .length((MODE_TOP + logical_height() + 8.0) as f32);
  (x.max(0.0), top, width, height)
}

/// The mode bar on the scene's output, while choosing.
fn mode_bar_of(scene: &Scene) -> Option<ModeBar> {
  scene
    .model
    .mode_bar()
    .filter(|(on, _)| *on == scene.output)
    .map(|(_, bar)| bar)
}

/// The frosted panel behind the toolbar and the mode bar, or the panel
/// whose backdrop is `backdrop`.
pub fn panel_rect(model: &Model, output: usize) -> Option<Rect> {
  if let Some((on, bar)) = model.toolbar() {
    return (on == output).then_some(bar.rect);
  }
  model
    .mode_bar()
    .filter(|(on, _)| *on == output)
    .map(|(_, bar)| bar.rect)
}

/// The text of the size readout of `rect`.
pub fn size_text(rect: Rect) -> String {
  format!("{} \u{d7} {}", rect.width, rect.height)
}

/// Where a readout pill goes: below the region's bottom left, else inside
/// it.
fn readout_box(
  scene: &Scene,
  region: Rect,
  text: &str,
) -> (f32, f32, f32, f32) {
  let size = scene.scale.length(12.0);
  let pad_x = scene.scale.length(9.0);
  let pad_y = scene.scale.length(4.0);
  let width = scene.font.width(text, size) + 2.0 * pad_x;
  let height = scene.font.line_height(size) + 2.0 * pad_y;
  let gap = scene.scale.length(8.0);
  let below = region.bottom() as f32 + gap;
  let y = if below + height <= scene.frozen.height as f32 {
    below
  } else {
    (region.bottom() as f32 - gap - height).max(0.0)
  };
  let x = (region.x as f32)
    .min(scene.frozen.width as f32 - width)
    .max(0.0);
  (x, y, width, height)
}

/// Where the loupe goes for the pointer at `point`: below right of it,
/// flipped near the output's edges.
fn loupe_rect(scene: &Scene, point: Point) -> Rect {
  let side = (LOUPE_SIZE * scene.scale.x).round() as i32;
  let offset = (LOUPE_OFFSET * scene.scale.x).round() as i32;
  let caption = (22.0 * scene.scale.y).round() as i32;
  let (px, py) = (point.x as i32, point.y as i32);
  let x = if px + offset + side <= scene.frozen.width as i32 {
    px + offset
  } else {
    px - offset - side
  };
  let y = if py + offset + side + caption <= scene.frozen.height as i32 {
    py + offset
  } else {
    py - offset - side - caption
  };
  Rect::new(x, y, side, side + caption)
}

fn pill_rect((x, y, width, height): (f32, f32, f32, f32)) -> Rect {
  Rect::around(x, y, x + width, y + height).inflate(2)
}

/// The items one output's frame shows.
pub fn items(scene: &Scene, bar: Option<&Toolbar>) -> Items {
  let model = scene.model;
  let output = scene.output;
  let border = scene.scale.length(8.0).ceil() as i32;
  let mut items = Vec::new();
  let annotating = model.annotating();
  let region = model.shown_region(output);
  if let Some(region) = region {
    items.push((
      hashed((region, annotating, model.hovering())),
      region.inflate(border),
    ));
    if !annotating {
      let text = size_text(region);
      let pill = readout_box(scene, region, &text);
      items.push((hashed(&text), pill_rect(pill)));
    }
  }
  if !annotating && !model.dragging_region() {
    items.push((hashed(hint(model.mode)), pill_rect(hint_box(scene))));
  }
  if let Some(bar) = mode_bar_of(scene) {
    items.push((hashed((bar.rect, model.mode)), bar.rect.inflate(2)));
  }
  if !annotating
    && model.mode == Mode::Region
    && let Some((on, point)) = model.pointer
    && on == output
  {
    let loupe = loupe_rect(scene, point);
    items.push((hashed((point.x as i32, point.y as i32)), loupe.inflate(2)));
  }
  if model.selection.is_some_and(|(on, _)| on == output) {
    let selected = model.selected;
    for (index, annotation) in model.document.annotations().iter().enumerate() {
      let bounds = annotation.bounds(model.measure()).inflate(border);
      let picked =
        selected == Some(index) && model.tool == ScreenshotTool::Move;
      items.push((hashed((hashed_debug(annotation), picked)), bounds));
    }
    if let Some(drawing) = &model.drawing {
      match &drawing.shape {
        Shape::Pen(points) | Shape::Highlighter(points) => {
          for (index, chunk) in points.chunks(STROKE_CHUNK).enumerate() {
            // Each chunk overlaps the next by a point, where they join.
            let end = ((index + 1) * STROKE_CHUNK + 1).min(points.len());
            let part = Annotation {
              shape: match &drawing.shape {
                Shape::Pen(_) => {
                  Shape::Pen(points[index * STROKE_CHUNK..end].to_vec())
                }
                _ => {
                  Shape::Highlighter(points[index * STROKE_CHUNK..end].to_vec())
                }
              },
              ..drawing.clone()
            };
            let _ = chunk;
            items.push((
              hashed(("chunk", hashed_debug(&part))),
              part.bounds(model.measure()).inflate(border),
            ));
          }
        }
        _ => items.push((
          hashed(("drawing", hashed_debug(drawing))),
          drawing.bounds(model.measure()).inflate(border),
        )),
      }
    }
    if let Some(edit) = &model.editing {
      let annotation = edit.annotation();
      items.push((
        hashed(("editing", hashed_debug(edit))),
        annotation.bounds(model.measure()).inflate(border * 2),
      ));
    }
  }
  if let Some(bar) = bar {
    let state = (
      model.mode,
      model.tool.as_str(),
      model.colour,
      model.width.to_bits(),
      model.document.can_undo(),
      model.document.can_redo(),
    );
    items.push((hashed((bar.rect, state)), bar.rect.inflate(2)));
  }
  Items(items)
}

/// Draws the part `area` of one output's frame.
pub fn draw(
  scene: &Scene,
  area: Rect,
  bar: Option<&Toolbar>,
  backdrop: Option<&BarBackdrop>,
) -> Pixmap {
  let model = scene.model;
  let output = scene.output;
  let region = model.shown_region(output);
  let mut pixmap = base(&scene.frozen, area, region, scene.dim);
  let origin = (area.x, area.y);
  let selection = model
    .selection
    .filter(|(on, _)| *on == output)
    .map(|(_, rect)| rect);
  if let Some(selection) = selection {
    draw_annotations(
      &mut pixmap,
      origin,
      &model.shown_annotations(),
      Some(selection),
      &scene.frozen,
      scene.font,
    );
    if let Some(edit) = &model.editing {
      draw_caret(&mut pixmap, origin, edit, scene);
    }
    if model.tool == ScreenshotTool::Move
      && let Some(index) = model.selected
      && let Some(annotation) = model.document.annotations().get(index)
    {
      let bounds = annotation.bounds(model.measure());
      draw_picked(&mut pixmap, origin, bounds, scene.scale);
    }
  }
  if let Some(region) = region {
    draw_outline(&mut pixmap, origin, region, scene.scale, model.annotating());
    if !model.annotating() {
      let text = size_text(region);
      let pill = readout_box(scene, region, &text);
      draw_pill(
        &mut pixmap,
        origin,
        pill,
        &text,
        scene.scale.length(12.0),
        scene,
      );
    }
  }
  if !model.annotating() && !model.dragging_region() {
    let pill = hint_box(scene);
    draw_pill(
      &mut pixmap,
      origin,
      pill,
      &hint(model.mode),
      scene.scale.length(13.0),
      scene,
    );
  }
  if !model.annotating()
    && model.mode == Mode::Region
    && let Some((on, point)) = model.pointer
    && on == output
  {
    draw_loupe(&mut pixmap, origin, point, scene);
  }
  if let Some(bar) = mode_bar_of(scene) {
    draw_mode_bar(&mut pixmap, origin, &bar, backdrop, scene);
  }
  if let Some(bar) = bar {
    draw_toolbar(&mut pixmap, origin, bar, backdrop, scene);
  }
  pixmap
}

fn draw_caret(
  pixmap: &mut Pixmap,
  origin: (i32, i32),
  edit: &TextEdit,
  scene: &Scene,
) {
  let annotation = edit.annotation();
  let (x, y, width, height) = annotation.text_box(scene.font);
  let (pad_x, pad_y) = text_padding(edit.size);
  let text_width = scene.font.width(&edit.text, edit.size);
  let caret_x =
    x + pad_x + text_width + scene.scale.length(1.0) - origin.0 as f32;
  let top = y + pad_y * 0.8 - origin.1 as f32;
  let bottom = y + height - pad_y * 0.8 - origin.1 as f32;
  let mut path = PathBuilder::new();
  path.move_to(caret_x, top);
  path.line_to(caret_x, bottom);
  if let Some(path) = path.finish() {
    let caret = if edit.colour.luminance() < 0.25 {
      Paint::from(Colour::BLACK)
    } else {
      Paint::from(edit.colour)
    };
    pixmap.stroke_path(
      &path,
      &caret.skia(),
      &stroke(scene.scale.length(1.5), LineCap::Butt, LineJoin::Miter),
      Transform::identity(),
      None,
    );
  }
  // An empty label shows its pill outlined.
  if edit.text.is_empty()
    && let Some(path) = rounded(
      x - origin.0 as f32,
      y - origin.1 as f32,
      width,
      height,
      height / 2.0,
    )
  {
    pixmap.stroke_path(
      &path,
      &white(0.6).skia(),
      &stroke(scene.scale.length(1.0), LineCap::Butt, LineJoin::Round),
      Transform::identity(),
      None,
    );
  }
}

fn draw_picked(
  pixmap: &mut Pixmap,
  origin: (i32, i32),
  bounds: Rect,
  scale: Scale,
) {
  let rect = bounds.translate(-origin.0, -origin.1);
  let Some(skia) = SkiaRect::from_xywh(
    rect.x as f32 + 0.5,
    rect.y as f32 + 0.5,
    rect.width as f32,
    rect.height as f32,
  ) else {
    return;
  };
  let mut dashed = stroke(scale.length(1.0), LineCap::Butt, LineJoin::Miter);
  dashed.dash =
    StrokeDash::new(vec![scale.length(4.0), scale.length(3.0)], 0.0);
  pixmap.stroke_path(
    &PathBuilder::from_rect(skia),
    &white(0.85).skia(),
    &dashed,
    Transform::identity(),
    None,
  );
  for handle in Handle::ALL.iter().take(4) {
    draw_handle(pixmap, origin, handle.position(bounds), scale);
  }
}

fn draw_handle(
  pixmap: &mut Pixmap,
  origin: (i32, i32),
  at: Point,
  scale: Scale,
) {
  let radius = scale.length(3.5);
  let Some(circle) = PathBuilder::from_circle(
    at.x - origin.0 as f32,
    at.y - origin.1 as f32,
    radius,
  ) else {
    return;
  };
  pixmap.fill_path(
    &circle,
    &white(1.0).skia(),
    FillRule::Winding,
    Transform::identity(),
    None,
  );
  pixmap.stroke_path(
    &circle,
    &black(0.35).skia(),
    &stroke(scale.length(1.0), LineCap::Butt, LineJoin::Round),
    Transform::identity(),
    None,
  );
}

/// The region's thin white outline, just outside it, and, once chosen,
/// its handles.
fn draw_outline(
  pixmap: &mut Pixmap,
  origin: (i32, i32),
  region: Rect,
  scale: Scale,
  handles: bool,
) {
  let line = scale.length(1.0).round().max(1.0);
  let rect = region.translate(-origin.0, -origin.1);
  if let Some(skia) = SkiaRect::from_xywh(
    rect.x as f32 - line / 2.0,
    rect.y as f32 - line / 2.0,
    rect.width as f32 + line,
    rect.height as f32 + line,
  ) {
    let mut paint = white(0.92).skia();
    paint.anti_alias = false;
    pixmap.stroke_path(
      &PathBuilder::from_rect(skia),
      &paint,
      &stroke(line, LineCap::Square, LineJoin::Miter),
      Transform::identity(),
      None,
    );
  }
  if handles {
    for handle in Handle::ALL {
      draw_handle(pixmap, origin, handle.position(region), scale);
    }
  }
}

/// A translucent dark pill with white text.
fn draw_pill(
  pixmap: &mut Pixmap,
  origin: (i32, i32),
  (x, y, width, height): (f32, f32, f32, f32),
  text: &str,
  size: f32,
  scene: &Scene,
) {
  let (x, y) = (x - origin.0 as f32, y - origin.1 as f32);
  if let Some(path) = rounded(x, y, width, height, height / 2.0) {
    pixmap.fill_path(
      &path,
      &black(0.55).skia(),
      FillRule::Winding,
      Transform::identity(),
      None,
    );
    pixmap.stroke_path(
      &path,
      &white(0.22).skia(),
      &stroke(scene.scale.length(1.0), LineCap::Butt, LineJoin::Round),
      Transform::identity(),
      None,
    );
  }
  let text_width = scene.font.width(text, size);
  let text_height = scene.font.line_height(size);
  scene.font.draw(
    pixmap,
    (0, 0),
    (
      x + (width - text_width) / 2.0,
      y + (height - text_height) / 2.0,
    ),
    text,
    size,
    white(0.95),
  );
}

/// The magnified pixels around the pointer, with the pointer's pixel
/// outlined and its position and colour below.
fn draw_loupe(
  pixmap: &mut Pixmap,
  origin: (i32, i32),
  point: Point,
  scene: &Scene,
) {
  let rect = loupe_rect(scene, point);
  let side = rect.width;
  let (left, top) = (rect.x - origin.0, rect.y - origin.1);
  let cell = side as f32 / LOUPE_PIXELS as f32;
  let (px, py) = (point.x.floor() as i32, point.y.floor() as i32);
  let half = LOUPE_PIXELS / 2;
  let clip_path = rounded(
    left as f32,
    top as f32,
    side as f32,
    side as f32,
    scene.scale.length(8.0),
  );
  let mut mask = Mask::new(pixmap.width(), pixmap.height());
  if let (Some(mask), Some(path)) = (&mut mask, &clip_path) {
    mask.fill_path(path, FillRule::Winding, true, Transform::identity());
  }
  for row in 0..LOUPE_PIXELS {
    for column in 0..LOUPE_PIXELS {
      let colour = scene.frozen.pixel(px - half + column, py - half + row);
      let x0 = left as f32 + column as f32 * cell;
      let y0 = top as f32 + row as f32 * cell;
      if let Some(skia) = SkiaRect::from_xywh(x0, y0, cell + 0.5, cell + 0.5) {
        let mut paint = Paint {
          c0: colour[0],
          c1: colour[1],
          c2: colour[2],
          a: 255,
        }
        .skia();
        paint.anti_alias = false;
        pixmap.fill_rect(skia, &paint, Transform::identity(), mask.as_ref());
      }
    }
  }
  let centre = SkiaRect::from_xywh(
    left as f32 + half as f32 * cell,
    top as f32 + half as f32 * cell,
    cell,
    cell,
  );
  if let Some(centre) = centre {
    let path = PathBuilder::from_rect(centre);
    pixmap.stroke_path(
      &path,
      &white(0.95).skia(),
      &stroke(scene.scale.length(1.0), LineCap::Square, LineJoin::Miter),
      Transform::identity(),
      None,
    );
  }
  if let Some(path) = &clip_path {
    pixmap.stroke_path(
      path,
      &white(0.85).skia(),
      &stroke(scene.scale.length(1.0), LineCap::Butt, LineJoin::Round),
      Transform::identity(),
      None,
    );
  }
  let colour = scene.frozen.pixel(px, py);
  let caption = format!(
    "{px}, {py}  {}",
    Colour::rgba(colour[2], colour[1], colour[0], 255).hex()
  );
  let size = scene.scale.length(11.0);
  let height = rect.height - side;
  let width = scene.font.width(&caption, size) + scene.scale.length(14.0);
  let x = rect.x as f32 + (side as f32 - width) / 2.0;
  let y = (rect.y + side) as f32 + scene.scale.length(3.0);
  draw_pill(
    pixmap,
    origin,
    (x, y, width, height as f32 - scene.scale.length(4.0)),
    &caption,
    size,
    scene,
  );
}

/// The mode bar: each mode's icon and label, the current one on a faint
/// white square, over the frosted panel.
fn draw_mode_bar(
  pixmap: &mut Pixmap,
  origin: (i32, i32),
  bar: &ModeBar,
  backdrop: Option<&BarBackdrop>,
  scene: &Scene,
) {
  draw_frosted(pixmap, origin, bar.rect, backdrop, scene);
  let size = scene.scale.length(13.0);
  for (button_rect, mode) in &bar.buttons {
    let square = button_rect.translate(-origin.0, -origin.1);
    if *mode == scene.model.mode {
      draw_active(pixmap, square, scene);
    }
    let side = (square.height as f32 * 0.6).round().max(1.0) as u32;
    let pad = (square.height - side as i32) / 2;
    if let Some(icon) = icons::icon(Button::Mode(*mode), side) {
      pixmap.draw_pixmap(
        square.x + pad + scene.scale.length(4.0) as i32,
        square.y + pad,
        icon.as_ref(),
        &PixmapPaint {
          opacity: 0.95,
          ..PixmapPaint::default()
        },
        Transform::identity(),
        None,
      );
    }
    let text_x =
      square.x as f32 + pad as f32 + side as f32 + scene.scale.length(11.0);
    let text_y = square.y as f32
      + (square.height as f32 - scene.font.line_height(size)) / 2.0;
    scene.font.draw(
      pixmap,
      (0, 0),
      (text_x, text_y),
      mode.label(),
      size,
      white(0.95),
    );
  }
}

/// A faint white rounded square behind the active button.
fn draw_active(pixmap: &mut Pixmap, square: Rect, scene: &Scene) {
  let Some(path) = rounded(
    square.x as f32,
    square.y as f32,
    square.width as f32,
    square.height as f32,
    scene.scale.length(7.0),
  ) else {
    return;
  };
  pixmap.fill_path(
    &path,
    &white(0.16).skia(),
    FillRule::Winding,
    Transform::identity(),
    None,
  );
  pixmap.stroke_path(
    &path,
    &white(0.45).skia(),
    &stroke(scene.scale.length(1.0), LineCap::Butt, LineJoin::Round),
    Transform::identity(),
    None,
  );
}

fn draw_toolbar(
  pixmap: &mut Pixmap,
  origin: (i32, i32),
  bar: &Toolbar,
  backdrop: Option<&BarBackdrop>,
  scene: &Scene,
) {
  let model = scene.model;
  draw_frosted(pixmap, origin, bar.rect, backdrop, scene);
  let rect = bar.rect.translate(-origin.0, -origin.1);
  let separator_top = rect.y as f32 + scene.scale.length(12.0);
  let separator_bottom = (rect.bottom()) as f32 - scene.scale.length(12.0);
  for x in &bar.separators {
    let x = (*x - origin.0) as f32 + 0.5;
    let mut path = PathBuilder::new();
    path.move_to(x, separator_top);
    path.line_to(x, separator_bottom);
    if let Some(path) = path.finish() {
      pixmap.stroke_path(
        &path,
        &white(0.22).skia(),
        &stroke(scene.scale.length(1.0), LineCap::Butt, LineJoin::Miter),
        Transform::identity(),
        None,
      );
    }
  }
  for (button_rect, button) in &bar.buttons {
    let square = button_rect.translate(-origin.0, -origin.1);
    let active = match button {
      Button::Tool(tool) => *tool == model.tool,
      Button::Mode(mode) => *mode == model.mode,
      _ => false,
    };
    if active {
      draw_active(pixmap, square, scene);
    }
    let enabled = match button {
      Button::Undo => model.document.can_undo(),
      Button::Redo => model.document.can_redo(),
      _ => true,
    };
    draw_icon(pixmap, square, *button, enabled, scene);
  }
}

/// The frosted panel of a bar at `bar`: the blurred, darkened capture of
/// `backdrop` (else a dark veil), rounded, with a hairline outline.
fn draw_frosted(
  pixmap: &mut Pixmap,
  origin: (i32, i32),
  bar: Rect,
  backdrop: Option<&BarBackdrop>,
  scene: &Scene,
) {
  let backdrop = backdrop.filter(|backdrop| backdrop.key.1 == bar);
  let rect = bar.translate(-origin.0, -origin.1);
  let radius = scene.scale.length(BAR_RADIUS);
  let Some(shape) = rounded(
    rect.x as f32,
    rect.y as f32,
    rect.width as f32,
    rect.height as f32,
    radius,
  ) else {
    return;
  };
  match backdrop {
    Some(backdrop) => {
      let pattern = Pattern::new(
        backdrop.pixmap.as_ref(),
        SpreadMode::Pad,
        FilterQuality::Nearest,
        1.0,
        Transform::from_translate(rect.x as f32, rect.y as f32),
      );
      let paint = SkiaPaint {
        shader: pattern,
        anti_alias: true,
        ..SkiaPaint::default()
      };
      pixmap.fill_path(
        &shape,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
      );
    }
    None => pixmap.fill_path(
      &shape,
      &black(0.6).skia(),
      FillRule::Winding,
      Transform::identity(),
      None,
    ),
  }
  pixmap.stroke_path(
    &shape,
    &white(0.28).skia(),
    &stroke(scene.scale.length(1.0), LineCap::Butt, LineJoin::Round),
    Transform::identity(),
    None,
  );
}

/// Draws `button`'s icon in its `square`: Lucide's outline icon in white,
/// or for colours and the width a dot in a 24-unit grid.
fn draw_icon(
  pixmap: &mut Pixmap,
  square: Rect,
  button: Button,
  enabled: bool,
  scene: &Scene,
) {
  let model = scene.model;
  let unit = square.width as f32 / 30.0 * 0.75;
  let left = square.x as f32 + (square.width as f32 - 24.0 * unit) / 2.0;
  let top = square.y as f32 + (square.height as f32 - 24.0 * unit) / 2.0;
  let transform = Transform::from_row(unit, 0.0, 0.0, unit, left, top);
  let paint = white(if enabled { 0.95 } else { 0.35 }).skia();
  // Lucide's outline icon, 18 of the button's 30 logical pixels.
  let side = (square.width as f32 * 0.6).round().max(1.0) as u32;
  if let Some(icon) = icons::icon(button, side) {
    let opacity = if enabled { 0.95 } else { 0.35 };
    pixmap.draw_pixmap(
      square.x + (square.width - side as i32) / 2,
      square.y + (square.height - side as i32) / 2,
      icon.as_ref(),
      &PixmapPaint {
        opacity,
        ..PixmapPaint::default()
      },
      Transform::identity(),
      None,
    );
    return;
  }
  let line = stroke(1.7, LineCap::Round, LineJoin::Round);
  let mut path = PathBuilder::new();
  let mut filled = PathBuilder::new();
  match button {
    Button::Colour(index) => {
      let colour = model.colours.get(index).copied().unwrap_or(Colour::WHITE);
      if let Some(circle) = PathBuilder::from_circle(12.0, 12.0, 6.5) {
        pixmap.fill_path(
          &circle,
          &Paint::from(colour).skia(),
          FillRule::Winding,
          transform,
          None,
        );
        pixmap.stroke_path(
          &circle,
          &white(0.55).skia(),
          &stroke(1.0, LineCap::Butt, LineJoin::Round),
          transform,
          None,
        );
      }
      if index == model.colour
        && let Some(ring) = PathBuilder::from_circle(12.0, 12.0, 10.0)
      {
        pixmap.stroke_path(&ring, &paint, &line, transform, None);
      }
      return;
    }
    Button::Width => {
      let radius = (model.width * 0.7).clamp(1.5, 8.0);
      if let Some(dot) = PathBuilder::from_circle(12.0, 12.0, radius) {
        filled.push_path(&dot);
      }
      if let Some(ring) = PathBuilder::from_circle(12.0, 12.0, 10.0) {
        path.push_path(&ring);
      }
    }
    _ => {}
  }
  if let Some(path) = path.finish() {
    pixmap.stroke_path(&path, &paint, &line, transform, None);
  }
  if let Some(path) = filled.finish() {
    pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
  }
}

/// Copies `pixmap`, drawn at `area`, into a `width`-pixel-wide buffer of
/// B, G, R, A rows.
pub fn blit(pixmap: &Pixmap, area: Rect, buffer: &mut [u8], width: u32) {
  let stride = width as usize * 4;
  let row_bytes = area.width as usize * 4;
  for row in 0..area.height as usize {
    let target = (area.y as usize + row) * stride + area.x as usize * 4;
    let source = row * row_bytes;
    buffer[target..target + row_bytes]
      .copy_from_slice(&pixmap.data()[source..source + row_bytes]);
  }
}

/// Draws `pixmap` over `target` at (`x`, `y`), for tests and previews.
pub fn draw_over(target: &mut Pixmap, pixmap: &Pixmap, x: i32, y: i32) {
  target.draw_pixmap(
    x,
    y,
    pixmap.as_ref(),
    &PixmapPaint::default(),
    Transform::identity(),
    None,
  );
}

#[cfg(test)]
mod tests {
  use shingle_config::ScreenshotConfig;

  use super::*;
  use crate::model::{Model, Output};

  /// A capture of `width` × `height` whose pixel (x, y) is blue x, green
  /// y and red 100.
  fn gradient(width: u32, height: u32) -> Vec<u8> {
    let mut bgra = Vec::new();
    for y in 0..height {
      for x in 0..width {
        bgra.extend_from_slice(&[x as u8, y as u8, 100, 255]);
      }
    }
    bgra
  }

  fn pixel(pixmap: &Pixmap, x: u32, y: u32) -> [u8; 4] {
    let index = ((y * pixmap.width() + x) * 4) as usize;
    pixmap.data()[index..index + 4].try_into().unwrap()
  }

  #[test]
  fn the_base_dims_outside_the_region_only() {
    let bgra = gradient(64, 64);
    let frozen = Frozen {
      bgra: &bgra,
      width: 64,
      height: 64,
    };
    let pixmap = base(
      &frozen,
      Rect::new(8, 8, 32, 32),
      Some(Rect::new(16, 16, 8, 8)),
      0.5,
    );
    assert_eq!(pixel(&pixmap, 10, 10), [18, 18, 100, 255]);
    assert_eq!(pixel(&pixmap, 0, 0), [4, 4, 50, 255]);
    // Off the capture is black.
    let off = base(&frozen, Rect::new(60, 60, 8, 8), None, 0.0);
    assert_eq!(pixel(&off, 7, 7), [0, 0, 0, 255]);
    assert_eq!(pixel(&off, 0, 0), [60, 60, 100, 255]);
  }

  #[test]
  fn the_export_is_the_region_with_its_annotations() {
    let bgra = gradient(200, 100);
    let frozen = Frozen {
      bgra: &bgra,
      width: 200,
      height: 100,
    };
    let font = Font::bundled();
    let red = Colour::rgba(255, 0, 0, 255);
    let annotations = [
      Annotation {
        shape: Shape::Box(Point::new(20.0, 20.0), Point::new(60.0, 60.0)),
        colour: red,
        width: 4.0,
      },
      Annotation {
        shape: Shape::Arrow(Point::new(70.0, 30.0), Point::new(150.0, 30.0)),
        colour: Colour::rgba(0, 255, 0, 255),
        width: 4.0,
      },
    ];
    let region = Rect::new(10, 10, 160, 80);
    let image = export(&frozen, region, &annotations, &font);
    assert_eq!((image.width(), image.height()), (160, 80));
    // The capture, unchanged, away from the annotations.
    assert_eq!(pixel(&image, 5, 75), [15, 85, 100, 255]);
    // The box's left edge at x 20, in red (B, G, R).
    assert_eq!(pixel(&image, 10, 30), [0, 0, 255, 255]);
    // Its inside is the capture.
    assert_eq!(pixel(&image, 30, 30), [40, 40, 100, 255]);
    // The arrow's shaft and head.
    assert_eq!(pixel(&image, 90, 20), [0, 255, 0, 255]);
    assert_eq!(pixel(&image, 136, 20), [0, 255, 0, 255]);
    // As PNG, in R, G, B order.
    let png = encode_png(&image).unwrap();
    let decoder = png::Decoder::new(std::io::Cursor::new(&png));
    let mut reader = decoder.read_info().unwrap();
    let mut decoded = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut decoded).unwrap();
    assert_eq!((info.width, info.height), (160, 80));
    let at = |x: usize, y: usize| {
      let index = (y * 160 + x) * 4;
      decoded[index..index + 4].to_vec()
    };
    assert_eq!(at(10, 30), [255, 0, 0, 255]);
    assert_eq!(at(5, 75), [100, 85, 15, 255]);
  }

  #[test]
  fn pixelated_boxes_average_blocks() {
    let bgra = gradient(64, 64);
    let frozen = Frozen {
      bgra: &bgra,
      width: 64,
      height: 64,
    };
    let font = Font::bundled();
    let annotation = Annotation {
      shape: Shape::Pixelate(Point::new(0.0, 0.0), Point::new(31.0, 31.0)),
      colour: Colour::WHITE,
      width: 1.0,
    };
    let image = export(&frozen, frozen.bounds(), &[annotation], &font);
    // Blocks of 8: the first averages x and y 0 to 7.
    assert_eq!(pixel(&image, 0, 0), [3, 3, 100, 255]);
    assert_eq!(pixel(&image, 7, 7), [3, 3, 100, 255]);
    assert_eq!(pixel(&image, 8, 0), [11, 3, 100, 255]);
    // Outside the box the capture.
    assert_eq!(pixel(&image, 40, 40), [40, 40, 100, 255]);
  }

  #[test]
  fn labels_draw_a_pill_and_text() {
    let bgra = vec![255; 200 * 60 * 4];
    let frozen = Frozen {
      bgra: &bgra,
      width: 200,
      height: 60,
    };
    let font = Font::bundled();
    let annotation = Annotation {
      shape: Shape::Text {
        text: "Hi".into(),
        at: Point::new(10.0, 10.0),
        size: 24.0,
      },
      colour: Colour::rgba(255, 255, 0, 255),
      width: 1.0,
    };
    let image = export(
      &frozen,
      frozen.bounds(),
      std::slice::from_ref(&annotation),
      &font,
    );
    let (x, y, width, height) = annotation.text_box(&font);
    // The pill darkens the white capture near its left end.
    let edge = pixel(&image, (x + height / 2.0) as u32, (y + 3.0) as u32);
    assert!(edge[0] < 120, "{edge:?}");
    // Yellow text: some pixels with red and green high, blue low.
    let mut yellow = 0;
    for py in y as u32..(y + height) as u32 {
      for px in x as u32..(x + width) as u32 {
        let [b, g, r, _] = pixel(&image, px, py);
        if r > 200 && g > 200 && b < 80 {
          yellow += 1;
        }
      }
    }
    assert!(yellow > 20, "{yellow}");
  }

  #[test]
  fn the_blur_smooths_and_keeps_flat_areas() {
    let mut flat = vec![50; 16 * 16 * 4];
    box_blur(&mut flat, 16, 16, 3);
    assert!(flat.iter().all(|value| *value == 50));
    let mut edge = Vec::new();
    for _ in 0..16 {
      for x in 0..16 {
        let value = if x < 8 { 0 } else { 240 };
        edge.extend_from_slice(&[value, value, value, 255]);
      }
    }
    box_blur(&mut edge, 16, 16, 2);
    let at = |x: usize| edge[(8 * 16 + x) * 4];
    assert!(at(7) > 40 && at(7) < 200, "{}", at(7));
    assert!(at(0) < at(7) && at(7) < at(8) && at(8) < at(15));
  }

  #[test]
  fn damage_covers_what_changed() {
    let a = Items(vec![
      (1, Rect::new(0, 0, 10, 10)),
      (2, Rect::new(50, 50, 10, 10)),
    ]);
    let b = Items(vec![
      (1, Rect::new(0, 0, 10, 10)),
      (3, Rect::new(52, 52, 10, 10)),
    ]);
    assert_eq!(b.damage(&a), vec![Rect::new(50, 50, 12, 12)]);
    assert!(a.damage(&a).is_empty());
    assert_eq!(
      merge(vec![
        Rect::new(0, 0, 5, 5),
        Rect::new(100, 0, 5, 5),
        Rect::new(4, 4, 5, 5)
      ]),
      vec![Rect::new(100, 0, 5, 5), Rect::new(0, 0, 9, 9)]
    );
  }

  #[test]
  fn a_growing_stroke_damages_its_end() {
    let outputs = vec![Output {
      name: None,
      size: (800, 600),
      scale: Scale { x: 1.0, y: 1.0 },
    }];
    let mut model = Model::new(
      outputs,
      &ScreenshotConfig::default(),
      Box::new(Font::bundled()),
    );
    model.select_output(0);
    model.tool = ScreenshotTool::Pen;
    model.pointer_motion(0, Point::new(100.0, 100.0));
    model.button(true);
    for step in 1..60 {
      model.pointer_motion(0, Point::new(100.0 + step as f32 * 5.0, 100.0));
    }
    let bgra = vec![0; 800 * 600 * 4];
    let font = Font::bundled();
    let scene = |model: &Model| {
      items(
        &Scene {
          model,
          output: 0,
          frozen: Frozen {
            bgra: &bgra,
            width: 800,
            height: 600,
          },
          scale: Scale { x: 1.0, y: 1.0 },
          font: &font,
          dim: 0.45,
        },
        None,
      )
    };
    let before = scene(&model);
    model.pointer_motion(0, Point::new(500.0, 100.0));
    let after = scene(&model);
    let damage = after.damage(&before);
    assert_eq!(damage.len(), 1);
    assert!(damage[0].x > 300, "{damage:?}");
  }

  #[test]
  fn a_frame_draws_the_region_toolbar_and_hint() {
    let outputs = vec![Output {
      name: None,
      size: (800, 600),
      scale: Scale { x: 1.0, y: 1.0 },
    }];
    let mut model = Model::new(
      outputs,
      &ScreenshotConfig::default(),
      Box::new(Font::bundled()),
    );
    let bgra = vec![200; 800 * 600 * 4];
    let font = Font::bundled();
    let frozen = Frozen {
      bgra: &bgra,
      width: 800,
      height: 600,
    };
    fn make<'a>(
      model: &'a Model,
      frozen: Frozen<'a>,
      font: &'a Font,
    ) -> Scene<'a> {
      Scene {
        model,
        output: 0,
        frozen,
        scale: Scale { x: 1.0, y: 1.0 },
        font,
        dim: 0.5,
      }
    }
    let whole = frozen.bounds();
    // Choosing: dimmed everywhere, the hint at the top.
    let frame = draw(&make(&model, frozen, &font), whole, None, None);
    assert_eq!(pixel(&frame, 5, 590), [100, 100, 100, 255]);
    let hint = hint_box(&make(&model, frozen, &font));
    let dark = pixel(
      &frame,
      (hint.0 + 4.0) as u32,
      (hint.1 + hint.3 / 2.0) as u32,
    );
    assert!(dark[0] < 100, "{dark:?}");
    model.select_output(0);
    model.selection = Some((0, Rect::new(100, 100, 400, 300)));
    let (_, bar) = model.toolbar().unwrap();
    let backdrop =
      BarBackdrop::new(0, bar.rect, &frozen, Scale { x: 1.0, y: 1.0 });
    let frame = draw(
      &make(&model, frozen, &font),
      whole,
      Some(&bar),
      Some(&backdrop),
    );
    // Clear inside the region, dimmed outside, a white outline between.
    assert_eq!(pixel(&frame, 300, 250), [200, 200, 200, 255]);
    assert_eq!(pixel(&frame, 50, 50), [100, 100, 100, 255]);
    assert!(pixel(&frame, 300, 99)[0] > 230);
    // The bar is the darkened blur of the capture.
    let inside =
      pixel(&frame, bar.rect.x as u32 + 3, bar.rect.centre().y as u32);
    assert!(inside[0] < 110 && inside[0] > 70, "{inside:?}");
  }
}
