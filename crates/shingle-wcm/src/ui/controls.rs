//! The controls: text fields, switches, sliders, segmented choices,
//! lists, colour swatches, buttons and key chips, in the minimal look.

use gloomy_core::{BoxStyle, Widget, widget::Color};

use super::{
  Ctx,
  kit::{Boxed, centred_label, icon, label, outlined, sized_label},
};
use crate::{text_edit::TextEdit, theme};

/// `text` cut with an ellipsis to fit `width`.
pub fn fit_text(ctx: &Ctx, text: &str, size: f32, width: f32) -> String {
  if ctx.m.width(text, size) <= width {
    return text.to_owned();
  }
  let mut characters = text.chars().collect::<Vec<_>>();
  while !characters.is_empty() {
    characters.pop();
    let candidate = format!("{}…", characters.iter().collect::<String>());
    if ctx.m.width(&candidate, size) <= width {
      return candidate;
    }
  }
  String::new()
}

/// The end of `text` that fits `width`, for a field being typed into.
fn tail_text(ctx: &Ctx, text: &str, size: f32, width: f32) -> String {
  let mut characters = text.chars().collect::<Vec<_>>();
  while ctx.m.width(&characters.iter().collect::<String>(), size) > width {
    characters.remove(0);
  }
  characters.into_iter().collect()
}

/// The outline of a control in its state.
fn state_outline(ctx: &Ctx, action: &str, focused: bool, error: bool) -> Color {
  if error {
    theme::error()
  } else if focused {
    theme::outline_strong()
  } else if ctx.hovered(action) {
    theme::outline_hover()
  } else {
    theme::outline()
  }
}

/// A one-line text field `width` wide for `action` (`field:KEY`,
/// `search`, `picker`): `shown` at rest, the buffer with a caret while
/// focused, a red outline with `error`.
#[allow(clippy::too_many_arguments)]
pub fn text_field(
  ctx: &Ctx,
  action: &str,
  shown: &str,
  edit: Option<&TextEdit>,
  placeholder: &str,
  width: f32,
  error: bool,
  suffix: &str,
) -> Widget {
  let size = theme::BODY;
  let height = theme::CONTROL;
  let suffix_width = if suffix.is_empty() {
    0.0
  } else {
    ctx.m.width(suffix, theme::SMALL) + 8.0
  };
  let room = (width - 20.0 - suffix_width).max(10.0);
  let mut free =
    Boxed::free()
      .hit(action)
      .width(width)
      .height(height)
      .style(outlined(
        state_outline(ctx, action, edit.is_some(), error),
        Some(theme::white(if edit.is_some() { 0.04 } else { 0.015 })),
      ));
  let text_y = (height - size * 1.3) / 2.0;
  match edit {
    Some(edit) => {
      let text = tail_text(ctx, &edit.text, size, room);
      let hidden = edit.text.chars().count() - text.chars().count();
      let before = edit.before_caret().chars().skip(hidden).collect::<String>();
      if edit.all_selected {
        let selected = ctx.m.width(&text, size);
        free = free.child(
          Boxed::row()
            .at(9.0, 6.0, selected + 2.0, height - 12.0)
            .style(BoxStyle::fill(theme::white(0.22)).with_radius(2.0))
            .build(),
        );
      }
      free =
        free.child(at(label(ctx.m, &text, size, theme::text()), 10.0, text_y));
      let caret = 10.0 + ctx.m.width(&before, size);
      free = free.child(
        Boxed::row()
          .at(caret, 7.0, 1.5, height - 14.0)
          .style(BoxStyle::fill(theme::outline_strong()))
          .build(),
      );
    }
    None if shown.is_empty() => {
      let text = fit_text(ctx, placeholder, size, room);
      free =
        free.child(at(label(ctx.m, &text, size, theme::faint()), 10.0, text_y));
    }
    None => {
      let text = fit_text(ctx, shown, size, room);
      free =
        free.child(at(label(ctx.m, &text, size, theme::text()), 10.0, text_y));
    }
  }
  if !suffix.is_empty() {
    let suffix_label = label(ctx.m, suffix, theme::SMALL, theme::dim());
    let x = width - suffix_width - 2.0;
    free = free.child(at(suffix_label, x, (height - theme::SMALL * 1.3) / 2.0));
  }
  free.build()
}

/// Puts a label at (`x`, `y`) inside a [`Boxed::free`] parent.
pub fn at(mut widget: Widget, x: f32, y: f32) -> Widget {
  match &mut widget {
    Widget::Label { x: lx, y: ly, .. } => {
      *lx = x;
      *ly = y;
    }
    Widget::Container { bounds, .. } => {
      bounds.x = x;
      bounds.y = y;
    }
    Widget::Icon { bounds, .. } => {
      bounds.x = x;
      bounds.y = y;
    }
    _ => {}
  }
  widget
}

/// A switch.
pub fn switch(ctx: &Ctx, action: &str, on: bool) -> Widget {
  let hovered = ctx.hovered(action);
  let track = if on {
    BoxStyle::fill(theme::white(if hovered { 1.0 } else { 0.9 }))
      .with_radius(11.0)
  } else {
    let outline = if hovered {
      theme::outline_hover()
    } else {
      theme::white(0.35)
    };
    BoxStyle::default()
      .with_border(outline, 1.0)
      .with_radius(11.0)
  };
  let knob = if on {
    BoxStyle::fill(theme::background()).with_radius(8.0)
  } else {
    BoxStyle::fill(theme::white(0.55)).with_radius(8.0)
  };
  Boxed::free()
    .hit(action)
    .width(40.0)
    .height(22.0)
    .style(track)
    .child(
      Boxed::row()
        .at(if on { 21.0 } else { 3.0 }, 3.0, 16.0, 16.0)
        .style(knob)
        .build(),
    )
    .build()
}

/// A slider track `width` wide with the knob at `fraction`.
pub fn slider(ctx: &Ctx, action: &str, fraction: f32, width: f32) -> Widget {
  let fraction = fraction.clamp(0.0, 1.0);
  let hovered = ctx.hovered(action) || ctx.dragging(action);
  let rail_y = 13.0;
  let knob = if hovered { 16.0 } else { 14.0 };
  Boxed::free()
    .hit(action)
    .width(width)
    .height(28.0)
    .child(
      Boxed::row()
        .at(0.0, rail_y, width, 2.0)
        .style(BoxStyle::fill(theme::white(0.16)).with_radius(1.0))
        .build(),
    )
    .child(
      Boxed::row()
        .at(0.0, rail_y, width * fraction, 2.0)
        .style(BoxStyle::fill(theme::white(0.8)).with_radius(1.0))
        .build(),
    )
    .child(
      Boxed::row()
        .at(
          (width * fraction - knob / 2.0).clamp(0.0, width - knob),
          14.0 - knob / 2.0,
          knob,
          knob,
        )
        .style(BoxStyle::fill(theme::white(0.95)).with_radius(knob / 2.0))
        .build(),
    )
    .build()
}

/// A segmented control over `options` (value, label), `selected` among
/// them, each a target `choice:KEY=VALUE` (or `prefix:KEY=VALUE`).
pub fn segmented(
  ctx: &Ctx,
  prefix: &str,
  key: &str,
  options: &[(String, String)],
  selected: Option<&str>,
  width: f32,
) -> Widget {
  let count = options.len().max(1) as f32;
  let segment = ((width - (count - 1.0) * 4.0) / count).floor();
  let mut row = Boxed::row().spacing(4.0);
  for (value, text) in options {
    let action = format!("{prefix}:{key}={value}");
    let chosen = selected == Some(value.as_str());
    let style = if chosen {
      outlined(theme::outline_strong(), Some(theme::white(0.12)))
    } else {
      outlined(
        if ctx.hovered(&action) {
          theme::outline_hover()
        } else {
          theme::outline()
        },
        None,
      )
    };
    let color = if chosen { theme::text() } else { theme::dim() };
    let shown = fit_text(ctx, text, theme::SMALL + 0.5, segment - 8.0);
    row = row.child(
      Boxed::row()
        .hit(&action)
        .width(segment)
        .height(theme::CONTROL - 2.0)
        .style(style)
        .child(centred_label(&shown, theme::SMALL + 0.5, color, segment))
        .build(),
    );
  }
  row.build()
}

/// A closed list showing `shown`, `select:KEY` to open it.
pub fn select_button(
  ctx: &Ctx,
  action: &str,
  shown: &str,
  width: f32,
  open: bool,
) -> Widget {
  let text = fit_text(ctx, shown, theme::BODY, width - 40.0);
  Boxed::row()
    .hit(action)
    .width(width)
    .height(theme::CONTROL)
    .style(outlined(state_outline(ctx, action, open, false), None))
    .child(Boxed::row().width(10.0).height(1.0).build())
    .child(sized_label(&text, theme::BODY, theme::text(), width - 38.0))
    .child(icon(
      if open {
        "chevron-down"
      } else {
        "chevron-right"
      },
      14,
      theme::dim(),
    ))
    .build()
}

/// The open list of a select: `options` (action, label), the current
/// one checked.
pub fn select_list(
  ctx: &Ctx,
  options: &[(String, String, bool)],
  width: f32,
) -> Widget {
  let mut column = Boxed::column()
    .padding(4.0)
    .style(outlined(theme::outline(), Some(theme::sidebar())));
  for (action, text, current) in options {
    let hovered = ctx.hovered(action);
    let style = if hovered {
      BoxStyle::fill(theme::wash()).with_radius(4.0)
    } else {
      BoxStyle::default()
    };
    column = column.child(
      Boxed::row()
        .hit(action)
        .width(width - 8.0)
        .height(28.0)
        .style(style)
        .child(Boxed::row().width(8.0).height(1.0).build())
        .child(if *current {
          icon("check", 14, theme::text())
        } else {
          Boxed::row().width(14.0).height(14.0).build()
        })
        .child(Boxed::row().width(8.0).height(1.0).build())
        .child(sized_label(text, theme::BODY, theme::text(), width - 48.0))
        .build(),
    );
  }
  column.build()
}

/// A colour swatch `side` square, `action` when given.
pub fn swatch(
  ctx: &Ctx,
  action: Option<&str>,
  color: Color,
  side: f32,
  selected: bool,
) -> Widget {
  let outline = match action {
    _ if selected => theme::outline_strong(),
    Some(action) if ctx.hovered(action) => theme::outline_hover(),
    _ => theme::outline(),
  };
  let mut style = BoxStyle::fill(color)
    .with_radius(theme::RADIUS - 1.0)
    .with_border(outline, 1.0);
  if color.3 < 0.01 {
    style.background = None;
  }
  let mut boxed = Boxed::row().width(side).height(side).style(style);
  if let Some(action) = action {
    boxed = boxed.hit(action);
  }
  boxed.build()
}

/// A button with an optional icon; `primary` is filled white.
pub fn button(
  ctx: &Ctx,
  action: &str,
  icon_name: Option<&str>,
  text: &str,
  primary: bool,
  enabled: bool,
) -> Widget {
  let hovered = enabled && ctx.hovered(action);
  let (style, color) = if !enabled {
    (outlined(theme::white(0.12), None), theme::faint())
  } else if primary {
    (
      outlined(
        theme::outline_strong(),
        Some(theme::white(if hovered { 0.2 } else { 0.12 })),
      ),
      theme::text(),
    )
  } else {
    (
      outlined(
        if hovered {
          theme::outline_hover()
        } else {
          theme::outline()
        },
        hovered.then(theme::wash),
      ),
      theme::text(),
    )
  };
  let mut row = Boxed::row()
    .height(theme::CONTROL)
    .style(style)
    .padding(0.0);
  if enabled {
    row = row.hit(action);
  }
  row = row.child(Boxed::row().width(12.0).height(1.0).build());
  if let Some(name) = icon_name {
    row = row
      .child(icon(name, 16, color))
      .child(Boxed::row().width(8.0).height(1.0).build());
  }
  row
    .child(label(ctx.m, text, theme::BODY, color))
    .child(Boxed::row().width(12.0).height(1.0).build())
    .build()
}

/// A square icon button.
pub fn icon_button(
  ctx: &Ctx,
  action: &str,
  name: &str,
  enabled: bool,
) -> Widget {
  let hovered = enabled && ctx.hovered(action);
  let color = if !enabled {
    theme::faint()
  } else if hovered {
    theme::text()
  } else {
    theme::dim()
  };
  let mut boxed = Boxed::row()
    .width(theme::CONTROL)
    .height(theme::CONTROL)
    .style(if hovered {
      outlined(theme::outline(), Some(theme::wash()))
    } else {
      BoxStyle::default().with_radius(theme::RADIUS)
    })
    .justify(gloomy_core::Justify::Center)
    .child(icon(name, 16, color));
  if enabled {
    boxed = boxed.hit(action);
  }
  boxed.build()
}

/// A text link such as "Reset section".
pub fn link(ctx: &Ctx, action: &str, icon_name: &str, text: &str) -> Widget {
  let color = if ctx.hovered(action) {
    theme::text()
  } else {
    theme::faint()
  };
  Boxed::row()
    .hit(action)
    .height(22.0)
    .spacing(6.0)
    .child(icon(icon_name, 14, color))
    .child(label(ctx.m, text, theme::SMALL, color))
    .build()
}

/// A key binding as a chip, `record:ID`; `recording` asks for keys.
pub fn key_chip(
  ctx: &Ctx,
  action: &str,
  text: &str,
  recording: bool,
  off: bool,
  width: f32,
) -> Widget {
  let (shown, color) = if recording {
    ("Press keys · Esc cancels".to_owned(), theme::text())
  } else if off {
    ("Off".to_owned(), theme::faint())
  } else {
    (text.to_owned(), theme::text())
  };
  let style = if recording {
    outlined(theme::outline_strong(), Some(theme::white(0.08)))
  } else {
    outlined(state_outline(ctx, action, false, false), None)
  };
  let shown = fit_text(ctx, &shown, theme::BODY - 0.5, width - 16.0);
  Boxed::row()
    .hit(action)
    .width(width)
    .height(theme::CONTROL - 2.0)
    .style(style)
    .child(centred_label(&shown, theme::BODY - 0.5, color, width))
    .build()
}
