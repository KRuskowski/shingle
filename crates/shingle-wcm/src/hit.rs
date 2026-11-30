//! Where things ended up after layout: the targets the pointer can hit,
//! the setting rows search jumps to and the scrolled content's extent.
//!
//! Gloomy hit-tests only its own controls; WCM's controls are boxes, so
//! the window finds them here by their `hit:` ids, in window
//! coordinates, clipped to the scrolled content.

use gloomy_core::Widget;

use crate::ui::kit::{CONTENT, HIT, ROW};

/// A rectangle in window coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
  /// Left edge.
  pub x: f32,
  /// Top edge.
  pub y: f32,
  /// Width.
  pub width: f32,
  /// Height.
  pub height: f32,
}

impl Area {
  /// Whether (`x`, `y`) is inside.
  pub fn contains(&self, x: f32, y: f32) -> bool {
    x >= self.x
      && y >= self.y
      && x < self.x + self.width
      && y < self.y + self.height
  }

  /// The part inside `clip`, or `None`.
  pub fn clipped(&self, clip: &Area) -> Option<Area> {
    let x = self.x.max(clip.x);
    let y = self.y.max(clip.y);
    let right = (self.x + self.width).min(clip.x + clip.width);
    let bottom = (self.y + self.height).min(clip.y + clip.height);
    (right > x && bottom > y).then_some(Area {
      x,
      y,
      width: right - x,
      height: bottom - y,
    })
  }
}

/// A target the pointer can hit.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
  /// Its action, the id without `hit:`.
  pub action: String,
  /// Where it is drawn, unclipped.
  pub area: Area,
  /// The part of it that can be hit.
  pub visible: Area,
  /// Whether it is in the scrolled content.
  pub content: bool,
}

/// What layout produced.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
  /// Targets in drawing order; later ones are on top.
  pub hits: Vec<Hit>,
  /// Every target in drawing order, scrolled out of view or not, for
  /// the keyboard; `visible` is empty for one out of view.
  pub all: Vec<Hit>,
  /// How far the content was scrolled when this was collected.
  pub scroll: f32,
  /// Setting rows by key, in content coordinates (before scrolling).
  pub rows: Vec<(String, Area)>,
  /// The scrolled content's viewport in window coordinates.
  pub viewport: Area,
  /// The height of everything in the scrolled content.
  pub content_height: f32,
}

impl Layout {
  /// The topmost target at (`x`, `y`).
  pub fn hit(&self, x: f32, y: f32) -> Option<&Hit> {
    self
      .hits
      .iter()
      .rev()
      .find(|hit| hit.visible.contains(x, y))
  }

  /// The target with `action`.
  pub fn find(&self, action: &str) -> Option<&Hit> {
    self.hits.iter().find(|hit| hit.action == action)
  }

  /// How far the content scrolls at most.
  pub fn max_scroll(&self) -> f32 {
    (self.content_height - self.viewport.height).max(0.0)
  }
}

/// Collects the layout of `root`, laid out, with the content scrolled
/// down by `scroll`.
pub fn collect(root: &Widget, scroll: f32, window: Area) -> Layout {
  let mut layout = Layout {
    scroll,
    ..Layout::default()
  };
  walk(root, (0.0, 0.0), window, scroll, false, &mut layout);
  layout
}

fn walk(
  widget: &Widget,
  origin: (f32, f32),
  clip: Area,
  scroll: f32,
  content: bool,
  layout: &mut Layout,
) {
  let Widget::Container {
    id,
    bounds,
    children,
    scrollable,
    padding,
    ..
  } = widget
  else {
    return;
  };
  let area = Area {
    x: origin.0 + bounds.x,
    y: origin.1 + bounds.y,
    width: bounds.width,
    height: bounds.height,
  };
  let mut child_origin = (area.x, area.y);
  let mut clip = clip;
  let mut content = content;
  if let Some(id) = id {
    if let Some(action) = id.strip_prefix(HIT) {
      let visible = area.clipped(&clip);
      let hit = Hit {
        action: action.to_owned(),
        area,
        visible: visible.unwrap_or_default(),
        content,
      };
      if visible.is_some() {
        layout.hits.push(hit.clone());
      }
      layout.all.push(hit);
    }
    if let Some(key) = id.strip_prefix(ROW) {
      let y = area.y - layout.viewport.y + scroll;
      layout.rows.push((key.to_owned(), Area { y, ..area }));
    }
    if id == CONTENT && *scrollable {
      layout.viewport = area;
      layout.content_height = children
        .iter()
        .map(|child| {
          let bounds = child.bounds();
          bounds.y + bounds.height
        })
        .fold(0.0, f32::max)
        + padding;
      clip = area.clipped(&clip).unwrap_or_default();
      child_origin.1 -= scroll;
      content = true;
    }
  }
  for child in children {
    walk(child, child_origin, clip, scroll, content, layout);
  }
}

#[cfg(test)]
mod tests {
  use gloomy_core::compute_layout;

  use super::*;
  use crate::ui::kit::{Boxed, gap};

  #[test]
  fn targets_are_found_in_window_coordinates_and_clipped() {
    let mut root = Boxed::column()
      .width(200.0)
      .height(100.0)
      .child(Boxed::row().hit("top").width(200.0).height(20.0).build())
      .child(
        Boxed::column()
          .id(CONTENT)
          .scroll()
          .width(200.0)
          .height(80.0)
          .child(gap(200.0, 30.0))
          .child(
            Boxed::row()
              .id("row:a.b")
              .width(200.0)
              .height(100.0)
              .child(
                Boxed::row()
                  .hit("inside")
                  .width(200.0)
                  .height(100.0)
                  .build(),
              )
              .build(),
          )
          .build(),
      )
      .build();
    compute_layout(&mut root, 0.0, 0.0, 200.0, 100.0);
    let window = Area {
      x: 0.0,
      y: 0.0,
      width: 200.0,
      height: 100.0,
    };
    let layout = collect(&root, 0.0, window);
    assert_eq!(layout.hit(10.0, 10.0).unwrap().action, "top");
    assert_eq!(layout.hit(10.0, 60.0).unwrap().action, "inside");
    assert_eq!(layout.content_height, 130.0);
    assert_eq!(layout.max_scroll(), 50.0);
    assert_eq!(layout.rows[0].1.y, 30.0);
    let scrolled = collect(&root, 40.0, window);
    let inside = scrolled.find("inside").unwrap();
    assert_eq!(inside.area.y, 20.0 + 30.0 - 40.0);
    // Clipped to the viewport: not above it.
    assert_eq!(inside.visible.y, 20.0);
    assert_eq!(scrolled.hit(10.0, 15.0).unwrap().action, "top");
    assert_eq!(scrolled.rows[0].1.y, 30.0, "rows ignore scrolling");
    // The keyboard reaches targets scrolled out of view too.
    let far = collect(&root, 0.0, window);
    assert_eq!(far.all.len(), 2);
    assert!(far.all[1].content && !far.all[0].content);
    let gone = collect(&root, 200.0, window);
    assert!(gone.find("inside").is_none());
    assert_eq!(gone.all.len(), 2);
    assert_eq!(gone.scroll, 200.0);
  }
}
