//! Icons placed in device pixels (docs/design/wcm.md, Decision 35).
//!
//! Gloomy lays everything out in logical pixels and draws boxes and text
//! scaled by the window's scale factor, but its image renderer (which
//! draws icons) takes positions and sizes as device pixels
//! (gloomy-core src/image_renderer.rs, `screen_size` without the scale).
//! At scale 1.5 every icon came out two thirds its size at two thirds
//! of its place. After layout, [`place_icons`] moves each icon's bounds
//! so that where Gloomy draws it, the parent's logical offset plus the
//! bounds, is its laid-out place times the scale, and its size the
//! logical size times the scale. Layout, hit testing and the pointer
//! stay logical.

use gloomy_core::Widget;

use crate::ui::kit::CONTENT;

/// Moves the icons of the laid-out `root` to device pixels for `scale`,
/// with the content scrolled down by `scroll` logical pixels, as it will
/// be drawn. Run once per layout: it changes the bounds it reads.
pub fn place_icons(root: &mut Widget, scroll: f32, scale: f32) {
  if (scale - 1.0).abs() < f32::EPSILON {
    return;
  }
  walk(root, (0.0, 0.0), scroll, scale);
}

/// Where an icon at logical `place` of `size` goes for `scale`, given as
/// the bounds' change: its new offset from where its parent puts it, and
/// its new size.
pub fn device_bounds(
  bounds: (f32, f32),
  place: (f32, f32),
  size: (f32, f32),
  scale: f32,
) -> (f32, f32, f32, f32) {
  (
    bounds.0 + place.0 * (scale - 1.0),
    bounds.1 + place.1 * (scale - 1.0),
    size.0 * scale,
    size.1 * scale,
  )
}

fn walk(widget: &mut Widget, origin: (f32, f32), scroll: f32, scale: f32) {
  match widget {
    Widget::Icon { bounds, .. } => {
      let place = (origin.0 + bounds.x, origin.1 + bounds.y);
      let (x, y, width, height) = device_bounds(
        (bounds.x, bounds.y),
        place,
        (bounds.width, bounds.height),
        scale,
      );
      bounds.x = x;
      bounds.y = y;
      bounds.width = width;
      bounds.height = height;
    }
    Widget::Container {
      id,
      bounds,
      children,
      scrollable,
      ..
    } => {
      let mut child = (origin.0 + bounds.x, origin.1 + bounds.y);
      if *scrollable && id.as_deref() == Some(CONTENT) {
        child.1 -= scroll;
      }
      for widget in children {
        walk(widget, child, scroll, scale);
      }
    }
    _ => {}
  }
}

#[cfg(test)]
mod tests {
  use gloomy_core::compute_layout;

  use super::*;
  use crate::{
    theme,
    ui::kit::{Boxed, gap, icon},
  };

  /// Where Gloomy draws `icon` under parents whose offsets add up to
  /// `offset`: offset plus bounds, and the bounds' size.
  fn drawn(widget: &Widget, offset: (f32, f32)) -> (f32, f32, f32, f32) {
    let bounds = widget.bounds();
    (
      offset.0 + bounds.x,
      offset.1 + bounds.y,
      bounds.width,
      bounds.height,
    )
  }

  fn tree() -> Widget {
    let mut root = Boxed::column()
      .width(400.0)
      .height(300.0)
      .child(
        Boxed::row()
          .width(400.0)
          .height(40.0)
          .child(gap(24.0, 1.0))
          .child(icon("x", 16, theme::text()))
          .build(),
      )
      .child(
        Boxed::column()
          .id(CONTENT)
          .scroll()
          .width(400.0)
          .height(260.0)
          .child(gap(400.0, 100.0))
          .child(
            Boxed::row()
              .width(400.0)
              .height(30.0)
              .child(gap(50.0, 1.0))
              .child(icon("x", 14, theme::text()))
              .build(),
          )
          .build(),
      )
      .build();
    compute_layout(&mut root, 0.0, 0.0, 400.0, 300.0);
    root
  }

  fn children(widget: &Widget) -> &[Widget] {
    match widget {
      Widget::Container { children, .. } => children,
      _ => &[],
    }
  }

  #[test]
  fn icons_land_at_their_place_times_the_scale() {
    for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
      let logical = tree();
      let mut root = logical.clone();
      place_icons(&mut root, 20.0, scale);
      // The header icon: its row is at the top, 24 px in, centred in
      // the 40 px row.
      let row = &children(&logical)[0];
      let laid = children(row)[1].bounds();
      let header = drawn(&children(&children(&root)[0])[1], (0.0, 0.0));
      let expect = (laid.x * scale, laid.y * scale);
      assert!((header.0 - expect.0).abs() < 1e-3, "{scale}: {header:?}");
      assert!((header.1 - expect.1).abs() < 1e-3, "{scale}: {header:?}");
      assert!((header.2 - 16.0 * scale).abs() < 1e-3);
      assert!((header.3 - 16.0 * scale).abs() < 1e-3);
      // The scrolled one: Gloomy's offset for it is the row's place
      // with the scroll taken off.
      let content = &children(&root)[1];
      let scrolled_row = &children(content)[1];
      let offset = (
        content.bounds().x + scrolled_row.bounds().x,
        content.bounds().y + scrolled_row.bounds().y - 20.0,
      );
      let inner = drawn(&children(scrolled_row)[1], offset);
      let laid_row = &children(&children(&logical)[1])[1];
      let laid_icon = children(laid_row)[1].bounds();
      let place = (offset.0 + laid_icon.x, offset.1 + laid_icon.y);
      assert!((inner.0 - place.0 * scale).abs() < 1e-3, "{scale}");
      assert!((inner.1 - place.1 * scale).abs() < 1e-3, "{scale}");
      assert!((inner.2 - 14.0 * scale).abs() < 1e-3);
    }
    assert_eq!(
      device_bounds((2.0, 3.0), (10.0, 20.0), (16.0, 16.0), 2.0),
      (12.0, 23.0, 32.0, 32.0)
    );
  }

  #[test]
  fn hit_targets_stay_logical_at_any_scale() {
    // The pointer comes in logical pixels (gloomy-app divides winit's
    // physical position by the scale), as layout is: a target is hit at
    // the same logical place whatever the scale, and icons moved for
    // drawing change no target.
    let window = crate::hit::Area {
      x: 0.0,
      y: 0.0,
      width: 400.0,
      height: 300.0,
    };
    let make = || {
      let mut root = Boxed::column()
        .width(400.0)
        .height(300.0)
        .child(
          Boxed::row()
            .hit("button")
            .width(100.0)
            .height(40.0)
            .child(icon("x", 16, theme::text()))
            .build(),
        )
        .build();
      compute_layout(&mut root, 0.0, 0.0, 400.0, 300.0);
      root
    };
    let plain = crate::hit::collect(&make(), 0.0, window);
    for scale in [1.25, 1.5, 1.75, 2.0] {
      let mut root = make();
      place_icons(&mut root, 0.0, scale);
      let layout = crate::hit::collect(&root, 0.0, window);
      assert_eq!(layout.hits, plain.hits);
      // A physical pointer position over the button's middle, as winit
      // reports it, divided by the scale.
      let (x, y) = (50.0 * scale, 20.0 * scale);
      let hit = layout.hit(x / scale, y / scale).map(|hit| &hit.action);
      assert_eq!(hit.map(String::as_str), Some("button"));
    }
  }
}
