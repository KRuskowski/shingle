//! The Monitors page's last source before the config: the outputs as
//! wlr-output-management describes them, for a compositor that answers
//! neither `shingle/list-outputs` nor `window-rules/list-outputs`, such
//! as Shingle without `--ipc` (docs/design/wcm.md, Decision 7).
//!
//! WCM opens a connection of its own to `WAYLAND_DISPLAY` beside
//! winit's, reads the heads and their modes until the manager's `done`,
//! and closes it: one short exchange each time the page reads the
//! outputs, with a deadline, so no event loop is shared with winit. It
//! only reads; Apply still writes the YAML Shingle reloads.

use std::{
  collections::HashMap,
  time::{Duration, Instant},
};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use wayland_client::{
  Connection, Dispatch, Proxy, QueueHandle, WEnum, event_created_child,
  globals::{GlobalListContents, registry_queue_init},
  protocol::{wl_output::Transform, wl_registry},
};
use wayland_protocols_wlr::output_management::v1::client::{
  zwlr_output_head_v1::{self, AdaptiveSyncState, ZwlrOutputHeadV1},
  zwlr_output_manager_v1::{self, ZwlrOutputManagerV1},
  zwlr_output_mode_v1::{self, ZwlrOutputModeV1},
};

use crate::monitors::{Mode, Monitor};

/// One head as its events describe it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Head {
  /// The head's object, by its protocol id.
  pub id: Option<u32>,
  /// The connector name.
  pub name: String,
  /// Make and model.
  pub description: String,
  /// Whether it is on.
  pub enabled: bool,
  /// Its place in the layout.
  pub position: (i32, i32),
  /// Its scale.
  pub scale: f64,
  /// Wayfire's name of its transform.
  pub transform: String,
  /// Adaptive sync.
  pub vrr: bool,
  /// Its modes' protocol ids, in order.
  pub modes: Vec<u32>,
  /// The mode it runs.
  pub current: Option<u32>,
}

/// What the events told so far.
#[derive(Default)]
struct State {
  heads: Vec<Head>,
  modes: HashMap<u32, Mode>,
  done: bool,
  finished: bool,
}

impl State {
  fn head(&mut self, id: u32) -> Option<&mut Head> {
    self.heads.iter_mut().find(|head| head.id == Some(id))
  }
}

/// Wayfire's name of a `wl_output` transform.
pub fn transform_name(transform: Transform) -> &'static str {
  match transform {
    Transform::_90 => "90",
    Transform::_180 => "180",
    Transform::_270 => "270",
    Transform::Flipped => "flipped",
    Transform::Flipped90 => "90_flipped",
    Transform::Flipped180 => "180_flipped",
    Transform::Flipped270 => "270_flipped",
    _ => "normal",
  }
}

/// The page's outputs of `heads`, whose modes are in `modes`.
pub fn monitors(heads: &[Head], modes: &HashMap<u32, Mode>) -> Vec<Monitor> {
  heads
    .iter()
    .map(|head| {
      let listed = head
        .modes
        .iter()
        .filter_map(|id| modes.get(id).copied())
        .collect::<Vec<_>>();
      let mode = head
        .current
        .as_ref()
        .and_then(|id| modes.get(id).copied())
        .or_else(|| listed.iter().find(|mode| mode.preferred).copied())
        .unwrap_or(Mode {
          width: 1280,
          height: 720,
          refresh_mhz: 0,
          preferred: false,
        });
      Monitor {
        name: head.name.clone(),
        description: head.description.clone(),
        enabled: head.enabled,
        x: head.position.0,
        y: head.position.1,
        mode,
        modes: listed,
        scale: if head.scale > 0.0 { head.scale } else { 1.0 },
        transform: head.transform.clone(),
        vrr: head.vrr,
      }
    })
    .collect()
}

/// The outputs of the compositor at `WAYLAND_DISPLAY`, read within
/// `timeout`; an error when it has no wlr-output-management or does not
/// answer in time.
pub fn read(timeout: Duration) -> Result<Vec<Monitor>, String> {
  let fail = |error: &dyn std::fmt::Display| format!("Wayland: {error}");
  let connection = Connection::connect_to_env().map_err(|e| fail(&e))?;
  let (globals, mut queue) =
    registry_queue_init::<State>(&connection).map_err(|e| fail(&e))?;
  let handle = queue.handle();
  let manager: ZwlrOutputManagerV1 = globals
    .bind(&handle, 1..=4, ())
    .map_err(|_| "no wlr-output-management".to_owned())?;
  let mut state = State::default();
  let deadline = Instant::now() + timeout;
  while !state.done && !state.finished {
    connection.flush().map_err(|e| fail(&e))?;
    queue.dispatch_pending(&mut state).map_err(|e| fail(&e))?;
    if state.done || state.finished {
      break;
    }
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
      return Err("wlr-output-management did not answer".into());
    }
    let Some(guard) = queue.prepare_read() else {
      continue;
    };
    let ready = {
      let mut fds = [PollFd::from_borrowed_fd(
        guard.connection_fd(),
        PollFlags::IN,
      )];
      let wait = Timespec {
        tv_sec: left.as_secs() as i64,
        tv_nsec: i64::from(left.subsec_nanos()),
      };
      match poll(&mut fds, Some(&wait)) {
        Ok(count) => count > 0,
        Err(rustix::io::Errno::INTR) => false,
        Err(error) => return Err(fail(&error)),
      }
    };
    if ready {
      guard.read().map_err(|e| fail(&e))?;
    }
  }
  if manager.version() >= 3 {
    manager.stop();
    let _ = connection.flush();
  }
  Ok(monitors(&state.heads, &state.modes))
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
  fn event(
    _: &mut Self,
    _: &wl_registry::WlRegistry,
    _: wl_registry::Event,
    _: &GlobalListContents,
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
  }
}

impl Dispatch<ZwlrOutputManagerV1, ()> for State {
  fn event(
    state: &mut Self,
    _: &ZwlrOutputManagerV1,
    event: zwlr_output_manager_v1::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    match event {
      zwlr_output_manager_v1::Event::Head { head } => state.heads.push(Head {
        id: Some(head.id().protocol_id()),
        enabled: true,
        scale: 1.0,
        transform: "normal".into(),
        ..Head::default()
      }),
      zwlr_output_manager_v1::Event::Done { .. } => state.done = true,
      zwlr_output_manager_v1::Event::Finished => state.finished = true,
      _ => {}
    }
  }

  event_created_child!(State, ZwlrOutputManagerV1, [
    zwlr_output_manager_v1::EVT_HEAD_OPCODE => (ZwlrOutputHeadV1, ()),
  ]);
}

impl Dispatch<ZwlrOutputHeadV1, ()> for State {
  fn event(
    state: &mut Self,
    proxy: &ZwlrOutputHeadV1,
    event: zwlr_output_head_v1::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    use zwlr_output_head_v1::Event;
    if let Event::Mode { mode } = &event {
      state.modes.insert(
        mode.id().protocol_id(),
        Mode {
          width: 0,
          height: 0,
          refresh_mhz: 0,
          preferred: false,
        },
      );
    }
    let Some(head) = state.head(proxy.id().protocol_id()) else {
      return;
    };
    match event {
      Event::Name { name } => head.name = name,
      Event::Description { description } => head.description = description,
      Event::Mode { mode } => head.modes.push(mode.id().protocol_id()),
      Event::Enabled { enabled } => head.enabled = enabled != 0,
      Event::CurrentMode { mode } => {
        head.current = Some(mode.id().protocol_id())
      }
      Event::Position { x, y } => head.position = (x, y),
      Event::Transform {
        transform: WEnum::Value(transform),
      } => head.transform = transform_name(transform).to_owned(),
      Event::Scale { scale } => head.scale = scale,
      Event::AdaptiveSync {
        state: WEnum::Value(sync),
      } => head.vrr = sync == AdaptiveSyncState::Enabled,
      Event::Finished => {
        let id = proxy.id().protocol_id();
        state.heads.retain(|head| head.id != Some(id));
      }
      _ => {}
    }
  }

  event_created_child!(State, ZwlrOutputHeadV1, [
    zwlr_output_head_v1::EVT_MODE_OPCODE => (ZwlrOutputModeV1, ()),
  ]);
}

impl Dispatch<ZwlrOutputModeV1, ()> for State {
  fn event(
    state: &mut Self,
    proxy: &ZwlrOutputModeV1,
    event: zwlr_output_mode_v1::Event,
    _: &(),
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    let Some(mode) = state.modes.get_mut(&proxy.id().protocol_id()) else {
      return;
    };
    match event {
      zwlr_output_mode_v1::Event::Size { width, height } => {
        mode.width = width.max(0) as u32;
        mode.height = height.max(0) as u32;
      }
      zwlr_output_mode_v1::Event::Refresh { refresh } => {
        mode.refresh_mhz = refresh.max(0) as u32;
      }
      zwlr_output_mode_v1::Event::Preferred => mode.preferred = true,
      _ => {}
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn heads_become_monitors_with_their_modes() {
    let mut head = Head {
      id: Some(7),
      name: "DP-1".into(),
      description: "Dell U2720Q".into(),
      enabled: true,
      position: (1920, 0),
      scale: 1.5,
      transform: "90".into(),
      vrr: true,
      ..Head::default()
    };
    let modes = HashMap::from([
      (
        8,
        Mode {
          width: 3840,
          height: 2160,
          refresh_mhz: 60000,
          preferred: true,
        },
      ),
      (
        9,
        Mode {
          width: 1920,
          height: 1080,
          refresh_mhz: 60000,
          preferred: false,
        },
      ),
    ]);
    head.modes = vec![8, 9];
    let listed = monitors(std::slice::from_ref(&head), &modes);
    assert_eq!(listed[0].modes.len(), 2);
    assert_eq!(listed[0].mode.width, 3840, "the preferred one");
    head.current = Some(9);
    let current = monitors(std::slice::from_ref(&head), &modes);
    assert_eq!(current[0].mode.width, 1920);
    head.modes.clear();
    head.current = None;
    let none = monitors(std::slice::from_ref(&head), &HashMap::new());
    assert_eq!(none.len(), 1);
    assert_eq!(none[0].mode.width, 1280, "no mode: the stand-in");
    assert_eq!((none[0].x, none[0].y), (1920, 0));
    assert!(none[0].vrr && none[0].enabled);
    assert_eq!(none[0].transform, "90");
    head.scale = 0.0;
    assert_eq!(monitors(&[head], &HashMap::new())[0].scale, 1.0);
    assert_eq!(transform_name(Transform::Flipped270), "270_flipped");
    assert_eq!(transform_name(Transform::Normal), "normal");
  }
}
