use std::{
  collections::{BTreeSet, HashMap},
  os::fd::{AsFd, OwnedFd},
  time::Duration,
};

use rustix::fs::{MemfdFlags, memfd_create};
use shingle_core::{Direction, Rect, WindowId};
use shingle_idle::LockState;
use wayland_protocols_misc::zwp_input_method_v2::server::
    zwp_input_method_keyboard_grab_v2::ZwpInputMethodKeyboardGrabV2;
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
    backend::{ClientId, ObjectId},
    protocol::{
        wl_keyboard::{self, WlKeyboard},
        wl_pointer::{self, WlPointer},
        wl_seat::{self, WlSeat},
        wl_touch::{self, WlTouch},
    },
};

use crate::{
  shell::{self, Role, XdgKind},
  state::CompositorState,
};

const DEFAULT_KEYMAP: &str = r#"xkb_keymap {
  xkb_keycodes "us" { include "evdev+aliases(qwerty)" };
  xkb_types "complete" { include "complete" };
  xkb_compatibility "complete" { include "complete" };
  xkb_symbols "us" { include "pc+us+inet(evdev)" };
};"#;

/// What produced a scroll, as `wl_pointer.axis_source` reports it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AxisSource {
  /// A mouse wheel, in discrete steps.
  #[default]
  Wheel,
  /// Fingers on a touchpad; the sequence ends with an axis stop.
  Finger,
  /// Continuous motion, such as button scrolling; it ends with an axis
  /// stop too.
  Continuous,
  /// A tilting wheel, sideways, in discrete steps.
  WheelTilt,
}

impl AxisSource {
  fn wl_source(self) -> wl_pointer::AxisSource {
    match self {
      AxisSource::Wheel => wl_pointer::AxisSource::Wheel,
      AxisSource::Finger => wl_pointer::AxisSource::Finger,
      AxisSource::Continuous => wl_pointer::AxisSource::Continuous,
      AxisSource::WheelTilt => wl_pointer::AxisSource::WheelTilt,
    }
  }

  /// Whether the protocol ends this source's scroll sequences with
  /// `wl_pointer.axis_stop`.
  fn stops(self) -> bool {
    matches!(self, AxisSource::Finger | AxisSource::Continuous)
  }
}

/// One scroll event.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Axis {
  /// Horizontal scroll distance in pixels; positive scrolls right.
  pub horizontal: f64,
  /// Vertical scroll distance in pixels; positive scrolls down.
  pub vertical: f64,
  /// Horizontal wheel steps, or 0 for smooth scrolling.
  pub horizontal_steps: i32,
  /// Vertical wheel steps, or 0 for smooth scrolling.
  pub vertical_steps: i32,
  /// What produced the scroll.
  pub source: AxisSource,
  /// The horizontal scroll sequence of a [`AxisSource::Finger`] or
  /// [`AxisSource::Continuous`] source ended, as libinput reports with a
  /// zero value; sent as `wl_pointer.axis_stop`.
  pub horizontal_stop: bool,
  /// The vertical scroll sequence ended; see
  /// [`Axis::horizontal_stop`].
  pub vertical_stop: bool,
}

/// Serialized xkb modifier state, as `wl_keyboard.modifiers` sends it.
/// The frontend computes it with its own xkb state and passes it to
/// `Compositor::keyboard_modifiers`; the masks are only meaningful with the
/// keymap set by `Compositor::set_keymap`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Modifiers {
  /// Modifiers whose keys are held down.
  pub depressed: u32,
  /// Modifiers latched until the next key press, such as sticky keys.
  pub latched: u32,
  /// Locked modifiers, such as Caps Lock and Num Lock.
  pub locked: u32,
  /// The effective layout (xkb group) index.
  pub group: u32,
}

struct TouchPoint {
  object: ObjectId,
  x: f64,
  y: f64,
}

pub(crate) struct InputState {
  pub(crate) keyboards: HashMap<ObjectId, WlKeyboard>,
  pub(crate) pointers: HashMap<ObjectId, WlPointer>,
  pub(crate) touches: HashMap<ObjectId, WlTouch>,
  active_touches: HashMap<i32, TouchPoint>,
  pub(crate) keyboard_focus: Option<ObjectId>,
  pub(crate) pointer_focus: Option<ObjectId>,
  pub(crate) pointer_x: f64,
  pub(crate) pointer_y: f64,
  pub(crate) cursor_surface: Option<ObjectId>,
  pub(crate) cursor_hotspot: (i32, i32),
  pub(crate) cursor_shape: Option<crate::cursor_shape::Shape>,
  /// Whether the client under the pointer has set a cursor, possibly an
  /// empty one, since the pointer entered its surface.
  pub(crate) cursor_set: bool,
  pub(crate) pointer_serial: u32,
  pointer_batch_depth: usize,
  pointer_event_time: Option<u32>,
  keyboard_event_time: Option<u32>,
  event_time: Option<Duration>,
  pub(crate) pressed_keys: BTreeSet<u32>,
  /// The surface the keyboards last entered and did not leave. Code that
  /// wants the focus chosen again clears `keyboard_focus` alone, so a
  /// surface chosen again keeps the keyboard without a second `enter`.
  keyboard_entered: Option<ObjectId>,
  /// The pointer buttons held down.
  pub(crate) pressed_buttons: BTreeSet<u32>,
  /// The surface with the pointer focus when the first of them was
  /// pressed.
  pub(crate) button_surface: Option<ObjectId>,
  pub(crate) modifiers: Modifiers,
  keymap: OwnedFd,
  keymap_size: u32,
  layouts: Vec<String>,
  repeat_rate: i32,
  repeat_delay: i32,
  scroll_speed: f64,
  natural_scroll: bool,
  /// Whether the backend's input devices already apply natural scrolling,
  /// as libinput does on the native backend, so the compositor must not
  /// invert again.
  pub(crate) device_natural_scroll: bool,
  pub(crate) devices: crate::input_device::InputDevices,
}

impl InputState {
  pub(crate) fn new(locked_modifiers: u32) -> Result<Self, String> {
    let (compiled, layouts) = compile_keymap(DEFAULT_KEYMAP)?;
    let (keymap, keymap_size) = create_keymap(&compiled)?;
    Ok(Self {
      keyboards: HashMap::new(),
      pointers: HashMap::new(),
      touches: HashMap::new(),
      active_touches: HashMap::new(),
      keyboard_focus: None,
      pointer_focus: None,
      pointer_x: 0.0,
      pointer_y: 0.0,
      cursor_surface: None,
      cursor_hotspot: (0, 0),
      cursor_shape: None,
      cursor_set: false,
      pointer_serial: 0,
      pointer_batch_depth: 0,
      pointer_event_time: None,
      keyboard_event_time: None,
      event_time: None,
      pressed_keys: BTreeSet::new(),
      keyboard_entered: None,
      pressed_buttons: BTreeSet::new(),
      button_surface: None,
      modifiers: Modifiers {
        locked: locked_modifiers,
        ..Modifiers::default()
      },
      keymap,
      keymap_size,
      layouts,
      repeat_rate: 40,
      repeat_delay: 400,
      scroll_speed: 1.0,
      natural_scroll: false,
      device_natural_scroll: false,
      devices: Default::default(),
    })
  }
}

pub(crate) fn create_globals(handle: &DisplayHandle) {
  handle.create_global::<CompositorState, WlSeat, ()>(8, ());
}

pub(crate) fn set_scroll(
  state: &mut CompositorState,
  speed: f64,
  natural: bool,
) {
  if speed.is_finite() && speed >= 0.0 {
    state.input.scroll_speed = speed;
  }
  state.input.natural_scroll = natural;
}

pub(crate) fn scroll_config(state: &CompositorState) -> (f64, bool) {
  (state.input.scroll_speed, state.input.natural_scroll)
}

pub(crate) fn set_repeat(state: &mut CompositorState, rate: u32, delay: u32) {
  state.input.repeat_rate = rate.min(i32::MAX as u32) as i32;
  state.input.repeat_delay = delay.min(i32::MAX as u32) as i32;
  for keyboard in state.input.keyboards.values() {
    send_repeat(&state.input, keyboard);
  }
  crate::input_method::repeats_changed(state);
}

pub(crate) fn send_repeat(state: &InputState, keyboard: &WlKeyboard) {
  if keyboard.version() >= 4 {
    keyboard.repeat_info(state.repeat_rate, state.repeat_delay);
  }
}

pub(crate) fn send_repeat_v2(
  state: &InputState,
  keyboard: &ZwpInputMethodKeyboardGrabV2,
) {
  keyboard.repeat_info(state.repeat_rate, state.repeat_delay);
}

pub(crate) fn set_keymap(
  state: &mut CompositorState,
  keymap: &str,
) -> Result<(), String> {
  if keymap.as_bytes().contains(&0) {
    return Err("keymap cannot contain an interior null byte".into());
  }
  let (compiled, layouts) = compile_keymap(keymap)?;
  let (fd, size) = create_keymap(&compiled)?;
  state.input.keymap = fd;
  state.input.keymap_size = size;
  state.input.layouts = layouts;
  state.input.modifiers.group = 0;
  for keyboard in state.input.keyboards.values() {
    send_keymap(state, keyboard);
  }
  crate::input_method::keymaps_changed(state);
  keyboard_modifiers(state, state.input.modifiers);
  Ok(())
}

pub(crate) fn keyboard_layouts(state: &CompositorState) -> &[String] {
  &state.input.layouts
}

/// Compiles an XKB keymap, which may use `include` statements, and returns
/// the compiled text clients receive with its layout names.
///
/// Clients get the compiled form, which needs no XKB data on their side, as
/// from wlroots compositors: Wayfire compiles the configured keymap in
/// `wf::keyboard_t::reload_input_options` (`src/core/seat/keyboard.cpp`)
/// and hands it to `wlr_keyboard_set_keymap`, which sends the text of
/// `xkb_keymap_get_as_string`.
fn compile_keymap(keymap: &str) -> Result<(String, Vec<String>), String> {
  use xkbcommon::xkb;
  let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
  let keymap = xkb::Keymap::new_from_string(
    &context,
    keymap.to_owned(),
    xkb::KEYMAP_FORMAT_TEXT_V1,
    xkb::KEYMAP_COMPILE_NO_FLAGS,
  )
  .ok_or_else(|| "failed to compile XKB keymap".to_string())?;
  if keymap.num_layouts() == 0 {
    return Err("XKB keymap contains no layouts".into());
  }
  let layouts = (0..keymap.num_layouts())
    .map(|index| {
      let name = keymap.layout_get_name(index);
      if name.is_empty() {
        "unknown".into()
      } else {
        name.into()
      }
    })
    .collect();
  let compiled = keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
  if compiled.is_empty() {
    return Err("failed to serialize XKB keymap".into());
  }
  Ok((compiled, layouts))
}

fn create_keymap(keymap: &str) -> Result<(OwnedFd, u32), String> {
  let mut bytes = keymap.as_bytes().to_vec();
  bytes.push(0);
  let fd = memfd_create("shingle-keymap", MemfdFlags::CLOEXEC)
    .map_err(|error| error.to_string())?;
  let mut written = 0;
  while written < bytes.len() {
    written += rustix::io::write(&fd, &bytes[written..])
      .map_err(|error| error.to_string())?;
  }
  let size = u32::try_from(bytes.len().saturating_sub(1))
    .map_err(|_| "keymap exceeds protocol size".to_string())?;
  Ok((fd, size))
}

fn seek_keymap(state: &CompositorState) -> bool {
  rustix::fs::seek(state.input.keymap.as_fd(), rustix::fs::SeekFrom::Start(0))
    .is_ok()
}

pub(crate) fn send_keymap(state: &CompositorState, keyboard: &WlKeyboard) {
  if seek_keymap(state) {
    keyboard.keymap(
      wl_keyboard::KeymapFormat::XkbV1,
      state.input.keymap.as_fd(),
      state.input.keymap_size,
    );
  }
}

pub(crate) fn send_keymap_v2(
  state: &CompositorState,
  keyboard: &ZwpInputMethodKeyboardGrabV2,
) {
  if seek_keymap(state) {
    keyboard.keymap(
      wl_keyboard::KeymapFormat::XkbV1,
      state.input.keymap.as_fd(),
      state.input.keymap_size,
    );
  }
}

struct SeatData;
pub(crate) struct KeyboardData;
struct PointerData;
struct TouchData;

impl GlobalDispatch<WlSeat, ()> for CompositorState {
  crate::security_context::protocol_can_view!("wl_seat");

  fn bind(
    _state: &mut Self,
    _handle: &DisplayHandle,
    _client: &Client,
    resource: New<WlSeat>,
    _global_data: &(),
    data_init: &mut DataInit<'_, Self>,
  ) {
    let seat = data_init.init(resource, SeatData);
    if seat.version() >= 2 {
      seat.name("shingle".into());
    }
    seat.capabilities(
      wl_seat::Capability::Pointer
        | wl_seat::Capability::Keyboard
        | wl_seat::Capability::Touch,
    );
  }
}

impl Dispatch<WlSeat, SeatData> for CompositorState {
  fn request(
    state: &mut Self,
    _client: &Client,
    _resource: &WlSeat,
    request: wl_seat::Request,
    _data: &SeatData,
    _dhandle: &DisplayHandle,
    data_init: &mut DataInit<'_, Self>,
  ) {
    match request {
      wl_seat::Request::GetPointer { id } => {
        let pointer = data_init.init(id, PointerData);
        state.input.pointers.insert(pointer.id(), pointer);
        let focus = state.input.pointer_focus.take();
        set_pointer_focus(state, focus);
      }
      wl_seat::Request::GetKeyboard { id } => {
        let keyboard = data_init.init(id, KeyboardData);
        send_keymap(state, &keyboard);
        send_repeat(&state.input, &keyboard);
        state
          .input
          .keyboards
          .insert(keyboard.id(), keyboard.clone());
        sync_focus(state);
        enter_new_keyboard(state, &keyboard);
      }
      wl_seat::Request::GetTouch { id } => {
        let touch = data_init.init(id, TouchData);
        state.input.touches.insert(touch.id(), touch);
      }
      wl_seat::Request::Release => {}
      _ => {}
    }
  }
}

impl Dispatch<WlKeyboard, KeyboardData> for CompositorState {
  fn request(
    _state: &mut Self,
    _client: &Client,
    _resource: &WlKeyboard,
    request: wl_keyboard::Request,
    _data: &KeyboardData,
    _dhandle: &DisplayHandle,
    _data_init: &mut DataInit<'_, Self>,
  ) {
    if let wl_keyboard::Request::Release = request {}
  }

  fn destroyed(
    state: &mut Self,
    _client: ClientId,
    resource: &WlKeyboard,
    _data: &KeyboardData,
  ) {
    state.input.keyboards.remove(&resource.id());
    crate::input_method::keyboard_destroyed(state, &resource.id());
  }
}

impl Dispatch<WlPointer, PointerData> for CompositorState {
  fn request(
    state: &mut Self,
    _client: &Client,
    _resource: &WlPointer,
    request: wl_pointer::Request,
    _data: &PointerData,
    _dhandle: &DisplayHandle,
    _data_init: &mut DataInit<'_, Self>,
  ) {
    match request {
      wl_pointer::Request::SetCursor {
        surface,
        hotspot_x,
        hotspot_y,
        ..
      } => {
        state.input.cursor_hotspot = (hotspot_x, hotspot_y);
        state.input.cursor_surface = surface.as_ref().map(Resource::id);
        state.input.cursor_shape = None;
        state.input.cursor_set = true;
        if let Some(surface) = surface
          && let Some(surface) = state.surfaces.get_mut(&surface.id())
          && matches!(surface.role, Role::None | Role::Cursor)
        {
          surface.role = Role::Cursor;
        }
      }
      wl_pointer::Request::Release => {}
      _ => {}
    }
  }

  fn destroyed(
    state: &mut Self,
    _client: ClientId,
    resource: &WlPointer,
    _data: &PointerData,
  ) {
    let object = resource.id();
    state.input.pointers.remove(&object);
    crate::pointer_protocols::pointer_destroyed(state, &object);
    crate::pointer_gestures::pointer_destroyed(state, &object);
  }
}

impl Dispatch<WlTouch, TouchData> for CompositorState {
  fn request(
    _state: &mut Self,
    _client: &Client,
    _resource: &WlTouch,
    request: wl_touch::Request,
    _data: &TouchData,
    _dhandle: &DisplayHandle,
    _data_init: &mut DataInit<'_, Self>,
  ) {
    if let wl_touch::Request::Release = request {}
  }

  fn destroyed(
    state: &mut Self,
    _client: ClientId,
    resource: &WlTouch,
    _data: &TouchData,
  ) {
    state.input.touches.remove(&resource.id());
  }
}

/// Gives the keyboard focus to `target` with the protocol's `leave` and
/// `enter`, as [`sync_focus`] does, for an exclusive layer surface.
pub(crate) fn focus_layer(state: &mut CompositorState, target: ObjectId) {
  set_keyboard_focus(state, Some(target));
}

pub(crate) fn sync_focus(state: &mut CompositorState) {
  match state.idle.lock_state() {
    LockState::Starting | LockState::Pending | LockState::Failed => {
      set_keyboard_focus(state, None);
      set_pointer_focus(state, None);
    }
    LockState::Locked => {
      let valid = state.input.keyboard_focus.as_ref().is_some_and(|object| {
        state.surfaces.get(object).is_some_and(|surface| {
          matches!(surface.role, Role::SessionLock { .. })
            && surface.buffer.is_some()
        })
      });
      if !valid {
        // The active output's lock surface, else any output's.
        let mut outputs = vec![state.active().id.clone()];
        outputs.extend(state.outputs.iter().map(|output| output.id.clone()));
        let target = outputs.iter().find_map(|output| {
          state
            .visible_surfaces_on(output)
            .into_iter()
            .find_map(|snapshot| state.surface_ids.get(&snapshot.id).cloned())
        });
        set_keyboard_focus(state, target.clone());
        set_pointer_focus(state, target);
      }
    }
    LockState::Unlocked => {
      if !state.show_desktop && crate::layer_shell::sync_exclusive_focus(state)
      {
        return;
      }
      let valid = !state.show_desktop
        && state.input.keyboard_focus.as_ref().is_some_and(|object| {
          state.surfaces.get(object).is_some_and(|surface| {
            role_accepts_keyboard(&surface.role)
              && surface.buffer.is_some()
              && window_for_object(state, object)
                .is_none_or(|window| !shell::is_minimized(state, window))
          })
        });
      if !valid {
        let target = if state.show_desktop {
          None
        } else {
          state
            .core
            .current_workspace(&state.active_output)
            .ok()
            .and_then(|workspace| {
              state.core.tree(&state.active_output, workspace).ok()
            })
            .and_then(|tree| tree.focused())
            .and_then(|window| object_for_window(state, window))
        };
        set_keyboard_focus(state, target.clone());
        set_pointer_focus(state, target);
      }
    }
  }
}

pub(crate) fn focus_at(
  state: &mut CompositorState,
  x: f64,
  y: f64,
) -> Option<WindowId> {
  match hit_at(state, x, y)? {
    Hit::Surface(target) => focus_object(state, target),
    // A click on a frame focuses its window; the pointer stays on the
    // frame, so no client gets it.
    Hit::Frame(window) => {
      let target = object_for_window(state, window)?;
      let focused = focus_object(state, target);
      set_pointer_focus(state, None);
      focused
    }
  }
}

pub(crate) fn focus_window(
  state: &mut CompositorState,
  window: WindowId,
) -> Option<WindowId> {
  if state.idle.lock_state() != LockState::Unlocked
    || state.show_desktop
    || shell::is_minimized(state, window)
  {
    return None;
  }
  let object = object_for_window(state, window)?;
  focus_object(state, object)
}

/// Gives the keyboard focus to a surface that is not a window's, such as
/// an unmanaged X window that wants focus when it maps. The pointer focus
/// stays where the pointer is, as Wayfire's `focus_request` leaves it:
/// moving it would end the pointer grab of the X client whose menu this
/// is.
pub(crate) fn focus_surface(state: &mut CompositorState, object: ObjectId) {
  if state.idle.lock_state() != LockState::Unlocked
    || state.show_desktop
    || !input_allowed(state, &object)
  {
    return;
  }
  set_keyboard_focus(state, Some(object));
  state
    .events
    .push(crate::Event::FocusChanged { window: None });
}

fn focus_object(
  state: &mut CompositorState,
  mut object: ObjectId,
) -> Option<WindowId> {
  if !input_allowed(state, &object) {
    return None;
  }
  let mut window = window_for_object(state, &object);
  if let Some(parent) = window {
    let target = topmost_modal_descendant(state, parent);
    if target != parent {
      object = object_for_window(state, target)?;
      window = Some(target);
    }
  }
  // Focusing a window focuses its output, as Wayfire's focus_view does
  // (src/core/window-manager.cpp).
  if let Some(output) = window
    .and_then(|window| state.core.window_info(window).ok())
    .and_then(|info| state.core.wset(info.wset).ok())
    .and_then(|wset| wset.output)
  {
    crate::output::set_active(state, &output);
  }
  let pointer_target = object.clone();
  // The keyboard goes to the surface with the role, never a subsurface
  // of it: a click inside a client's subsurface, such as the dropdowns
  // Firefox draws as subsurfaces of its window, must not take the
  // window's keyboard focus, or the client closes them as it does any
  // menu on a focus loss (Wayfire focuses the view's main surface).
  let object = role_surface(state, object);
  let keyboard_target =
    main_surface(state, object, state.focus_main_surface_instead_of_popup);
  set_keyboard_focus(state, Some(keyboard_target));
  set_pointer_focus(state, Some(pointer_target));
  if let Some(window) = window {
    if state.core.focus_window(window).is_ok() {
      state.focus_sequence = state.focus_sequence.wrapping_add(1).max(1);
      state.focus_recency.insert(window, state.focus_sequence);
      let _ = state.core.raise_window(window);
      if !state.all_dialogs_modal {
        raise_descendants(state, window);
      }
    }
    shell::reconfigure_all(state);
  }
  state.events.push(crate::Event::FocusChanged { window });
  window
}

/// The surface whose role `object` belongs to: `object` itself, or the
/// toplevel, popup or other role surface its chain of subsurfaces hangs
/// from.
pub(crate) fn role_surface(
  state: &CompositorState,
  mut object: ObjectId,
) -> ObjectId {
  // A cycle cannot form, as wl_subcompositor refuses an ancestor as a
  // parent; the bound only guards against a broken map.
  for _ in 0..64 {
    match state.surfaces.get(&object).map(|surface| &surface.role) {
      Some(Role::Subsurface { parent, .. }) if *parent != object => {
        object = parent.clone();
      }
      _ => break,
    }
  }
  object
}

/// The surface a click on popup `object` gives the keyboard: the first
/// popup up its chain that holds an explicit grab (`xdg_popup.grab`), or
/// the toplevel or layer surface the chain hangs from. A popup without a
/// grab never takes the keyboard, as in wlroots' compositors, where only
/// a grab moves it there: Firefox's context menus have none, and a click
/// on one that took the keyboard from its window closed the menu before
/// the release could choose Paste or Copy (the operator's session,
/// 2026-12-06). With `skip_grabs`, the
/// `focus_main_surface_instead_of_popup` workaround for Qt, grabbing
/// popups are passed over too.
fn main_surface(
  state: &CompositorState,
  mut object: ObjectId,
  skip_grabs: bool,
) -> ObjectId {
  loop {
    let Some(surface) = state.surfaces.get(&object) else {
      return object;
    };
    let Role::Xdg {
      kind: Some(XdgKind::Popup(popup)),
      ..
    } = &surface.role
    else {
      return object;
    };
    if popup.parent == object || (popup.grab && !skip_grabs) {
      return object;
    }
    object = popup.parent.clone();
  }
}

fn topmost_modal_descendant(
  state: &CompositorState,
  parent: WindowId,
) -> WindowId {
  let Ok(location) = state.core.window_location(parent) else {
    return parent;
  };
  state
    .core
    .tree(&location.output, location.workspace)
    .ok()
    .and_then(|tree| {
      tree.stack_order().iter().rev().copied().find(|candidate| {
        *candidate != parent
          && is_descendant(state, *candidate, parent)
          && (state.all_dialogs_modal
            || crate::dialog::is_modal(state, *candidate))
          && !shell::is_minimized(state, *candidate)
      })
    })
    .unwrap_or(parent)
}

fn is_descendant(
  state: &CompositorState,
  window: WindowId,
  ancestor: WindowId,
) -> bool {
  let mut parent = state
    .core
    .window_info(window)
    .ok()
    .and_then(|info| info.parent);
  while let Some(candidate) = parent {
    if candidate == ancestor {
      return true;
    }
    parent = state
      .core
      .window_info(candidate)
      .ok()
      .and_then(|info| info.parent);
  }
  false
}

fn raise_descendants(state: &mut CompositorState, parent: WindowId) {
  let descendants = state
    .core
    .window_location(parent)
    .ok()
    .and_then(|location| {
      state.core.tree(&location.output, location.workspace).ok()
    })
    .map(|tree| {
      tree
        .stack_order()
        .iter()
        .copied()
        .filter(|candidate| is_descendant(state, *candidate, parent))
        .collect::<Vec<_>>()
    })
    .unwrap_or_default();
  for window in descendants {
    let _ = state.core.raise_window(window);
  }
}

pub(crate) fn focus_directional(
  state: &mut CompositorState,
  direction: Direction,
) -> Result<Option<WindowId>, crate::Error> {
  let current = focused_window(state);
  if !state.focus.across_outputs {
    let Some(current) = current else {
      return Ok(None);
    };
    return focus_adjacent(state, current, direction);
  }
  let tiled = current.is_some_and(|window| {
    state
      .core
      .window_info(window)
      .is_ok_and(|info| info.state.floating.is_none())
  });
  let next = match current {
    Some(current) if tiled => focus_adjacent(state, current, direction)?,
    // A floating window looks for windows wholly past its edge on its own
    // output first, as a tile does.
    Some(current) => {
      let from = crate::output::directional::source_rect(state, Some(current));
      let candidates = crate::output::directional::candidates_on(
        state,
        &state.active_output.clone(),
        Some(current),
      );
      let next = crate::output::directional::nearest_window(
        from,
        direction,
        &candidates,
        true,
      );
      if let Some(next) = next {
        focus_window(state, next);
      }
      next
    }
    None => None,
  };
  if next.is_some() {
    return Ok(next);
  }
  let from = crate::output::directional::source_rect(state, current);
  crate::output::directional::focus_across(state, from, direction)
}

/// Wayfire's simple-tile `focus_adjacent` on the active output: the
/// nearest tile in `direction` from the tiled window `current`.
fn focus_adjacent(
  state: &mut CompositorState,
  current: WindowId,
  direction: Direction,
) -> Result<Option<WindowId>, crate::Error> {
  let next = adjacent_tile(state, current, direction)?;
  if let Some(window) = next {
    let current_state = state.core.window_info(current)?.state;
    if current_state.maximized {
      shell::set_maximized(state, current, false)?;
      shell::set_maximized(state, window, true)?;
    }
    if current_state.fullscreen {
      shell::set_fullscreen(state, current, false)?;
    }
    focus_window(state, window);
    if current_state.fullscreen && state.keep_fullscreen_on_adjacent {
      shell::set_fullscreen(state, window, true)?;
    }
  }
  Ok(next)
}

/// The tile simple-tile's `focus_adjacent` goes to from the tiled window
/// `current` in `direction` on the active output, if any.
pub(crate) fn adjacent_tile(
  state: &CompositorState,
  current: WindowId,
  direction: Direction,
) -> Result<Option<WindowId>, crate::Error> {
  let workspace = state.core.current_workspace(&state.active_output)?;
  let tree = state.core.tree(&state.active_output, workspace)?;
  let source = tree.window_layout(current)?;
  Ok(
    tree
      .layout()
      .into_iter()
      .filter(|layout| layout.window != current)
      .filter(|layout| {
        tree
          .leaf_state(layout.window)
          .is_ok_and(|state| state.floating.is_none() && !state.minimized)
      })
      .filter_map(|layout| {
        direction
          .score(source.node, layout.node)
          .map(|(primary, cross)| (primary, cross, layout.window))
      })
      .min_by_key(|(primary, cross, window)| (*primary, *cross, *window))
      .map(|(_, _, window)| window),
  )
}

/// Moves the focused window in `direction`: past the adjacent tile on the
/// active output as simple-tile's move bindings do, or, with
/// `focus.across_outputs` and no tile that way, onto the output next to
/// the active one. Returns whether a window moved.
pub(crate) fn move_directional(
  state: &mut CompositorState,
  direction: Direction,
) -> Result<bool, crate::Error> {
  let Some(source) = focused_window(state) else {
    return Ok(false);
  };
  let tiled = state.core.window_info(source)?.state.floating.is_none();
  if tiled && let Some(target) = adjacent_tile(state, source, direction)? {
    focus_adjacent(state, source, direction)?;
    drop_window(state, source, target, direction)?;
    return Ok(true);
  }
  if !state.focus.across_outputs {
    if tiled {
      return Ok(false);
    }
    // Wayfire's simple-tile moves only tiles.
    return Err(shingle_core::ShingleError::WindowNotFound(source.0).into());
  }
  crate::output::directional::move_across(state, source, direction)
}

pub(crate) fn drop_window(
  state: &mut CompositorState,
  source: WindowId,
  target: WindowId,
  direction: Direction,
) -> Result<(), crate::Error> {
  state.core.drop_window(source, target, direction)?;
  shell::reconfigure_all(state);
  focus_window(state, source);
  Ok(())
}

pub(crate) fn resize_window(
  state: &mut CompositorState,
  window: WindowId,
  direction: Direction,
  delta: i32,
  minimum_extent: u32,
) -> Result<bool, crate::Error> {
  if minimum_extent == 0 {
    return Err(shingle_core::ShingleError::MinimumExtent.into());
  }
  if let Some(mut geometry) = state.core.window_info(window)?.state.floating {
    let original = geometry;
    let (client_minimum, client_maximum) =
      shell::size_constraints(state, window).unwrap_or(((0, 0), (0, 0)));
    match direction {
      Direction::Left | Direction::Right => {
        let minimum = i64::from(minimum_extent)
          .max(i64::from(client_minimum.0))
          .max(i64::from(state.resize.min_width));
        let maximum = if client_maximum.0 > 0 {
          i64::from(client_maximum.0).max(minimum)
        } else {
          i64::from(i32::MAX)
        };
        let width = if direction == Direction::Left {
          i64::from(geometry.width) - i64::from(delta)
        } else {
          i64::from(geometry.width) + i64::from(delta)
        }
        .clamp(minimum, maximum);
        if direction == Direction::Left {
          let right = i64::from(geometry.x) + i64::from(geometry.width);
          geometry.x = (right - width) as i32;
        }
        geometry.width = width as u32;
      }
      Direction::Up | Direction::Down => {
        let minimum = i64::from(minimum_extent)
          .max(i64::from(client_minimum.1))
          .max(i64::from(state.resize.min_height));
        let maximum = if client_maximum.1 > 0 {
          i64::from(client_maximum.1).max(minimum)
        } else {
          i64::from(i32::MAX)
        };
        let height = if direction == Direction::Up {
          i64::from(geometry.height) - i64::from(delta)
        } else {
          i64::from(geometry.height) + i64::from(delta)
        }
        .clamp(minimum, maximum);
        if direction == Direction::Up {
          let bottom = i64::from(geometry.y) + i64::from(geometry.height);
          geometry.y = (bottom - height) as i32;
        }
        geometry.height = height as u32;
      }
    }
    if geometry == original {
      return Ok(false);
    }
    state.core.set_floating(window, Some(geometry))?;
    shell::sync_floating_geometry(state, window, geometry);
    shell::reconfigure_all(state);
    return Ok(true);
  }
  let changed =
    state
      .core
      .resize_window(window, direction, delta, minimum_extent)?;
  shell::reconfigure_all(state);
  Ok(changed)
}

pub(crate) fn resize_floating_from(
  state: &mut CompositorState,
  window: WindowId,
  horizontal: Option<Direction>,
  vertical: Option<Direction>,
  original: Rect,
  delta_x: i32,
  delta_y: i32,
) -> Result<bool, crate::Error> {
  let minimum_extent = state.minimum_extent;
  if minimum_extent == 0 {
    return Err(shingle_core::ShingleError::MinimumExtent.into());
  }
  if state.core.window_info(window)?.state.floating.is_none() {
    return Ok(false);
  }
  let (client_minimum, client_maximum) =
    shell::size_constraints(state, window).unwrap_or(((0, 0), (0, 0)));
  let minimum_width = i64::from(minimum_extent)
    .max(i64::from(client_minimum.0))
    .max(i64::from(state.resize.min_width))
    .max(1);
  let minimum_height = i64::from(minimum_extent)
    .max(i64::from(client_minimum.1))
    .max(i64::from(state.resize.min_height))
    .max(1);
  let maximum_width = if client_maximum.0 > 0 {
    i64::from(client_maximum.0).max(minimum_width)
  } else {
    i64::from(i32::MAX)
  };
  let maximum_height = if client_maximum.1 > 0 {
    i64::from(client_maximum.1).max(minimum_height)
  } else {
    i64::from(i32::MAX)
  };

  let mut desired = original;
  match horizontal {
    Some(Direction::Left) => {
      desired.width = (i64::from(desired.width) - i64::from(delta_x))
        .clamp(minimum_width, maximum_width) as u32;
    }
    Some(Direction::Right) => {
      desired.width = (i64::from(desired.width) + i64::from(delta_x))
        .clamp(minimum_width, maximum_width) as u32;
    }
    _ => {}
  }
  match vertical {
    Some(Direction::Up) => {
      desired.height = (i64::from(desired.height) - i64::from(delta_y))
        .clamp(minimum_height, maximum_height) as u32;
    }
    Some(Direction::Down) => {
      desired.height = (i64::from(desired.height) + i64::from(delta_y))
        .clamp(minimum_height, maximum_height) as u32;
    }
    _ => {}
  }

  let ratio = f64::from(original.width) / f64::from(original.height);
  let width_delta = i64::from(desired.width) - i64::from(original.width);
  let height_delta = i64::from(desired.height) - i64::from(original.height);
  let shrinking = if width_delta.abs() > height_delta.abs() {
    width_delta < 0
  } else {
    height_delta < 0
  };
  let new_ratio = f64::from(desired.width) / f64::from(desired.height);
  let clamp_width =
    |width: f64| (width as i64).clamp(minimum_width, maximum_width) as u32;
  let clamp_height =
    |height: f64| (height as i64).clamp(minimum_height, maximum_height) as u32;
  if (new_ratio < ratio) != shrinking {
    desired.width = clamp_width(f64::from(desired.height) * ratio);
    desired.height = clamp_height(f64::from(desired.width) / ratio);
    desired.width = clamp_width(f64::from(desired.height) * ratio);
  } else {
    desired.height = clamp_height(f64::from(desired.width) / ratio);
    desired.width = clamp_width(f64::from(desired.height) * ratio);
    desired.height = clamp_height(f64::from(desired.width) / ratio);
  }
  desired.width =
    i64::from(desired.width).clamp(minimum_width, maximum_width) as u32;
  desired.height =
    i64::from(desired.height).clamp(minimum_height, maximum_height) as u32;
  // A left or top drag moves that edge, so the opposite one stays where it
  // was at the start, whatever the limits and the ratio made of the size.
  if horizontal == Some(Direction::Left) {
    let right = i64::from(original.x) + i64::from(original.width);
    desired.x = (right - i64::from(desired.width))
      .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
  }
  if vertical == Some(Direction::Up) {
    let bottom = i64::from(original.y) + i64::from(original.height);
    desired.y = (bottom - i64::from(desired.height))
      .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
  }
  if desired == original {
    return Ok(false);
  }
  state.core.set_floating(window, Some(desired))?;
  shell::sync_floating_geometry(state, window, desired);
  shell::reconfigure_all(state);
  Ok(true)
}

pub(crate) fn toggle_maximized(
  state: &mut CompositorState,
  window: WindowId,
) -> Result<bool, crate::Error> {
  let maximized = !state.core.window_info(window)?.state.maximized;
  shell::set_maximized(state, window, maximized)?;
  Ok(maximized)
}

pub(crate) fn begin_pointer_batch(state: &mut CompositorState) {
  state.input.pointer_batch_depth += 1;
}

pub(crate) fn pointer_event_time(state: &mut CompositorState, time: u32) {
  state.input.pointer_event_time = Some(time);
}

pub(crate) fn end_pointer_batch(state: &mut CompositorState) {
  state.input.pointer_batch_depth =
    state.input.pointer_batch_depth.saturating_sub(1);
  state.input.pointer_event_time = None;
  if state.input.pointer_batch_depth > 0 {
    return;
  }
  if let Some(target) = state.input.pointer_focus.clone() {
    for pointer in pointers_for(state, &target) {
      pointer_frame(state, &pointer);
    }
  }
}

pub(crate) fn pointer_motion(state: &mut CompositorState, x: f64, y: f64) {
  let dx = x - state.input.pointer_x;
  let dy = y - state.input.pointer_y;
  pointer_motion_inner(state, x, y, Some((dx, dy, dx, dy)));
}

pub(crate) fn pointer_relative_motion(
  state: &mut CompositorState,
  dx: f64,
  dy: f64,
  dx_unaccel: f64,
  dy_unaccel: f64,
) {
  let x = state.input.pointer_x + dx;
  let y = state.input.pointer_y + dy;
  pointer_motion_inner(state, x, y, Some((dx, dy, dx_unaccel, dy_unaccel)));
}

/// Moves the pointer while the frontend holds it, as during a move or
/// resize drag, a rotation, Expo or Scale: the cursor follows it, but no
/// client gets the motion and the pointer focus stays, as Wayfire's input
/// grabs keep motion from clients. Without it the cursor stayed where the
/// drag began on outputs that draw it from the compositor's position (the
/// native backend's cursor plane; nested's host draws its own).
pub(crate) fn pointer_move_held(state: &mut CompositorState, x: f64, y: f64) {
  activity(state);
  let (x, y) = crate::output::clamp(state, x, y);
  state.input.pointer_x = x;
  state.input.pointer_y = y;
}

pub(crate) fn pointer_warp(state: &mut CompositorState, x: f64, y: f64) {
  pointer_motion_inner(state, x, y, None);
}

fn pointer_motion_inner(
  state: &mut CompositorState,
  x: f64,
  y: f64,
  relative: Option<(f64, f64, f64, f64)>,
) {
  activity(state);
  if let Some((dx, dy, dx_unaccel, dy_unaccel)) = relative {
    crate::pointer_protocols::relative_motion(
      state, dx, dy, dx_unaccel, dy_unaccel,
    );
  }
  if relative.is_some() && crate::pointer_protocols::locked(state) {
    return;
  }
  // The pointer stays on the layout, pulled to the closest point of an
  // output as wlr_cursor does.
  let (x, y) = crate::output::clamp(state, x, y);
  let (x, y) = crate::pointer_protocols::constrain(state, x, y);
  state.input.pointer_x = x;
  state.input.pointer_y = y;
  crate::wayfire_shell::input_moved(state, x, y);
  // During an X client's drag the X surface keeps the pointer, so that
  // Xwayland sees the motion and the release wherever the pointer goes.
  let grab = crate::data_device::pointer_grab(state).or_else(|| {
    // The implicit grab: while a button is held, the surface it was
    // pressed on keeps the pointer wherever the pointer goes, as in
    // wlroots' seat. Without it dragging a scrollbar's handle, or
    // selecting text, stopped when the pointer left the window (the
    // operator's workstation, 2026-11-30).
    held_button_surface(state)
  });
  let hit = if grab.is_some() {
    None
  } else {
    hit_at(state, x, y)
  };
  let target = match &hit {
    Some(Hit::Surface(object)) => Some(object.clone()),
    _ => grab,
  };
  set_pointer_focus(state, target.clone());
  let frame = match hit {
    Some(Hit::Frame(window)) => Some(window),
    _ => None,
  };
  // A frame takes the point where its window is drawn.
  let (dx, dy) = frame.map_or((0, 0), |window| {
    crate::straddle::window_shift(state, window)
  });
  crate::decorator::pointer_moved(
    state,
    frame,
    x - f64::from(dx),
    y - f64::from(dy),
  );
  let Some(target) = target else {
    return;
  };
  let Some((local_x, local_y)) = local_position(state, &target) else {
    return;
  };
  let time = timestamp(state);
  for pointer in pointers_for(state, &target) {
    pointer.motion(time, local_x, local_y);
    pointer_frame(state, &pointer);
  }
}

pub(crate) fn pointer_button(
  state: &mut CompositorState,
  button: u32,
  pressed: bool,
) {
  if pressed {
    if state.input.pressed_buttons.is_empty() {
      state.input.button_surface = state.input.pointer_focus.clone();
    }
    state.input.pressed_buttons.insert(button);
  } else {
    state.input.pressed_buttons.remove(&button);
  }
  pointer_button_inner(state, button, pressed);
  if state.input.pressed_buttons.is_empty() {
    let held = state.input.button_surface.take();
    // An X client's drag lets the pointer go: it moves to whatever is
    // under it, and so does the implicit grab's surface when the button
    // was released over another surface.
    let under = hit_at(state, state.input.pointer_x, state.input.pointer_y)
      .and_then(|hit| match hit {
        Hit::Surface(object) => Some(object),
        Hit::Frame(_) => None,
      });
    let released_elsewhere = held.is_some() && held != under;
    if crate::data_device::release_grab(state) || released_elsewhere {
      let (x, y) = (state.input.pointer_x, state.input.pointer_y);
      pointer_warp(state, x, y);
    }
  }
}

/// The surface a held button was pressed on while it still exists and
/// takes pointer input: the target of the implicit grab.
fn held_button_surface(state: &CompositorState) -> Option<ObjectId> {
  if state.input.pressed_buttons.is_empty() {
    return None;
  }
  state
    .input
    .button_surface
    .clone()
    .filter(|object| state.surfaces.contains_key(object))
    .filter(|object| pointer_allowed(state, object))
}

/// Whether `client` holds the implicit grab a drag starts from: a pointer
/// button pressed on one of its surfaces and still held, or a touch point
/// down on one.
pub(crate) fn holds_implicit_grab(
  state: &CompositorState,
  client: &ClientId,
) -> bool {
  let owned = |object: &ObjectId| {
    state
      .surfaces
      .get(object)
      .is_some_and(|surface| &surface.client == client)
  };
  let pointer = !state.input.pressed_buttons.is_empty()
    && state.input.button_surface.as_ref().is_some_and(owned);
  pointer
    || state
      .input
      .active_touches
      .values()
      .any(|point| owned(&point.object))
}

/// The surface a drag is over: the one under the pointer that takes
/// pointer input, whichever surface has the pointer focus.
pub(crate) fn drag_target(state: &CompositorState) -> Option<ObjectId> {
  let (x, y) = (state.input.pointer_x, state.input.pointer_y);
  surface_at(state, x, y).filter(|object| pointer_allowed(state, object))
}

/// The X surface a button is held on, where an X client's drag starts.
pub(crate) fn x_drag_origin(state: &CompositorState) -> Option<ObjectId> {
  if state.input.pressed_buttons.is_empty() {
    return None;
  }
  let object = state.input.button_surface.clone()?;
  state
    .surfaces
    .get(&object)
    .is_some_and(|surface| matches!(surface.role, Role::Xwayland(_)))
    .then_some(object)
}

fn pointer_button_inner(
  state: &mut CompositorState,
  button: u32,
  pressed: bool,
) {
  activity(state);
  state.wayfire_shell.modifiers.interrupt();
  let (x, y) = (state.input.pointer_x, state.input.pointer_y);
  let modifiers = state.input.modifiers;
  // Num Lock and Caps Lock are no binding modifiers: Wayfire focuses on a
  // click with either locked even without `focus_button_with_modifiers`.
  let modifiers_active = modifiers.depressed != 0 || modifiers.latched != 0;
  // A press on another output focuses it before anything else, as
  // Wayfire's pointer.cpp does for the first pressed button.
  if pressed {
    crate::output::focus_output_at(state, x, y);
  }
  let previous_focus = focused_window(state);
  let button_name = match button {
    0x110 => Some("btn_left"),
    0x111 => Some("btn_right"),
    0x112 => Some("btn_middle"),
    0x113 => Some("btn_back"),
    0x114 => Some("btn_forward"),
    _ => None,
  };
  let focus_changed = if pressed
    && (state.focus.button_with_modifiers || !modifiers_active)
    && button_name.is_some_and(|name| {
      state
        .focus
        .buttons
        .iter()
        .any(|binding| binding.modifiers.is_empty() && binding.key == name)
    }) {
    focus_at(state, x, y).is_some_and(|window| Some(window) != previous_focus)
  } else {
    false
  };
  if focus_changed && !state.focus.buttons_passthrough {
    return;
  }
  // A press on a frame is the frame's, never a client's.
  if crate::decorator::pointer_button(state, button, pressed) {
    return;
  }
  let Some(target) = state.input.pointer_focus.clone() else {
    return;
  };
  let serial = state.serial();
  let time = timestamp(state);
  let button_state = if pressed {
    wl_pointer::ButtonState::Pressed
  } else {
    wl_pointer::ButtonState::Released
  };
  for pointer in pointers_for(state, &target) {
    pointer.button(serial, time, button, button_state);
    pointer_frame(state, &pointer);
  }
  if !pressed {
    crate::data_device::drop_drag(state);
  }
}

pub(crate) fn pointer_axis_detailed(state: &mut CompositorState, axis: Axis) {
  let Axis {
    horizontal,
    vertical,
    horizontal_steps,
    vertical_steps,
    source,
    horizontal_stop,
    vertical_stop,
  } = axis;
  activity(state);
  state.wayfire_shell.modifiers.interrupt();
  let Some(target) = state.input.pointer_focus.clone() else {
    return;
  };
  if !pointer_allowed(state, &target) {
    return;
  }
  let speed = state.input.scroll_speed;
  let invert = state.input.natural_scroll && !state.input.device_natural_scroll;
  let direction = if invert { -1 } else { 1 };
  // Scroll amounts are in the surface's units, as motion is: X pixels
  // for an X window under `xwayland.zero_scaling`. Wheel clicks are not.
  let units = crate::xwayland::scale::of_object(state, &target);
  let horizontal = horizontal * speed * f64::from(direction) * units;
  let vertical = vertical * speed * f64::from(direction) * units;
  let (horizontal_steps, vertical_steps) = if speed == 0.0 {
    (0, 0)
  } else {
    (
      horizontal_steps.saturating_mul(direction),
      vertical_steps.saturating_mul(direction),
    )
  };
  let time = timestamp(state);
  for pointer in pointers_for(state, &target) {
    if pointer.version() >= 5 {
      pointer.axis_source(source.wl_source());
    }
    for (axis, value, steps, stop) in [
      (
        wl_pointer::Axis::HorizontalScroll,
        horizontal,
        horizontal_steps,
        horizontal_stop,
      ),
      (
        wl_pointer::Axis::VerticalScroll,
        vertical,
        vertical_steps,
        vertical_stop,
      ),
    ] {
      if steps != 0 {
        if pointer.version() >= 5 {
          pointer.axis_discrete(axis, steps);
        }
        if pointer.version() >= 8 {
          pointer.axis_value120(axis, steps.saturating_mul(120));
        }
      }
      if value != 0.0 {
        pointer.axis(time, axis, value);
      }
      // Only finger and continuous sequences end with axis_stop, as
      // wlroots' wlr_seat_pointer_notify_axis sends it.
      if stop && source.stops() && pointer.version() >= 5 {
        pointer.axis_stop(time, axis);
      }
    }
    pointer_frame(state, &pointer);
  }
}

pub(crate) fn pointer_axis_virtual(
  state: &mut CompositorState,
  axis: wl_pointer::Axis,
  value: f64,
  discrete: i32,
  source: Option<wl_pointer::AxisSource>,
  stop: bool,
) {
  activity(state);
  let Some(target) = state.input.pointer_focus.clone() else {
    return;
  };
  if !pointer_allowed(state, &target) {
    return;
  }
  // In the surface's units, as in `pointer_axis_detailed`.
  let value = value * crate::xwayland::scale::of_object(state, &target);
  let time = timestamp(state);
  for pointer in pointers_for(state, &target) {
    if let Some(source) = source
      && pointer.version() >= 5
    {
      pointer.axis_source(source);
    }
    if discrete != 0 {
      if pointer.version() >= 5 {
        pointer.axis_discrete(axis, discrete);
      }
      if pointer.version() >= 8 {
        pointer.axis_value120(axis, discrete.saturating_mul(120));
      }
    }
    if value != 0.0 {
      pointer.axis(time, axis, value);
    }
    if stop && pointer.version() >= 6 {
      pointer.axis_stop(time, axis);
    }
    pointer_frame(state, &pointer);
  }
}

pub(crate) fn touch_down(state: &mut CompositorState, id: i32, x: f64, y: f64) {
  activity(state);
  if state.input.active_touches.contains_key(&id) {
    return;
  }
  state.wayfire_shell.modifiers.interrupt();
  // A touch down on another output focuses it, as in Wayfire's touch.cpp.
  if state.input.active_touches.is_empty() {
    crate::output::focus_output_at(state, x, y);
  }
  let Some(object) = surface_at(state, x, y) else {
    return;
  };
  let Some(surface) = state
    .surfaces
    .get(&object)
    .map(|surface| surface.resource.clone())
  else {
    return;
  };
  let Some(geometry) = crate::straddle::drawn_rect(state, &object) else {
    return;
  };
  let (local_x, local_y) = crate::xwayland::scale::point_for(
    state,
    &object,
    (x - f64::from(geometry.x), y - f64::from(geometry.y)),
  );
  state
    .input
    .active_touches
    .insert(id, TouchPoint { object, x, y });
  let serial = state.serial();
  let time = timestamp(state);
  for touch in touches_for(state, id) {
    touch.down(serial, time, &surface, id, local_x, local_y);
    touch_frame(&touch);
  }
}

pub(crate) fn touch_motion(
  state: &mut CompositorState,
  id: i32,
  x: f64,
  y: f64,
) {
  activity(state);
  let Some(point) = state.input.active_touches.get_mut(&id) else {
    return;
  };
  point.x = x;
  point.y = y;
  let object = point.object.clone();
  // Hotspots follow the first touch point, as Wayfire's follow touch 0.
  if id == 0 {
    crate::wayfire_shell::input_moved(state, x, y);
  }
  let Some(geometry) = crate::straddle::drawn_rect(state, &object) else {
    return;
  };
  let (local_x, local_y) = crate::xwayland::scale::point_for(
    state,
    &object,
    (x - f64::from(geometry.x), y - f64::from(geometry.y)),
  );
  let time = timestamp(state);
  for touch in touches_for(state, id) {
    touch.motion(time, id, local_x, local_y);
    touch_frame(&touch);
  }
}

pub(crate) fn touch(state: &mut CompositorState, id: i32, x: f64, y: f64) {
  if state.input.active_touches.contains_key(&id) {
    touch_motion(state, id, x, y);
  } else {
    touch_down(state, id, x, y);
  }
}

pub(crate) fn touch_up(state: &mut CompositorState, id: i32) {
  activity(state);
  let touches = touches_for(state, id);
  if state.input.active_touches.remove(&id).is_none() {
    return;
  }
  let serial = state.serial();
  let time = timestamp(state);
  for touch in touches {
    touch.up(serial, time, id);
    touch_frame(&touch);
  }
}

pub(crate) fn touch_cancel(state: &mut CompositorState, id: i32) {
  activity(state);
  let touches = touches_for(state, id);
  let Some(point) = state.input.active_touches.remove(&id) else {
    return;
  };
  // wl_touch.cancel ends every point the client has, so forget them all,
  // as wlroots' wlr_seat_touch_notify_cancel does for the client.
  let client = state
    .surfaces
    .get(&point.object)
    .map(|surface| surface.client.clone());
  state.input.active_touches.retain(|_, other| {
    state
      .surfaces
      .get(&other.object)
      .map(|surface| &surface.client)
      != client.as_ref()
  });
  for touch in touches {
    touch.cancel();
    touch_frame(&touch);
  }
}

fn touches_for(state: &CompositorState, id: i32) -> Vec<WlTouch> {
  let Some(client) = state
    .input
    .active_touches
    .get(&id)
    .and_then(|point| state.surfaces.get(&point.object))
    .map(|surface| surface.client.clone())
  else {
    return Vec::new();
  };
  state
    .input
    .touches
    .values()
    .filter(|touch| {
      touch.client().map(|client| client.id()).as_ref() == Some(&client)
    })
    .cloned()
    .collect()
}

fn touch_frame(touch: &WlTouch) {
  if touch.version() >= 6 {
    touch.frame();
  }
}

pub(crate) fn keyboard_key(
  state: &mut CompositorState,
  key: u32,
  pressed: bool,
) {
  keyboard_key_inner(state, key, pressed, None);
}

pub(crate) fn forward_keyboard_key(
  state: &mut CompositorState,
  key: u32,
  pressed: bool,
  time: u32,
) {
  keyboard_key_inner(state, key, pressed, Some(time));
}

pub(crate) fn virtual_keyboard_key(
  state: &mut CompositorState,
  key: u32,
  pressed: bool,
  time: u32,
) {
  keyboard_key_inner(state, key, pressed, Some(time));
}

fn keyboard_key_inner(
  state: &mut CompositorState,
  key: u32,
  pressed: bool,
  event_time: Option<u32>,
) {
  activity(state);
  state.input.keyboard_event_time = event_time;
  if crate::input_method::hardware_key(state, key, pressed, event_time) {
    state.input.keyboard_event_time = None;
    return;
  }
  // The keys held are the seat's, whoever has the focus: the next
  // `enter` lists them and a key released without a focus is not held.
  // A press always goes out, also of a key whose release a grab took, as
  // wlroots' seat sends it.
  let changed = if pressed {
    state.input.pressed_keys.insert(key);
    true
  } else {
    state.input.pressed_keys.remove(&key)
  };
  let Some(target) = state.input.keyboard_focus.clone() else {
    state.input.keyboard_event_time = None;
    return;
  };
  if !changed || !input_allowed(state, &target) {
    state.input.keyboard_event_time = None;
    return;
  }
  let serial = state.serial();
  let time = state
    .input
    .keyboard_event_time
    .unwrap_or_else(|| timestamp(state));
  state.input.keyboard_event_time = None;
  let key_state = if pressed {
    wl_keyboard::KeyState::Pressed
  } else {
    wl_keyboard::KeyState::Released
  };
  for keyboard in keyboards_for(state, &target) {
    keyboard.key(serial, time, key, key_state);
  }
}

/// Sends the focused client the release of `key` if the seat delivered
/// the key's press or listed it in an `enter`, bypassing input-method
/// grabs: a binding took the release, and only a client that was told
/// that the key is down must hear that it is up. Afterwards no `enter`
/// lists the key.
pub(crate) fn release_delivered_key(state: &mut CompositorState, key: u32) {
  if !state.input.pressed_keys.remove(&key) {
    return;
  }
  let Some(target) = state.input.keyboard_focus.clone() else {
    return;
  };
  if !input_allowed(state, &target) {
    return;
  }
  let serial = state.serial();
  let time = timestamp(state);
  for keyboard in keyboards_for(state, &target) {
    keyboard.key(serial, time, key, wl_keyboard::KeyState::Released);
  }
}

pub(crate) fn keyboard_modifiers(
  state: &mut CompositorState,
  modifiers: Modifiers,
) {
  activity(state);
  state.input.modifiers = modifiers;
  let keyboard = crate::ipc::keyboard_state(state);
  state.ipc_events.push(serde_json::json!({
      "event": "keyboard-modifier-state-changed",
      "state": keyboard,
  }));
  if crate::input_method::hardware_modifiers(state, modifiers) {
    return;
  }
  let Some(target) = state.input.keyboard_focus.clone() else {
    return;
  };
  if input_allowed(state, &target) {
    send_modifiers(state, &target);
  }
}

/// Sends a new `keyboard` an `enter` for the surface the keyboards
/// entered, with the held keys and the modifiers, when that surface is its
/// client's. Only the new keyboard: the client's others entered it
/// already, and another client's surface is none of its business. Before,
/// every keyboard of the focused client got a second `enter` whenever any
/// client asked for a keyboard, as the power menu does.
fn enter_new_keyboard(state: &mut CompositorState, keyboard: &WlKeyboard) {
  let Some(target) = state.input.keyboard_entered.clone() else {
    return;
  };
  let Some(surface) = state.surfaces.get(&target) else {
    return;
  };
  if keyboard.client().map(|client| client.id()).as_ref()
    != Some(&surface.client)
  {
    return;
  }
  let resource = surface.resource.clone();
  let keys = state
    .input
    .pressed_keys
    .iter()
    .flat_map(|key| key.to_ne_bytes())
    .collect::<Vec<_>>();
  let serial = state.serial();
  keyboard.enter(serial, &resource, keys);
  let modifiers = state.input.modifiers;
  let serial = state.serial();
  keyboard.modifiers(
    serial,
    modifiers.depressed,
    modifiers.latched,
    modifiers.locked,
    modifiers.group,
  );
}

fn set_keyboard_focus(state: &mut CompositorState, target: Option<ObjectId>) {
  if target
    .as_ref()
    .is_some_and(|object| !input_allowed(state, object))
  {
    return;
  }
  if state.input.keyboard_focus == target {
    return;
  }
  state.input.keyboard_focus = None;
  let old = state.input.keyboard_entered.take();
  if target.is_some() && old == target {
    // Chosen again after a refocus: it never lost the keyboard, and its
    // held keys' releases still reach it, as in Wayfire.
    state.input.keyboard_focus = target.clone();
    state.input.keyboard_entered = target;
    return;
  }
  if let Some(old) = old
    && let Some(resource) = state
      .surfaces
      .get(&old)
      .map(|surface| surface.resource.clone())
  {
    let serial = state.serial();
    for keyboard in keyboards_for(state, &old) {
      keyboard.leave(serial, &resource);
    }
  }
  // The keys stay held: the next surface's `enter` lists them, and their
  // releases reach it, as wlroots' seat sends them.
  let Some(target) = target else {
    return;
  };
  let Some(surface) = state.surfaces.get(&target) else {
    return;
  };
  let resource = surface.resource.clone();
  state.input.keyboard_focus = Some(target.clone());
  state.input.keyboard_entered = Some(target.clone());
  let serial = state.serial();
  let keys = state
    .input
    .pressed_keys
    .iter()
    .flat_map(|key| key.to_ne_bytes())
    .collect::<Vec<_>>();
  for keyboard in keyboards_for(state, &target) {
    keyboard.enter(serial, &resource, keys.clone());
  }
  send_modifiers(state, &target);
}

fn set_pointer_focus(state: &mut CompositorState, target: Option<ObjectId>) {
  if target
    .as_ref()
    .is_some_and(|object| !pointer_allowed(state, object))
  {
    return;
  }
  if state.input.pointer_focus == target {
    return;
  }
  state.input.cursor_set = false;
  let old = state.input.pointer_focus.take();
  if let Some(old) = old
    && let Some(resource) = state
      .surfaces
      .get(&old)
      .map(|surface| surface.resource.clone())
  {
    let serial = state.serial();
    for pointer in pointers_for(state, &old) {
      pointer.leave(serial, &resource);
      pointer_frame(state, &pointer);
    }
  }
  let Some(target) = target else {
    return;
  };
  let Some(surface) = state.surfaces.get(&target) else {
    return;
  };
  let resource = surface.resource.clone();
  let Some((x, y)) = local_position(state, &target) else {
    return;
  };
  state.input.pointer_focus = Some(target.clone());
  let serial = state.serial();
  state.input.pointer_serial = serial;
  for pointer in pointers_for(state, &target) {
    pointer.enter(serial, &resource, x, y);
    pointer_frame(state, &pointer);
  }
  crate::pointer_protocols::sync(state);
}

fn send_modifiers(state: &mut CompositorState, target: &ObjectId) {
  let serial = state.serial();
  let modifiers = state.input.modifiers;
  for keyboard in keyboards_for(state, target) {
    keyboard.modifiers(
      serial,
      modifiers.depressed,
      modifiers.latched,
      modifiers.locked,
      modifiers.group,
    );
  }
}

fn keyboards_for(
  state: &CompositorState,
  object: &ObjectId,
) -> Vec<WlKeyboard> {
  let Some(client) = state.surfaces.get(object).map(|surface| &surface.client)
  else {
    return Vec::new();
  };
  state
    .input
    .keyboards
    .values()
    .filter(|keyboard| {
      keyboard.client().map(|client| client.id()).as_ref() == Some(client)
    })
    .cloned()
    .collect()
}

fn pointers_for(state: &CompositorState, object: &ObjectId) -> Vec<WlPointer> {
  let Some(client) = state.surfaces.get(object).map(|surface| &surface.client)
  else {
    return Vec::new();
  };
  state
    .input
    .pointers
    .values()
    .filter(|pointer| {
      pointer.client().map(|client| client.id()).as_ref() == Some(client)
    })
    .cloned()
    .collect()
}

/// Returns whether a surface with this role may take keyboard focus while
/// the session is unlocked.
fn role_accepts_keyboard(role: &Role) -> bool {
  match role {
    Role::Xdg { kind: Some(_), .. } | Role::Subsurface { .. } => true,
    Role::Layer(layer) => layer.accepts_keyboard(),
    Role::Xwayland(role) => role.accepts_keyboard(),
    _ => false,
  }
}

/// Whether a surface takes pointer input: one that may take the keyboard,
/// and also an unmanaged X window that may not, such as a menu.
fn pointer_allowed(state: &CompositorState, object: &ObjectId) -> bool {
  input_allowed(state, object)
    || (state.idle.lock_state() == LockState::Unlocked
      && state.surfaces.get(object).is_some_and(|surface| {
        match &surface.role {
          Role::Xwayland(role) => role.accepts_pointer(),
          // Every layer surface takes the pointer where its input region
          // is, whatever its keyboard interactivity, as in wlroots: a
          // panel or wallpaper without the keyboard still gets clicks.
          Role::Layer(_) => true,
          _ => false,
        }
      }))
}

fn input_allowed(state: &CompositorState, object: &ObjectId) -> bool {
  let Some(surface) = state.surfaces.get(object) else {
    return false;
  };
  match state.idle.lock_state() {
    LockState::Unlocked => role_accepts_keyboard(&surface.role),
    LockState::Locked => matches!(surface.role, Role::SessionLock { .. }),
    LockState::Starting | LockState::Pending | LockState::Failed => false,
  }
}

/// What is under a layout point.
enum Hit {
  /// A surface, which takes the input.
  Surface(ObjectId),
  /// The server-side frame of a window (`decorator.rs`).
  Frame(WindowId),
}

/// What is under layout point (`x`, `y`): among the surfaces drawn on the
/// output there, else on the first output, the topmost whose input region
/// contains it, or the frame of a toplevel, which is just below the
/// toplevel's own surface.
fn hit_at(state: &CompositorState, x: f64, y: f64) -> Option<Hit> {
  let output = crate::surface_outputs::output_at(state, x, y)
    .unwrap_or_else(|| state.primary().id.clone());
  state
    .visible_surfaces_on(&output)
    .into_iter()
    .rev()
    .filter(|snapshot| {
      !matches!(
        snapshot.role,
        crate::SurfaceRole::Cursor | crate::SurfaceRole::DragIcon
      )
    })
    .find_map(|snapshot| {
      let object = state.surface_ids.get(&snapshot.id)?;
      if crate::data_device::in_drag_icon(state, object) {
        return None;
      }
      let surface = state.surfaces.get(object)?;
      if contains(snapshot.geometry, x, y)
        && crate::region::contains(
          state,
          surface,
          x - f64::from(snapshot.geometry.x),
          y - f64::from(snapshot.geometry.y),
        )
      {
        return Some(Hit::Surface(object.clone()));
      }
      if snapshot.role != crate::SurfaceRole::Toplevel {
        return None;
      }
      // The frame is where the window is drawn.
      let (dx, dy) = snapshot.shift;
      crate::decorator::frame_at(
        state,
        object,
        x - f64::from(dx),
        y - f64::from(dy),
      )
      .map(Hit::Frame)
    })
}

/// The surface under layout point (`x`, `y`), unless a frame is above it.
fn surface_at(state: &CompositorState, x: f64, y: f64) -> Option<ObjectId> {
  match hit_at(state, x, y)? {
    Hit::Surface(object) => Some(object),
    Hit::Frame(_) => None,
  }
}

fn contains(rect: Rect, x: f64, y: f64) -> bool {
  x >= f64::from(rect.x)
    && y >= f64::from(rect.y)
    && x < f64::from(rect.x) + f64::from(rect.width)
    && y < f64::from(rect.y) + f64::from(rect.height)
}

/// The pointer's position on `object`'s surface, from the top left of
/// where it is drawn, in its client's units: logical pixels, or X pixels
/// for an X window (crate::xwayland::scale).
pub(crate) fn local_position(
  state: &CompositorState,
  object: &ObjectId,
) -> Option<(f64, f64)> {
  let geometry = crate::straddle::drawn_rect(state, object)?;
  Some(crate::xwayland::scale::point_for(
    state,
    object,
    (
      state.input.pointer_x - f64::from(geometry.x),
      state.input.pointer_y - f64::from(geometry.y),
    ),
  ))
}

/// The surface of `window`'s toplevel, once it is mapped with a buffer.
pub(crate) fn object_for_window(
  state: &CompositorState,
  window: WindowId,
) -> Option<ObjectId> {
  if state
    .core
    .window_info(window)
    .is_ok_and(|info| info.presence != shingle_core::WindowPresence::Mapped)
  {
    return None;
  }
  state.surfaces.iter().find_map(|(object, surface)| {
    let matches = surface.role.toplevel().is_some_and(|toplevel| {
      toplevel.window() == Some(window) && surface.buffer.is_some()
    });
    matches.then_some(object.clone())
  })
}

pub(crate) fn window_for_object(
  state: &CompositorState,
  object: &ObjectId,
) -> Option<WindowId> {
  let surface = state.surfaces.get(object)?;
  if let Some(toplevel) = surface.role.toplevel() {
    return toplevel.window();
  }
  match &surface.role {
    Role::Xdg {
      kind: Some(XdgKind::Popup(popup)),
      ..
    } => window_for_object(state, &popup.parent),
    Role::Subsurface { parent, .. } => window_for_object(state, parent),
    _ => None,
  }
}

pub(crate) fn window_at(
  state: &CompositorState,
  x: f64,
  y: f64,
) -> Option<WindowId> {
  match hit_at(state, x, y)? {
    Hit::Surface(object) => window_for_object(state, &object),
    Hit::Frame(window) => Some(window),
  }
}

pub(crate) fn focused_window(state: &CompositorState) -> Option<WindowId> {
  if state.show_desktop {
    return None;
  }
  if let Some(object) = &state.input.keyboard_focus {
    return window_for_object(state, object);
  }
  let workspace = state.core.current_workspace(&state.active_output).ok()?;
  state
    .core
    .tree(&state.active_output, workspace)
    .ok()?
    .focused()
}

fn pointer_frame(state: &CompositorState, pointer: &WlPointer) {
  if state.input.pointer_batch_depth == 0 && pointer.version() >= 5 {
    pointer.frame();
  }
}

/// Sets the backend's time for the seat input that follows, or clears it.
pub(crate) fn set_event_time(
  state: &mut CompositorState,
  time: Option<Duration>,
) {
  state.input.event_time = time;
}

/// Returns the `CLOCK_MONOTONIC` time of the input being handled: the
/// backend's event time if one is set, otherwise now.
pub(crate) fn event_time(state: &CompositorState) -> Duration {
  state
    .input
    .event_time
    .unwrap_or_else(crate::clock::monotonic_now)
}

/// Returns the millisecond timestamp for an input event. A virtual
/// pointer's own request time wins over the seat's event time.
pub(crate) fn timestamp(state: &CompositorState) -> u32 {
  state
    .input
    .pointer_event_time
    .unwrap_or_else(|| crate::clock::millis(event_time(state)))
}

/// Returns the microsecond timestamp for relative pointer motion.
pub(crate) fn timestamp_usec(state: &CompositorState) -> u64 {
  match state.input.pointer_event_time {
    Some(millis) => u64::from(millis) * 1000,
    None => event_time(state).as_micros() as u64,
  }
}

pub(crate) fn activity(state: &mut CompositorState) {
  let commands = state.idle.activity(state.now());
  state.process_idle_commands(commands);
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::input_device::tests::test_state;

  #[test]
  fn aspect_resize_from_the_left_and_top_keeps_the_far_edges() {
    let mut state = test_state();
    let output = state.active_output.clone();
    let window = state
      .core
      .attach_window(&output, Default::default())
      .unwrap();
    let original = Rect::new(100, 100, 200, 100);
    state.core.set_floating(window, Some(original)).unwrap();
    state.resize.min_width = 150;
    state.resize.min_height = 75;
    let floating = |state: &CompositorState| {
      state
        .core
        .window_info(window)
        .unwrap()
        .state
        .floating
        .unwrap()
    };

    // Dragging the left edge 100 px right hits the minimum width.
    let left = Some(Direction::Left);
    assert!(
      resize_floating_from(&mut state, window, left, None, original, 100, 0)
        .unwrap()
    );
    let geometry = floating(&state);
    assert_eq!((geometry.width, geometry.height), (150, 75));
    assert_eq!(geometry.x + geometry.width as i32, 300, "{geometry:?}");

    // Dragging the top edge 60 px down hits the minimum height.
    let up = Some(Direction::Up);
    resize_floating_from(&mut state, window, None, up, original, 0, 60)
      .unwrap();
    let geometry = floating(&state);
    assert_eq!((geometry.width, geometry.height), (150, 75));
    assert_eq!(geometry.y + geometry.height as i32, 200, "{geometry:?}");
  }

  #[test]
  fn timestamps_default_to_the_monotonic_clock() {
    let state = test_state();
    let before = crate::clock::monotonic_now();
    let usec = timestamp_usec(&state);
    let after = crate::clock::monotonic_now();
    assert!(before.as_micros() as u64 <= usec);
    assert!(usec <= after.as_micros() as u64);
    let millis = timestamp(&state);
    assert!(millis >= crate::clock::millis(before));
  }

  #[test]
  fn backend_event_time_is_used_until_cleared() {
    let mut state = test_state();
    set_event_time(&mut state, Some(Duration::from_micros(123_456_789)));
    assert_eq!(timestamp(&state), 123_456);
    assert_eq!(timestamp_usec(&state), 123_456_789);
    set_event_time(&mut state, None);
    assert_ne!(timestamp_usec(&state), 123_456_789);
  }

  /// A `us,de` keymap as `include` statements, as a hand-written keymap file
  /// (`xkb_file`) may give it.
  const US_DE: &str = r#"xkb_keymap {
  xkb_keycodes { include "evdev+aliases(qwerty)" };
  xkb_types { include "complete" };
  xkb_compatibility { include "complete" };
  xkb_symbols { include "pc+us+de:2+inet(evdev)" };
};"#;

  /// Compiles a keymap a client received with no XKB data at all, as a
  /// client without the compositor's XKB files would, and returns its
  /// layout names.
  fn compiled_layouts(keymap: &str) -> Vec<String> {
    use xkbcommon::xkb;
    assert!(
      !keymap.contains("include"),
      "the keymap is not compiled:\n{keymap}"
    );
    let context = xkb::Context::new(
      xkb::CONTEXT_NO_DEFAULT_INCLUDES | xkb::CONTEXT_NO_ENVIRONMENT_NAMES,
    );
    let keymap = xkb::Keymap::new_from_string(
      &context,
      keymap.to_owned(),
      xkb::KEYMAP_FORMAT_TEXT_V1,
      xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
    .expect("the keymap compiles without XKB data");
    (0..keymap.num_layouts())
      .map(|index| keymap.layout_get_name(index).to_owned())
      .collect()
  }

  fn us_de() -> Vec<String> {
    vec!["English (US)".to_owned(), "German".to_owned()]
  }

  #[test]
  fn scrolls_report_their_source_and_touchpad_scrolls_stop() {
    use wayland_client::{
      WEnum,
      protocol::{wl_pointer, wl_seat::WlSeat},
    };
    let (mut compositor, path) = crate::tests::test_compositor();
    let device = compositor.add_input_device(crate::InputDeviceInfo {
      name: "test pointer".into(),
      vendor: None,
      product: None,
      kind: crate::InputDeviceKind::Pointer,
    });
    let mut client =
      crate::test_client::TestClient::connect(&mut compositor, &path);
    let seat = client.bind::<WlSeat>(8);
    let _pointer = seat.get_pointer(&client.handle, ());
    let toplevel = client.toplevel(&mut compositor, "scrolled");
    client.attach_buffer(&mut compositor, &toplevel.surface, 64, 64);
    compositor.pointer_motion(device, 10.0, 10.0);
    client.roundtrip(&mut compositor);
    let scroll = |compositor: &mut crate::Compositor,
                  client: &mut crate::test_client::TestClient,
                  axis: Axis| {
      client.events.pointer.clear();
      compositor.pointer_axis_detailed(device, axis);
      client.roundtrip(compositor);
      let sources = client
        .events
        .pointer
        .iter()
        .filter_map(|event| match event {
          wl_pointer::Event::AxisSource {
            axis_source: WEnum::Value(source),
          } => Some(*source),
          _ => None,
        })
        .collect::<Vec<_>>();
      let stops = client
        .events
        .pointer
        .iter()
        .filter_map(|event| match event {
          wl_pointer::Event::AxisStop {
            axis: WEnum::Value(axis),
            ..
          } => Some(*axis),
          _ => None,
        })
        .collect::<Vec<_>>();
      (sources, stops)
    };

    let wheel = Axis {
      vertical: 10.0,
      vertical_steps: 1,
      ..Axis::default()
    };
    assert_eq!(
      scroll(&mut compositor, &mut client, wheel),
      (vec![wl_pointer::AxisSource::Wheel], vec![])
    );
    let finger = Axis {
      vertical: 3.0,
      source: AxisSource::Finger,
      ..Axis::default()
    };
    assert_eq!(
      scroll(&mut compositor, &mut client, finger),
      (vec![wl_pointer::AxisSource::Finger], vec![])
    );
    let lifted = Axis {
      source: AxisSource::Finger,
      vertical_stop: true,
      ..Axis::default()
    };
    assert_eq!(
      scroll(&mut compositor, &mut client, lifted),
      (
        vec![wl_pointer::AxisSource::Finger],
        vec![wl_pointer::Axis::VerticalScroll]
      )
    );
  }

  #[test]
  fn natural_scroll_is_left_to_devices_that_apply_it() {
    use wayland_client::protocol::{wl_pointer, wl_seat::WlSeat};
    let (mut compositor, path) = crate::tests::test_compositor();
    let device = compositor.add_input_device(crate::InputDeviceInfo {
      name: "test pointer".into(),
      vendor: None,
      product: None,
      kind: crate::InputDeviceKind::Pointer,
    });
    let mut client =
      crate::test_client::TestClient::connect(&mut compositor, &path);
    let seat = client.bind::<WlSeat>(8);
    let _pointer = seat.get_pointer(&client.handle, ());
    let toplevel = client.toplevel(&mut compositor, "scrolled");
    client.attach_buffer(&mut compositor, &toplevel.surface, 64, 64);
    compositor.pointer_motion(device, 10.0, 10.0);
    client.roundtrip(&mut compositor);
    set_scroll(&mut compositor.state, 1.0, true);
    let mut vertical = |compositor: &mut crate::Compositor| {
      client.events.pointer.clear();
      compositor.pointer_axis_detailed(
        device,
        Axis {
          vertical: 15.0,
          vertical_steps: 1,
          ..Axis::default()
        },
      );
      client.roundtrip(compositor);
      client
        .events
        .pointer
        .iter()
        .find_map(|event| match event {
          wl_pointer::Event::Axis { value, .. } => Some(*value),
          _ => None,
        })
        .expect("an axis event")
    };
    assert_eq!(vertical(&mut compositor), -15.0);
    compositor.set_device_natural_scroll(true);
    assert_eq!(vertical(&mut compositor), 15.0);
    // A reload keeps the backend's choice.
    set_scroll(&mut compositor.state, 1.0, true);
    assert_eq!(vertical(&mut compositor), 15.0);
  }

  #[test]
  fn touch_cancel_ends_every_point_of_the_client() {
    use wayland_client::protocol::{wl_seat::WlSeat, wl_touch};
    let (mut compositor, path) = crate::tests::test_compositor();
    let device = compositor.add_input_device(crate::InputDeviceInfo {
      name: "test touch".into(),
      vendor: None,
      product: None,
      kind: crate::InputDeviceKind::Touch,
    });
    let mut client =
      crate::test_client::TestClient::connect(&mut compositor, &path);
    let seat = client.bind::<WlSeat>(7);
    let _touch = seat.get_touch(&client.handle, ());
    let toplevel = client.toplevel(&mut compositor, "touched");
    client.attach_buffer(&mut compositor, &toplevel.surface, 64, 64);
    compositor.touch_down(device, 1, 10.0, 10.0);
    compositor.touch_down(device, 2, 20.0, 20.0);
    // wl_touch.cancel ends the client's whole sequence, both points.
    compositor.touch_cancel(device, 1);
    client.roundtrip(&mut compositor);
    client.events.touch.clear();

    // So point 2 is up for the client: lifting it sends nothing, and a new
    // touch with its ID starts a new point.
    compositor.touch_up(device, 2);
    client.roundtrip(&mut compositor);
    assert!(
      client
        .events
        .touch
        .iter()
        .all(|event| matches!(event, wl_touch::Event::Frame)),
      "{:?}",
      client.events.touch
    );
    compositor.touch_down(device, 2, 30.0, 30.0);
    client.roundtrip(&mut compositor);
    assert!(
      client
        .events
        .touch
        .iter()
        .any(|event| matches!(event, wl_touch::Event::Down { id: 2, .. })),
      "{:?}",
      client.events.touch
    );
  }

  #[test]
  fn wl_keyboard_receives_compiled_keymaps() {
    use wayland_client::protocol::wl_seat::WlSeat;
    let (mut compositor, path) = crate::tests::test_compositor();
    let mut client =
      crate::test_client::TestClient::connect(&mut compositor, &path);
    let seat = client.bind::<WlSeat>(7);
    let _keyboard = seat.get_keyboard(&client.handle, ());
    client.roundtrip(&mut compositor);
    assert_eq!(client.events.keymaps.len(), 1);
    assert_eq!(
      compiled_layouts(&client.events.keymaps[0]),
      vec!["English (US)".to_owned()]
    );

    // A live config reload sends the new keymap to bound keyboards.
    compositor.set_keymap(US_DE).unwrap();
    client.roundtrip(&mut compositor);
    assert_eq!(client.events.keymaps.len(), 2);
    assert_eq!(compiled_layouts(&client.events.keymaps[1]), us_de());
  }

  #[test]
  fn virtual_keyboard_keymaps_reach_clients_compiled() {
    use wayland_client::protocol::wl_seat::WlSeat;
    use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::
      zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;
    let (mut compositor, path) = crate::tests::test_compositor();
    let mut client =
      crate::test_client::TestClient::connect(&mut compositor, &path);
    let seat = client.bind::<WlSeat>(7);
    let _keyboard = seat.get_keyboard(&client.handle, ());
    let manager = client.bind::<ZwpVirtualKeyboardManagerV1>(1);
    let virtual_keyboard =
      manager.create_virtual_keyboard(&seat, &client.handle, ());
    let fd = memfd_create("shingle-test-keymap", MemfdFlags::CLOEXEC).unwrap();
    rustix::io::pwrite(&fd, US_DE.as_bytes(), 0).unwrap();
    virtual_keyboard.keymap(1, fd.as_fd(), US_DE.len() as u32);
    client.roundtrip(&mut compositor);
    let keymap = client.events.keymaps.last().expect("a keymap was sent");
    assert_eq!(compiled_layouts(keymap), us_de());
  }

  #[test]
  fn input_method_keyboard_grabs_receive_compiled_keymaps() {
    use wayland_client::protocol::wl_seat::WlSeat;
    use wayland_protocols_misc::zwp_input_method_v2::client::
      zwp_input_method_manager_v2::ZwpInputMethodManagerV2;
    let (mut compositor, path) = crate::tests::test_compositor();
    let mut client =
      crate::test_client::TestClient::connect(&mut compositor, &path);
    let seat = client.bind::<WlSeat>(7);
    let manager = client.bind::<ZwpInputMethodManagerV2>(1);
    let input_method = manager.get_input_method(&seat, &client.handle, ());
    let _grab = input_method.grab_keyboard(&client.handle, ());
    client.roundtrip(&mut compositor);
    assert_eq!(client.events.grab_keymaps.len(), 1);
    assert_eq!(
      compiled_layouts(&client.events.grab_keymaps[0]),
      vec!["English (US)".to_owned()]
    );

    compositor.set_keymap(US_DE).unwrap();
    client.roundtrip(&mut compositor);
    assert_eq!(client.events.grab_keymaps.len(), 2);
    assert_eq!(compiled_layouts(&client.events.grab_keymaps[1]), us_de());
  }

  #[test]
  fn virtual_pointer_request_time_wins_over_backend_time() {
    let mut state = test_state();
    set_event_time(&mut state, Some(Duration::from_millis(5_000)));
    pointer_event_time(&mut state, 42);
    assert_eq!(timestamp(&state), 42);
    assert_eq!(timestamp_usec(&state), 42_000);
    end_pointer_batch(&mut state);
    assert_eq!(timestamp(&state), 5_000);
  }
}

#[cfg(test)]
mod held_key_tests;
#[cfg(test)]
mod implicit_grab_tests;
#[cfg(test)]
mod popup_focus_tests;
#[cfg(test)]
mod subsurface_tests;
