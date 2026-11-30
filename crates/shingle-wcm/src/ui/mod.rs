//! The window's contents as Gloomy widgets, rebuilt from [`App`] for
//! every change (docs/design/wcm.md, "Shell"): a sidebar of pages with
//! Lucide icons, a header with the search field, undo, redo and "Revert
//! to file", the scrolled page and a status line. Narrow windows get an
//! icon-only sidebar and controls under their labels.

pub mod controls;
pub mod curve;
pub mod keys;
pub mod kit;
pub mod lists;
pub mod log;
pub mod monitors;
pub mod plugins;
pub mod rules;
pub mod scale;
pub mod settings;

use gloomy_core::{Align, BoxStyle, Justify, Widget};

use crate::{
  app::{App, Drag, Reload, Status},
  schema::Page,
  theme,
};
use controls::{icon_button, link, text_field};
use kit::{Boxed, CONTENT, Measure, fill, icon, label, sized_label};

/// What every part of the view needs.
pub struct Ctx<'a> {
  /// The state shown.
  pub app: &'a App,
  /// Text widths.
  pub m: &'a dyn Measure,
  /// The settings column's width.
  pub column: f32,
  /// The width of a setting's control.
  pub editor: f32,
  /// Whether controls go under their labels.
  pub stacked: bool,
  /// The configuration as a YAML tree, serialized once a build.
  pub tree: serde_yaml::Value,
}

impl Ctx<'_> {
  /// The value at `key`, or null.
  pub fn value(&self, key: &str) -> serde_yaml::Value {
    crate::value::get(&self.tree, key)
      .cloned()
      .unwrap_or(serde_yaml::Value::Null)
  }
}

impl Ctx<'_> {
  /// Whether the pointer is over target `action`.
  pub fn hovered(&self, action: &str) -> bool {
    self.app.hover.as_deref() == Some(action)
      || self.app.nav.as_deref() == Some(action)
  }

  /// Whether target `action` is being dragged.
  pub fn dragging(&self, action: &str) -> bool {
    match &self.app.drag {
      Some(Drag::Slider { key, .. }) => action == format!("slider:{key}"),
      _ => false,
    }
  }

  /// Whether target `action` has the keyboard.
  pub fn focused(&self, action: &str) -> bool {
    self.app.focus.as_deref() == Some(action)
  }
}

/// The whole window, `width` by `height` logical pixels.
pub fn build(app: &App, width: f32, height: f32, m: &dyn Measure) -> Widget {
  let narrow = width < theme::NARROW;
  let sidebar_width = if narrow {
    theme::SIDEBAR_NARROW
  } else {
    theme::SIDEBAR
  };
  let main_width = (width - sidebar_width - 1.0).max(200.0);
  let margin = if narrow { 16.0 } else { 36.0 };
  let column = (main_width - 2.0 * margin).clamp(160.0, theme::COLUMN);
  let stacked = column < 560.0;
  let editor = if stacked {
    column - 32.0
  } else {
    (column * 0.42).clamp(220.0, 360.0)
  };
  let ctx = Ctx {
    app,
    m,
    column,
    editor,
    stacked,
    tree: crate::value::tree(&app.config),
  };
  let content_height = height - theme::HEADER - theme::STATUS - 2.0;
  let page = if !app.search.text.trim().is_empty() {
    settings::search_results(&ctx)
  } else {
    match app.page {
      Page::Monitors => monitors::page(&ctx),
      Page::Keys => keys::page(&ctx),
      Page::Commands => lists::commands_page(&ctx),
      Page::Rules => rules::page(&ctx),
      Page::Plugins => plugins::page(&ctx),
      Page::Log => log::page(&ctx),
      page => settings::page(&ctx, page),
    }
  };
  let content = Boxed::column()
    .id(CONTENT)
    .scroll()
    .width(main_width)
    .height(content_height.max(10.0))
    .align(Align::Center)
    .child(Boxed::row().width(column).height(24.0).build())
    .child(page)
    .child(Boxed::row().width(column).height(48.0).build())
    .build();
  let main = Boxed::column()
    .width(main_width)
    .height(height)
    .align(Align::Center)
    .child(header(&ctx, main_width))
    .child(kit::hairline(main_width))
    .child(content)
    .child(kit::hairline(main_width))
    .child(status_line(&ctx, main_width))
    .build();
  let shell = Boxed::row()
    .at(0.0, 0.0, width, height)
    .align(Align::Start)
    .style(BoxStyle::fill(theme::background()))
    .child(sidebar(&ctx, sidebar_width, height, narrow))
    .child(
      Boxed::row()
        .width(1.0)
        .height(height)
        .style(BoxStyle::fill(theme::line()))
        .build(),
    )
    .child(main)
    .build();
  let mut root = Boxed::free()
    .at(0.0, 0.0, width, height)
    .style(BoxStyle::fill(theme::background()))
    .child(shell);
  if let Some(overlay) = overlay(&ctx, width, height) {
    root = root.child(overlay);
  }
  if let Some(ring) = focus_ring(app) {
    root = root.child(ring);
  }
  root.build()
}

/// A ring around the keyboard's target, where the last layout put it,
/// moved by any scrolling since.
fn focus_ring(app: &App) -> Option<Widget> {
  let nav = app.nav.as_deref()?;
  let hit = app.layout.all.iter().find(|hit| hit.action == nav)?;
  let mut area = hit.area;
  if hit.content {
    area.y += app.layout.scroll - app.scroll;
    let viewport = app.layout.viewport;
    if area.y < viewport.y
      || area.y + area.height > viewport.y + viewport.height
    {
      return None;
    }
  }
  Some(
    Boxed::row()
      .at(
        area.x - 3.0,
        area.y - 3.0,
        area.width + 6.0,
        area.height + 6.0,
      )
      .style(
        BoxStyle::default()
          .with_border(theme::white(0.7), 1.5)
          .with_radius(theme::RADIUS + 3.0),
      )
      .build(),
  )
}

/// The pages, with icons and names.
fn sidebar(ctx: &Ctx, width: f32, height: f32, narrow: bool) -> Widget {
  let mut column = Boxed::column()
    .width(width)
    .height(height)
    .padding(10.0)
    .spacing(2.0)
    .style(BoxStyle::fill(theme::sidebar()));
  let item_width = width - 20.0;
  // Every page fits without scrolling, down to short windows.
  let title = if height < 640.0 { 8.0 } else { 54.0 };
  let item_height =
    ((height - title - 24.0) / Page::ALL.len() as f32 - 2.0).clamp(20.0, 34.0);
  if narrow || height < 640.0 {
    column = column.child(Boxed::row().width(item_width).height(title).build());
  } else {
    column = column.child(
      Boxed::row()
        .width(item_width)
        .height(54.0)
        .spacing(10.0)
        .child(Boxed::row().width(4.0).height(1.0).build())
        .child(icon("settings", 18, theme::text()))
        .child(label(ctx.m, "Settings", 16.0, theme::text()))
        .build(),
    );
  }
  let searching = !ctx.app.search.text.trim().is_empty();
  for page in Page::ALL {
    let action = format!("page:{}", page.name());
    let selected = page == ctx.app.page && !searching;
    let hovered = ctx.hovered(&action);
    let color = if selected || hovered {
      theme::text()
    } else {
      theme::dim()
    };
    let style = if selected {
      BoxStyle::fill(theme::white(0.07)).with_radius(theme::RADIUS)
    } else if hovered {
      BoxStyle::fill(theme::white(0.035)).with_radius(theme::RADIUS)
    } else {
      BoxStyle::default()
    };
    let mut item = Boxed::row()
      .hit(&action)
      .width(item_width)
      .height(item_height)
      .style(style);
    if narrow {
      item = item
        .justify(Justify::Center)
        .child(icon(page.icon(), 18, color));
    } else {
      item = item
        .spacing(12.0)
        .child(Boxed::row().width(2.0).height(1.0).build())
        .child(icon(page.icon(), 16, color))
        .child(sized_label(
          page.title(),
          theme::BODY,
          color,
          item_width - 50.0,
        ));
    }
    column = column.child(item.build());
  }
  column.build()
}

/// Search, undo, redo and "Revert to file".
fn header(ctx: &Ctx, width: f32) -> Widget {
  let app = ctx.app;
  let search_focused = ctx.focused("search");
  let search_width =
    (ctx.column - 3.0 * (theme::CONTROL + 6.0) - 150.0).clamp(120.0, 520.0);
  let field = text_field(
    ctx,
    "search",
    &app.search.text,
    search_focused.then_some(&app.search),
    "Search settings, keys and pages",
    search_width - 26.0,
    false,
    "",
  );
  let search = Boxed::row()
    .width(search_width)
    .height(theme::CONTROL)
    .spacing(8.0)
    .child(icon("search", 16, theme::dim()))
    .child(field)
    .build();
  let mut row = Boxed::row()
    .width(ctx.column)
    .height(theme::HEADER)
    .spacing(6.0)
    .child(search)
    .child(fill());
  if !app.search.text.is_empty() {
    row = row.child(icon_button(ctx, "clear-search", "x", true));
  }
  row = row
    .child(icon_button(ctx, "undo", "undo-2", app.history.can_undo()))
    .child(icon_button(ctx, "redo", "redo-2", app.history.can_redo()))
    .child(if ctx.column >= 600.0 {
      controls::button(
        ctx,
        "revert",
        Some("history"),
        "Revert to file",
        false,
        true,
      )
    } else {
      icon_button(ctx, "revert", "history", true)
    });
  Boxed::row()
    .width(width)
    .height(theme::HEADER)
    .justify(Justify::Center)
    .child(row.build())
    .build()
}

/// "Saved", Shingle's error, or where changes go.
fn status_line(ctx: &Ctx, width: f32) -> Widget {
  let app = ctx.app;
  let text = app.status_text();
  let (name, color) = match &app.status {
    Status::Error(_) | Status::Saved(Reload::Failed(_)) => {
      ("triangle-alert", theme::error())
    }
    Status::Saved(Reload::Checked(Some(_))) => {
      ("triangle-alert", theme::warning())
    }
    Status::Saved(Reload::NotSeen) => ("info", theme::dim()),
    Status::Saved(_) => ("circle-check", theme::dim()),
    _ => ("info", theme::faint()),
  };
  let shown = controls::fit_text(ctx, &text, theme::SMALL, ctx.column - 30.0);
  Boxed::row()
    .width(width)
    .height(theme::STATUS)
    .justify(Justify::Center)
    .child(
      Boxed::row()
        .width(ctx.column)
        .height(theme::STATUS)
        .spacing(8.0)
        .child(icon(name, 14, color))
        .child(label(ctx.m, &shown, theme::SMALL, color))
        .child(fill())
        .build(),
    )
    .build()
}

/// The keep-or-revert prompt and the command picker.
fn overlay(ctx: &Ctx, width: f32, height: f32) -> Option<Widget> {
  let card = if let Some(confirm) = &ctx.app.confirm {
    plugins::confirm_card(ctx, confirm)
  } else if let Some(trial) = &ctx.app.monitors.trial {
    monitors::trial_card(ctx, trial)
  } else if ctx.app.picker.is_some() {
    lists::picker_card(ctx, height)
  } else {
    return None;
  };
  let (card_width, card_height) = kit::size_of(&card);
  let card = Boxed::column()
    .at(
      ((width - card_width) / 2.0).max(0.0),
      ((height - card_height) / 2.5).max(0.0),
      card_width,
      card_height,
    )
    .child(card)
    .build();
  Some(
    Boxed::free()
      .hit("overlay")
      .at(0.0, 0.0, width, height)
      .style(BoxStyle::fill((0.0, 0.0, 0.0, 0.55)))
      .child(card)
      .build(),
  )
}

/// A page's title and summary.
pub fn page_title(ctx: &Ctx, page: Page) -> Widget {
  Boxed::column()
    .width(ctx.column)
    .spacing(6.0)
    .child(label(ctx.m, page.title(), 22.0, theme::text()))
    .child(kit::paragraph(
      ctx.m,
      page.summary(),
      theme::SMALL + 0.5,
      theme::dim(),
      ctx.column,
    ))
    .child(Boxed::row().width(ctx.column).height(10.0).build())
    .build()
}

/// A section heading with an optional "Reset section" link.
pub fn section_heading(ctx: &Ctx, title: &str, reset: Option<usize>) -> Widget {
  let mut row = Boxed::row()
    .width(ctx.column)
    .height(36.0)
    .child(Boxed::row().width(2.0).height(1.0).build())
    .child(label(ctx.m, title, theme::BODY - 0.5, theme::dim()))
    .child(fill());
  if let Some(index) = reset {
    row = row.child(link(
      ctx,
      &format!("reset:{index}"),
      "rotate-ccw",
      "Reset section to defaults",
    ));
  }
  row.build()
}

/// A card around `rows`, with hairlines between them.
pub fn card(ctx: &Ctx, rows: Vec<Widget>) -> Widget {
  let mut column = Boxed::column().width(ctx.column).style(
    BoxStyle::default()
      .with_border(theme::line(), 1.0)
      .with_radius(theme::RADIUS + 2.0),
  );
  let count = rows.len();
  for (index, row) in rows.into_iter().enumerate() {
    column = column.child(row);
    if index + 1 < count {
      column = column.child(kit::hairline(ctx.column));
    }
  }
  column.build()
}

/// Sections stacked with space between.
pub fn stack(ctx: &Ctx, parts: Vec<Widget>) -> Widget {
  Boxed::column()
    .width(ctx.column)
    .spacing(8.0)
    .children(parts)
    .build()
}
