//! The Plugins page: Wayfire's plugins as switches with a line each, and
//! the question asked before one that matters is turned off.

use gloomy_core::{Align, BoxStyle, Widget};

use super::{
  Ctx, card,
  controls::{button, link, switch},
  kit::{Boxed, ROW, fill, label, paragraph, sized_label},
  page_title, section_heading, stack,
};
use crate::{
  app::Confirm,
  plugins::{self, ALWAYS_ON, GROUPS, Plugin},
  schema::Page,
  theme,
};

/// The Plugins page.
pub fn page(ctx: &Ctx) -> Widget {
  let config = &ctx.app.config;
  let mut parts = vec![page_title(ctx, Page::Plugins)];
  let note = match &config.plugins {
    None => "Every plugin is on: the file has no plugins list.".to_owned(),
    Some(list) => {
      let off = GROUPS
        .iter()
        .flat_map(|group| group.plugins)
        .filter(|plugin| !list.iter().any(|name| name == plugin.name))
        .count();
      match off {
        0 => "Every plugin is on.".to_owned(),
        1 => "1 plugin is off.".to_owned(),
        count => format!("{count} plugins are off."),
      }
    }
  };
  let mut summary = Boxed::row()
    .width(ctx.column)
    .height(36.0)
    .child(Boxed::row().width(2.0).height(1.0).build())
    .child(label(ctx.m, &note, theme::SMALL + 0.5, theme::dim()))
    .child(fill());
  if config.plugins.is_some() {
    summary = summary.child(link(
      ctx,
      "all-plugins",
      "rotate-ccw",
      "Turn every plugin on",
    ));
  }
  parts.push(summary.build());
  for group in GROUPS {
    parts.push(section_heading(ctx, group.title, None));
    let rows = group
      .plugins
      .iter()
      .map(|plugin| {
        let on = plugins::enabled(config, plugin.name);
        plugin_row(ctx, plugin, Some(on))
      })
      .collect();
    parts.push(card(ctx, rows));
    parts.push(Boxed::row().width(ctx.column).height(8.0).build());
  }
  parts.push(section_heading(ctx, "Always on", None));
  parts.push(card(
    ctx,
    ALWAYS_ON
      .iter()
      .map(|plugin| plugin_row(ctx, plugin, None))
      .collect(),
  ));
  stack(ctx, parts)
}

/// One plugin: its name and line, and its switch; `None` for one that
/// is always on.
fn plugin_row(ctx: &Ctx, plugin: &Plugin, on: Option<bool>) -> Widget {
  let inner = ctx.column - 32.0;
  let text_width = inner - 64.0;
  let id = format!("plugin.{}", plugin.name);
  let flashed = ctx
    .app
    .flash
    .as_ref()
    .is_some_and(|(flash, _)| *flash == id);
  let title_color = if on == Some(false) {
    theme::dim()
  } else {
    theme::text()
  };
  let text = Boxed::column()
    .width(text_width)
    .spacing(3.0)
    .child(
      Boxed::row()
        .spacing(10.0)
        .child(label(ctx.m, plugin.title, theme::BODY, title_color))
        .child(label(ctx.m, plugin.name, theme::SMALL, theme::faint()))
        .build(),
    )
    .child(paragraph(
      ctx.m,
      plugin.help,
      theme::SMALL,
      theme::dim(),
      text_width,
    ))
    .build();
  let control = match on {
    Some(on) => switch(ctx, &format!("plugin:{}", plugin.name), on),
    None => sized_label("On", theme::SMALL + 0.5, theme::faint(), 40.0),
  };
  Boxed::column()
    .id(format!("{ROW}{id}"))
    .width(ctx.column)
    .padding(16.0)
    .style(if flashed {
      BoxStyle::fill(theme::white(0.06)).with_radius(theme::RADIUS)
    } else {
      BoxStyle::default()
    })
    .child(
      Boxed::row()
        .width(inner)
        .align(Align::Center)
        .child(text)
        .child(fill())
        .child(control)
        .build(),
    )
    .build()
}

/// The question asked before a change that matters.
pub fn confirm_card(ctx: &Ctx, confirm: &Confirm) -> Widget {
  let width = 460.0_f32.min(ctx.column + 40.0);
  Boxed::column()
    .width(width)
    .padding(22.0)
    .spacing(14.0)
    .style(
      BoxStyle::fill(theme::sidebar())
        .with_border(theme::outline(), 1.0)
        .with_radius(theme::RADIUS + 4.0),
    )
    .child(label(ctx.m, &confirm.title, 18.0, theme::text()))
    .child(paragraph(
      ctx.m,
      &confirm.text,
      theme::BODY,
      theme::dim(),
      width - 44.0,
    ))
    .child(
      Boxed::row()
        .width(width - 44.0)
        .spacing(10.0)
        .child(fill())
        .child(button(ctx, "cancel", None, "Cancel", false, true))
        .child(button(ctx, "confirm", None, &confirm.button, true, true))
        .build(),
    )
    .build()
}
