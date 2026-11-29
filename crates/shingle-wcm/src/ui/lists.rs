//! The list pages: command bindings with the application picker,
//! autostart, and window rules.

use gloomy_core::{Align, BoxStyle, Widget};

use super::{
  Ctx, card,
  controls::{button, icon_button, switch, text_field},
  keys::{chip_for, conflict_line},
  kit::{Boxed, ROW, fill, label, paragraph, sized_label},
  page_title, section_heading,
  settings::{error_line, field},
  stack,
};
use crate::{schema::Page, theme};

/// A small switch with its name.
fn option(ctx: &Ctx, key: &str, text: &str, on: bool) -> Widget {
  Boxed::row()
    .spacing(8.0)
    .child(switch(ctx, &format!("toggle:{key}"), on))
    .child(label(ctx.m, text, theme::SMALL + 0.5, theme::dim()))
    .build()
}

/// The Commands page.
pub fn commands_page(ctx: &Ctx) -> Widget {
  let app = ctx.app;
  let inner = ctx.column - 28.0;
  let mut parts = vec![page_title(ctx, Page::Commands)];
  parts.push(section_heading(ctx, "Command bindings", None));
  let mut rows = Vec::new();
  for (index, command) in app.config.commands.iter().enumerate() {
    let binding_id = format!("commands.{index}.binding");
    let command_key = format!("commands.{index}.command");
    let chip_width = if ctx.stacked { inner } else { 200.0 };
    let command_width = if ctx.stacked {
      inner - 2.0 * (theme::CONTROL + 6.0)
    } else {
      inner - chip_width - 2.0 * (theme::CONTROL + 6.0) - 12.0
    };
    let command_row = Boxed::row()
      .spacing(6.0)
      .child(field(
        ctx,
        &command_key,
        "rofi -show drun",
        command_width,
        "",
      ))
      .child(icon_button(
        ctx,
        &format!("pick:{index}"),
        "app-window",
        true,
      ))
      .child(icon_button(
        ctx,
        &format!("remove-command:{index}"),
        "trash-2",
        true,
      ))
      .build();
    let top = if ctx.stacked {
      Boxed::column()
        .width(inner)
        .spacing(8.0)
        .child(chip_for(ctx, &binding_id, chip_width))
        .child(command_row)
        .build()
    } else {
      Boxed::row()
        .width(inner)
        .spacing(12.0)
        .child(chip_for(ctx, &binding_id, chip_width))
        .child(command_row)
        .build()
    };
    let options = Boxed::row()
      .spacing(22.0)
      .child(option(
        ctx,
        &format!("commands.{index}.repeatable"),
        "Repeat while held",
        command.repeatable,
      ))
      .child(option(
        ctx,
        &format!("commands.{index}.on_release"),
        "On release",
        command.on_release,
      ))
      .child(option(
        ctx,
        &format!("commands.{index}.always"),
        "Also while locked",
        command.always,
      ))
      .build();
    let mut column = Boxed::column()
      .id(format!("{ROW}{binding_id}"))
      .width(ctx.column)
      .padding(14.0)
      .spacing(10.0)
      .child(top)
      .child(options);
    if let Some(conflict) = conflict_line(ctx, &binding_id, inner) {
      column = column.child(conflict);
    }
    for key in [&binding_id, &command_key] {
      if let Some(error) = app.errors.get(key) {
        column = column.child(error_line(ctx, error, inner));
      }
    }
    rows.push(column.build());
  }
  if !rows.is_empty() {
    parts.push(card(ctx, rows));
  }
  parts.push(add_row(ctx, "add-command", "Add a command binding"));
  parts.push(section_heading(ctx, "Autostart", None));
  parts.push(paragraph(
    ctx.m,
    "Run once when Shingle starts. Commands a restored session already \
     started are skipped.",
    theme::SMALL + 0.5,
    theme::dim(),
    ctx.column,
  ));
  let autostart = app
    .config
    .autostart
    .iter()
    .enumerate()
    .map(|(index, _)| {
      item_row(
        ctx,
        &format!("autostart.{index}"),
        &format!("remove-autostart:{index}"),
        "waybar",
      )
    })
    .collect::<Vec<_>>();
  if !autostart.is_empty() {
    parts.push(card(ctx, autostart));
  }
  parts.push(add_row(ctx, "add-autostart", "Add an autostart command"));
  stack(ctx, parts)
}

/// A field with a remove button, and its refusal.
fn item_row(ctx: &Ctx, key: &str, remove: &str, placeholder: &str) -> Widget {
  let inner = ctx.column - 28.0;
  let mut column = Boxed::column()
    .id(format!("{ROW}{key}"))
    .width(ctx.column)
    .padding(14.0)
    .spacing(8.0)
    .child(
      Boxed::row()
        .spacing(6.0)
        .child(field(
          ctx,
          key,
          placeholder,
          inner - theme::CONTROL - 6.0,
          "",
        ))
        .child(icon_button(ctx, remove, "trash-2", true))
        .build(),
    );
  if let Some(error) = ctx.app.errors.get(key) {
    column = column.child(error_line(ctx, error, inner));
  }
  column.build()
}

/// An "Add …" button on its own row.
fn add_row(ctx: &Ctx, action: &str, text: &str) -> Widget {
  Boxed::row()
    .width(ctx.column)
    .height(48.0)
    .child(button(ctx, action, Some("plus"), text, false, true))
    .child(fill())
    .build()
}

/// The Window rules page.
pub fn rules_page(ctx: &Ctx) -> Widget {
  let mut parts = vec![page_title(ctx, Page::Rules)];
  parts.push(paragraph(
    ctx.m,
    "on EVENT if MATCHER then ACTION. Events: created, maximized, \
     unmaximized, minimized, fullscreened. For example: on created if \
     app_id is \"pavucontrol\" then set alpha 0.9",
    theme::SMALL + 0.5,
    theme::dim(),
    ctx.column,
  ));
  parts.push(Boxed::row().width(ctx.column).height(8.0).build());
  let rows = ctx
    .app
    .config
    .window_rules
    .iter()
    .enumerate()
    .map(|(index, _)| {
      item_row(
        ctx,
        &format!("window_rules.{index}"),
        &format!("remove-rule:{index}"),
        "on created if app_id is \"foot\" then maximize",
      )
    })
    .collect::<Vec<_>>();
  if !rows.is_empty() {
    parts.push(card(ctx, rows));
  }
  parts.push(add_row(ctx, "add-rule", "Add a rule"));
  stack(ctx, parts)
}

/// The application picker over the page.
pub fn picker_card(ctx: &Ctx, height: f32) -> Widget {
  let app = ctx.app;
  let width = 520.0_f32.min(ctx.column + 40.0);
  let inner = width - 32.0;
  let Some(picker) = &app.picker else {
    return Boxed::row().build();
  };
  let picked = app.picked();
  let visible = (((height - 220.0) / 40.0).floor() as usize).clamp(3, 10);
  let first = picker.selected.saturating_sub(visible - 1);
  let mut list = Boxed::column().width(inner).spacing(2.0);
  for (index, entry) in picked.iter().enumerate().skip(first).take(visible) {
    let action = format!("app:{index}");
    let style = if index == picker.selected {
      BoxStyle::fill(theme::white(0.08)).with_radius(theme::RADIUS)
    } else if ctx.hovered(&action) {
      BoxStyle::fill(theme::white(0.04)).with_radius(theme::RADIUS)
    } else {
      BoxStyle::default()
    };
    list = list.child(
      Boxed::row()
        .hit(&action)
        .width(inner)
        .height(38.0)
        .spacing(10.0)
        .style(style)
        .child(Boxed::row().width(2.0).height(1.0).build())
        .child(sized_label(
          &entry.name,
          theme::BODY,
          theme::text(),
          inner * 0.45,
        ))
        .child(sized_label(
          &super::controls::fit_text(
            ctx,
            &entry.command,
            theme::SMALL,
            inner * 0.5,
          ),
          theme::SMALL,
          theme::faint(),
          inner * 0.5,
        ))
        .build(),
    );
  }
  if picked.is_empty() {
    list = list.child(label(
      ctx.m,
      "No application matches.",
      theme::BODY,
      theme::dim(),
    ));
  }
  Boxed::column()
    .width(width)
    .padding(16.0)
    .spacing(12.0)
    .align(Align::Start)
    .style(
      BoxStyle::fill(theme::sidebar())
        .with_border(theme::outline(), 1.0)
        .with_radius(theme::RADIUS + 4.0),
    )
    .child(
      Boxed::row()
        .width(inner)
        .child(label(ctx.m, "Choose an application", 17.0, theme::text()))
        .child(fill())
        .child(icon_button(ctx, "close-picker", "x", true))
        .build(),
    )
    .child(text_field(
      ctx,
      "picker",
      &picker.query.text,
      Some(&picker.query),
      "Type to filter",
      inner,
      false,
      "",
    ))
    .child(list.build())
    .build()
}
