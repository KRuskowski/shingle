//! The minimal look of Shingle's own clients (docs/design/wcm.md,
//! "Look"): near-black, slim white outlines, white text, understated
//! feedback.
//!
//! Colours are written in sRGB and handed to Gloomy linear, since it
//! draws into an sRGB target.

use gloomy_core::widget::Color;

/// An sRGB colour with `alpha` as Gloomy wants it.
pub fn srgb(hex: u32, alpha: f32) -> Color {
  let channel = |shift: u32| decode(((hex >> shift) & 0xff) as f32 / 255.0);
  (channel(16), channel(8), channel(0), alpha)
}

/// The linear value of sRGB `value`.
fn decode(value: f32) -> f32 {
  if value <= 0.04045 {
    value / 12.92
  } else {
    ((value + 0.055) / 1.055).powf(2.4)
  }
}

/// White at `alpha` as a design tool blends it, in sRGB: Gloomy blends
/// in linear light, where 8 % white over black would look like 31 %, so
/// the alpha is decoded first.
pub fn white(alpha: f32) -> Color {
  (1.0, 1.0, 1.0, decode(alpha.clamp(0.0, 1.0)))
}

/// The window's background.
pub fn background() -> Color {
  srgb(0x0d0e10, 1.0)
}

/// The sidebar, a shade darker.
pub fn sidebar() -> Color {
  srgb(0x09090b, 1.0)
}

/// Text.
pub fn text() -> Color {
  white(0.92)
}

/// Secondary text: descriptions, units, keys.
pub fn dim() -> Color {
  white(0.5)
}

/// Hints and disabled things.
pub fn faint() -> Color {
  white(0.3)
}

/// Hairlines between areas.
pub fn line() -> Color {
  white(0.08)
}

/// The outline of a control at rest.
pub fn outline() -> Color {
  white(0.24)
}

/// The outline under the pointer.
pub fn outline_hover() -> Color {
  white(0.5)
}

/// The outline of a focused or selected control.
pub fn outline_strong() -> Color {
  white(0.92)
}

/// The fill of a hovered row or selected item.
pub fn wash() -> Color {
  white(0.05)
}

/// Inline errors.
pub fn error() -> Color {
  srgb(0xff8a80, 1.0)
}

/// Warnings such as conflicts and gaps.
pub fn warning() -> Color {
  srgb(0xffd180, 1.0)
}

/// Corner radius of controls.
pub const RADIUS: f32 = 6.0;
/// Height of a one-line control.
pub const CONTROL: f32 = 32.0;
/// Text size of labels.
pub const BODY: f32 = 14.5;
/// Text size of descriptions.
pub const SMALL: f32 = 12.5;
/// Width of the sidebar with names.
pub const SIDEBAR: f32 = 228.0;
/// Width of the sidebar with icons only, in narrow windows.
pub const SIDEBAR_NARROW: f32 = 60.0;
/// Below this window width the sidebar shows icons only.
pub const NARROW: f32 = 820.0;
/// Height of the header with the search field.
pub const HEADER: f32 = 64.0;
/// Height of the status line.
pub const STATUS: f32 = 34.0;
/// The widest the settings column gets.
pub const COLUMN: f32 = 860.0;

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn srgb_is_decoded_to_linear() {
    assert_eq!(srgb(0xffffff, 1.0), (1.0, 1.0, 1.0, 1.0));
    assert_eq!(srgb(0x000000, 0.5), (0.0, 0.0, 0.0, 0.5));
    let (r, _, _, _) = srgb(0x808080, 1.0);
    assert!((r - 0.2158).abs() < 1e-3, "{r}");
    assert_eq!(white(1.0), (1.0, 1.0, 1.0, 1.0));
    assert!(white(0.5).3 < 0.25);
  }
}
