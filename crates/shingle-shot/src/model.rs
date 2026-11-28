//! What the keys and the pointer do: choosing the region, then the
//! annotations, without Wayland, so that it is unit-tested
//! (docs/design/screenshot.md, sections 3 and 4).

use serde_json::{Value, json};
use shingle_config::{ScreenshotAction, ScreenshotConfig, ScreenshotTool};

use crate::{
  annotation::{Annotation, Colour, Document, Measure, Shape},
  geometry::{Handle, Point, Rect, Scale},
  toolbar::{Button, Mode, ModeBar, Toolbar},
};

/// How far the pointer moves before a press becomes a drag, in logical
/// pixels.
const DRAG_THRESHOLD: f32 = 3.0;
/// How far an annotation's bounds, which include a margin around its
/// stroke, may reach past a new region that still contains it.
const CONTAIN_SLACK: i32 = 4;
/// How near a handle or a stroke the pointer must be, in logical pixels.
const REACH: f32 = 6.0;
/// The stroke widths the width keys step through, in logical pixels.
pub const WIDTHS: [f32; 10] =
  [1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0, 24.0, 32.0];
/// The widths the toolbar's width button cycles through.
pub const BUTTON_WIDTHS: [f32; 3] = [2.0, 4.0, 8.0];

/// One output as the tool shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
  /// Its `wl_output` name, if known.
  pub name: Option<String>,
  /// Its capture's size in physical pixels.
  pub size: (u32, u32),
  /// Its logical-to-physical mapping.
  pub scale: Scale,
}

impl Output {
  /// All of it, in its physical pixels.
  pub fn bounds(&self) -> Rect {
    Rect::new(0, 0, self.size.0 as i32, self.size.1 as i32)
  }
}

/// A window the pointer can pick, in an output's physical pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
  /// Which output, by index.
  pub output: usize,
  /// Its rectangle, frame included, cut to the output.
  pub rect: Rect,
  /// Its title, for the trace.
  pub title: String,
}

/// A key, as the tool tells them apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
  /// Escape.
  Escape,
  /// Return or keypad Enter.
  Enter,
  /// Backspace.
  Backspace,
  /// Delete.
  Delete,
  /// The arrow keys.
  Left,
  /// Right.
  Right,
  /// Up.
  Up,
  /// Down.
  Down,
  /// The space bar, without text editing.
  Space,
  /// A character typed with Ctrl or Alt held, lower case.
  Char(char),
  /// Typed text.
  Text(String),
}

/// The modifiers held with a key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
  /// Either Control.
  pub ctrl: bool,
  /// Either Shift.
  pub shift: bool,
  /// Either Alt.
  pub alt: bool,
}

/// What finishing does with the image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finish {
  /// Copies it.
  Copy,
  /// Saves it.
  Save,
  /// Both.
  Both,
}

impl Finish {
  /// Whether it copies.
  pub fn copies(self) -> bool {
    matches!(self, Self::Copy | Self::Both)
  }

  /// Whether it saves.
  pub fn saves(self) -> bool {
    matches!(self, Self::Save | Self::Both)
  }
}

impl From<ScreenshotAction> for Finish {
  fn from(action: ScreenshotAction) -> Self {
    match action {
      ScreenshotAction::Both => Self::Both,
      ScreenshotAction::Copy => Self::Copy,
      ScreenshotAction::Save => Self::Save,
    }
  }
}

/// What an input asks of the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
  /// Nothing changed.
  None,
  /// The scene changed.
  Redraw,
  /// The image is done: copy or save it and close.
  Finish(Finish),
  /// Close without an image.
  Cancel,
}

/// The cursor the pointer should show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
  /// A crosshair, for choosing and drawing.
  Crosshair,
  /// The arrow, over the toolbar.
  Default,
  /// Over an annotation the move tool can drag.
  Move,
  /// Over a handle.
  Resize(Handle),
  /// The text tool.
  Text,
}

/// A label being typed.
#[derive(Clone, Debug, PartialEq)]
pub struct TextEdit {
  /// Its pill's top left corner.
  pub at: Point,
  /// What is typed so far.
  pub text: String,
  /// Its font size in pixels.
  pub size: f32,
  /// Its colour.
  pub colour: Colour,
}

impl TextEdit {
  /// The label as an annotation.
  pub fn annotation(&self) -> Annotation {
    Annotation {
      shape: Shape::Text {
        text: self.text.clone(),
        at: self.at,
        size: self.size,
      },
      colour: self.colour,
      width: 1.0,
    }
  }
}

/// A press being dragged.
#[derive(Clone, Debug, PartialEq)]
enum Drag {
  /// Choosing a new region on `output` from `start`.
  Region {
    output: usize,
    start: Point,
    moved: bool,
  },
  /// Moving one of the region's handles.
  RegionHandle(Handle),
  /// Drawing [`Model::drawing`].
  Draw,
  /// Moving annotation `index` from where the press was.
  Move {
    index: usize,
    last: Point,
    before: Vec<Annotation>,
  },
  /// Resizing annotation `index` by a handle of its bounds `from`.
  Resize {
    index: usize,
    handle: Handle,
    from: Rect,
    original: Annotation,
    before: Vec<Annotation>,
  },
}

/// The tool's state.
pub struct Model {
  /// The outputs, as captured.
  pub outputs: Vec<Output>,
  /// The windows the pointer can pick, topmost first.
  pub windows: Vec<Window>,
  /// The output and physical point the pointer is at.
  pub pointer: Option<(usize, Point)>,
  /// The chosen region and its output, once there is one.
  pub selection: Option<(usize, Rect)>,
  /// The annotations.
  pub document: Document,
  /// The annotation that the move tool, Delete and the arrow keys act on.
  pub selected: Option<usize>,
  /// The shape being drawn.
  pub drawing: Option<Annotation>,
  /// The label being typed.
  pub editing: Option<TextEdit>,
  /// The tool.
  pub tool: ScreenshotTool,
  /// The colour presets.
  pub colours: Vec<Colour>,
  /// The chosen preset.
  pub colour: usize,
  /// The stroke width in logical pixels.
  pub width: f32,
  /// What Enter does.
  pub action: Finish,
  /// What the trace last reported, so that only changes are traced.
  pub status: String,
  /// What a click chooses while choosing.
  pub mode: Mode,
  /// The region before a mode button went back to choosing, which Esc
  /// restores.
  pub previous: Option<(usize, Rect)>,
  /// The output the annotations are on, kept while choosing again.
  annotated: Option<usize>,
  drag: Option<Drag>,
  measure: Box<dyn Measure>,
}

/// The font size of labels for a stroke width, in logical pixels.
pub fn text_size(width: f32) -> f32 {
  14.0 + 2.0 * width
}

impl Model {
  /// The tool on `outputs`, configured by `config`, with `measure` for
  /// labels.
  pub fn new(
    outputs: Vec<Output>,
    config: &ScreenshotConfig,
    measure: Box<dyn Measure>,
  ) -> Self {
    Self {
      outputs,
      windows: Vec::new(),
      pointer: None,
      selection: None,
      document: Document::default(),
      selected: None,
      drawing: None,
      editing: None,
      tool: config.tool,
      colours: config
        .colors
        .iter()
        .copied()
        .map(Colour::from_unit)
        .collect(),
      colour: 0,
      width: config.width as f32,
      action: config.action.into(),
      status: String::new(),
      mode: Mode::Region,
      previous: None,
      annotated: None,
      drag: None,
      measure,
    }
  }

  /// The text measure.
  pub fn measure(&self) -> &dyn Measure {
    self.measure.as_ref()
  }

  /// The chosen colour.
  pub fn current_colour(&self) -> Colour {
    self
      .colours
      .get(self.colour)
      .copied()
      .unwrap_or(Colour::WHITE)
  }

  /// Whether a region is chosen.
  pub fn annotating(&self) -> bool {
    self.selection.is_some()
  }

  /// The region shown on `output`: the chosen one, the one being
  /// dragged, or, while choosing, the window (window mode) or the output
  /// (screen mode) under the pointer.
  pub fn shown_region(&self, output: usize) -> Option<Rect> {
    if let Some(Drag::Region {
      output: from,
      start,
      moved: true,
    }) = &self.drag
    {
      return (*from == output)
        .then(|| self.region_to(*from, *start))
        .flatten();
    }
    if let Some((on, rect)) = self.selection {
      return (on == output).then_some(rect);
    }
    match self.mode {
      Mode::Region => None,
      Mode::Window => self
        .hovered_window()
        .filter(|window| window.output == output)
        .map(|window| window.rect),
      Mode::Screen => self
        .pointer
        .filter(|(on, point)| *on == output && !self.on_mode_bar(*on, *point))
        .and_then(|(on, _)| self.outputs.get(on))
        .map(Output::bounds),
    }
  }

  /// Whether the region shown is the one under the pointer, in window or
  /// screen mode, rather than chosen or dragged.
  pub fn hovering(&self) -> bool {
    self.selection.is_none()
      && !matches!(self.drag, Some(Drag::Region { moved: true, .. }))
      && self
        .pointer
        .is_some_and(|(on, _)| self.shown_region(on).is_some())
  }

  /// The mode bar while choosing, on the output under the pointer (else
  /// the first).
  pub fn mode_bar(&self) -> Option<(usize, ModeBar)> {
    if self.selection.is_some() {
      return None;
    }
    let output = self.pointer_output();
    let info = self.outputs.get(output)?;
    Some((output, ModeBar::layout(info.size, info.scale)))
  }

  /// Whether `point` on `output` is on the mode bar.
  fn on_mode_bar(&self, output: usize, point: Point) -> bool {
    self
      .mode_bar()
      .is_some_and(|(on, bar)| on == output && bar.rect.contains(point))
  }

  /// Switches the capture mode while choosing.
  pub fn set_mode(&mut self, mode: Mode) -> Effect {
    self.mode = mode;
    self.drag = None;
    Effect::Redraw
  }

  /// Whether a new region is being dragged.
  pub fn dragging_region(&self) -> bool {
    matches!(self.drag, Some(Drag::Region { moved: true, .. }))
  }

  /// The window under the pointer.
  pub fn hovered_window(&self) -> Option<&Window> {
    let (output, point) = self.pointer?;
    self.window_at(output, point)
  }

  fn window_at(&self, output: usize, point: Point) -> Option<&Window> {
    self
      .windows
      .iter()
      .find(|window| window.output == output && window.rect.contains(point))
  }

  /// The region from `start` to the pointer, cut to the output.
  fn region_to(&self, output: usize, start: Point) -> Option<Rect> {
    let (on, point) = self.pointer?;
    let bounds = self.outputs.get(output)?.bounds();
    let point = if on == output { point } else { start };
    let rect = Rect::from_corners(start, point).intersect(bounds);
    (!rect.is_empty()).then_some(rect)
  }

  /// The toolbar, on the region's output.
  pub fn toolbar(&self) -> Option<(usize, Toolbar)> {
    let (output, rect) = self.selection?;
    let info = self.outputs.get(output)?;
    Some((
      output,
      Toolbar::layout(rect, info.size, info.scale, self.colours.len()),
    ))
  }

  fn scale(&self, output: usize) -> Scale {
    self
      .outputs
      .get(output)
      .map_or(Scale { x: 1.0, y: 1.0 }, |output| output.scale)
  }

  /// A logical length in `output`'s physical pixels.
  fn length(&self, output: usize, logical: f32) -> f32 {
    self.scale(output).length(logical)
  }

  /// Chooses all of `output`.
  pub fn select_output(&mut self, output: usize) -> Effect {
    let Some(bounds) = self.outputs.get(output).map(Output::bounds) else {
      return Effect::None;
    };
    self.choose(output, bounds);
    Effect::Redraw
  }

  /// Makes `rect` on `output` the region. Annotations made on another
  /// output are dropped, as they cannot be on this one; on the same
  /// output those the new rectangle does not contain are dropped, as one
  /// undoable step (docs/design/screenshot.md, Decisions 11).
  fn choose(&mut self, output: usize, rect: Rect) {
    let on = self.selection.map(|(on, _)| on).or(self.annotated);
    if on.is_some_and(|on| on != output) {
      self.document = Document::default();
      self.selected = None;
    } else if !self.document.annotations().is_empty() {
      let measure = self.measure.as_ref();
      let keep = rect.inflate(CONTAIN_SLACK);
      self.document.change(|list| {
        list.retain(|annotation| {
          let bounds = annotation.bounds(measure);
          keep.intersect(bounds) == bounds
        })
      });
      self.selected = None;
    }
    self.selection = Some((output, rect));
    self.annotated = Some(output);
    self.previous = None;
    self.drag = None;
  }

  /// Leaves the region to choose again in `mode`, keeping it for Esc and
  /// the annotations for the new region.
  fn choose_again(&mut self, mode: Mode) -> Effect {
    self.previous = self.selection.take();
    self.drawing = None;
    self.editing = None;
    self.selected = None;
    self.mode = mode;
    self.drag = None;
    Effect::Redraw
  }

  /// The output the pointer is on, else the first.
  fn pointer_output(&self) -> usize {
    self.pointer.map_or(0, |(output, _)| output)
  }

  /// The pointer moved to `point` on `output`.
  pub fn pointer_motion(&mut self, output: usize, point: Point) -> Effect {
    let previous = self.pointer;
    self.pointer = Some((output, point));
    let Some(drag) = self.drag.clone() else {
      // Choosing shows the window under the pointer and the loupe.
      return if self.selection.is_none() && previous != self.pointer {
        Effect::Redraw
      } else {
        Effect::None
      };
    };
    match drag {
      Drag::Region {
        output: from,
        start,
        moved,
      } => {
        let far = output != from
          || start.distance(point) >= self.length(from, DRAG_THRESHOLD);
        // Only region mode drags; a window or the screen is clicked. With
        // a region the move tool drags a new one in any mode.
        let drags = self.mode == Mode::Region || self.selection.is_some();
        if !moved && far && drags {
          self.drag = Some(Drag::Region {
            output: from,
            start,
            moved: true,
          });
        }
      }
      Drag::RegionHandle(handle) => {
        if let Some((on, rect)) = self.selection
          && on == output
        {
          let bounds = self.outputs[on].bounds();
          let dragged = handle.drag(rect, point).intersect(bounds);
          if !dragged.is_empty() {
            self.selection = Some((on, dragged));
          }
        }
      }
      Drag::Draw => {
        if self.selection.is_some_and(|(on, _)| on == output) {
          self.extend_drawing(point);
        }
      }
      Drag::Move {
        index,
        last,
        before,
      } => {
        let mut list = self.document.annotations().to_vec();
        if let Some(annotation) = list.get_mut(index) {
          annotation.translate(point.x - last.x, point.y - last.y);
        }
        self.document.set_live(list);
        self.drag = Some(Drag::Move {
          index,
          last: point,
          before,
        });
      }
      Drag::Resize {
        index,
        handle,
        from,
        ref original,
        ..
      } => {
        let to = handle.drag(from, point);
        let mut resized = original.clone();
        resized.map(from, to);
        let mut list = self.document.annotations().to_vec();
        if let Some(annotation) = list.get_mut(index) {
          *annotation = resized;
        }
        self.document.set_live(list);
      }
    }
    Effect::Redraw
  }

  /// The drawn shape extended to `point`.
  fn extend_drawing(&mut self, point: Point) {
    let Some(drawing) = &mut self.drawing else {
      return;
    };
    match &mut drawing.shape {
      Shape::Pen(points) | Shape::Highlighter(points) => {
        if points.last().is_none_or(|last| last.distance(point) >= 1.0) {
          points.push(point);
        }
      }
      Shape::Box(_, end) | Shape::Arrow(_, end) | Shape::Pixelate(_, end) => {
        *end = point;
      }
      Shape::Text { .. } => {}
    }
  }

  /// The left button was pressed (`pressed`) or released.
  pub fn button(&mut self, pressed: bool) -> Effect {
    let Some((output, point)) = self.pointer else {
      return Effect::None;
    };
    if pressed {
      self.press(output, point)
    } else {
      self.release(output, point)
    }
  }

  fn press(&mut self, output: usize, point: Point) -> Effect {
    if self.editing.is_some() {
      self.commit_text();
    }
    let Some((on, region)) = self.selection else {
      if let Some((bar_output, bar)) = self.mode_bar()
        && bar_output == output
        && bar.rect.contains(point)
      {
        return match bar.mode_at(point) {
          Some(mode) => self.set_mode(mode),
          None => Effect::Redraw,
        };
      }
      self.drag = Some(Drag::Region {
        output,
        start: point,
        moved: false,
      });
      return Effect::Redraw;
    };
    if let Some((bar_output, bar)) = self.toolbar()
      && bar_output == output
      && bar.rect.contains(point)
    {
      return match bar.button_at(point) {
        Some(button) => self.toolbar_button(button),
        None => Effect::Redraw,
      };
    }
    let reach = self.length(output, REACH);
    if on == output
      && let Some(handle) = Handle::at(region, point, reach)
    {
      self.drag = Some(Drag::RegionHandle(handle));
      return Effect::Redraw;
    }
    match self.tool {
      ScreenshotTool::Move => self.press_move(output, point, reach),
      _ if on != output => Effect::None,
      ScreenshotTool::Text => {
        let size = self.length(output, text_size(self.width));
        let height = self.measure.line_height(size)
          + 2.0 * crate::annotation::text_padding(size).1;
        self.editing = Some(TextEdit {
          at: point.offset(0.0, -height / 2.0),
          text: String::new(),
          size,
          colour: self.current_colour(),
        });
        self.selected = None;
        Effect::Redraw
      }
      tool => {
        let width = self.length(output, self.width);
        let shape = match tool {
          ScreenshotTool::Pen => Shape::Pen(vec![point]),
          ScreenshotTool::Highlighter => Shape::Highlighter(vec![point]),
          ScreenshotTool::Box => Shape::Box(point, point),
          ScreenshotTool::Pixelate => Shape::Pixelate(point, point),
          _ => Shape::Arrow(point, point),
        };
        self.drawing = Some(Annotation {
          shape,
          colour: self.current_colour(),
          width,
        });
        self.drag = Some(Drag::Draw);
        Effect::Redraw
      }
    }
  }

  fn press_move(&mut self, output: usize, point: Point, reach: f32) -> Effect {
    let on_region = self.selection.is_some_and(|(on, _)| on == output);
    if on_region {
      if let Some(index) = self.selected
        && let Some(annotation) = self.document.annotations().get(index)
      {
        let bounds = annotation.bounds(self.measure.as_ref());
        if let Some(handle) = Handle::at(bounds, point, reach) {
          self.drag = Some(Drag::Resize {
            index,
            handle,
            from: bounds,
            original: annotation.clone(),
            before: self.document.annotations().to_vec(),
          });
          return Effect::Redraw;
        }
      }
      if let Some(index) =
        self.document.hit(point, reach, self.measure.as_ref())
      {
        self.selected = Some(index);
        self.drag = Some(Drag::Move {
          index,
          last: point,
          before: self.document.annotations().to_vec(),
        });
        return Effect::Redraw;
      }
    }
    let inside = self
      .selection
      .is_some_and(|(on, rect)| on == output && rect.contains(point));
    if inside {
      self.selected = None;
    } else {
      // Outside the region the move tool chooses a new one.
      self.drag = Some(Drag::Region {
        output,
        start: point,
        moved: false,
      });
    }
    Effect::Redraw
  }

  fn release(&mut self, output: usize, point: Point) -> Effect {
    let Some(drag) = self.drag.take() else {
      return Effect::None;
    };
    match drag {
      Drag::Region {
        output: from,
        start,
        moved,
      } => {
        if moved {
          if let Some(rect) = self.region_to(from, start) {
            self.choose(from, rect);
          }
        } else if self.selection.is_none() {
          match self.mode {
            Mode::Region => {}
            Mode::Window => {
              if let Some(window) = self.window_at(output, point).cloned() {
                self.choose(window.output, window.rect);
              }
            }
            Mode::Screen => {
              if let Some(bounds) = self.outputs.get(output).map(Output::bounds)
              {
                self.choose(output, bounds);
              }
            }
          }
        }
      }
      Drag::RegionHandle(_) => {}
      Drag::Draw => {
        if let Some(drawing) = self.drawing.take()
          && !trivial(&drawing)
        {
          self.document.add(drawing);
          self.selected = Some(self.document.annotations().len() - 1);
        }
      }
      Drag::Move { before, .. } | Drag::Resize { before, .. } => {
        self.document.commit_since(before);
      }
    }
    Effect::Redraw
  }

  fn toolbar_button(&mut self, button: Button) -> Effect {
    match button {
      Button::Mode(Mode::Screen) => {
        let output = self.selection.map_or(0, |(on, _)| on);
        self.mode = Mode::Screen;
        self.select_output(output)
      }
      Button::Mode(mode) => self.choose_again(mode),
      Button::Tool(tool) => self.set_tool(tool),
      Button::Colour(index) => self.set_colour(index),
      Button::Width => {
        let next = BUTTON_WIDTHS
          .iter()
          .copied()
          .find(|width| *width > self.width)
          .unwrap_or(BUTTON_WIDTHS[0]);
        self.set_width(next)
      }
      Button::Undo => self.undo(),
      Button::Redo => self.redo(),
      Button::Copy => Effect::Finish(Finish::Copy),
      Button::Save => Effect::Finish(Finish::Save),
    }
  }

  fn set_tool(&mut self, tool: ScreenshotTool) -> Effect {
    self.tool = tool;
    if tool != ScreenshotTool::Move {
      self.selected = None;
    }
    Effect::Redraw
  }

  /// Picks colour preset `index`; with the move tool it also recolours
  /// the selected annotation.
  fn set_colour(&mut self, index: usize) -> Effect {
    if index >= self.colours.len() {
      return Effect::None;
    }
    self.colour = index;
    let colour = self.colours[index];
    if let Some(edit) = &mut self.editing {
      edit.colour = colour;
    }
    if self.tool == ScreenshotTool::Move
      && let Some(selected) = self.selected
    {
      self.document.change(|list| {
        if let Some(annotation) = list.get_mut(selected) {
          annotation.colour = colour;
        }
      });
    }
    Effect::Redraw
  }

  fn set_width(&mut self, width: f32) -> Effect {
    self.width = width;
    let output = self.selection.map_or(0, |(on, _)| on);
    let size = self.scale(output).length(text_size(width));
    if let Some(edit) = &mut self.editing {
      edit.size = size;
    }
    Effect::Redraw
  }

  fn step_width(&mut self, up: bool) -> Effect {
    let next = if up {
      WIDTHS.iter().copied().find(|width| *width > self.width)
    } else {
      WIDTHS
        .iter()
        .rev()
        .copied()
        .find(|width| *width < self.width)
    };
    match next {
      Some(width) => self.set_width(width),
      None => Effect::None,
    }
  }

  fn undo(&mut self) -> Effect {
    self.selected = None;
    if self.document.undo() {
      Effect::Redraw
    } else {
      Effect::None
    }
  }

  fn redo(&mut self) -> Effect {
    self.selected = None;
    if self.document.redo() {
      Effect::Redraw
    } else {
      Effect::None
    }
  }

  /// Adds the label being typed, unless it is empty.
  fn commit_text(&mut self) {
    if let Some(edit) = self.editing.take()
      && !edit.text.trim().is_empty()
    {
      self.document.add(edit.annotation());
      self.selected = Some(self.document.annotations().len() - 1);
    }
  }

  /// A key was pressed with `modifiers`.
  pub fn key(&mut self, key: Key, modifiers: Modifiers) -> Effect {
    if self.editing.is_some()
      && let Some(effect) = self.edit_key(&key, modifiers)
    {
      return effect;
    }
    if modifiers.ctrl {
      return match key {
        Key::Char('z') if modifiers.shift => self.redo(),
        Key::Char('z') => self.undo(),
        Key::Char('y') => self.redo(),
        Key::Char('c') if self.annotating() => Effect::Finish(Finish::Copy),
        Key::Char('s') if self.annotating() => Effect::Finish(Finish::Save),
        _ => Effect::None,
      };
    }
    match key {
      // Esc while choosing again goes back to the region it left.
      Key::Escape => match self.previous.take() {
        Some((output, rect)) if self.selection.is_none() => {
          self.selection = Some((output, rect));
          self.drag = None;
          Effect::Redraw
        }
        _ => Effect::Cancel,
      },
      Key::Space => self.select_output(self.pointer_output()),
      Key::Enter => {
        if self.annotating() {
          Effect::Finish(self.action)
        } else if let Some((output, rect)) = self
          .pointer
          .and_then(|(on, _)| Some((on, self.shown_region(on)?)))
        {
          self.choose(output, rect);
          Effect::Redraw
        } else {
          Effect::None
        }
      }
      _ if !self.annotating() => match key {
        Key::Text(text) => match text.as_str() {
          "f" => self.select_output(self.pointer_output()),
          "r" => self.set_mode(Mode::Region),
          "w" => self.set_mode(Mode::Window),
          "s" => self.set_mode(Mode::Screen),
          _ => Effect::None,
        },
        _ => Effect::None,
      },
      Key::Delete | Key::Backspace => self.delete(),
      Key::Left => self.nudge(-1.0, 0.0, modifiers),
      Key::Right => self.nudge(1.0, 0.0, modifiers),
      Key::Up => self.nudge(0.0, -1.0, modifiers),
      Key::Down => self.nudge(0.0, 1.0, modifiers),
      Key::Text(text) => self.text_key(&text),
      Key::Char(_) => Effect::None,
    }
  }

  /// Keys while a label is typed; `None` for those that act as usual
  /// once it is added.
  fn edit_key(&mut self, key: &Key, modifiers: Modifiers) -> Option<Effect> {
    let edit = self.editing.as_mut()?;
    if modifiers.ctrl {
      self.commit_text();
      return None;
    }
    Some(match key {
      Key::Escape => {
        self.editing = None;
        Effect::Redraw
      }
      Key::Enter => {
        self.commit_text();
        Effect::Redraw
      }
      Key::Backspace => {
        edit.text.pop();
        Effect::Redraw
      }
      Key::Space => {
        edit.text.push(' ');
        Effect::Redraw
      }
      Key::Text(text) => {
        edit.text.push_str(text);
        Effect::Redraw
      }
      _ => Effect::None,
    })
  }

  fn text_key(&mut self, text: &str) -> Effect {
    let tool = match text {
      "v" | "m" => ScreenshotTool::Move,
      "p" => ScreenshotTool::Pen,
      "r" | "b" => ScreenshotTool::Box,
      "a" => ScreenshotTool::Arrow,
      "t" => ScreenshotTool::Text,
      "h" => ScreenshotTool::Highlighter,
      "x" => ScreenshotTool::Pixelate,
      "[" | "-" => return self.step_width(false),
      "]" | "=" | "+" => return self.step_width(true),
      "f" => return self.select_output(self.pointer_output()),
      digit => {
        return match digit.parse::<usize>() {
          Ok(number) if (1..=9).contains(&number) => {
            self.set_colour(number - 1)
          }
          _ => Effect::None,
        };
      }
    };
    self.set_tool(tool)
  }

  /// Removes the selected annotation, else the last.
  fn delete(&mut self) -> Effect {
    let count = self.document.annotations().len();
    let Some(index) = self.selected.or(count.checked_sub(1)) else {
      return Effect::None;
    };
    self.document.remove(index);
    self.selected = None;
    Effect::Redraw
  }

  /// Moves the selected annotation, else the last, by a pixel, ten with
  /// Shift.
  fn nudge(&mut self, dx: f32, dy: f32, modifiers: Modifiers) -> Effect {
    let count = self.document.annotations().len();
    let Some(index) = self.selected.or(count.checked_sub(1)) else {
      return Effect::None;
    };
    let step = if modifiers.shift { 10.0 } else { 1.0 };
    self.document.change(|list| {
      if let Some(annotation) = list.get_mut(index) {
        annotation.translate(dx * step, dy * step);
      }
    });
    self.selected = Some(index);
    Effect::Redraw
  }

  /// The cursor for the pointer where it is.
  pub fn cursor(&self) -> Cursor {
    let Some((output, point)) = self.pointer else {
      return Cursor::Crosshair;
    };
    if let Some(Drag::RegionHandle(handle)) = &self.drag {
      return Cursor::Resize(*handle);
    }
    if self.drag.is_some() {
      return match self.drag {
        Some(Drag::Move { .. }) => Cursor::Move,
        Some(Drag::Resize { handle, .. }) => Cursor::Resize(handle),
        _ => Cursor::Crosshair,
      };
    }
    let Some((on, region)) = self.selection else {
      return if self.on_mode_bar(output, point) {
        Cursor::Default
      } else {
        Cursor::Crosshair
      };
    };
    if let Some((_, bar)) = self.toolbar().filter(|(bar, _)| *bar == output)
      && bar.rect.contains(point)
    {
      return Cursor::Default;
    }
    let reach = self.length(output, REACH);
    if on == output
      && let Some(handle) = Handle::at(region, point, reach)
    {
      return Cursor::Resize(handle);
    }
    match self.tool {
      ScreenshotTool::Text => Cursor::Text,
      ScreenshotTool::Move => {
        if let Some(index) = self.selected
          && let Some(annotation) = self.document.annotations().get(index)
          && let Some(handle) =
            Handle::at(annotation.bounds(self.measure.as_ref()), point, reach)
        {
          return Cursor::Resize(handle);
        }
        if on == output
          && self
            .document
            .hit(point, reach, self.measure.as_ref())
            .is_some()
        {
          Cursor::Move
        } else {
          Cursor::Default
        }
      }
      _ => Cursor::Crosshair,
    }
  }

  /// What is drawn on the region's output, bottom first: the document's
  /// annotations, then the one being drawn or typed.
  pub fn shown_annotations(&self) -> Vec<Annotation> {
    let mut list = self.document.annotations().to_vec();
    list.extend(self.drawing.clone());
    list.extend(self.editing.as_ref().map(TextEdit::annotation));
    list
  }

  /// The state as JSON for the trace, in physical pixels.
  pub fn describe(&self) -> Value {
    let rect = |rect: Rect| {
      json!({"x": rect.x, "y": rect.y, "width": rect.width,
             "height": rect.height})
    };
    let annotations = self
      .document
      .annotations()
      .iter()
      .map(|annotation| {
        let mut value = json!({
          "kind": annotation.shape.kind(),
          "colour": annotation.colour.hex(),
          "width": annotation.width,
          "bounds": rect(annotation.bounds(self.measure.as_ref())),
        });
        if let Shape::Text { text, .. } = &annotation.shape {
          value["text"] = json!(text);
        }
        value
      })
      .collect::<Vec<_>>();
    let selection = self.selection.map(|(output, region)| {
      json!({
        "output": self.outputs[output].name,
        "rect": rect(region),
      })
    });
    let toolbar = self.toolbar().map(|(_, bar)| {
      let buttons = bar
        .buttons
        .iter()
        .map(|(rect_of, button)| {
          json!({"button": format!("{button:?}"), "rect": rect(*rect_of)})
        })
        .collect::<Vec<_>>();
      json!({"rect": rect(bar.rect), "buttons": buttons})
    });
    let mode_bar = self.mode_bar().map(|(output, bar)| {
      let buttons = bar
        .buttons
        .iter()
        .map(|(rect_of, mode)| {
          json!({"mode": mode.as_str(), "rect": rect(*rect_of)})
        })
        .collect::<Vec<_>>();
      json!({
        "output": self.outputs[output].name,
        "rect": rect(bar.rect),
        "buttons": buttons,
      })
    });
    json!({
      "phase": if self.annotating() { "annotate" } else { "select" },
      "mode": self.mode.as_str(),
      "mode_bar": mode_bar,
      "previous": self.previous.map(|(_, region)| rect(region)),
      "selection": selection,
      "hovered": self.hovered_window().map(|window| json!({
        "title": window.title, "rect": rect(window.rect),
      })),
      "tool": self.tool.as_str(),
      "colour": self.current_colour().hex(),
      "width": self.width,
      "annotations": annotations,
      "selected": self.selected,
      "editing": self.editing.as_ref().map(|edit| edit.text.clone()),
      "can_undo": self.document.can_undo(),
      "can_redo": self.document.can_redo(),
      "windows": self.windows.len(),
      "toolbar": toolbar,
    })
  }
}

/// Whether a drawn shape is too small to keep: a box, arrow or pixelated
/// box under two pixels across.
fn trivial(annotation: &Annotation) -> bool {
  match &annotation.shape {
    Shape::Box(a, b) | Shape::Arrow(a, b) | Shape::Pixelate(a, b) => {
      a.distance(*b) < 2.0
    }
    _ => false,
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::annotation::tests::FixedMeasure;

  fn model(scale: f64) -> Model {
    let output = |name: &str, size: (u32, u32)| Output {
      name: Some(name.into()),
      size,
      scale: Scale { x: scale, y: scale },
    };
    let mut model = Model::new(
      vec![output("A", (1280, 720)), output("B", (800, 600))],
      &ScreenshotConfig::default(),
      Box::new(FixedMeasure),
    );
    model.windows = vec![
      Window {
        output: 0,
        rect: Rect::new(100, 100, 300, 200),
        title: "top".into(),
      },
      Window {
        output: 0,
        rect: Rect::new(50, 50, 600, 400),
        title: "below".into(),
      },
    ];
    model
  }

  fn drag(model: &mut Model, output: usize, from: Point, to: Point) {
    model.pointer_motion(output, from);
    model.button(true);
    model.pointer_motion(
      output,
      Point::new((from.x + to.x) / 2.0, (from.y + to.y) / 2.0),
    );
    model.pointer_motion(output, to);
    model.button(false);
  }

  const PLAIN: Modifiers = Modifiers {
    ctrl: false,
    shift: false,
    alt: false,
  };
  const CTRL: Modifiers = Modifiers {
    ctrl: true,
    shift: false,
    alt: false,
  };

  #[test]
  fn a_drag_chooses_a_region_on_its_output() {
    let mut model = model(1.0);
    drag(
      &mut model,
      1,
      Point::new(10.0, 20.0),
      Point::new(209.0, 119.0),
    );
    assert_eq!(model.selection, Some((1, Rect::new(10, 20, 200, 100))));
    assert!(model.annotating());
    // A drag past the output's edge is cut to it.
    let mut model = self::model(1.0);
    drag(
      &mut model,
      1,
      Point::new(700.0, 500.0),
      Point::new(900.0, 900.0),
    );
    assert_eq!(model.selection, Some((1, Rect::new(700, 500, 100, 100))));
  }

  #[test]
  fn window_mode_takes_the_topmost_window_and_space_the_output() {
    let mut model = model(1.0);
    // Region mode, the default, shows no window and a click takes none.
    model.pointer_motion(0, Point::new(120.0, 120.0));
    assert!(!model.hovering());
    model.button(true);
    model.button(false);
    assert_eq!(model.selection, None);
    model.key(Key::Text("w".into()), PLAIN);
    assert_eq!(model.mode, Mode::Window);
    assert!(model.hovering());
    assert_eq!(model.shown_region(0), Some(Rect::new(100, 100, 300, 200)));
    model.button(true);
    model.button(false);
    assert_eq!(model.selection, Some((0, Rect::new(100, 100, 300, 200))));
    let mut model = self::model(1.0);
    model.mode = Mode::Window;
    model.pointer_motion(0, Point::new(60.0, 60.0));
    assert_eq!(model.key(Key::Enter, PLAIN), Effect::Redraw);
    assert_eq!(model.selection, Some((0, Rect::new(50, 50, 600, 400))));
    let mut model = self::model(1.0);
    model.mode = Mode::Window;
    model.pointer_motion(1, Point::new(5.0, 5.0));
    // No window there: a click chooses nothing.
    model.button(true);
    model.button(false);
    assert_eq!(model.selection, None);
    model.key(Key::Space, PLAIN);
    assert_eq!(model.selection, Some((1, Rect::new(0, 0, 800, 600))));
  }

  #[test]
  fn the_mode_bar_and_its_keys_switch_modes_while_choosing() {
    let mut model = model(1.0);
    let (on, bar) = model.mode_bar().unwrap();
    assert_eq!(on, 0);
    let click = |model: &mut Model, mode: Mode| {
      let centre = bar.rect_of(mode).unwrap().centre();
      model.pointer_motion(0, centre);
      let effect = model.button(true);
      model.button(false);
      effect
    };
    assert_eq!(click(&mut model, Mode::Screen), Effect::Redraw);
    assert_eq!(model.mode, Mode::Screen);
    // The click on the bar chose nothing, and the bar is not the screen.
    assert_eq!(model.selection, None);
    assert_eq!(model.cursor(), Cursor::Default);
    assert_eq!(model.shown_region(0), None);
    click(&mut model, Mode::Window);
    assert_eq!(model.mode, Mode::Window);
    click(&mut model, Mode::Region);
    assert_eq!(model.mode, Mode::Region);
    for (key, mode) in [
      ("s", Mode::Screen),
      ("w", Mode::Window),
      ("r", Mode::Region),
    ] {
      model.key(Key::Text(key.into()), PLAIN);
      assert_eq!(model.mode, mode);
    }
    // The bar follows the pointer's output.
    model.pointer_motion(1, Point::new(400.0, 300.0));
    assert_eq!(model.mode_bar().unwrap().0, 1);
    // Screen mode shows and takes the output under the pointer.
    model.key(Key::Text("s".into()), PLAIN);
    assert_eq!(model.shown_region(1), Some(Rect::new(0, 0, 800, 600)));
    model.button(true);
    model.button(false);
    assert_eq!(model.selection, Some((1, Rect::new(0, 0, 800, 600))));
    assert!(model.mode_bar().is_none());
    // Once annotating, R is the box again.
    model.key(Key::Text("r".into()), PLAIN);
    assert_eq!(model.tool, ScreenshotTool::Box);
    assert_eq!(model.mode, Mode::Screen);
  }

  #[test]
  fn switching_after_a_choice_keeps_only_contained_annotations() {
    let mut model = model(1.0);
    drag(
      &mut model,
      0,
      Point::new(40.0, 40.0),
      Point::new(799.0, 499.0),
    );
    assert_eq!(model.selection, Some((0, Rect::new(40, 40, 760, 460))));
    model.tool = ScreenshotTool::Box;
    // One box inside the window at 100, 100, one outside it.
    drag(
      &mut model,
      0,
      Point::new(150.0, 150.0),
      Point::new(250.0, 250.0),
    );
    drag(
      &mut model,
      0,
      Point::new(600.0, 420.0),
      Point::new(700.0, 480.0),
    );
    assert_eq!(model.document.annotations().len(), 2);
    let (_, bar) = model.toolbar().unwrap();
    let press = |model: &mut Model, button: Button| {
      let centre = bar.rect_of(button).unwrap().centre();
      model.pointer_motion(0, centre);
      model.button(true);
      model.button(false);
    };
    // Screen keeps them all: the output contains them.
    press(&mut model, Button::Mode(Mode::Screen));
    assert_eq!(model.selection, Some((0, Rect::new(0, 0, 1280, 720))));
    assert_eq!(model.mode, Mode::Screen);
    assert_eq!(model.document.annotations().len(), 2);
    // Window goes back to choosing; Esc returns to the region.
    let (_, bar) = model.toolbar().unwrap();
    let centre = bar.rect_of(Button::Mode(Mode::Window)).unwrap().centre();
    model.pointer_motion(0, centre);
    model.button(true);
    model.button(false);
    assert_eq!(model.selection, None);
    assert_eq!(model.mode, Mode::Window);
    assert_eq!(model.previous, Some((0, Rect::new(0, 0, 1280, 720))));
    assert_eq!(model.key(Key::Escape, PLAIN), Effect::Redraw);
    assert_eq!(model.selection, Some((0, Rect::new(0, 0, 1280, 720))));
    // Again, and a click on the window keeps only the box inside it.
    let (_, bar) = model.toolbar().unwrap();
    let centre = bar.rect_of(Button::Mode(Mode::Window)).unwrap().centre();
    model.pointer_motion(0, centre);
    model.button(true);
    model.button(false);
    model.pointer_motion(0, Point::new(120.0, 120.0));
    model.button(true);
    model.button(false);
    assert_eq!(model.selection, Some((0, Rect::new(100, 100, 300, 200))));
    assert_eq!(model.document.annotations().len(), 1);
    // The drop is one undoable step.
    model.key(Key::Char('z'), CTRL);
    assert_eq!(model.document.annotations().len(), 2);
    // Region goes back to dragging; a second Esc cancels.
    let (_, bar) = model.toolbar().unwrap();
    let centre = bar.rect_of(Button::Mode(Mode::Region)).unwrap().centre();
    model.pointer_motion(0, centre);
    model.button(true);
    model.button(false);
    assert_eq!(model.mode, Mode::Region);
    drag(
      &mut model,
      0,
      Point::new(10.0, 300.0),
      Point::new(1000.0, 700.0),
    );
    assert_eq!(model.selection, Some((0, Rect::new(10, 300, 991, 401))));
    assert_eq!(
      model
        .document
        .annotations()
        .iter()
        .map(|annotation| annotation.shape.kind())
        .collect::<Vec<_>>(),
      ["box"]
    );
    model.key(Key::Text("x".into()), PLAIN);
    assert_eq!(model.key(Key::Escape, PLAIN), Effect::Cancel);
  }

  #[test]
  fn shapes_are_drawn_undone_and_redone() {
    let mut model = model(1.0);
    model.select_output(0);
    model.tool = ScreenshotTool::Arrow;
    drag(
      &mut model,
      0,
      Point::new(10.0, 10.0),
      Point::new(100.0, 100.0),
    );
    model.key(Key::Text("r".into()), PLAIN);
    assert_eq!(model.tool, ScreenshotTool::Box);
    drag(
      &mut model,
      0,
      Point::new(200.0, 200.0),
      Point::new(300.0, 250.0),
    );
    model.key(Key::Text("p".into()), PLAIN);
    drag(
      &mut model,
      0,
      Point::new(400.0, 400.0),
      Point::new(450.0, 420.0),
    );
    let kinds = |model: &Model| {
      model
        .document
        .annotations()
        .iter()
        .map(|annotation| annotation.shape.kind())
        .collect::<Vec<_>>()
    };
    assert_eq!(kinds(&model), ["arrow", "box", "pen"]);
    assert_eq!(model.key(Key::Char('z'), CTRL), Effect::Redraw);
    assert_eq!(kinds(&model), ["arrow", "box"]);
    let redo = Modifiers {
      shift: true,
      ..CTRL
    };
    model.key(Key::Char('z'), redo);
    assert_eq!(kinds(&model), ["arrow", "box", "pen"]);
    model.key(Key::Char('z'), CTRL);
    model.key(Key::Char('y'), CTRL);
    assert_eq!(kinds(&model), ["arrow", "box", "pen"]);
    // A click without a drag draws no arrow.
    model.key(Key::Text("a".into()), PLAIN);
    drag(
      &mut model,
      0,
      Point::new(10.0, 10.0),
      Point::new(10.5, 10.0),
    );
    assert_eq!(kinds(&model).len(), 3);
  }

  #[test]
  fn colours_and_widths_apply_to_new_shapes() {
    let mut model = model(2.0);
    model.select_output(0);
    model.key(Key::Text("2".into()), PLAIN);
    model.key(Key::Text("]".into()), PLAIN);
    assert_eq!(model.width, 6.0);
    model.key(Key::Text("[".into()), PLAIN);
    model.key(Key::Text("[".into()), PLAIN);
    assert_eq!(model.width, 3.0);
    drag(
      &mut model,
      0,
      Point::new(50.0, 50.0),
      Point::new(150.0, 150.0),
    );
    let annotation = &model.document.annotations()[0];
    assert_eq!(annotation.colour, model.colours[1]);
    // Physical pixels at scale 2.
    assert_eq!(annotation.width, 6.0);
    // The move tool recolours the selected annotation.
    model.key(Key::Text("v".into()), PLAIN);
    model.selected = Some(0);
    model.key(Key::Text("4".into()), PLAIN);
    assert_eq!(model.document.annotations()[0].colour, model.colours[3]);
    model.key(Key::Text("9".into()), PLAIN);
    assert_eq!(model.colour, 3);
  }

  #[test]
  fn labels_are_typed_and_committed() {
    let mut model = model(1.0);
    model.select_output(0);
    model.key(Key::Text("t".into()), PLAIN);
    model.pointer_motion(0, Point::new(100.0, 100.0));
    model.button(true);
    model.button(false);
    for text in ["H", "i"] {
      model.key(Key::Text(text.into()), PLAIN);
    }
    model.key(Key::Space, PLAIN);
    model.key(Key::Text("x".into()), PLAIN);
    model.key(Key::Backspace, PLAIN);
    // Typing does not switch tools.
    assert_eq!(model.tool, ScreenshotTool::Text);
    assert_eq!(model.editing.as_ref().unwrap().text, "Hi ");
    model.key(Key::Text("!".into()), PLAIN);
    assert_eq!(model.key(Key::Enter, PLAIN), Effect::Redraw);
    assert!(model.editing.is_none());
    let Shape::Text { text, size, .. } = &model.document.annotations()[0].shape
    else {
      panic!("not a label");
    };
    assert_eq!(text, "Hi !");
    assert_eq!(*size, text_size(4.0));
    // Escape drops a label being typed, not the tool.
    model.pointer_motion(0, Point::new(300.0, 300.0));
    model.button(true);
    model.key(Key::Text("y".into()), PLAIN);
    assert_eq!(model.key(Key::Escape, PLAIN), Effect::Redraw);
    assert_eq!(model.document.annotations().len(), 1);
    // Ctrl+S adds the label and saves.
    model.button(true);
    model.key(Key::Text("z".into()), PLAIN);
    assert_eq!(
      model.key(Key::Char('s'), CTRL),
      Effect::Finish(Finish::Save)
    );
    assert_eq!(model.document.annotations().len(), 2);
  }

  #[test]
  fn the_move_tool_drags_resizes_and_deletes() {
    let mut model = model(1.0);
    model.select_output(0);
    model.tool = ScreenshotTool::Box;
    drag(
      &mut model,
      0,
      Point::new(100.0, 100.0),
      Point::new(200.0, 200.0),
    );
    model.key(Key::Text("v".into()), PLAIN);
    // On the top edge, away from its handles.
    drag(
      &mut model,
      0,
      Point::new(130.0, 100.0),
      Point::new(160.0, 110.0),
    );
    assert_eq!(
      model.document.annotations()[0].shape,
      Shape::Box(Point::new(130.0, 110.0), Point::new(230.0, 210.0))
    );
    assert_eq!(model.selected, Some(0));
    // One undo step for the whole drag.
    model.key(Key::Char('z'), CTRL);
    assert_eq!(
      model.document.annotations()[0].shape,
      Shape::Box(Point::new(100.0, 100.0), Point::new(200.0, 200.0))
    );
    model.selected = Some(0);
    let bounds = model.document.annotations()[0].bounds(model.measure());
    let corner = Handle::BottomRight.position(bounds);
    model.pointer_motion(0, corner);
    assert_eq!(model.cursor(), Cursor::Resize(Handle::BottomRight));
    drag(
      &mut model,
      0,
      corner,
      corner.offset(bounds.width as f32, 0.0),
    );
    let resized = model.document.annotations()[0].bounds(model.measure());
    assert!(
      resized.width > bounds.width + bounds.width / 2,
      "{resized:?}"
    );
    model.key(
      Key::Right,
      Modifiers {
        shift: true,
        ..PLAIN
      },
    );
    let moved = model.document.annotations()[0].bounds(model.measure());
    assert_eq!(moved.x, resized.x + 10);
    model.key(Key::Delete, PLAIN);
    assert!(model.document.annotations().is_empty());
    model.key(Key::Char('z'), CTRL);
    assert_eq!(model.document.annotations().len(), 1);
  }

  #[test]
  fn the_region_handles_resize_it() {
    let mut model = model(1.0);
    drag(
      &mut model,
      0,
      Point::new(100.0, 100.0),
      Point::new(299.0, 199.0),
    );
    drag(
      &mut model,
      0,
      Point::new(300.0, 200.0),
      Point::new(400.0, 250.0),
    );
    assert_eq!(model.selection, Some((0, Rect::new(100, 100, 300, 150))));
  }

  #[test]
  fn keys_finish_and_cancel() {
    let mut model = model(1.0);
    assert_eq!(model.key(Key::Enter, PLAIN), Effect::None);
    assert_eq!(model.key(Key::Char('c'), CTRL), Effect::None);
    model.select_output(0);
    assert_eq!(model.key(Key::Enter, PLAIN), Effect::Finish(Finish::Both));
    assert_eq!(
      model.key(Key::Char('c'), CTRL),
      Effect::Finish(Finish::Copy)
    );
    assert_eq!(
      model.key(Key::Char('s'), CTRL),
      Effect::Finish(Finish::Save)
    );
    assert_eq!(model.key(Key::Escape, PLAIN), Effect::Cancel);
    model.action = Finish::Save;
    assert_eq!(model.key(Key::Enter, PLAIN), Effect::Finish(Finish::Save));
  }

  #[test]
  fn the_toolbar_picks_tools_and_finishes() {
    let mut model = model(1.0);
    drag(
      &mut model,
      0,
      Point::new(100.0, 100.0),
      Point::new(799.0, 399.0),
    );
    let (_, bar) = model.toolbar().unwrap();
    let click = |model: &mut Model, button: Button| {
      let centre = bar.rect_of(button).unwrap().centre();
      model.pointer_motion(0, centre);
      let effect = model.button(true);
      model.button(false);
      effect
    };
    click(&mut model, Button::Tool(ScreenshotTool::Pen));
    assert_eq!(model.tool, ScreenshotTool::Pen);
    click(&mut model, Button::Colour(2));
    assert_eq!(model.colour, 2);
    click(&mut model, Button::Width);
    assert_eq!(model.width, 8.0);
    click(&mut model, Button::Width);
    assert_eq!(model.width, 2.0);
    assert_eq!(model.cursor(), Cursor::Default);
    assert_eq!(
      click(&mut model, Button::Copy),
      Effect::Finish(Finish::Copy)
    );
    assert!(model.document.annotations().is_empty());
  }

  #[test]
  fn a_region_on_another_output_drops_the_annotations() {
    let mut model = model(1.0);
    model.select_output(0);
    drag(
      &mut model,
      0,
      Point::new(10.0, 10.0),
      Point::new(100.0, 100.0),
    );
    assert_eq!(model.document.annotations().len(), 1);
    model.pointer_motion(1, Point::new(1.0, 1.0));
    model.key(Key::Space, PLAIN);
    assert_eq!(model.selection, Some((1, Rect::new(0, 0, 800, 600))));
    assert!(model.document.annotations().is_empty());
  }

  #[test]
  fn the_trace_describes_the_state() {
    let mut model = model(1.0);
    model.select_output(0);
    drag(
      &mut model,
      0,
      Point::new(10.0, 10.0),
      Point::new(100.0, 100.0),
    );
    let described = model.describe();
    assert_eq!(described["phase"], "annotate");
    assert_eq!(described["selection"]["output"], "A");
    assert_eq!(described["annotations"][0]["kind"], "arrow");
    assert_eq!(
      described["toolbar"]["buttons"].as_array().unwrap().len(),
      21
    );
    assert_eq!(described["mode"], "region");
    assert!(described["mode_bar"].is_null());
  }
}
