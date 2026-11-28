//! The minimal style's backdrop: a blurred, slightly darkened copy of the
//! output the launcher opens on, behind the panel alone, like frosted
//! glass, while the rest of the output stays sharp
//! (docs/design/launcher.md, section 14).
//!
//! The panel is drawn on lavapipe, so a GPU blur would run on the CPU
//! anyway; the capture is shrunk to about [`SMALL`] pixels across, blurred
//! there with three box passes, which approach a Gaussian, darkened, and
//! stretched back to the buffer's size with bilinear filtering and an
//! ordered dither, so that the smooth gradients do not band. Every step
//! works on whole rows, which the compiler vectorises.

use crate::icon_cache::IconPixels;

/// How bright the blurred output stays: a little darkened, so that white
/// text reads over a light desktop too.
pub const DIM: f32 = 0.75;
/// The longer side of the shrunk copy that is blurred, in pixels.
pub const SMALL: u32 = 240;
/// The box blur's radius in pixels of the shrunk copy, and its passes:
/// three passes of 9 pixels give a sigma of about 4.5 there, some 36
/// pixels on a 1920 pixel output, which leaves no text readable.
const RADIUS: usize = 4;
const PASSES: usize = 3;
/// A 4x4 Bayer matrix, the ordered dither's thresholds in sixteenths.
const BAYER: [[u32; 4]; 4] =
  [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// A blurred, darkened copy of an output, small.
#[derive(Clone, Debug, PartialEq)]
pub struct Blurred {
  /// Width in pixels.
  pub width: u32,
  /// Height in pixels.
  pub height: u32,
  /// B, G, R, A per pixel, times 256, A always opaque.
  values: Vec<u16>,
}

impl Blurred {
  /// The B, G, R value of pixel (`x`, `y`) in 0–255, for tests and the
  /// trace.
  pub fn pixel(&self, x: u32, y: u32) -> [f32; 3] {
    let index = (y as usize * self.width as usize + x as usize) * 4;
    let value = |offset: usize| f32::from(self.values[index + offset]) / 256.0;
    [value(0), value(1), value(2)]
  }
}

/// How much smaller the shrunk copy of a `width` × `height` capture is.
pub fn factor(width: u32, height: u32) -> u32 {
  width.max(height).div_ceil(SMALL).max(1)
}

/// Blurs a `width` × `height` capture of tightly packed B, G, R, A rows
/// and darkens it to `dim`; `None` for an empty or short one.
pub fn blur(width: u32, height: u32, bgra: &[u8], dim: f32) -> Option<Blurred> {
  let pixels = width as usize * height as usize;
  if pixels == 0 || bgra.len() < pixels * 4 {
    return None;
  }
  let factor = factor(width, height) as usize;
  let small_width = (width as usize).div_ceil(factor);
  let small_height = (height as usize).div_ceil(factor);
  let mut small = shrink(width as usize, height as usize, bgra, factor);
  let mut scratch = vec![0.0; small.len()];
  for _ in 0..PASSES {
    box_pass(
      &small,
      &mut scratch,
      small_width,
      small_height,
      1,
      small_width,
    );
    box_pass(
      &scratch,
      &mut small,
      small_height,
      small_width,
      small_width,
      1,
    );
  }
  let dim = dim.clamp(0.0, 1.0) * 256.0;
  let mut values = Vec::with_capacity(small_width * small_height * 4);
  for pixel in small.chunks_exact(3) {
    for channel in pixel {
      values.push((channel * dim).round().clamp(0.0, 65280.0) as u16);
    }
    values.push(65280);
  }
  Some(Blurred {
    width: small_width as u32,
    height: small_height as u32,
    values,
  })
}

/// The mean B, G, R of each `factor` × `factor` block, the last ones of a
/// row or column over the pixels they have.
fn shrink(width: usize, height: usize, bgra: &[u8], factor: usize) -> Vec<f32> {
  let small_width = width.div_ceil(factor);
  let small_height = height.div_ceil(factor);
  let mut small = vec![0.0; small_width * small_height * 3];
  let mut sums = vec![0_u32; small_width * 3];
  for block in 0..small_height {
    sums.fill(0);
    let top = block * factor;
    let rows = factor.min(height - top);
    for y in top..top + rows {
      let row = &bgra[y * width * 4..(y + 1) * width * 4];
      for (column, pixels) in row.chunks(factor * 4).enumerate() {
        let sum = &mut sums[column * 3..column * 3 + 3];
        for pixel in pixels.chunks_exact(4) {
          sum[0] += u32::from(pixel[0]);
          sum[1] += u32::from(pixel[1]);
          sum[2] += u32::from(pixel[2]);
        }
      }
    }
    for column in 0..small_width {
      let columns = factor.min(width - column * factor);
      let count = (columns * rows) as f32;
      for channel in 0..3 {
        small[(block * small_width + column) * 3 + channel] =
          sums[column * 3 + channel] as f32 / count;
      }
    }
  }
  small
}

/// One box blur of radius [`RADIUS`] along `lines` lines of `length`
/// pixels, from `source` into `target`; consecutive pixels of a line are
/// `step` pixels apart and lines `stride` pixels. The edges are extended.
fn box_pass(
  source: &[f32],
  target: &mut [f32],
  length: usize,
  lines: usize,
  step: usize,
  stride: usize,
) {
  let span = (2 * RADIUS + 1) as f32;
  let last = length as isize - 1;
  for line in 0..lines {
    let at = |index: isize| {
      let clamped = index.clamp(0, last) as usize;
      (line * stride + clamped * step) * 3
    };
    let mut sum = [0.0_f32; 3];
    for index in -(RADIUS as isize)..=RADIUS as isize {
      let pixel = at(index);
      for channel in 0..3 {
        sum[channel] += source[pixel + channel];
      }
    }
    for index in 0..length as isize {
      let pixel = at(index);
      for channel in 0..3 {
        target[pixel + channel] = sum[channel] / span;
      }
      let leaving = at(index - RADIUS as isize);
      let entering = at(index + RADIUS as isize + 1);
      for channel in 0..3 {
        sum[channel] += source[entering + channel] - source[leaving + channel];
      }
    }
  }
}

/// Where output pixel `index` of `length` samples a line of `small`
/// pixels: the two pixels and the second one's weight in 256ths.
fn sample(index: usize, length: usize, small: usize) -> (usize, usize, u32) {
  let position = ((index as f32 + 0.5) * small as f32 / length as f32 - 0.5)
    .clamp(0.0, (small - 1) as f32);
  let first = position.floor() as usize;
  let second = (first + 1).min(small - 1);
  let weight = ((position - first as f32) * 256.0).round() as u32;
  (first, second, weight)
}

/// `blurred` stretched to `width` × `height` pixels of opaque `ARGB8888`
/// in memory order (B, G, R, A), filtered bilinearly and dithered.
pub fn stretch(blurred: &Blurred, width: u32, height: u32) -> Vec<u8> {
  let (width, height) = (width as usize, height as usize);
  let mut out = vec![0_u8; width * height * 4];
  if width == 0 || height == 0 || blurred.width == 0 || blurred.height == 0 {
    return out;
  }
  let small_width = blurred.width as usize;
  let small_height = blurred.height as usize;
  // Every row of the small image stretched across, still times 256.
  let columns = (0..width)
    .map(|x| sample(x, width, small_width))
    .collect::<Vec<_>>();
  let mut across = vec![0_u32; small_height * width * 4];
  for y in 0..small_height {
    let source =
      &blurred.values[y * small_width * 4..(y + 1) * small_width * 4];
    let target = &mut across[y * width * 4..(y + 1) * width * 4];
    for (x, &(first, second, weight)) in columns.iter().enumerate() {
      for channel in 0..4 {
        let a = u32::from(source[first * 4 + channel]);
        let b = u32::from(source[second * 4 + channel]);
        target[x * 4 + channel] = (a * (256 - weight) + b * weight) >> 8;
      }
    }
  }
  // The dither of each row modulo 4, in 65536ths of a level; alpha is
  // at 255 exactly and stays there.
  let dither = (0..4)
    .map(|row| {
      (0..width * 4)
        .map(|index| {
          let threshold = BAYER[row][(index / 4) % 4];
          // Each channel takes another threshold, so that grey does not
          // tint.
          let threshold = (threshold + 5 * (index % 4) as u32) % 16;
          threshold * 4096 + 2048
        })
        .collect::<Vec<_>>()
    })
    .collect::<Vec<_>>();
  for (y, row) in out.chunks_exact_mut(width * 4).enumerate() {
    let (first, second, weight) = sample(y, height, small_height);
    let top = &across[first * width * 4..(first + 1) * width * 4];
    let bottom = &across[second * width * 4..(second + 1) * width * 4];
    let dither = &dither[y % 4];
    let keep = 256 - weight;
    for index in 0..row.len() {
      let value = top[index] * keep + bottom[index] * weight + dither[index];
      row[index] = (value >> 16).min(255) as u8;
    }
  }
  out
}

/// `source`, premultiplied `ARGB8888` bytes, at opacity `alpha` (0 to 256)
/// into `target`.
pub fn fade(source: &[u8], alpha: u32, target: &mut [u8]) {
  let alpha = alpha.min(256);
  for (target, source) in target.iter_mut().zip(source) {
    *target = ((u32::from(*source) * alpha + 128) >> 8) as u8;
  }
}

/// `source`, premultiplied `ARGB8888` bytes, at opacity `alpha` (0 to
/// 256) over `base`, one premultiplied pixel, into `target`: the blur
/// fading in over the veil.
pub fn fade_over(source: &[u8], alpha: u32, base: [u8; 4], target: &mut [u8]) {
  let alpha = alpha.min(256);
  let keep = 256 - alpha;
  for (target, source) in target.chunks_exact_mut(4).zip(source.chunks_exact(4))
  {
    for channel in 0..4 {
      let value = u32::from(source[channel]) * alpha
        + u32::from(base[channel]) * keep
        + 128;
      target[channel] = (value >> 8) as u8;
    }
  }
}

/// Cuts row `row` of a panel `height` rows high, premultiplied
/// `ARGB8888`, to a rounded rectangle with corners of `radius` pixels,
/// with an antialiased edge: outside the corners the row is transparent.
pub fn round_corners(row: usize, height: usize, radius: f32, under: &mut [u8]) {
  let width = under.len() / 4;
  if radius <= 0.0 || width == 0 {
    return;
  }
  let y = row as f32 + 0.5;
  let from_edge = y.min(height as f32 - y);
  if from_edge >= radius {
    return;
  }
  let dy = radius - from_edge;
  let span = (radius.ceil() as usize).min(width);
  for column in (0..span).chain(width.saturating_sub(span).max(span)..width) {
    let x = column as f32 + 0.5;
    let from_side = x.min(width as f32 - x);
    if from_side >= radius {
      continue;
    }
    let dx = radius - from_side;
    let distance = (dx * dx + dy * dy).sqrt();
    let kept = (radius - distance + 0.5).clamp(0.0, 1.0);
    let kept = (kept * 256.0).round() as u32;
    for value in &mut under[column * 4..column * 4 + 4] {
      *value = ((u32::from(*value) * kept + 128) >> 8) as u8;
    }
  }
}

/// Composites one row of the panel's coverage over `under` into `out`.
///
/// The minimal style is drawn in white and black alone, onto a clear of
/// red 0 and green 1, with Gloomy's blending: so its red channel is the
/// panel's white, premultiplied, and green minus red is how much of what
/// is under the panel shows through. `coverage` holds those rows as
/// read back (B, G, R, A), `under` and `out` premultiplied `ARGB8888`.
pub fn over(coverage: &[u8], under: &[u8], out: &mut [u8]) {
  for ((out, coverage), under) in out
    .chunks_exact_mut(4)
    .zip(coverage.chunks_exact(4))
    .zip(under.chunks_exact(4))
  {
    let white = u32::from(coverage[2]);
    let through = u32::from(coverage[1].saturating_sub(coverage[2]));
    let mix = |value: u8| {
      (white + (u32::from(value) * through + 127) / 255).min(255) as u8
    };
    out[0] = mix(under[0]);
    out[1] = mix(under[1]);
    out[2] = mix(under[2]);
    out[3] =
      (255 - through + (u32::from(under[3]) * through + 127) / 255) as u8;
  }
}

/// Composites `icon`, straight RGBA, over `under`, premultiplied
/// `ARGB8888`, pixel for pixel.
pub fn icon_over(icon: &[u8], under: &mut [u8]) {
  for (under, icon) in under.chunks_exact_mut(4).zip(icon.chunks_exact(4)) {
    let alpha = u32::from(icon[3]);
    let keep = 255 - alpha;
    let mix = |colour: u8, below: u8| {
      ((u32::from(colour) * alpha + u32::from(below) * keep + 127) / 255) as u8
    };
    under[0] = mix(icon[2], under[0]);
    under[1] = mix(icon[1], under[1]);
    under[2] = mix(icon[0], under[2]);
    under[3] = (alpha + (u32::from(under[3]) * keep + 127) / 255) as u8;
  }
}

/// Where the capture of the output stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capture {
  /// Not asked for: the classic style, `blur: false`, or a compositor
  /// without wlr-screencopy.
  Off,
  /// Asked for and not ready yet.
  Pending,
  /// Ready, and being blurred or blurred; from copies asked for before
  /// the first frame ([`usable`]), however late they arrived.
  Done,
  /// Failed, timed out, or only from copies asked for after the first
  /// frame, which may show the launcher itself.
  Missed,
}

/// Whether a copy asked for at `requested` can be the backdrop of a
/// surface first committed at `first_commit`, if it was: the compositor
/// copies what it shows after the request, so only a request before the
/// first commit leaves the launcher out of the copy, however late the
/// copy arrives.
pub fn usable(
  requested: Option<std::time::Instant>,
  first_commit: Option<std::time::Instant>,
) -> bool {
  requested.is_some_and(|requested| {
    first_commit.is_none_or(|commit| requested < commit)
  })
}

/// What the minimal style's backdrop shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
  /// Nothing yet: the output shows through while its blur is made.
  Nothing,
  /// The dark veil, [`crate::theme::Theme::backdrop`].
  Veil,
  /// The blurred capture.
  Blur,
}

impl Source {
  /// What the backdrop shows with the capture at `capture`, a blur
  /// `blurred` or not yet, and `veiled` when the first frame came before
  /// the capture and showed the veil, which then stays until the blur
  /// fades in over it.
  pub fn of(capture: Capture, blurred: bool, veiled: bool) -> Self {
    match capture {
      Capture::Off | Capture::Missed => Self::Veil,
      Capture::Done if blurred => Self::Blur,
      Capture::Done | Capture::Pending if veiled => Self::Veil,
      Capture::Done | Capture::Pending => Self::Nothing,
    }
  }

  /// Its name in the trace.
  pub fn name(self) -> &'static str {
    match self {
      Self::Nothing => "none",
      Self::Veil => "veil",
      Self::Blur => "blur",
    }
  }
}

/// An icon placed in the panel at device pixel (`x`, `y`).
#[derive(Clone, Copy, Debug)]
pub struct Placed<'a> {
  /// Its left edge.
  pub x: i64,
  /// Its top edge.
  pub y: i64,
  /// Its pixels.
  pub icon: &'a IconPixels,
}

/// Composes row `y` of the minimal style's panel into `out`: `under`,
/// the backdrop's row already faded, gets the icons crossing the row and
/// then the panel's `coverage` row over it ([`over`]). The icons go under
/// the coverage, so the menu and the dragged entry cover them.
pub fn compose_row(
  y: i64,
  coverage: &[u8],
  under: &mut [u8],
  icons: &[Placed],
  out: &mut [u8],
) {
  icons_onto(y, under, icons);
  over(coverage, under, out);
}

/// Composes the rows of `icons` that cross row `y` of the panel onto
/// `row`, premultiplied `ARGB8888`. The power menu puts its white icons
/// over the panel's coverage with it, so that its tint does not grey
/// them.
pub fn icons_onto(y: i64, row: &mut [u8], icons: &[Placed]) {
  let under = row;
  let width = (under.len() / 4) as i64;
  for placed in icons {
    let icon = placed.icon;
    let row = y - placed.y;
    if row < 0 || row >= i64::from(icon.height) {
      continue;
    }
    let left = placed.x.max(0);
    let right = (placed.x + i64::from(icon.width)).min(width);
    if left >= right {
      continue;
    }
    let start = (row * i64::from(icon.width) + left - placed.x) as usize * 4;
    let end = start + (right - left) as usize * 4;
    icon_over(
      &icon.rgba[start..end],
      &mut under[left as usize * 4..right as usize * 4],
    );
  }
}

/// The eased opacity, 0 to 256, of a fade `elapsed` of `duration`
/// seconds in: quick at first and soft to land.
pub fn eased(elapsed: f32, duration: f32) -> u32 {
  if duration <= 0.0 {
    return 256;
  }
  let progress = (elapsed / duration).clamp(0.0, 1.0);
  let eased = 1.0 - (1.0 - progress) * (1.0 - progress);
  (eased * 256.0).round() as u32
}

#[cfg(test)]
mod tests {
  use super::*;

  /// A `width` × `height` capture of vertical stripes `stripe` pixels
  /// wide, white and black.
  fn stripes(width: u32, height: u32, stripe: u32) -> Vec<u8> {
    let mut bgra = Vec::new();
    for _ in 0..height {
      for x in 0..width {
        let value = if (x / stripe).is_multiple_of(2) {
          255
        } else {
          0
        };
        bgra.extend_from_slice(&[value, value, value, 255]);
      }
    }
    bgra
  }

  #[test]
  fn the_copy_is_shrunk_to_about_small_pixels() {
    assert_eq!(factor(1920, 1080), 8);
    assert_eq!(factor(1080, 1920), 8);
    assert_eq!(factor(3840, 2160), 16);
    assert_eq!(factor(200, 100), 1);
    let blurred = blur(1920, 1080, &stripes(1920, 1080, 4), 1.0).unwrap();
    assert_eq!((blurred.width, blurred.height), (240, 135));
    assert_eq!(blur(10, 10, &[0; 8], 1.0), None);
    assert_eq!(blur(0, 10, &[], 1.0), None);
  }

  #[test]
  fn a_flat_capture_stays_flat_and_is_dimmed() {
    let grey = [200_u8, 100, 50, 255].repeat(64 * 48);
    let blurred = blur(64, 48, &grey, 0.5).unwrap();
    for (x, y) in [(0, 0), (31, 20), (63, 47)] {
      let [b, g, r] = blurred.pixel(x, y);
      assert!((b - 100.0).abs() < 0.01, "{b}");
      assert!((g - 50.0).abs() < 0.01, "{g}");
      assert!((r - 25.0).abs() < 0.01, "{r}");
    }
    let stretched = stretch(&blurred, 64, 48);
    assert!(stretched.chunks_exact(4).all(|pixel| {
      pixel[3] == 255
        && (99..=101).contains(&pixel[0])
        && (49..=51).contains(&pixel[1])
        && (24..=26).contains(&pixel[2])
    }));
  }

  #[test]
  fn sharp_edges_become_smooth() {
    // Black on the left half, white on the right: the stretched blur
    // climbs gradually, a few levels a pixel, from black to white.
    let (width, height) = (960, 540);
    let bgra = stripes(width, height, width / 2)
      .chunks_exact(4)
      .map(|pixel| 255 - pixel[0])
      .flat_map(|value| [value, value, value, 255])
      .collect::<Vec<_>>();
    let blurred = blur(width, height, &bgra, 1.0).unwrap();
    let stretched = stretch(&blurred, width, height);
    let row = height as usize / 2;
    let values = (0..width as usize)
      .map(|x| i32::from(stretched[(row * width as usize + x) * 4]))
      .collect::<Vec<_>>();
    let steepest = values
      .windows(2)
      .map(|pair| (pair[1] - pair[0]).abs())
      .max()
      .unwrap();
    assert!(steepest <= 8, "steepest step {steepest}");
    assert!(values[0] < 5 && values[width as usize - 1] > 250);
    // The edge is spread over many pixels either side.
    let middle = width as usize / 2;
    assert!(values[middle - 24] > 10 && values[middle + 24] < 245);
  }

  #[test]
  fn stretching_dithers_between_levels() {
    // A small image with values between two levels dithers to both.
    let blurred = Blurred {
      width: 1,
      height: 1,
      values: vec![100 * 256 + 128, 100 * 256 + 128, 100 * 256 + 128, 65280],
    };
    let stretched = stretch(&blurred, 8, 8);
    let blues = stretched.chunks_exact(4).map(|pixel| pixel[0]);
    let high = blues.clone().filter(|value| *value == 101).count();
    let low = blues.clone().filter(|value| *value == 100).count();
    assert_eq!(high + low, 64);
    assert_eq!(high, 32);
    assert!(stretched.chunks_exact(4).all(|pixel| pixel[3] == 255));
  }

  #[test]
  fn fades_scale_premultiplied_bytes() {
    let mut target = [0_u8; 4];
    fade(&[200, 100, 0, 255], 128, &mut target);
    assert_eq!(target, [100, 50, 0, 128]);
    fade(&[200, 100, 0, 255], 256, &mut target);
    assert_eq!(target, [200, 100, 0, 255]);
    fade(&[200, 100, 0, 255], 0, &mut target);
    assert_eq!(target, [0, 0, 0, 0]);
    assert_eq!(eased(0.0, 0.2), 0);
    assert_eq!(eased(0.2, 0.2), 256);
    assert_eq!(eased(1.0, 0.2), 256);
    assert_eq!(eased(0.1, 0.2), 192);
    assert_eq!(eased(0.0, 0.0), 256);
  }

  #[test]
  fn coverage_puts_white_over_what_is_under() {
    let under = [40, 80, 120, 255];
    let mut out = [0_u8; 4];
    // Nothing drawn: the clear, red 0 and green 255.
    over(&[0, 255, 0, 0], &under, &mut out);
    assert_eq!(out, under);
    // Opaque white.
    over(&[255, 255, 255, 255], &under, &mut out);
    assert_eq!(out, [255, 255, 255, 255]);
    // Opaque black hides what is under.
    over(&[0, 0, 0, 255], &under, &mut out);
    assert_eq!(out, [0, 0, 0, 255]);
    // White at half: half of white and half of what is under.
    over(&[128, 255, 128, 0], &under, &mut out);
    assert_eq!(out, [148, 168, 188, 255]);
    // Over a transparent backdrop the result is translucent.
    over(&[128, 255, 128, 0], &[0, 0, 0, 0], &mut out);
    assert_eq!(out, [128, 128, 128, 128]);
  }

  #[test]
  fn rows_get_their_icons_under_the_coverage_cut_at_the_edges() {
    // A 2x2 red icon half outside the panel's left edge, on rows 1 and 2.
    let icon = IconPixels {
      width: 2,
      height: 2,
      rgba: [255, 0, 0, 255].repeat(4),
    };
    let icons = [Placed {
      x: -1,
      y: 1,
      icon: &icon,
    }];
    let clear = [0, 255, 0, 0].repeat(3);
    let grey = [50, 50, 50, 255].repeat(3);
    let mut out = vec![0; 12];
    let mut under = grey.clone();
    compose_row(0, &clear, &mut under, &icons, &mut out);
    assert_eq!(out, grey);
    let mut under = grey.clone();
    compose_row(1, &clear, &mut under, &icons, &mut out);
    assert_eq!(&out[..4], &[0, 0, 255, 255]);
    assert_eq!(&out[4..], &grey[4..]);
    // Opaque black coverage, as the menu's, hides the icon.
    let mut under = grey.clone();
    let black = [0, 0, 0, 255].repeat(3);
    compose_row(2, &black, &mut under, &icons, &mut out);
    assert_eq!(out, [0, 0, 0, 255].repeat(3));
    let mut under = grey.clone();
    compose_row(3, &clear, &mut under, &icons, &mut out);
    assert_eq!(out, grey);
  }

  #[test]
  fn icons_onto_the_composed_row_keep_their_colour_over_the_tint() {
    let white = IconPixels {
      width: 1,
      height: 1,
      rgba: vec![255, 255, 255, 255],
    };
    let icons = [Placed {
      x: 1,
      y: 0,
      icon: &white,
    }];
    // A 30 % black tint over grey, as the panel's.
    let tint = [0, 255 - 77, 0, 77].repeat(2);
    let mut under = [100, 100, 100, 255].repeat(2);
    let mut out = vec![0; 8];
    compose_row(0, &tint, &mut under, &[], &mut out);
    icons_onto(0, &mut out, &icons);
    assert_eq!(&out[4..], &[255, 255, 255, 255]);
    assert!(out[0] < 100);
    // Under the tint the same icon would be greyed.
    let mut under = [100, 100, 100, 255].repeat(2);
    compose_row(0, &tint, &mut under, &icons, &mut out);
    assert!(out[4] < 200, "{out:?}");
  }

  #[test]
  fn the_backdrop_waits_for_its_blur_and_falls_back_to_the_veil() {
    assert_eq!(Source::of(Capture::Off, false, false), Source::Veil);
    assert_eq!(Source::of(Capture::Pending, false, false), Source::Nothing);
    assert_eq!(Source::of(Capture::Done, false, false), Source::Nothing);
    assert_eq!(Source::of(Capture::Done, true, false), Source::Blur);
    assert_eq!(Source::of(Capture::Missed, true, false), Source::Veil);
    assert_eq!(Source::Blur.name(), "blur");
  }

  #[test]
  fn a_late_capture_asked_for_before_the_first_frame_replaces_the_veil() {
    use std::time::{Duration, Instant};
    let requested = Instant::now();
    let first_commit = requested + Duration::from_millis(90);
    // The first frame came before the capture: the veil shows while the
    // thread still waits.
    assert_eq!(Source::of(Capture::Pending, false, true), Source::Veil);
    // The copy, asked for before the first commit, arrives 67 ms after
    // it: usable, and the veil stays until it is blurred.
    assert!(usable(Some(requested), Some(first_commit)));
    assert_eq!(Source::of(Capture::Done, false, true), Source::Veil);
    assert_eq!(Source::of(Capture::Done, true, true), Source::Blur);
    // A copy asked for after the first commit may show the launcher.
    assert!(!usable(
      Some(first_commit + Duration::from_millis(1)),
      Some(first_commit)
    ));
    assert!(!usable(None, Some(first_commit)));
    // Before any frame every requested copy is usable.
    assert!(usable(Some(requested), None));
    assert_eq!(Source::of(Capture::Missed, false, true), Source::Veil);
    // The blur fades in over the veil: half way it is half of each.
    let mut target = [0_u8; 4];
    fade_over(&[200, 100, 0, 255], 128, [0, 0, 0, 180], &mut target);
    assert_eq!(target, [100, 50, 0, 218]);
    fade_over(&[200, 100, 0, 255], 256, [0, 0, 0, 180], &mut target);
    assert_eq!(target, [200, 100, 0, 255]);
    fade_over(&[200, 100, 0, 255], 0, [0, 0, 0, 180], &mut target);
    assert_eq!(target, [0, 0, 0, 180]);
  }

  #[test]
  fn the_panels_backdrop_is_cut_to_its_rounded_corners() {
    let (width, height, radius) = (40, 30, 8.0);
    let row = |index: usize| {
      let mut under = [100_u8, 100, 100, 255].repeat(width);
      round_corners(index, height, radius, &mut under);
      under
    };
    let alpha = |under: &[u8], column: usize| under[column * 4 + 3];
    // The corner pixel is outside, the middle of the top edge inside.
    let top = row(0);
    assert_eq!(alpha(&top, 0), 0);
    assert_eq!(alpha(&top, width - 1), 0);
    assert_eq!(alpha(&top, width / 2), 255);
    let bottom = row(height - 1);
    assert_eq!(alpha(&bottom, 0), 0);
    assert_eq!(alpha(&bottom, width - 1), 0);
    // Rows past the radius and the middle of every row stay whole.
    assert!(row(15).chunks_exact(4).all(|pixel| pixel[3] == 255));
    assert_eq!(alpha(&row(3), 20), 255);
    // The edge is antialiased: a row near the corner has a partial pixel.
    let near = row(2);
    assert!((0..8).any(|column| (1..255).contains(&alpha(&near, column))));
    // Premultiplied: colour falls with alpha.
    assert!(near.chunks_exact(4).all(|pixel| pixel[0] <= pixel[3]));
    // No radius leaves the row alone.
    let mut flat = [100_u8, 100, 100, 255].repeat(width);
    round_corners(0, height, 0.0, &mut flat);
    assert!(flat.chunks_exact(4).all(|pixel| pixel[3] == 255));
  }

  #[test]
  fn icons_go_over_straight() {
    let mut under = [40, 80, 120, 255, 10, 10, 10, 255];
    icon_over(&[255, 0, 0, 255, 0, 0, 255, 0], &mut under);
    // RGBA red over BGRA: red, then the second pixel unchanged.
    assert_eq!(under, [0, 0, 255, 255, 10, 10, 10, 255]);
    let mut under = [0, 0, 0, 0];
    icon_over(&[0, 255, 0, 128], &mut under);
    assert_eq!(under, [0, 128, 0, 128]);
  }
}
