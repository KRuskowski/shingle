//! The Window rules page: each rule a card of fields (when, which
//! windows, what it does), switched on and off, moved by its grip or
//! arrows, with the open windows it matches; and the open windows, each
//! with a button that starts a rule for it (docs/design/wcm.md, "Window
//! rules").

use gloomy_core::{Align, BoxStyle, Justify, Widget};
use shingle_config::MatchField;

use super::{
  Ctx, card,
  controls::{
    button, fit_text, icon_button, link, segmented, select_button, select_list,
    switch,
  },
  kit::{Boxed, ROW, fill, icon, label, paragraph, sized_label},
  page_title,
  settings::{error_line, field},
  stack,
};
use crate::{
  app::Drag,
  rules::{
    ActionKind, Matcher, RuleForm, SLOTS, TYPES, event_label, field_label,
  },
  schema::Page,
  theme,
};

/// The width of the labels on the left of a card.
const LABEL: f32 = 112.0;

/// The Window rules page.
pub fn page(ctx: &Ctx) -> Widget {
  let app = ctx.app;
  let mut parts = vec![page_title(ctx, Page::Rules)];
  parts.push(paragraph(
    ctx.m,
    "Rules apply in this order when their event happens, so a later rule \
     can undo an earlier one; drag a rule by its grip or use the arrows. \
     Whether a window tiles is Tiling › Tile new windows matching.",
    theme::SMALL + 0.5,
    theme::dim(),
    ctx.column,
  ));
  parts.push(Boxed::row().width(ctx.column).height(8.0).build());
  let dragging = match &app.drag {
    Some(Drag::Rule { index, y }) => Some((*index, app.rule_drop(*y))),
    _ => None,
  };
  let count = app.config.window_rules.len();
  let mut cards = Vec::new();
  for index in 0..count {
    if let Some((from, to)) = dragging
      && to == index
      && to != from
      && to != from + 1
    {
      cards.push(drop_line(ctx));
    }
    if let Some(form) = app.rule_form(index) {
      let dragged = dragging.is_some_and(|(from, _)| from == index);
      cards.push(rule_card(ctx, index, &form, dragged));
    }
  }
  if let Some((from, to)) = dragging
    && to == count
    && from + 1 != count
  {
    cards.push(drop_line(ctx));
  }
  parts.push(
    Boxed::column()
      .width(ctx.column)
      .spacing(12.0)
      .children(cards)
      .build(),
  );
  parts.push(
    Boxed::row()
      .width(ctx.column)
      .height(48.0)
      .child(button(
        ctx,
        "add-rule",
        Some("plus"),
        "Add a rule",
        false,
        true,
      ))
      .child(fill())
      .build(),
  );
  parts.push(open_windows(ctx));
  stack(ctx, parts)
}

/// Where a dragged rule would land.
fn drop_line(ctx: &Ctx) -> Widget {
  Boxed::row()
    .width(ctx.column)
    .height(2.0)
    .style(BoxStyle::fill(theme::outline_strong()).with_radius(1.0))
    .build()
}

/// A label on the left of a card and `content` beside it, or under it
/// in narrow windows.
fn line(ctx: &Ctx, text: &str, content: Widget) -> Widget {
  let inner = ctx.column - 32.0;
  if ctx.stacked {
    return Boxed::column()
      .width(inner)
      .spacing(6.0)
      .child(label(ctx.m, text, theme::SMALL + 0.5, theme::dim()))
      .child(content)
      .build();
  }
  Boxed::row()
    .width(inner)
    .align(Align::Start)
    .child(
      Boxed::row()
        .width(LABEL)
        .height(theme::CONTROL)
        .child(sized_label(text, theme::SMALL + 0.5, theme::dim(), LABEL))
        .build(),
    )
    .child(content)
    .build()
}

/// The width beside the labels.
fn content_width(ctx: &Ctx) -> f32 {
  let inner = ctx.column - 32.0;
  if ctx.stacked { inner } else { inner - LABEL }
}

/// The list of a select under it, when open.
fn list_if_open(
  ctx: &Ctx,
  key: &str,
  options: Vec<(String, String, bool)>,
  width: f32,
) -> Option<Widget> {
  (ctx.app.expanded.as_deref() == Some(key))
    .then(|| select_list(ctx, &options, width))
}

/// One rule's card.
fn rule_card(
  ctx: &Ctx,
  index: usize,
  form: &RuleForm,
  dragged: bool,
) -> Widget {
  let app = ctx.app;
  let inner = ctx.column - 32.0;
  let width = content_width(ctx);
  let id = format!("rule.{index}");
  let flashed = app.flash.as_ref().is_some_and(|(flash, _)| *flash == id);
  let count = app.config.window_rules.len();
  // Header: grip, switch, what it does in words, arrows and delete.
  let grip = Boxed::row()
    .hit(format!("rule-grip:{index}"))
    .width(20.0)
    .height(theme::CONTROL)
    .justify(Justify::Center)
    .child(icon(
      "grip-vertical",
      16,
      if ctx.hovered(&format!("rule-grip:{index}")) || dragged {
        theme::text()
      } else {
        theme::faint()
      },
    ))
    .build();
  let summary = summary(form);
  let summary_width =
    (inner - 20.0 - 40.0 - 3.0 * theme::CONTROL - 40.0).max(60.0);
  let header = Boxed::row()
    .width(inner)
    .spacing(10.0)
    .child(grip)
    .child(switch(ctx, &format!("rule-toggle:{index}"), form.enabled))
    .child(sized_label(
      &fit_text(ctx, &summary, theme::BODY, summary_width),
      theme::BODY,
      if form.enabled {
        theme::text()
      } else {
        theme::dim()
      },
      summary_width,
    ))
    .child(fill())
    .child(icon_button(
      ctx,
      &format!("rule-up:{index}"),
      "arrow-up",
      index > 0,
    ))
    .child(icon_button(
      ctx,
      &format!("rule-down:{index}"),
      "arrow-down",
      index + 1 < count,
    ))
    .child(icon_button(
      ctx,
      &format!("rule-remove:{index}"),
      "trash-2",
      true,
    ))
    .build();
  let mut column = Boxed::column()
    .id(format!("{ROW}{id}"))
    .width(ctx.column)
    .padding(16.0)
    .spacing(12.0)
    .style(
      BoxStyle {
        background: (flashed || dragged).then(|| theme::white(0.05)),
        ..BoxStyle::default()
      }
      .with_border(
        if dragged {
          theme::outline_strong()
        } else {
          theme::line()
        },
        1.0,
      )
      .with_radius(theme::RADIUS + 2.0),
    )
    .child(header);
  // When.
  let event_key = format!("rule:{index}.event");
  column = column.child(line(
    ctx,
    "When the window",
    select_button(
      ctx,
      &format!("select:{event_key}"),
      event_label(form.event),
      200.0_f32.min(width),
      app.expanded.as_deref() == Some(event_key.as_str()),
    ),
  ));
  if let Some(list) = list_if_open(
    ctx,
    &event_key,
    shingle_config::RuleEvent::ALL
      .into_iter()
      .map(|event| {
        (
          format!("rule-event:{index}={}", event.name()),
          event_label(event).to_owned(),
          event == form.event,
        )
      })
      .collect(),
    200.0,
  ) {
    column = column.child(line(ctx, "", list));
  }
  // Which windows.
  column = column.child(line(ctx, "Windows", matcher(ctx, index, form, width)));
  // What it does.
  column = column.child(line(ctx, "Do", action(ctx, index, form, width)));
  let action_key = format!("rule:{index}.action");
  if let Some(list) = list_if_open(
    ctx,
    &action_key,
    ActionKind::ALL
      .into_iter()
      .map(|kind| {
        (
          format!("rule-action:{index}={}", kind.name()),
          kind.label().to_owned(),
          kind == form.action,
        )
      })
      .collect(),
    240.0,
  ) {
    column = column.child(line(ctx, "", list));
  }
  let slot_key = format!("rule:{index}.slot");
  if let Some(list) = list_if_open(
    ctx,
    &slot_key,
    SLOTS
      .iter()
      .map(|slot| {
        (
          format!("rule-slot:{index}={slot}"),
          slot_label(slot),
          form.arguments.first().map(String::as_str) == Some(*slot),
        )
      })
      .collect(),
    200.0,
  ) {
    column = column.child(line(ctx, "", list));
  }
  // The open windows it matches.
  column = column.child(line(ctx, "Matches now", matches(ctx, index, width)));
  for (key, error) in &app.errors {
    let ours = key == &format!("rule:{index}")
      || key.starts_with(&format!("rule:{index}."));
    if ours {
      column = column.child(error_line(ctx, error, inner));
    }
  }
  column = column.child(sized_label(
    &fit_text(ctx, &form.text(), theme::SMALL, inner),
    theme::SMALL,
    theme::faint(),
    inner,
  ));
  column.build()
}

/// The rule in words: "Opens: Maximize".
fn summary(form: &RuleForm) -> String {
  let windows = match &form.matcher {
    Matcher::Simple(simple) if simple.conditions.is_empty() => {
      "Any window".to_owned()
    }
    Matcher::Simple(simple) => simple
      .conditions
      .iter()
      .map(|condition| match condition.value.as_str() {
        "" => "…".to_owned(),
        value => value.to_owned(),
      })
      .collect::<Vec<_>>()
      .join(if simple.any { " or " } else { ", " }),
    Matcher::Custom(text) => text.clone(),
  };
  let arguments = form.arguments.join(" ");
  let action = if arguments.is_empty() {
    form.action.label().to_owned()
  } else {
    format!("{} {arguments}", form.action.label())
  };
  format!("{windows} {}: {action}", event_label(form.event))
}

/// What snap slot `slot` is called.
fn slot_label(slot: &str) -> String {
  let words = slot.replace('_', " ");
  let mut characters = words.chars();
  characters
    .next()
    .map(|first| first.to_uppercase().collect::<String>() + characters.as_str())
    .unwrap_or_default()
}

/// The conditions of a rule, or its matcher as text.
fn matcher(ctx: &Ctx, index: usize, form: &RuleForm, width: f32) -> Widget {
  let app = ctx.app;
  let mut column = Boxed::column().width(width).spacing(8.0);
  match &form.matcher {
    Matcher::Custom(_) => {
      column = column
        .child(field(
          ctx,
          &format!("rule:{index}.matcher"),
          "app_id is \"foot\"",
          width,
          "",
        ))
        .child(paragraph(
          ctx.m,
          "A matcher the list cannot show, such as one with !, \
           parentheses or fullscreen.",
          theme::SMALL,
          theme::dim(),
          width,
        ))
        .child(
          Boxed::row()
            .child(link(
              ctx,
              &format!("rule-as-list:{index}"),
              "rotate-ccw",
              "Start over as a list of conditions",
            ))
            .build(),
        );
    }
    Matcher::Simple(simple) => {
      if simple.conditions.len() > 1 {
        let options = [
          ("all".to_owned(), "All of these".to_owned()),
          ("any".to_owned(), "Any of these".to_owned()),
        ];
        column = column.child(segmented(
          ctx,
          "rule-join",
          &index.to_string(),
          &options,
          Some(if simple.any { "any" } else { "all" }),
          260.0_f32.min(width),
        ));
      }
      if simple.conditions.is_empty() {
        column = column.child(
          Boxed::row()
            .height(theme::CONTROL)
            .child(label(ctx.m, "Every window", theme::BODY, theme::text()))
            .build(),
        );
      }
      for (n, condition) in simple.conditions.iter().enumerate() {
        let field_key = format!("rule:{index}.c.{n}.field");
        let type_key = format!("rule:{index}.c.{n}.type");
        let select_width = 110.0;
        let op_width = 170.0;
        let value_width =
          (width - select_width - op_width - theme::CONTROL - 18.0).max(80.0);
        let value = if condition.field == MatchField::Type {
          select_button(
            ctx,
            &format!("select:{type_key}"),
            &condition.value,
            value_width,
            app.expanded.as_deref() == Some(type_key.as_str()),
          )
        } else {
          field(
            ctx,
            &format!("rule:{index}.c.{n}"),
            if condition.field == MatchField::AppId {
              "foot"
            } else {
              "Title"
            },
            value_width,
            "",
          )
        };
        let operators = [
          ("is".to_owned(), "is".to_owned()),
          ("contains".to_owned(), "contains".to_owned()),
        ];
        column = column.child(
          Boxed::row()
            .spacing(6.0)
            .child(select_button(
              ctx,
              &format!("select:{field_key}"),
              field_label(condition.field),
              select_width,
              app.expanded.as_deref() == Some(field_key.as_str()),
            ))
            .child(segmented(
              ctx,
              "rule-op",
              &format!("{index}.{n}"),
              &operators,
              Some(if condition.contains { "contains" } else { "is" }),
              op_width,
            ))
            .child(value)
            .child(icon_button(
              ctx,
              &format!("rule-remove-cond:{index}.{n}"),
              "x",
              true,
            ))
            .build(),
        );
        if let Some(list) = list_if_open(
          ctx,
          &field_key,
          [MatchField::AppId, MatchField::Title, MatchField::Type]
            .into_iter()
            .map(|field| {
              (
                format!("rule-field:{index}.{n}={}", field.name()),
                field_label(field).to_owned(),
                field == condition.field,
              )
            })
            .collect(),
          select_width.max(160.0),
        ) {
          column = column.child(list);
        }
        if let Some(list) = list_if_open(
          ctx,
          &type_key,
          TYPES
            .iter()
            .map(|kind| {
              (
                format!("rule-type:{index}.{n}={kind}"),
                (*kind).to_owned(),
                condition.value == *kind,
              )
            })
            .collect(),
          180.0,
        ) {
          column = column.child(list);
        }
      }
      column = column.child(
        Boxed::row()
          .spacing(18.0)
          .child(link(
            ctx,
            &format!("rule-add-cond:{index}"),
            "plus",
            "Add a condition",
          ))
          .child(link(
            ctx,
            &format!("rule-as-text:{index}"),
            "pencil",
            "Edit as text",
          ))
          .build(),
      );
    }
  }
  column.build()
}

/// The action's choice and its arguments.
fn action(ctx: &Ctx, index: usize, form: &RuleForm, width: f32) -> Widget {
  let app = ctx.app;
  let action_key = format!("rule:{index}.action");
  let choice_width = 220.0_f32.min(width);
  let mut row = Boxed::row().spacing(8.0).child(select_button(
    ctx,
    &format!("select:{action_key}"),
    form.action.label(),
    choice_width,
    app.expanded.as_deref() == Some(action_key.as_str()),
  ));
  let names = form.action.arguments();
  let room = width - choice_width - 8.0;
  match form.action {
    ActionKind::Snap => {
      let slot_key = format!("rule:{index}.slot");
      let shown = form
        .arguments
        .first()
        .map_or_else(String::new, |slot| slot_label(slot));
      row = row.child(select_button(
        ctx,
        &format!("select:{slot_key}"),
        &shown,
        160.0_f32.min(room),
        app.expanded.as_deref() == Some(slot_key.as_str()),
      ));
    }
    _ if !names.is_empty() => {
      let each = ((room - 8.0 * (names.len() as f32 - 1.0))
        / names.len() as f32)
        .clamp(64.0, if names.len() == 1 { 200.0 } else { 96.0 });
      for (k, name) in names.iter().enumerate() {
        let suffix = match (form.action, *name) {
          (ActionKind::GeometryPercent, _) => "%",
          (ActionKind::Alpha | ActionKind::Output, _) => "",
          (ActionKind::GeometryX11, _) => "",
          (ActionKind::Workspace, _) => "",
          _ => "px",
        };
        row = row.child(field(
          ctx,
          &format!("rule:{index}.arg.{k}"),
          name,
          each,
          suffix,
        ));
      }
    }
    _ => {}
  }
  let mut column = Boxed::column().width(width).spacing(6.0).child(row.build());
  let hint = match form.action {
    ActionKind::Workspace => "Column and row counted from 0.",
    ActionKind::Alpha => "0 is invisible, 1 opaque.",
    ActionKind::GeometryX11 => {
      "Such as 800x600+10+20; - counts from the \
                                right or bottom."
    }
    ActionKind::Output => "A connector such as DP-1, or make and model.",
    ActionKind::Move | ActionKind::Geometry => "In the output's pixels.",
    _ => "",
  };
  if !hint.is_empty() {
    column =
      column.child(paragraph(ctx.m, hint, theme::SMALL, theme::dim(), width));
  }
  column.build()
}

/// The open windows rule `index` matches, in words.
fn matches(ctx: &Ctx, index: usize, width: f32) -> Widget {
  let (text, color) = match ctx.app.rule_matches(index) {
    None => (
      "Open windows show here when WCM can reach Shingle.".to_owned(),
      theme::faint(),
    ),
    Some(views) if views.is_empty() => {
      ("No open window.".to_owned(), theme::dim())
    }
    Some(views) => (
      views
        .iter()
        .map(|view| view.name())
        .collect::<Vec<_>>()
        .join(" · "),
      theme::text(),
    ),
  };
  Boxed::row()
    .height(theme::CONTROL)
    .child(sized_label(
      &fit_text(ctx, &text, theme::SMALL + 0.5, width),
      theme::SMALL + 0.5,
      color,
      width,
    ))
    .build()
}

/// The open windows, each with "Add a rule".
fn open_windows(ctx: &Ctx) -> Widget {
  let app = ctx.app;
  let mut heading = Boxed::row()
    .width(ctx.column)
    .height(36.0)
    .child(Boxed::row().width(2.0).height(1.0).build())
    .child(label(
      ctx.m,
      "Open windows",
      theme::BODY - 0.5,
      theme::dim(),
    ))
    .child(fill());
  if app.ipc.is_some() {
    heading =
      heading.child(link(ctx, "refresh-views", "refresh-cw", "Read again"));
  }
  let mut parts = vec![
    Boxed::row().width(ctx.column).height(8.0).build(),
    heading.build(),
  ];
  match &app.views {
    None => parts.push(paragraph(
      ctx.m,
      "WCM lists the open windows when it can reach Shingle over IPC.",
      theme::SMALL + 0.5,
      theme::dim(),
      ctx.column,
    )),
    Some(views) if views.is_empty() => parts.push(paragraph(
      ctx.m,
      "No windows are open.",
      theme::SMALL + 0.5,
      theme::dim(),
      ctx.column,
    )),
    Some(views) => {
      let inner = ctx.column - 32.0;
      let rows = views
        .iter()
        .map(|view| {
          let matched = (0..app.config.window_rules.len())
            .filter(|index| {
              app
                .rule_matches(*index)
                .is_some_and(|views| views.iter().any(|v| v.id == view.id))
            })
            .count();
          let note = match matched {
            0 => "No rule".to_owned(),
            1 => "1 rule".to_owned(),
            count => format!("{count} rules"),
          };
          let text_width = inner - 160.0;
          Boxed::row()
            .id(format!("{ROW}view.{}", view.id))
            .width(ctx.column)
            .padding(14.0)
            .spacing(12.0)
            .child(
              Boxed::column()
                .width(text_width)
                .spacing(3.0)
                .child(sized_label(
                  &fit_text(
                    ctx,
                    if view.app_id.is_empty() {
                      "(no app ID)"
                    } else {
                      &view.app_id
                    },
                    theme::BODY,
                    text_width,
                  ),
                  theme::BODY,
                  theme::text(),
                  text_width,
                ))
                .child(sized_label(
                  &fit_text(
                    ctx,
                    &format!("{} · {note}", view.title),
                    theme::SMALL,
                    text_width,
                  ),
                  theme::SMALL,
                  theme::dim(),
                  text_width,
                ))
                .build(),
            )
            .child(fill())
            .child(button(
              ctx,
              &format!("rule-from:{}", view.id),
              Some("plus"),
              "Add a rule",
              false,
              true,
            ))
            .build()
        })
        .collect();
      parts.push(card(ctx, rows));
    }
  }
  Boxed::column()
    .width(ctx.column)
    .spacing(8.0)
    .children(parts)
    .build()
}
