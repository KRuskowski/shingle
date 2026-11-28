//! The power menu's panel as Gloomy widgets (docs/design/power-menu.md,
//! section 3): a row of large buttons, each a white outline icon over
//! its label, and a hint line, laid out by the launcher itself as its
//! own panel is, so that pointer targets are known exactly.

use gloomy_core::{BoxStyle, widget::TextAlign};

use crate::{
  model::Target,
  power::{PowerMenu, letter},
  theme::{Color, Theme},
  view::{Frame, IconSlot, Rect, boxed, label, outlined, set_children},
};

/// The sizes of the menu's parts, from the theme's font size.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Metrics {
  padding: f32,
  gap: f32,
  button: (f32, f32),
  icon: f32,
  hint: f32,
  small: f32,
}

impl Metrics {
  fn new(theme: &Theme) -> Self {
    let size = theme.font_size;
    Self {
      padding: (size * 1.5).round(),
      gap: size.round(),
      button: ((size * 7.0).round(), (size * 7.0).round()),
      icon: icon_size(theme),
      hint: (size * 2.0).round(),
      small: (size * 0.8).round(),
    }
  }
}

/// The side of a button's icon in logical pixels.
pub fn icon_size(theme: &Theme) -> f32 {
  (theme.font_size * 2.75).round()
}

/// The stroke of the buttons' icons in Lucide's units of 24: thinner
/// than Lucide's 2, so that the large icons stay slim outlines.
pub const STROKE: f32 = 1.5;

/// The panel's size for `count` buttons, before it shrinks to fit the
/// output.
pub fn panel_size(theme: &Theme, count: usize) -> (f32, f32) {
  let metrics = Metrics::new(theme);
  let count = count.max(1) as f32;
  (
    2.0 * metrics.padding
      + count * metrics.button.0
      + (count - 1.0) * metrics.gap,
    2.0 * metrics.padding + metrics.button.1 + metrics.hint,
  )
}

/// `theme` with the menu's panel size for `count` buttons, so that the
/// launcher's placement and frosted glass serve the menu unchanged.
pub fn themed(theme: &Theme, count: usize) -> Theme {
  let (width, height) = panel_size(theme, count);
  Theme {
    width,
    height,
    ..theme.clone()
  }
}

/// `color` at `share` of its opacity.
fn faded(color: Color, share: f32) -> Color {
  (color.0, color.1, color.2, color.3 * share)
}

/// Builds the frame of `menu` for a panel of `size`. `measure` gives the
/// width of a text at a font size, and `loaded` whether an icon is ready
/// to draw; a button whose icon is not shows its letter.
pub fn build(
  menu: &PowerMenu,
  theme: &Theme,
  size: (f32, f32),
  measure: &dyn Fn(&str, f32) -> f32,
  loaded: &dyn Fn(&str) -> bool,
) -> Frame {
  let metrics = Metrics::new(theme);
  let count = menu.buttons.len().max(1) as f32;
  // The buttons shrink when the panel had to, keeping their gaps.
  let width = ((size.0 - 2.0 * metrics.padding - (count - 1.0) * metrics.gap)
    / count)
    .min(metrics.button.0)
    .max(1.0);
  let height = (size.1 - 2.0 * metrics.padding - metrics.hint)
    .min(metrics.button.1)
    .max(1.0);
  let row_width = count * width + (count - 1.0) * metrics.gap;
  let left = ((size.0 - row_width) / 2.0).floor();
  let mut children = Vec::new();
  let mut icons = Vec::new();
  let mut regions = vec![(Rect::new(0.0, 0.0, size.0, size.1), Target::Panel)];
  for (index, button) in menu.buttons.iter().enumerate() {
    let rect = Rect::new(
      left + index as f32 * (width + metrics.gap),
      metrics.padding,
      width,
      height,
    );
    let armed = menu.is_armed(index);
    let focused = index == menu.selected;
    let style = if armed {
      BoxStyle::fill(theme.selection).with_border(theme.accent, theme.line)
    } else if focused {
      outlined(
        BoxStyle::fill(theme.selection),
        theme.selection_border,
        theme.line,
      )
    } else if menu.hover == Target::Row(index) {
      outlined(
        BoxStyle::fill(theme.hover),
        faded(theme.panel_border, 0.6),
        theme.line,
      )
    } else {
      outlined(
        BoxStyle::default(),
        faded(theme.panel_border, 0.6),
        theme.line,
      )
    };
    let mut widget = boxed(rect, style.with_radius(theme.radius.max(6.0)));
    let icon = crate::power::icon(button.action);
    let icon_top = (rect.height * 0.2).round();
    let icon_rect = Rect::new(
      ((rect.width - metrics.icon) / 2.0).round(),
      icon_top,
      metrics.icon,
      metrics.icon,
    );
    let mut parts = Vec::new();
    if loaded(&icon) {
      icons.push(IconSlot {
        rect: Rect::new(
          rect.x + icon_rect.x,
          rect.y + icon_rect.y,
          icon_rect.width,
          icon_rect.height,
        ),
        icon,
        row: index,
      });
    }
    let shown = menu.label(index);
    let text_size = theme.font_size;
    let fitted = fit(&shown, rect.width - 8.0, text_size, measure);
    let text_top = icon_top + metrics.icon + (text_size * 0.6).round();
    parts.push(label(
      &fitted,
      Rect::new(0.0, text_top, rect.width, text_size * 1.6),
      text_size,
      theme.text,
      TextAlign::Center,
    ));
    // The key that chooses it, small in the top right corner.
    let key = letter(button.action).to_ascii_uppercase().to_string();
    parts.push(label(
      &key,
      Rect::new(0.0, 4.0, rect.width - 9.0, metrics.small * 1.5),
      metrics.small,
      theme.dim_text,
      TextAlign::Right,
    ));
    set_children(&mut widget, parts);
    children.push(widget);
    regions.push((rect, Target::Row(index)));
  }
  let hint = menu.hint();
  let colour = if menu.status.is_empty() {
    theme.dim_text
  } else {
    theme.accent_text()
  };
  let hint_width = size.0 - 2.0 * metrics.padding;
  children.push(label(
    &fit(&hint, hint_width, metrics.small, measure),
    Rect::new(
      metrics.padding,
      metrics.padding + height,
      hint_width,
      metrics.hint,
    ),
    metrics.small,
    colour,
    TextAlign::Center,
  ));
  let mut main = boxed(
    Rect::new(0.0, 0.0, size.0, size.1),
    outlined(
      BoxStyle::fill(theme.panel).with_radius(theme.radius),
      theme.panel_border,
      theme.line,
    ),
  );
  set_children(&mut main, children);
  Frame {
    main,
    overlay: boxed(Rect::new(0.0, 0.0, size.0, size.1), BoxStyle::default()),
    icons,
    regions,
  }
}

/// `text` cut with an ellipsis to fit `width` at `size`.
fn fit(
  text: &str,
  width: f32,
  size: f32,
  measure: &dyn Fn(&str, f32) -> f32,
) -> String {
  if measure(text, size) <= width {
    return text.to_owned();
  }
  let characters = text.chars().collect::<Vec<_>>();
  (0..characters.len())
    .rev()
    .map(|count| {
      let kept = characters[..count].iter().collect::<String>();
      format!("{}…", kept.trim_end())
    })
    .find(|cut| measure(cut, size) <= width)
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
  use std::time::Instant;

  use gloomy_core::Widget;
  use shingle_config::PowerConfig;

  use super::*;
  use crate::model::{Key, Modifiers};

  fn measure(text: &str, size: f32) -> f32 {
    text.chars().count() as f32 * size * 0.5
  }

  fn labels(widget: &Widget, found: &mut Vec<String>) {
    match widget {
      Widget::Label { text, .. } => found.push(text.clone()),
      Widget::Container { children, .. } => {
        for child in children {
          labels(child, found);
        }
      }
      _ => {}
    }
  }

  #[test]
  fn five_buttons_fit_a_row_with_the_hint_below() {
    let theme = Theme::default();
    assert_eq!(panel_size(&theme, 5), (672.0, 192.0));
    let themed = themed(&theme, 5);
    assert_eq!((themed.width, themed.height), (672.0, 192.0));
    assert_eq!(themed.text, theme.text);
    let menu = PowerMenu::new(&PowerConfig::default());
    let size = (672.0, 192.0);
    let frame = build(&menu, &theme, size, &measure, &|_| true);
    assert_eq!(frame.hit((-1.0, 5.0), size), Target::Backdrop);
    assert_eq!(frame.hit((5.0, 5.0), size), Target::Panel);
    assert_eq!(frame.hit((30.0, 30.0), size), Target::Row(0));
    assert_eq!(frame.hit((24.0 + 4.0 * 128.0 + 5.0, 100.0), size), {
      Target::Row(4)
    });
    // Between two buttons is the panel.
    assert_eq!(frame.hit((24.0 + 112.0 + 8.0, 60.0), size), Target::Panel);
    assert_eq!(frame.icons.len(), 5);
    assert_eq!(
      frame.icons[0].rect,
      Rect::new(24.0 + 34.0, 46.0, 44.0, 44.0)
    );
    assert_eq!(frame.icons[4].icon, "shingle-lucide:power");
    let mut text = Vec::new();
    labels(&frame.main, &mut text);
    for wanted in ["Lock", "Log out", "Suspend", "Restart", "Shut down"] {
      assert!(text.contains(&wanted.to_owned()), "{wanted}: {text:?}");
    }
    for key in ["L", "E", "U", "R", "S"] {
      assert!(text.contains(&key.to_owned()), "{key}");
    }
    assert!(text.contains(&"← → choose · Enter · Esc closes".to_owned()));
  }

  #[test]
  fn an_armed_button_asks_and_missing_icons_leave_no_slot() {
    let theme = Theme::default();
    let mut menu = PowerMenu::new(&PowerConfig::default());
    menu.key(&Key::Text("r".into()), Modifiers::NONE, Instant::now());
    let size = panel_size(&theme, 5);
    let frame = build(&menu, &theme, size, &measure, &|icon| {
      icon != "shingle-lucide:lock"
    });
    assert_eq!(frame.icons.len(), 4);
    let mut text = Vec::new();
    labels(&frame.main, &mut text);
    assert!(text.contains(&"Restart?".to_owned()));
    assert!(text.iter().any(|text| text.starts_with("Press Enter")));
  }

  #[test]
  fn a_narrow_panel_shrinks_the_buttons() {
    let theme = Theme::default();
    let menu = PowerMenu::new(&PowerConfig::default());
    let size = (400.0, 192.0);
    let frame = build(&menu, &theme, size, &measure, &|_| false);
    let rects = frame
      .regions
      .iter()
      .filter(|(_, target)| matches!(target, Target::Row(_)))
      .map(|(rect, _)| *rect)
      .collect::<Vec<_>>();
    assert_eq!(rects.len(), 5);
    let last = rects[4];
    assert!(last.x + last.width <= 400.0 - 24.0 + 0.5, "{last:?}");
    assert!(rects[0].width < 112.0);
    assert_eq!(
      fit("Shut down", 30.0, 10.0, &measure),
      "Shut…",
      "labels are cut"
    );
  }
}
