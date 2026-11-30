//! The window: winit input into [`App`], and [`crate::ui`] drawn with
//! Gloomy.

use std::{
  cell::RefCell,
  rc::Rc,
  time::{Duration, Instant},
};

use anyhow::Result;
use gloomy_app::GloomyApp;
use gloomy_core::{
  InteractionState, Vec2, Widget, compute_layout, render_ui, text::TextRenderer,
};
use shingle_config::Modifier;
use winit::{
  event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta},
  keyboard::{Key, ModifiersState, NamedKey},
  platform::scancode::PhysicalKeyExtScancode,
};

use crate::{
  app::{App, KeyInput, Named, TITLE},
  hit::{self, Area},
  icons, ui,
};

/// How often the view is rebuilt without input, for countdowns and the
/// status line.
const REFRESH: Duration = Duration::from_millis(200);

struct Window {
  app: App,
  ui: Widget,
  interaction: InteractionState,
  pointer: (f32, f32),
  dirty: bool,
  built: Option<Instant>,
  /// The scale the icons were rasterized for, if they were.
  icons: Option<f32>,
  /// The scroll the icons were placed for.
  placed_scroll: f32,
}

/// Opens the window and runs until it is closed.
pub fn run(app: App) -> Result<()> {
  let state = Rc::new(RefCell::new(Window {
    app,
    ui: Widget::container(),
    interaction: InteractionState::default(),
    pointer: (0.0, 0.0),
    dirty: true,
    built: None,
    icons: None,
    placed_scroll: 0.0,
  }));
  let cursor = state.clone();
  let mouse = state.clone();
  let keyboard = state.clone();
  let modifiers = state.clone();
  let scroll = state.clone();
  let draw = state;
  GloomyApp::new()
    .with_title(TITLE)
    .with_size(1100, 780)
    .on_cursor_move(move |window, x, y| {
      let mut state = cursor.borrow_mut();
      state.pointer = (x, y);
      state.app.pointer_moved(x, y);
      state.dirty = true;
      window.window.request_redraw();
    })
    .on_mouse_input(move |window, element, button| {
      if button != MouseButton::Left {
        return;
      }
      let mut state = mouse.borrow_mut();
      let (x, y) = state.pointer;
      match element {
        ElementState::Pressed => state.app.pointer_pressed(x, y),
        ElementState::Released => state.app.pointer_released(x, y),
      }
      state.dirty = true;
      window.window.request_redraw();
    })
    .on_keyboard_input(move |window, event| {
      let mut state = keyboard.borrow_mut();
      state.app.key(&key_input(&event));
      state.dirty = true;
      window.window.request_redraw();
    })
    .on_modifiers_changed(move |_window, changed| {
      let mut state = modifiers.borrow_mut();
      state.app.modifiers = held(changed.state());
    })
    .on_scroll(move |window, delta, _phase| {
      let dy = match delta {
        MouseScrollDelta::LineDelta(_, y) => y * 48.0,
        MouseScrollDelta::PixelDelta(position) => position.y as f32,
      };
      let mut state = scroll.borrow_mut();
      state.app.scrolled(dy);
      state.dirty = true;
      window.window.request_redraw();
    })
    .on_draw(move |window, context| {
      let mut state = draw.borrow_mut();
      let state = &mut *state;
      // The scale Gloomy draws at, which follows ScaleFactorChanged
      // through the resize that comes with it.
      let scale = window.renderer.scale_factor;
      if state.icons != Some(scale) {
        // Rasterized again at the new size, so that they stay sharp.
        let textures = icons::textures(context.device, context.queue, scale);
        icons::register(&mut window.renderer, textures);
        state.icons = Some(scale);
        state.dirty = true;
        state
          .app
          .emit(serde_json::json!({"event": "scale", "scale": scale}));
      }
      let now = Instant::now();
      state.app.tick(now);
      let size = window.renderer.size();
      let stale = state.built.is_none_or(|built| now - built >= REFRESH);
      // Icons are placed for one scroll; another needs a new layout.
      let moved = state.placed_scroll != state.app.scroll;
      if state.dirty || stale || moved || state.app.animating(now) {
        let measure: &TextRenderer = window.renderer.text();
        state.ui = ui::build(&state.app, size.x, size.y, measure);
        compute_layout(&mut state.ui, 0.0, 0.0, size.x, size.y);
        let area = Area {
          x: 0.0,
          y: 0.0,
          width: size.x,
          height: size.y,
        };
        let layout = hit::collect(&state.ui, state.app.scroll, area);
        if state.app.laid_out(layout) {
          let layout = hit::collect(&state.ui, state.app.scroll, area);
          state.app.laid_out(layout);
        }
        ui::scale::place_icons(&mut state.ui, state.app.scroll, scale);
        state.placed_scroll = state.app.scroll;
        let (x, y) = state.pointer;
        state.app.hover =
          state.app.layout.hit(x, y).map(|hit| hit.action.clone());
        state.dirty = false;
        state.built = Some(now);
      }
      state.interaction.scroll_offsets.insert(
        ui::kit::CONTENT.to_owned(),
        Vec2::new(0.0, state.app.scroll),
      );
      render_ui(
        &state.ui,
        &mut window.renderer,
        context.device,
        context.queue,
        Some(&state.interaction),
        None,
      );
    })
    .run()
}

/// The modifiers winit reports as Shingle names them.
fn held(state: ModifiersState) -> Vec<Modifier> {
  let mut held = Vec::new();
  if state.super_key() {
    held.push(Modifier::Super);
  }
  if state.control_key() {
    held.push(Modifier::Control);
  }
  if state.alt_key() {
    held.push(Modifier::Alt);
  }
  if state.shift_key() {
    held.push(Modifier::Shift);
  }
  held
}

/// A winit key event as WCM handles it: the evdev code for the
/// recorder, the named key and the text.
fn key_input(event: &KeyEvent) -> KeyInput {
  let named = match &event.logical_key {
    Key::Named(NamedKey::Escape) => Named::Escape,
    Key::Named(NamedKey::Enter) => Named::Enter,
    Key::Named(NamedKey::Tab) => Named::Tab,
    Key::Named(NamedKey::Backspace) => Named::Backspace,
    Key::Named(NamedKey::Delete) => Named::Delete,
    Key::Named(NamedKey::ArrowLeft) => Named::Left,
    Key::Named(NamedKey::ArrowRight) => Named::Right,
    Key::Named(NamedKey::ArrowUp) => Named::Up,
    Key::Named(NamedKey::ArrowDown) => Named::Down,
    Key::Named(NamedKey::Home) => Named::Home,
    Key::Named(NamedKey::End) => Named::End,
    Key::Named(NamedKey::PageUp) => Named::PageUp,
    Key::Named(NamedKey::PageDown) => Named::PageDown,
    _ => Named::Other,
  };
  let text = match &event.logical_key {
    Key::Character(text) => Some(text.to_string()),
    Key::Named(NamedKey::Space) => Some(" ".to_owned()),
    _ => None,
  };
  KeyInput {
    code: event.physical_key.to_scancode(),
    named,
    text,
    pressed: event.state == ElementState::Pressed,
  }
}
