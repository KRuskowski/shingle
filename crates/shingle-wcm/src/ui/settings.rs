//! Settings pages built from [`crate::schema`], each setting with its
//! editor, and the search results.

use gloomy_core::{Align, BoxStyle, Widget};
use serde_yaml::Value;

use super::{
  Ctx, card,
  controls::{
    fit_text, segmented, select_button, select_list, slider, swatch, switch,
    text_field,
  },
  curve,
  kit::{self, Boxed, ROW, fill, icon, label, paragraph, sized_label},
  page_title, section_heading, stack,
};
use crate::{
  schema::{self, EASINGS, Editor, Page, Setting, Unit},
  theme, value,
};

/// Colours offered under a colour's field.
const PRESETS: &[&str] = &[
  "#FFFFFF",
  "#D9D9D9",
  "#9E9E9E",
  "#5C5C5C",
  "#2B2B2B",
  "#1A1A1A",
  "#000000",
  "#FF8A80",
  "#FFD180",
  "#B9F6CA",
  "#80D8FF",
  "#B388FF",
  "#337D00",
  "#00000000",
];

/// A page of schema sections.
pub fn page(ctx: &Ctx, page: Page) -> Widget {
  let mut parts = vec![page_title(ctx, page)];
  parts.extend(sections(ctx, page));
  stack(ctx, parts)
}

/// The schema sections of `page`, headed and carded.
pub fn sections(ctx: &Ctx, page: Page) -> Vec<Widget> {
  let mut parts = Vec::new();
  for (index, section) in schema::SECTIONS.iter().enumerate() {
    if section.page != page {
      continue;
    }
    parts.push(section_heading(ctx, section.title, Some(index)));
    let rows = section
      .settings
      .iter()
      .map(|setting| setting_row(ctx, setting))
      .collect();
    parts.push(card(ctx, rows));
    parts.push(Boxed::row().width(ctx.column).height(8.0).build());
  }
  parts
}

/// What `option` of `key` is called.
pub fn choice_label(key: &str, option: &str) -> String {
  let special = match (key, option) {
    ("xwayland.mode", "true") => "Always",
    ("xwayland.mode", "lazy") => "When needed",
    ("xwayland.mode", "false") => "Never",
    ("workspaces.wraparound", "false") => "No",
    ("workspaces.wraparound", "true") => "Yes",
    ("workspaces.wraparound", "on_end") => "At the end",
    (_, "easeOutElastic") => "Elastic",
    (_, "on-button-down") => "With a button",
    _ => "",
  };
  if !special.is_empty() {
    return special.to_owned();
  }
  let words = option.replace(['_', '-'], " ");
  let mut characters = words.chars();
  match characters.next() {
    Some(first) => {
      first.to_uppercase().collect::<String>() + characters.as_str()
    }
    None => String::new(),
  }
}

/// One setting: label and description on the left, its editor on the
/// right (below in narrow windows), and why a value was refused.
pub fn setting_row(ctx: &Ctx, setting: &Setting) -> Widget {
  let app = ctx.app;
  let key = setting.key;
  let flashed = app.flash.as_ref().is_some_and(|(flash, _)| flash == key);
  let inner = ctx.column - 32.0;
  let text_width = if ctx.stacked {
    inner
  } else {
    inner - ctx.editor - 24.0
  };
  let changed = app.changed_in(&ctx.tree, key);
  let title = if changed {
    // A dot says it is not Shingle's default; the arrow puts that back.
    let reset = format!("reset-key:{key}");
    let color = if ctx.hovered(&reset) {
      theme::text()
    } else {
      theme::faint()
    };
    let shown = label(ctx.m, setting.label, theme::BODY, theme::text());
    let room = text_width - 12.0 - 30.0;
    let shown = if kit::size_of(&shown).0 > room {
      sized_label(setting.label, theme::BODY, theme::text(), room)
    } else {
      shown
    };
    Boxed::row()
      .width(text_width)
      .spacing(6.0)
      .child(
        Boxed::row()
          .width(6.0)
          .height(6.0)
          .style(BoxStyle::fill(theme::dim()).with_radius(3.0))
          .build(),
      )
      .child(shown)
      .child(
        Boxed::row()
          .hit(reset)
          .width(20.0)
          .height(20.0)
          .justify(gloomy_core::Justify::Center)
          .child(icon("rotate-ccw", 14, color))
          .build(),
      )
      .child(fill())
      .build()
  } else {
    sized_label(setting.label, theme::BODY, theme::text(), text_width)
  };
  let mut text = Boxed::column().width(text_width).spacing(3.0).child(title);
  if !setting.help.is_empty() {
    text = text.child(paragraph(
      ctx.m,
      setting.help,
      theme::SMALL,
      theme::dim(),
      text_width,
    ));
  }
  let editor = editor(ctx, setting);
  let body = if ctx.stacked {
    Boxed::column()
      .width(inner)
      .spacing(10.0)
      .child(text.build())
      .child(editor)
      .build()
  } else {
    let editor = Boxed::row()
      .width(ctx.editor)
      .justify(gloomy_core::Justify::End)
      .child(editor)
      .build();
    Boxed::row()
      .width(inner)
      .align(Align::Center)
      .spacing(24.0)
      .child(text.build())
      .child(editor)
      .build()
  };
  let mut column = Boxed::column().width(inner).spacing(8.0).child(body);
  if let Some(error) = app.errors.get(key) {
    column = column.child(error_line(ctx, error, inner));
  }
  if app.expanded.as_deref() == Some(key)
    && let Some(list) = expanded(ctx, setting)
  {
    column = column.child(
      Boxed::row()
        .width(inner)
        .justify(gloomy_core::Justify::End)
        .child(list)
        .build(),
    );
  }
  Boxed::column()
    .id(format!("{ROW}{key}"))
    .width(ctx.column)
    .padding(16.0)
    .style(if flashed {
      BoxStyle::fill(theme::white(0.06)).with_radius(theme::RADIUS)
    } else {
      BoxStyle::default()
    })
    .child(column.build())
    .build()
}

/// A refusal under a setting.
pub fn error_line(ctx: &Ctx, error: &str, width: f32) -> Widget {
  Boxed::row()
    .width(width)
    .spacing(8.0)
    .align(Align::Start)
    .child(icon("triangle-alert", 14, theme::error()))
    .child(paragraph(
      ctx.m,
      error,
      theme::SMALL,
      theme::error(),
      width - 24.0,
    ))
    .build()
}

/// The text field of `key` with the app's edit state.
pub fn field(
  ctx: &Ctx,
  key: &str,
  placeholder: &str,
  width: f32,
  suffix: &str,
) -> Widget {
  let action = format!("field:{key}");
  let focused = ctx.focused(&action);
  text_field(
    ctx,
    &action,
    &ctx.app.shown_text(key),
    focused.then_some(&ctx.app.edit),
    placeholder,
    width,
    ctx.app.errors.contains_key(key),
    suffix,
  )
}

/// A slider with its value typed beside it.
fn slider_editor(
  ctx: &Ctx,
  key: &str,
  current: Option<f64>,
  min: f64,
  max: f64,
  unit: Unit,
) -> Widget {
  let value_width = 92.0;
  let track = (ctx.editor - value_width - 14.0).max(60.0);
  let shown = current.map_or(min, |current| unit.shown(current));
  let fraction = ((shown - min) / (max - min).max(f64::EPSILON)) as f32;
  Boxed::row()
    .spacing(14.0)
    .child(slider(ctx, &format!("slider:{key}"), fraction, track))
    .child(field(ctx, key, "", value_width, unit.suffix()))
    .build()
}

/// The editor of `setting`.
fn editor(ctx: &Ctx, setting: &Setting) -> Widget {
  let app = ctx.app;
  let key = setting.key;
  let current = ctx.value(key);
  let width = ctx.editor;
  match setting.editor {
    Editor::Switch => switch(
      ctx,
      &format!("toggle:{key}"),
      current.as_bool() == Some(true),
    ),
    Editor::Slider { min, max, unit, .. } => {
      slider_editor(ctx, key, value::as_f64(&current), min, max, unit)
    }
    Editor::Number { unit } => field(ctx, key, "", 140.0, unit.suffix()),
    Editor::Duration { max, easing } => {
      let slider =
        slider_editor(ctx, key, value::as_f64(&current), 0.0, max, Unit::Ms);
      let Some(easing) = easing else {
        return slider;
      };
      let curve = Some(ctx.value(easing))
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default();
      let options = EASINGS
        .iter()
        .map(|name| ((*name).to_owned(), choice_label(easing, name)))
        .collect::<Vec<_>>();
      let length = value::as_f64(&current).unwrap_or(0.0);
      let mut column = Boxed::column()
        .spacing(8.0)
        .align(Align::End)
        .child(slider)
        .child(curve::preview(
          ctx,
          key,
          curve::parse(&curve),
          length,
          width,
        ))
        .child(segmented(
          ctx,
          "easing",
          easing,
          &options,
          Some(&curve),
          width,
        ));
      if !EASINGS.contains(&curve.as_str()) {
        column = column.child(label(ctx.m, &curve, theme::SMALL, theme::dim()));
      }
      column.build()
    }
    Editor::Optional {
      min,
      max,
      unit,
      off,
      ..
    } => {
      let on = !current.is_null();
      let toggle = switch(ctx, &format!("optional:{key}"), on);
      if !on {
        return Boxed::row()
          .spacing(12.0)
          .child(label(ctx.m, off, theme::BODY, theme::dim()))
          .child(toggle)
          .build();
      }
      let value_width = 92.0;
      let track = (width - value_width - 40.0 - 28.0).max(40.0);
      let shown = value::as_f64(&current).map_or(min, |set| unit.shown(set));
      Boxed::row()
        .spacing(14.0)
        .child(toggle)
        .child(slider(
          ctx,
          &format!("slider:{key}"),
          ((shown - min) / (max - min)) as f32,
          track,
        ))
        .child(field(ctx, key, "", value_width, unit.suffix()))
        .build()
    }
    Editor::Color => {
      // An unset colour shows the one it falls back to.
      let fallback = crate::schema::COLOR_FALLBACKS
        .iter()
        .find(|(unset, _)| *unset == key)
        .map(|(_, other)| ctx.value(other))
        .and_then(|other| value::as_rgba(&other));
      let rgba = value::as_rgba(&current)
        .or(fallback)
        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
      let open = app.expanded.as_deref() == Some(key);
      Boxed::row()
        .spacing(8.0)
        .child(swatch(
          ctx,
          Some(&format!("select:{key}")),
          color_of(rgba),
          theme::CONTROL,
          open,
        ))
        .child(field(ctx, key, "#RRGGBB", 150.0, ""))
        .build()
    }
    Editor::Colors => {
      let colours = match &current {
        Value::Sequence(list) => {
          list.iter().filter_map(value::as_rgba).collect::<Vec<_>>()
        }
        _ => Vec::new(),
      };
      let swatches = Boxed::row().spacing(6.0).children(
        colours
          .iter()
          .map(|rgba| swatch(ctx, None, color_of(*rgba), 20.0, false)),
      );
      Boxed::column()
        .spacing(8.0)
        .align(Align::End)
        .child(swatches.build())
        .child(field(ctx, key, "#RRGGBB; …", width, ""))
        .build()
    }
    Editor::Choice(options) => {
      let selected = value::text(&current, setting.editor);
      let labelled = options
        .iter()
        .map(|option| ((*option).to_owned(), choice_label(key, option)))
        .collect::<Vec<_>>();
      let fits = labelled.len() <= 4
        && labelled.iter().all(|(_, text)| {
          ctx.m.width(text, theme::SMALL + 0.5) + 16.0
            <= width / labelled.len() as f32
        });
      if fits {
        segmented(ctx, "choice", key, &labelled, Some(&selected), width)
      } else {
        let open = app.expanded.as_deref() == Some(key);
        select_button(
          ctx,
          &format!("select:{key}"),
          &choice_label(key, &selected),
          width.min(260.0),
          open,
        )
      }
    }
    Editor::Text(placeholder) | Editor::Path(placeholder) => {
      field(ctx, key, placeholder, width, "")
    }
    Editor::Matcher => field(ctx, key, "app_id is \"foot\"", width, ""),
    Editor::Binding | Editor::Bindings => field(ctx, key, "none", width, ""),
  }
}

/// The open list or palette under a setting.
fn expanded(ctx: &Ctx, setting: &Setting) -> Option<Widget> {
  let key = setting.key;
  let current = ctx.value(key);
  match setting.editor {
    Editor::Choice(options) => {
      let selected = value::text(&current, setting.editor);
      let items = options
        .iter()
        .map(|option| {
          (
            format!("choice:{key}={option}"),
            choice_label(key, option),
            *option == selected,
          )
        })
        .collect::<Vec<_>>();
      Some(select_list(ctx, &items, ctx.editor.min(260.0)))
    }
    Editor::Color => {
      let shown = value::as_rgba(&current).map(value::hex);
      let mut row = Boxed::row().spacing(6.0);
      for preset in PRESETS {
        let rgba = shingle_config::parse_color(preset).ok()?;
        row = row.child(swatch(
          ctx,
          Some(&format!("swatch:{key}={preset}")),
          color_of(rgba),
          22.0,
          shown.as_deref() == Some(*preset),
        ));
      }
      Some(row.build())
    }
    _ => None,
  }
}

/// A config colour as Gloomy's, which is linear.
pub fn color_of(rgba: [f64; 4]) -> gloomy_core::widget::Color {
  let linear = |part: f64| {
    let part = part.clamp(0.0, 1.0);
    if part <= 0.04045 {
      part / 12.92
    } else {
      ((part + 0.055) / 1.055).powf(2.4)
    }
  };
  (
    linear(rgba[0]) as f32,
    linear(rgba[1]) as f32,
    linear(rgba[2]) as f32,
    rgba[3].clamp(0.0, 1.0) as f32,
  )
}

/// The search results in place of the page.
pub fn search_results(ctx: &Ctx) -> Widget {
  let results = ctx.app.results();
  let mut parts = vec![
    Boxed::column()
      .width(ctx.column)
      .spacing(6.0)
      .child(label(ctx.m, "Search", 22.0, theme::text()))
      .child(label(
        ctx.m,
        &match results.len() {
          0 => "Nothing matches.".to_owned(),
          1 => "1 match. Enter opens it.".to_owned(),
          count => format!("{count} matches. Enter opens the highlighted one."),
        },
        theme::SMALL + 0.5,
        theme::dim(),
      ))
      .child(Boxed::row().width(ctx.column).height(10.0).build())
      .build(),
  ];
  let rows = results
    .iter()
    .take(60)
    .enumerate()
    .map(|(index, item)| {
      let action = format!("result:{index}");
      let selected = index == ctx.app.search_selected;
      let style = if selected {
        BoxStyle::fill(theme::white(0.07)).with_radius(theme::RADIUS)
      } else if ctx.hovered(&action) {
        BoxStyle::fill(theme::white(0.035)).with_radius(theme::RADIUS)
      } else {
        BoxStyle::default()
      };
      let inner = ctx.column - 32.0;
      let key_text = fit_text(ctx, &item.key, theme::SMALL, inner * 0.35);
      Boxed::row()
        .hit(&action)
        .width(ctx.column)
        .padding(12.0)
        .spacing(14.0)
        .style(style)
        .child(icon(item.page.icon(), 16, theme::dim()))
        .child(
          Boxed::column()
            .width(inner * 0.6)
            .spacing(3.0)
            .child(sized_label(
              &item.title,
              theme::BODY,
              theme::text(),
              inner * 0.6,
            ))
            .child(sized_label(
              &item.path,
              theme::SMALL,
              theme::dim(),
              inner * 0.6,
            ))
            .build(),
        )
        .child(fill())
        .child(label(ctx.m, &key_text, theme::SMALL, theme::faint()))
        .build()
    })
    .collect::<Vec<_>>();
  if !rows.is_empty() {
    parts.push(card(ctx, rows));
  }
  stack(ctx, parts)
}
