//! The Monitors page: the outputs as rectangles to drag into place, the
//! selected one's mode, scale, transform, VRR and switch, and the
//! keep-or-revert prompt after Apply.

use std::time::Instant;

use gloomy_core::{Align, BoxStyle, Justify, Widget};

use super::{
  Ctx, card,
  controls::{at, button, segmented, select_button, select_list, switch},
  kit::{Boxed, centred_label, fill, icon, label, paragraph, sized_label},
  page_title, section_heading,
  settings::sections,
  stack,
};
use crate::{
  app::CANVAS_MARGIN,
  monitors::{self, Fit, Source, Trial},
  schema::Page,
  theme,
};

/// The scales offered.
const SCALES: &[&str] = &["1", "1.25", "1.5", "1.75", "2"];
/// The transforms offered, in Wayfire's spelling.
const TRANSFORMS: &[&str] = &[
  "normal",
  "90",
  "180",
  "270",
  "flipped",
  "90_flipped",
  "180_flipped",
  "270_flipped",
];

/// What a transform is called.
fn transform_label(transform: &str) -> String {
  match transform {
    "normal" => "Normal".into(),
    "90" => "90°".into(),
    "180" => "180°".into(),
    "270" => "270°".into(),
    "flipped" => "Flipped".into(),
    other => format!(
      "Flipped, {}°",
      other
        .trim_end_matches("_flipped")
        .trim_start_matches("flipped-")
    ),
  }
}

/// The page.
pub fn page(ctx: &Ctx) -> Widget {
  let app = ctx.app;
  let state = &app.monitors;
  let mut parts = vec![page_title(ctx, Page::Monitors)];
  let canvas_height = (ctx.column * 0.42).clamp(200.0, 340.0);
  parts.push(canvas(ctx, ctx.column, canvas_height));
  let source = match state.source {
    Source::Shingle => "The outputs as Shingle drives them.",
    Source::Wayfire => {
      "From Wayfire's IPC: sizes and places only, no list of modes."
    }
    Source::Wayland => {
      "From wlr-output-management, as Shingle's IPC could not be asked: \
       the outputs and their modes."
    }
    Source::Config => {
      "From the config: Shingle could not be asked, so these are the \
       outputs it names."
    }
  };
  let problems = monitors::problems(&state.staged);
  let mut notes = Boxed::column().width(ctx.column).spacing(6.0);
  for problem in &problems {
    notes = notes.child(
      Boxed::row()
        .spacing(8.0)
        .child(icon("triangle-alert", 14, theme::warning()))
        .child(label(
          ctx.m,
          &problem.message(),
          theme::SMALL + 0.5,
          theme::warning(),
        ))
        .build(),
    );
  }
  notes = notes.child(
    Boxed::row()
      .spacing(8.0)
      .child(icon("info", 14, theme::faint()))
      .child(label(ctx.m, source, theme::SMALL, theme::faint()))
      .build(),
  );
  parts.push(notes.build());
  let changed = state.changed();
  parts.push(
    Boxed::row()
      .width(ctx.column)
      .height(52.0)
      .spacing(10.0)
      .child(button(
        ctx,
        "apply-monitors",
        Some("check"),
        "Apply",
        true,
        changed,
      ))
      .child(button(
        ctx,
        "discard-monitors",
        None,
        "Discard",
        false,
        changed,
      ))
      .child(fill())
      .child(button(
        ctx,
        "reload-outputs",
        Some("rotate-ccw"),
        "Read again",
        false,
        true,
      ))
      .build(),
  );
  if let Some(monitor) = state.staged.get(state.selected) {
    let title = if monitor.description.is_empty() {
      monitor.name.clone()
    } else {
      monitor.description.clone()
    };
    parts.push(section_heading(ctx, &title, None));
    parts.push(card(ctx, monitor_rows(ctx)));
  }
  parts.push(Boxed::row().width(ctx.column).height(8.0).build());
  parts.extend(sections(ctx, Page::Monitors));
  stack(ctx, parts)
}

/// The outputs drawn to scale; the selected one outlined white.
fn canvas(ctx: &Ctx, width: f32, height: f32) -> Widget {
  let state = &ctx.app.monitors;
  let fit = Fit::new(&state.staged, width, height, CANVAS_MARGIN);
  let mut free = Boxed::free()
    .hit("canvas")
    .width(width)
    .height(height)
    .style(
      BoxStyle::fill(theme::white(0.015))
        .with_border(theme::line(), 1.0)
        .with_radius(theme::RADIUS + 2.0),
    );
  for (index, monitor) in state.staged.iter().enumerate() {
    let rect = monitor.rect();
    let (x, y) = fit.to_canvas(rect.x, rect.y);
    let w = rect.width as f32 * fit.scale;
    let h = rect.height as f32 * fit.scale;
    let action = format!("monitor:{index}");
    let selected = index == state.selected;
    let outline = if selected {
      theme::outline_strong()
    } else if ctx.hovered(&action) {
      theme::outline_hover()
    } else {
      theme::outline()
    };
    let fill = if monitor.enabled {
      theme::white(if selected { 0.08 } else { 0.04 })
    } else {
      theme::white(0.0)
    };
    let (width_px, height_px) = monitor.size();
    let name_color = if monitor.enabled {
      theme::text()
    } else {
      theme::faint()
    };
    let size_text = if monitor.enabled {
      format!("{width_px} × {height_px}")
    } else {
      "Off".to_owned()
    };
    free = free.child(
      Boxed::column()
        .hit(&action)
        .at(x, y, w.max(8.0), h.max(8.0))
        .justify(Justify::Center)
        .align(Align::Center)
        .spacing(2.0)
        .style(
          BoxStyle::fill(fill)
            .with_border(outline, if selected { 1.5 } else { 1.0 })
            .with_radius(4.0),
        )
        .child(centred_label(&monitor.name, theme::BODY, name_color, w))
        .child(centred_label(&size_text, theme::SMALL, theme::dim(), w))
        .build(),
    );
  }
  if state.staged.is_empty() {
    free = free.child(at(
      label(ctx.m, "No outputs.", theme::BODY, theme::dim()),
      20.0,
      20.0,
    ));
  }
  free.build()
}

/// A row of the selected output's settings.
fn row(ctx: &Ctx, title: &str, control: Widget) -> Widget {
  let inner = ctx.column - 32.0;
  Boxed::row()
    .width(ctx.column)
    .padding(16.0)
    .child(sized_label(
      title,
      theme::BODY,
      theme::text(),
      inner - ctx.editor,
    ))
    .child(fill())
    .child(control)
    .build()
}

/// The selected output's settings.
fn monitor_rows(ctx: &Ctx) -> Vec<Widget> {
  let state = &ctx.app.monitors;
  let monitor = &state.staged[state.selected];
  let mut rows = vec![row(ctx, "On", switch(ctx, "enable", monitor.enabled))];
  let open = ctx.app.expanded.as_deref() == Some("mode");
  let mode =
    select_button(ctx, "select:mode", &monitor.mode.label(), ctx.editor, open);
  if monitor.modes.is_empty() {
    rows.push(row(
      ctx,
      "Mode",
      label(ctx.m, &monitor.mode.label(), theme::BODY, theme::dim()),
    ));
  } else {
    rows.push(row(ctx, "Mode", mode));
    if open {
      let items = monitor
        .modes
        .iter()
        .enumerate()
        .map(|(index, mode)| {
          let mut text = mode.label();
          if mode.preferred {
            text.push_str("  · preferred");
          }
          (format!("mode:{index}"), text, mode.same(&monitor.mode))
        })
        .collect::<Vec<_>>();
      rows.push(
        Boxed::row()
          .width(ctx.column)
          .padding(16.0)
          .justify(Justify::End)
          .child(select_list(ctx, &items, ctx.editor))
          .build(),
      );
    }
  }
  let scales = SCALES
    .iter()
    .map(|scale| ((*scale).to_owned(), format!("{scale}×")))
    .collect::<Vec<_>>();
  let current = crate::value::format_number(monitor.scale);
  rows.push(row(
    ctx,
    "Scale",
    segmented(ctx, "scale", "", &scales, Some(&current), ctx.editor),
  ));
  let open = ctx.app.expanded.as_deref() == Some("transform");
  rows.push(row(
    ctx,
    "Rotation",
    select_button(
      ctx,
      "select:transform",
      &transform_label(&monitor.transform),
      ctx.editor.min(220.0),
      open,
    ),
  ));
  if open {
    let items = TRANSFORMS
      .iter()
      .map(|transform| {
        (
          format!("transform:{transform}"),
          transform_label(transform),
          *transform == monitor.transform,
        )
      })
      .collect::<Vec<_>>();
    rows.push(
      Boxed::row()
        .width(ctx.column)
        .padding(16.0)
        .justify(Justify::End)
        .child(select_list(ctx, &items, ctx.editor.min(220.0)))
        .build(),
    );
  }
  rows.push(row(
    ctx,
    "Variable refresh rate",
    switch(ctx, "vrr", monitor.vrr),
  ));
  rows
}

/// The prompt after Apply.
pub fn trial_card(ctx: &Ctx, trial: &Trial) -> Widget {
  let left = trial.seconds_left(Instant::now());
  let width = 440.0;
  Boxed::column()
    .width(width)
    .padding(22.0)
    .spacing(14.0)
    .style(
      BoxStyle::fill(theme::sidebar())
        .with_border(theme::outline(), 1.0)
        .with_radius(theme::RADIUS + 4.0),
    )
    .child(label(
      ctx.m,
      "Keep these display settings?",
      18.0,
      theme::text(),
    ))
    .child(paragraph(
      ctx.m,
      &format!(
        "The outputs go back to how they were in {left} s unless you keep \
         them."
      ),
      theme::BODY,
      theme::dim(),
      width - 44.0,
    ))
    .child(
      Boxed::row()
        .width(width - 44.0)
        .spacing(10.0)
        .child(fill())
        .child(button(
          ctx,
          "revert-monitors",
          Some("rotate-ccw"),
          "Revert",
          false,
          true,
        ))
        .child(button(ctx, "keep", Some("check"), "Keep", true, true))
        .build(),
    )
    .build()
}
