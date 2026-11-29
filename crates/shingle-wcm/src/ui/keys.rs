//! The Keys page: every binding by area with its action in words, the
//! recorder, and conflicts.

use gloomy_core::{Align, BoxStyle, Widget};

use super::{
  Ctx, card,
  controls::{icon_button, key_chip},
  kit::{Boxed, ROW, fill, icon, label, paragraph, sized_label},
  page_title, section_heading,
  settings::{error_line, field, sections},
  stack,
};
use crate::{
  keys::{self, Area, Entry},
  schema::Page,
  theme,
};

/// The page.
pub fn page(ctx: &Ctx) -> Widget {
  let entries = keys::inventory(&ctx.app.config);
  let mut parts = vec![page_title(ctx, Page::Keys)];
  let conflicts = keys::conflicts(&entries);
  if !conflicts.is_empty() {
    parts.push(section_heading(ctx, "Conflicts", None));
    let rows = conflicts
      .iter()
      .map(|group| {
        let names = group
          .iter()
          .map(|entry| entry.action.as_str())
          .collect::<Vec<_>>()
          .join(" · ");
        let text = format!("{}: {names}", keys::describe(&group[0].binding));
        Boxed::row()
          .width(ctx.column)
          .padding(14.0)
          .spacing(10.0)
          .align(Align::Start)
          .child(icon("triangle-alert", 14, theme::warning()))
          .child(paragraph(
            ctx.m,
            &text,
            theme::SMALL + 0.5,
            theme::warning(),
            ctx.column - 60.0,
          ))
          .build()
      })
      .collect();
    parts.push(card(ctx, rows));
  }
  for area in Area::ALL {
    let in_area = entries
      .iter()
      .filter(|entry| entry.area == area)
      .collect::<Vec<_>>();
    if in_area.is_empty() {
      continue;
    }
    parts.push(section_heading(ctx, area.title(), None));
    let rows = in_area
      .into_iter()
      .map(|entry| binding_row(ctx, entry, &entries))
      .collect();
    parts.push(card(ctx, rows));
  }
  parts.extend(sections(ctx, Page::Keys));
  stack(ctx, parts)
}

/// One binding: its action, its chip and what else uses the chord.
pub fn binding_row(ctx: &Ctx, entry: &Entry, entries: &[Entry]) -> Widget {
  let app = ctx.app;
  let inner = ctx.column - 28.0;
  let chip_width = if ctx.stacked { inner - 40.0 } else { 230.0 };
  let off = keys::chord(&entry.binding).is_none();
  let others = keys::conflicts_of(entries, &entry.id);
  let mut text = Boxed::column().spacing(3.0).width(if ctx.stacked {
    inner
  } else {
    inner - chip_width - 60.0
  });
  let text_width = if ctx.stacked {
    inner
  } else {
    inner - chip_width - 60.0
  };
  text = text.child(sized_label(
    &entry.action,
    theme::BODY,
    theme::text(),
    text_width,
  ));
  if !others.is_empty() {
    let names = others
      .iter()
      .map(|other| other.action.as_str())
      .collect::<Vec<_>>()
      .join(", ");
    text = text.child(
      Boxed::row()
        .spacing(6.0)
        .child(icon("triangle-alert", 14, theme::warning()))
        .child(sized_label(
          &format!("Also: {names}"),
          theme::SMALL,
          theme::warning(),
          text_width - 20.0,
        ))
        .build(),
    );
  }
  let control = if entry.is_pointer() {
    field(ctx, &entry.id, "none", chip_width, "")
  } else {
    key_chip(
      ctx,
      &format!("record:{}", entry.id),
      &keys::describe(&entry.binding),
      app.recording.as_deref() == Some(entry.id.as_str()),
      off,
      chip_width,
    )
  };
  let clear = if off {
    Boxed::row()
      .width(theme::CONTROL)
      .height(theme::CONTROL)
      .build()
  } else {
    icon_button(ctx, &format!("unbind:{}", entry.id), "x", true)
  };
  let controls = Boxed::row()
    .spacing(6.0)
    .child(control)
    .child(clear)
    .build();
  let body = if ctx.stacked {
    Boxed::column()
      .width(inner)
      .spacing(8.0)
      .child(text.build())
      .child(controls)
      .build()
  } else {
    Boxed::row()
      .width(inner)
      .child(text.build())
      .child(fill())
      .child(controls)
      .build()
  };
  let flashed = app
    .flash
    .as_ref()
    .is_some_and(|(flash, _)| *flash == entry.id);
  let mut column = Boxed::column().width(inner).spacing(6.0).child(body);
  if let Some(error) = app.errors.get(&entry.id) {
    column = column.child(error_line(ctx, error, inner));
  }
  Boxed::column()
    .id(format!("{ROW}{}", entry.id))
    .width(ctx.column)
    .padding(14.0)
    .style(if flashed {
      BoxStyle::fill(theme::white(0.06)).with_radius(theme::RADIUS)
    } else {
      BoxStyle::default()
    })
    .child(column.build())
    .build()
}

/// A key chip with nothing else, for the Commands page.
pub fn chip_for(ctx: &Ctx, id: &str, width: f32) -> Widget {
  let entries = keys::inventory(&ctx.app.config);
  let entry = entries.iter().find(|entry| entry.id == id);
  let (text, off) = entry.map_or(("Off".to_owned(), true), |entry| {
    (
      keys::describe(&entry.binding),
      keys::chord(&entry.binding).is_none(),
    )
  });
  key_chip(
    ctx,
    &format!("record:{id}"),
    &text,
    ctx.app.recording.as_deref() == Some(id),
    off,
    width,
  )
}

/// What else the binding `id` shares its chord with, as a warning line.
pub fn conflict_line(ctx: &Ctx, id: &str, width: f32) -> Option<Widget> {
  let entries = keys::inventory(&ctx.app.config);
  let others = keys::conflicts_of(&entries, id);
  if others.is_empty() {
    return None;
  }
  let names = others
    .iter()
    .map(|other| other.action.as_str())
    .collect::<Vec<_>>()
    .join(", ");
  Some(
    Boxed::row()
      .spacing(6.0)
      .child(icon("triangle-alert", 14, theme::warning()))
      .child(label(
        ctx.m,
        &super::controls::fit_text(
          ctx,
          &format!("Also: {names}"),
          theme::SMALL,
          width,
        ),
        theme::SMALL,
        theme::warning(),
      ))
      .build(),
  )
}
