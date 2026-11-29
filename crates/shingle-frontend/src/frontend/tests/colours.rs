//! Configured colours are drawn as the bytes Wayfire writes for them
//! (crates/shingle-render/src/color.rs): the background, Expo's
//! background and its cells and the drop preview, on the GPU.

use shingle_render::srgb_fill;

use super::*;

/// `#336699FF`: mid-tones, which a linear reading draws much lighter.
fn colour() -> [f64; 4] {
  shingle_config::parse_color("#336699FF").expect("a colour")
}

/// The bytes Wayfire writes for [`colour`].
const BYTES: (u8, u8, u8) = (0x33, 0x66, 0x99);

/// No animations to wait for.
fn config() -> ShingleConfig {
  let mut config = ShingleConfig::default();
  config.animate.open_animation = "none".into();
  config.tiling.animation_duration = 0;
  config.expo.duration_ms = 0;
  config
}

#[test]
fn the_background_colour_is_drawn_as_its_bytes() {
  let Some(mut target) = recording_target() else {
    return;
  };
  let mut config = config();
  config.background_color = colour();
  let mut fixture = Fixture::new(config);
  assert_eq!(fixture.pixel(&mut target, 10, 10), BYTES);
  assert_eq!(fixture.pixel(&mut target, 999, 799), BYTES);
}

#[test]
fn expos_background_is_drawn_as_its_bytes() {
  let Some(mut target) = recording_target() else {
    return;
  };
  let mut config = config();
  config.expo.background = colour();
  // An empty workspace shows the core background, undimmed here.
  config.background_color = [0.6, 0.2, 0.4, 1.0];
  config.expo.inactive_brightness = 1.0;
  // Flat, so that its edges are where the layout puts them.
  config.expo.float.enabled = false;
  let mut fixture = Fixture::new(config);
  fixture.window("alpha");
  fixture.tap(KEY_E, &[KEY_LEFTMETA]);
  let empty = fixture.frontend.expo.as_ref().expect("Expo is open").cells[2];
  // Around the cells.
  assert_eq!(fixture.pixel(&mut target, 0, 0), BYTES);
  let core = (153, 51, 102);
  let centre = (
    empty.x + empty.width as i32 / 2,
    empty.y + empty.height as i32 / 2,
  );
  assert_eq!(fixture.pixel(&mut target, centre.0, centre.1), core);
  // Up to its edges, without a border: Wayfire's expo draws none.
  let (right, bottom) = (
    empty.x + empty.width as i32 - 1,
    empty.y + empty.height as i32 - 1,
  );
  for (x, y) in [
    (empty.x, centre.1),
    (right, centre.1),
    (centre.0, empty.y),
    (centre.0, bottom),
  ] {
    assert_eq!(fixture.pixel(&mut target, x, y), core, "at {x}, {y}");
  }
  assert_eq!(fixture.pixel(&mut target, empty.x - 1, centre.1), BYTES);
}

#[test]
fn the_drop_preview_is_drawn_in_its_premultiplied_bytes() {
  let mut config = config();
  // The flat preview, which the drag effects' gliding outline replaces.
  config.grid.effects.enabled = false;
  config.tiling.preview_base_color = [0.5, 0.5, 1.0, 0.5];
  config.tiling.preview_border_color = colour();
  config.tiling.preview_border_width = 3;
  let mut fixture = Fixture::new(config);
  let rect = RenderRect {
    x: 100,
    y: 100,
    width: 200,
    height: 100,
  };
  fixture.frontend.drop_preview = Some(rect);
  let mut tiles = Vec::new();
  fixture.frontend.append_drop_preview(&mut tiles);
  // Premultiplied as Wayfire's colour rectangles are, and linear.
  assert_eq!(tiles[0].color, srgb_fill([0.5, 0.5, 1.0, 0.5]));
  assert_eq!(tiles[0].color[2], 0.5);
  assert!(
    tiles[1..]
      .iter()
      .all(|tile| tile.color == srgb_fill(colour()))
  );
  let Some(mut target) = recording_target() else {
    return;
  };
  // The border, opaque, shows its bytes.
  assert_eq!(fixture.pixel(&mut target, 101, 150), BYTES);
}

#[test]
fn the_snap_preview_has_moves_colours() {
  let mut config = config();
  config.grid.preview_base_color = [1.0, 0.0, 0.0, 0.5];
  config.grid.preview_border_color = [0.0, 1.0, 0.0, 1.0];
  config.grid.preview_border_width = 5;
  let mut fixture = Fixture::new(config);
  fixture.frontend.drop_preview = Some(RenderRect {
    x: 100,
    y: 100,
    width: 200,
    height: 100,
  });
  fixture.frontend.drop_preview_snaps = true;
  let mut tiles = Vec::new();
  fixture.frontend.append_drop_preview(&mut tiles);
  assert_eq!(tiles[0].color, srgb_fill([1.0, 0.0, 0.0, 0.5]));
  assert!(
    tiles[1..]
      .iter()
      .all(|tile| tile.color == srgb_fill([0.0, 1.0, 0.0, 1.0]))
  );
  // The top border is the configured width.
  assert_eq!(tiles[1].geometry.height, 5);
  // simple-tile's drop preview keeps its own colours.
  fixture.frontend.drop_preview_snaps = false;
  let mut tiles = Vec::new();
  fixture.frontend.append_drop_preview(&mut tiles);
  assert_eq!(tiles[0].color, srgb_fill([0.5, 0.5, 1.0, 0.5]));
}
