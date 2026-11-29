//! Building blocks over Gloomy's widgets: boxes that know their size,
//! labels measured with the real font, icons and the hit targets the
//! window's own hit testing finds by id (see [`crate::hit`]).

use gloomy_core::{
  Align, BoxStyle, Direction, Justify, Layout, Widget, WidgetBounds,
  text::TextRenderer,
  widget::{Color, TextAlign},
};

use crate::{icons, theme};

/// The prefix of a container id that the pointer can hit.
pub const HIT: &str = "hit:";
/// The prefix of a setting row's id, for scrolling to it.
pub const ROW: &str = "row:";
/// The id of the scrolled content.
pub const CONTENT: &str = "content";

/// Text widths for layout.
pub trait Measure {
  /// The advance width of `text` at `size`.
  fn width(&self, text: &str, size: f32) -> f32;
}

/// A guess without a font, for tests: Inter's average advance.
#[cfg(test)]
pub struct Estimate;

#[cfg(test)]
impl Measure for Estimate {
  fn width(&self, text: &str, size: f32) -> f32 {
    text.chars().count() as f32 * size * 0.52
  }
}

impl Measure for TextRenderer {
  fn width(&self, text: &str, size: f32) -> f32 {
    self.measure(text, size, None).x
  }
}

/// Text Gloomy shows as written: it reads `<` with `>` as markup.
pub fn plain(text: &str) -> String {
  if text.contains('<') && text.contains('>') {
    text.replace('<', "‹").replace('>', "›")
  } else {
    text.to_owned()
  }
}

/// A label of one line, as wide as its text.
pub fn label(m: &dyn Measure, text: &str, size: f32, color: Color) -> Widget {
  let text = plain(text);
  let width = m.width(&text, size).ceil() + 1.0;
  sized_label(&text, size, color, width)
}

/// A label `width` wide; longer text runs past it.
pub fn sized_label(text: &str, size: f32, color: Color, width: f32) -> Widget {
  let mut widget = Widget::label(plain(text));
  if let Widget::Label {
    size: label_size,
    color: label_color,
    width: label_width,
    height,
    ..
  } = &mut widget
  {
    *label_size = size;
    *label_color = color;
    *label_width = width.max(1.0);
    *height = (size * 1.3).ceil();
  }
  widget
}

/// A label with its text centred in `width`.
pub fn centred_label(
  text: &str,
  size: f32,
  color: Color,
  width: f32,
) -> Widget {
  let mut widget = sized_label(text, size, color, width);
  if let Widget::Label { text_align, .. } = &mut widget {
    *text_align = TextAlign::Center;
  }
  widget
}

/// `text` broken at spaces into lines no wider than `width`.
pub fn wrap(m: &dyn Measure, text: &str, size: f32, width: f32) -> Vec<String> {
  let mut lines = Vec::new();
  let mut line = String::new();
  for word in text.split_whitespace() {
    let candidate = if line.is_empty() {
      word.to_owned()
    } else {
      format!("{line} {word}")
    };
    if !line.is_empty() && m.width(&candidate, size) > width {
      lines.push(std::mem::replace(&mut line, word.to_owned()));
    } else {
      line = candidate;
    }
  }
  if !line.is_empty() {
    lines.push(line);
  }
  lines
}

/// Lines of wrapped text in a column `width` wide.
pub fn paragraph(
  m: &dyn Measure,
  text: &str,
  size: f32,
  color: Color,
  width: f32,
) -> Widget {
  let lines = wrap(m, text, size, width)
    .into_iter()
    .map(|line| sized_label(&line, size, color, width))
    .collect::<Vec<_>>();
  Boxed::column()
    .spacing(2.0)
    .width(width)
    .children(lines)
    .build()
}

/// Icon `name` at one of [`icons::SIZES`].
pub fn icon(name: &str, size: u32, color: Color) -> Widget {
  Widget::Icon {
    id: String::new(),
    icon_name: icons::texture(name, size),
    size: size as f32,
    color: Some(color),
    bounds: WidgetBounds::default(),
    flex: 0.0,
    grid_col: None,
    grid_row: None,
    col_span: 1,
    row_span: 1,
  }
}

/// Empty space.
#[cfg(test)]
pub fn gap(width: f32, height: f32) -> Widget {
  Boxed::row().width(width).height(height).build()
}

/// A box that grows to fill its row or column.
pub fn fill() -> Widget {
  Boxed::row().flex(1.0).height(1.0).build()
}

/// A hairline across `width`.
pub fn hairline(width: f32) -> Widget {
  Boxed::row()
    .width(width)
    .height(1.0)
    .style(BoxStyle::fill(theme::line()))
    .build()
}

/// The style of a control: `outline` around, optionally filled.
pub fn outlined(outline: Color, fill: Option<Color>) -> BoxStyle {
  let mut style = BoxStyle::default()
    .with_border(outline, 1.0)
    .with_radius(theme::RADIUS);
  style.background = fill;
  style
}

/// A container under construction. Rows and columns that are not given
/// a size take their children's, which Gloomy does not do for columns.
pub struct Boxed {
  id: Option<String>,
  direction: Direction,
  children: Vec<Widget>,
  spacing: f32,
  padding: f32,
  width: Option<f32>,
  height: Option<f32>,
  position: Option<(f32, f32)>,
  flex: f32,
  style: BoxStyle,
  align: Align,
  justify: Justify,
  scroll: bool,
}

impl Boxed {
  fn new(direction: Direction) -> Self {
    Self {
      id: None,
      direction,
      children: Vec::new(),
      spacing: 0.0,
      padding: 0.0,
      width: None,
      height: None,
      position: None,
      flex: 0.0,
      style: BoxStyle::default(),
      align: Align::Center,
      justify: Justify::Start,
      scroll: false,
    }
  }

  /// Children left to right, centred vertically.
  pub fn row() -> Self {
    Self::new(Direction::Row)
  }

  /// Children top to bottom, at the left.
  pub fn column() -> Self {
    Self {
      align: Align::Start,
      ..Self::new(Direction::Column)
    }
  }

  /// Children where [`Boxed::at`] puts them.
  pub fn free() -> Self {
    Self::new(Direction::None)
  }

  /// The id the window finds it by.
  pub fn id(mut self, id: impl Into<String>) -> Self {
    self.id = Some(id.into());
    self
  }

  /// A target the pointer can hit, `hit:ACTION`.
  pub fn hit(self, action: impl AsRef<str>) -> Self {
    self.id(format!("{HIT}{}", action.as_ref()))
  }

  /// Adds a child.
  pub fn child(mut self, child: Widget) -> Self {
    self.children.push(child);
    self
  }

  /// Adds children.
  pub fn children(
    mut self,
    children: impl IntoIterator<Item = Widget>,
  ) -> Self {
    self.children.extend(children);
    self
  }

  /// Space between children.
  pub fn spacing(mut self, spacing: f32) -> Self {
    self.spacing = spacing;
    self
  }

  /// Space inside the edges.
  pub fn padding(mut self, padding: f32) -> Self {
    self.padding = padding;
    self
  }

  /// A fixed width.
  pub fn width(mut self, width: f32) -> Self {
    self.width = Some(width.max(0.0));
    self
  }

  /// A fixed height.
  pub fn height(mut self, height: f32) -> Self {
    self.height = Some(height.max(0.0));
    self
  }

  /// A place in a [`Boxed::free`] parent, with its size.
  pub fn at(mut self, x: f32, y: f32, width: f32, height: f32) -> Self {
    self.position = Some((x, y));
    self.width = Some(width.max(0.0));
    self.height = Some(height.max(0.0));
    self
  }

  /// A share of the free space along the parent's direction.
  pub fn flex(mut self, flex: f32) -> Self {
    self.flex = flex;
    self
  }

  /// Background, border and radius.
  pub fn style(mut self, style: BoxStyle) -> Self {
    self.style = style;
    self
  }

  /// Cross-axis alignment of the children.
  pub fn align(mut self, align: Align) -> Self {
    self.align = align;
    self
  }

  /// Main-axis distribution of the children.
  pub fn justify(mut self, justify: Justify) -> Self {
    self.justify = justify;
    self
  }

  /// Scrolls its children.
  pub fn scroll(mut self) -> Self {
    self.scroll = true;
    self
  }

  /// The widget.
  pub fn build(self) -> Widget {
    let sizes = self.children.iter().map(size_of).collect::<Vec<_>>();
    let gaps = self.spacing * sizes.len().saturating_sub(1) as f32;
    let pad = 2.0 * self.padding;
    let (along, across) = match self.direction {
      Direction::Row => (
        sizes.iter().map(|size| size.0).sum::<f32>() + gaps,
        sizes.iter().map(|size| size.1).fold(0.0, f32::max),
      ),
      Direction::Column => (
        sizes.iter().map(|size| size.1).sum::<f32>() + gaps,
        sizes.iter().map(|size| size.0).fold(0.0, f32::max),
      ),
      _ => (0.0, 0.0),
    };
    let (natural_width, natural_height) = match self.direction {
      Direction::Column => (across + pad, along + pad),
      _ => (along + pad, across + pad),
    };
    let width = self.width.unwrap_or(natural_width);
    let height = self.height.unwrap_or(natural_height);
    let mut widget = Widget::container();
    if let Widget::Container {
      id,
      scrollable,
      bounds,
      width: fixed_width,
      height: fixed_height,
      style,
      padding,
      layout,
      flex,
      children,
      ..
    } = &mut widget
    {
      *id = self.id;
      *scrollable = self.scroll;
      let (x, y) = self.position.unwrap_or((0.0, 0.0));
      *bounds = WidgetBounds {
        x,
        y,
        width,
        height,
      };
      *fixed_width = Some(width.max(0.01));
      *fixed_height = Some(height.max(0.01));
      *style = self.style;
      *padding = self.padding;
      *layout = Layout {
        direction: self.direction,
        spacing: self.spacing,
        align_items: self.align,
        justify_content: self.justify,
        template_columns: Vec::new(),
      };
      *flex = self.flex;
      *children = self.children;
    }
    widget
  }
}

/// The size a widget asks for.
pub fn size_of(widget: &Widget) -> (f32, f32) {
  match widget {
    Widget::Container {
      width,
      height,
      bounds,
      ..
    } => (
      width.unwrap_or(bounds.width),
      height.unwrap_or(bounds.height),
    ),
    Widget::Label { width, height, .. } => (*width, *height),
    Widget::Icon { size, .. } => (*size, *size),
    other => {
      let bounds = other.bounds();
      (bounds.width, bounds.height)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn boxes_take_their_childrens_size() {
    let m = Estimate;
    let row = Boxed::row()
      .spacing(10.0)
      .padding(4.0)
      .child(gap(20.0, 10.0))
      .child(gap(30.0, 16.0))
      .build();
    assert_eq!(size_of(&row), (20.0 + 10.0 + 30.0 + 8.0, 16.0 + 8.0));
    let column = Boxed::column()
      .spacing(5.0)
      .child(gap(20.0, 10.0))
      .child(gap(30.0, 16.0))
      .build();
    assert_eq!(size_of(&column), (30.0, 31.0));
    assert!(size_of(&label(&m, "abc", 10.0, theme::text())).0 > 15.0);
    assert_eq!(plain("<super> KEY_Q"), "‹super› KEY_Q");
    assert_eq!(plain("a < b"), "a < b");
  }

  #[test]
  fn text_wraps_at_spaces() {
    let lines = wrap(&Estimate, "one two three four five", 10.0, 50.0);
    assert!(lines.len() > 1);
    assert_eq!(lines.join(" "), "one two three four five");
    assert!(wrap(&Estimate, "", 10.0, 50.0).is_empty());
  }
}
