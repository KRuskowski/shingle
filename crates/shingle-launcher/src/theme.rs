//! How the launcher looks (docs/design/launcher.md, sections 8 and 14).

use shingle_config::{LauncherConfig, LauncherStyle};

/// An RGBA colour with components from 0 to 1.
pub type Color = (f32, f32, f32, f32);

/// White at `alpha`.
const fn white(alpha: f32) -> Color {
  (1.0, 1.0, 1.0, alpha)
}

/// Black at `alpha`.
const fn black(alpha: f32) -> Color {
  (0.0, 0.0, 0.0, alpha)
}

/// Sizes and colours of the panel.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
  /// The look; [`LauncherStyle::Minimal`] draws in white and black alone
  /// over a blurred backdrop.
  pub style: LauncherStyle,
  /// In the minimal style, whether the backdrop is a blurred capture of
  /// the output rather than [`Theme::backdrop`].
  pub blur: bool,
  /// The panel's width in logical pixels.
  pub width: f32,
  /// The panel's height in logical pixels.
  pub height: f32,
  /// The size of entry names; the rest scales with it.
  pub font_size: f32,
  /// Over the rest of the output, premultiplied when drawn; in the
  /// minimal style, the veil without a capture.
  pub backdrop: Color,
  /// The panel's background.
  pub panel: Color,
  /// The panel's outline.
  pub panel_border: Color,
  /// The search field's background.
  pub field: Color,
  /// The search field's outline.
  pub field_border: Color,
  /// Hovered rows and categories.
  pub hover: Color,
  /// Names and typed text.
  pub text: Color,
  /// Hints, comments and counts.
  pub dim_text: Color,
  /// The caret, the prompt, favourite marks and drop targets.
  pub accent: Color,
  /// The selected row and category.
  pub selection: Color,
  /// The selected row's and category's outline, if any.
  pub selection_border: Color,
  /// The context menu's background.
  pub menu: Color,
  /// The context menu's outline.
  pub menu_border: Color,
  /// The tile of an entry without an icon.
  pub tile: Color,
  /// The tile's outline.
  pub tile_border: Color,
  /// The dragged entry's background.
  pub ghost: Color,
  /// The width of every outline in logical pixels.
  pub line: f32,
  /// The radius of the panel's corners in logical pixels.
  pub radius: f32,
}

impl Default for Theme {
  /// The minimal style at the default sizes.
  fn default() -> Self {
    Self::from_config(&LauncherConfig::default())
  }
}

impl Theme {
  /// The theme of Shingle's `launcher` section.
  pub fn from_config(config: &LauncherConfig) -> Self {
    let color = |value: [f64; 4]| {
      (
        value[0] as f32,
        value[1] as f32,
        value[2] as f32,
        value[3] as f32,
      )
    };
    let width = config.width as f32;
    let height = config.height as f32;
    let font_size = config.font_size as f32;
    match config.style {
      LauncherStyle::Minimal => Self {
        blur: config.blur,
        width,
        height,
        font_size,
        ..Self::minimal()
      },
      LauncherStyle::Classic => {
        let colors = &config.colors;
        let field = color(colors.field);
        let selection = color(colors.selection);
        let (r, g, b, _) = selection;
        Self {
          style: LauncherStyle::Classic,
          blur: false,
          width,
          height,
          font_size,
          backdrop: color(colors.backdrop),
          panel: color(colors.panel),
          panel_border: selection,
          field,
          field_border: selection,
          hover: field,
          text: color(colors.text),
          dim_text: color(colors.dim_text),
          accent: color(colors.accent),
          selection,
          selection_border: black(0.0),
          menu: field,
          menu_border: selection,
          tile: field,
          tile_border: black(0.0),
          ghost: (r, g, b, 0.9),
          line: 1.0,
          radius: 0.0,
        }
      }
    }
  }

  /// The minimal style: white text and slim white outlines, faint white
  /// fills for the selection and hover, a faint dark tint over the blur
  /// behind the panel, as shingle-lock's minimal style looks.
  fn minimal() -> Self {
    Self {
      style: LauncherStyle::Minimal,
      blur: true,
      width: 760.0,
      height: 480.0,
      font_size: 16.0,
      backdrop: black(0.7),
      panel: black(0.3),
      panel_border: white(0.32),
      field: black(0.0),
      field_border: white(0.85),
      hover: white(0.06),
      text: white(1.0),
      dim_text: white(0.6),
      accent: white(1.0),
      selection: white(0.12),
      selection_border: white(0.5),
      menu: black(0.62),
      menu_border: white(0.5),
      tile: black(0.0),
      tile_border: white(0.6),
      ghost: black(0.55),
      line: 1.5,
      radius: 12.0,
    }
  }

  /// Every colour of the theme, for checks such as
  /// [`Theme::is_monochrome`].
  pub fn colors(&self) -> [Color; 15] {
    [
      self.backdrop,
      self.panel,
      self.panel_border,
      self.field,
      self.field_border,
      self.hover,
      self.text,
      self.dim_text,
      self.accent,
      self.selection,
      self.selection_border,
      self.menu,
      self.menu_border,
      self.tile,
      self.tile_border,
    ]
  }

  /// Whether every colour is a grey, as the minimal style's coverage
  /// drawing needs ([`crate::backdrop::over`]); the dragged entry's
  /// background included.
  pub fn is_monochrome(&self) -> bool {
    self
      .colors()
      .iter()
      .chain([&self.ghost])
      .all(|(r, g, b, _)| r == g && g == b)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_default_is_the_minimal_style_in_greys() {
    let theme = Theme::from_config(&LauncherConfig::default());
    assert_eq!(theme, Theme::default());
    assert_eq!(theme.style, LauncherStyle::Minimal);
    assert!(theme.blur);
    assert!(theme.is_monochrome());
    assert_eq!(theme.text, (1.0, 1.0, 1.0, 1.0));
    let config = LauncherConfig {
      width: 1000,
      blur: false,
      ..LauncherConfig::default()
    };
    let theme = Theme::from_config(&config);
    assert_eq!(theme.width, 1000.0);
    assert!(!theme.blur);
  }

  #[test]
  fn the_classic_style_takes_the_configured_colours() {
    let mut config = LauncherConfig {
      style: LauncherStyle::Classic,
      width: 1000,
      ..LauncherConfig::default()
    };
    config.colors.accent = [1.0, 0.0, 1.0, 1.0];
    let theme = Theme::from_config(&config);
    assert_eq!(theme.width, 1000.0);
    assert_eq!(theme.accent, (1.0, 0.0, 1.0, 1.0));
    assert_eq!(theme.panel, (0.11, 0.12, 0.15, 1.0));
    assert_eq!(theme.hover, theme.field);
    assert_eq!(theme.panel_border, theme.selection);
    assert_eq!(theme.selection_border.3, 0.0);
    assert_eq!(theme.line, 1.0);
    assert!(!theme.blur);
    assert!(!theme.is_monochrome());
  }
}
