//! Expo on the GPU: cells without a border, the output's layers in each
//! cell and the cells' float, which settles flat when Expo closes.

use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;

use super::*;

/// A 2x1 grid without zooms or fades to wait for.
fn config() -> ShingleConfig {
  let mut config = ShingleConfig::default();
  config.workspaces.width = 2;
  config.workspaces.height = 1;
  config.animate.open_animation = "none".into();
  config.tiling.animation_duration = 0;
  config.expo.duration_ms = 0;
  config.expo.transition_length_ms = 0;
  config.expo.offset = 10;
  config
}

/// The colour and projection of each tile of a frame.
type Looks = Vec<([f32; 4], Option<shingle_render::Projection>)>;

/// Draws a frame and returns the colour and projection of its tiles and
/// their rectangles.
fn frame(
  fixture: &mut Fixture,
  target: &mut RecordingTarget,
) -> (Looks, Vec<(RenderRect, bool)>) {
  fixture.process();
  fixture
    .frontend
    .render(&mut fixture.host, &primary(), target)
    .expect("the frame renders");
  (
    target.looks.last().cloned().expect("a frame"),
    target.frames.last().cloned().expect("a frame"),
  )
}

#[test]
fn the_cells_float_while_expo_is_open_and_land_flat() {
  let Some(mut target) = recording_target() else {
    return;
  };
  let mut fixture = Fixture::new(config());
  fixture.window("alpha");
  fixture.tap(KEY_E, &[KEY_LEFTMETA]);
  let cells = fixture
    .frontend
    .expo
    .as_ref()
    .expect("Expo is open")
    .cells
    .clone();
  let (first, rects) = frame(&mut fixture, &mut target);
  // Both cells' fills and the window's thumbnail are transformed.
  let fills = rects
    .iter()
    .enumerate()
    .filter(|(_, (rect, textured))| !textured && cells.contains(rect))
    .map(|(index, _)| index)
    .collect::<Vec<_>>();
  assert_eq!(fills.len(), 2, "{rects:?}");
  assert!(
    first.iter().all(|(_, projection)| projection.is_some()),
    "{first:?}"
  );
  std::thread::sleep(Duration::from_millis(200));
  let redraws = fixture.host.redraws;
  let (second, _) = frame(&mut fixture, &mut target);
  assert!(
    fixture.host.redraws > redraws,
    "Expo asks for the next frame"
  );
  // The cells moved, a little: the tilts and the depth together put no
  // corner of a 780-pixel cell more than a dozen pixels away from the
  // flat layout.
  for index in fills {
    let (before, after) = (first[index].1, second[index].1);
    assert_ne!(before, after, "cell {index} moved");
    let rect = rects[index].0;
    let corner = after
      .expect("floating")
      .apply(rect.x as f32, rect.y as f32)
      .expect("in front of the eye")
      .0;
    assert!(
      (corner[0] - rect.x as f32).abs() < 12.0
        && (corner[1] - rect.y as f32).abs() < 12.0,
      "{corner:?} of {rect:?}"
    );
  }
  // Closing draws the flat workspace at once and stops asking.
  fixture.tap(KEY_ESC, &[]);
  let (looks, _) = frame(&mut fixture, &mut target);
  assert!(looks.iter().all(|(_, projection)| projection.is_none()));
  render_until_idle(&mut fixture, &mut target);
}

#[test]
fn without_the_float_expo_is_flat_and_idle() {
  let Some(mut target) = recording_target() else {
    return;
  };
  let mut config = config();
  config.expo.float.enabled = false;
  let mut fixture = Fixture::new(config);
  fixture.window("alpha");
  fixture.tap(KEY_E, &[KEY_LEFTMETA]);
  render_until_idle(&mut fixture, &mut target);
  let (looks, _) = frame(&mut fixture, &mut target);
  assert!(looks.iter().all(|(_, projection)| projection.is_none()));
}

#[test]
fn each_cell_shows_the_layers_and_only_its_fill() {
  let Some(mut target) = recording_target() else {
    return;
  };
  let mut config = config();
  config.expo.float.enabled = false;
  let mut fixture = Fixture::new(config);
  let compositor = fixture.frontend.compositor_mut();
  let (_wallpaper, _wallpaper_role) =
    fixture
      .client
      .layer_surface(compositor, Layer::Background, 40);
  let compositor = fixture.frontend.compositor_mut();
  let (_panel, _panel_role) =
    fixture.client.layer_surface(compositor, Layer::Top, 30);
  fixture.window("alpha");
  fixture.tap(KEY_E, &[KEY_LEFTMETA]);
  let cells = fixture
    .frontend
    .expo
    .as_ref()
    .expect("Expo is open")
    .cells
    .clone();
  let (looks, rects) = frame(&mut fixture, &mut target);
  // The output is 1000x800, each cell 485x780: the 40-pixel wallpaper
  // strip is 39 high in a cell, the 30-pixel panel 29.
  let strips = |height: u32| {
    rects
      .iter()
      .enumerate()
      .filter(|(_, (rect, textured))| *textured && rect.height == height)
      .map(|(index, (rect, _))| (index, *rect))
      .collect::<Vec<_>>()
  };
  let (wallpapers, panels) = (strips(39), strips(29));
  assert_eq!(wallpapers.len(), 2, "{rects:?}");
  assert_eq!(panels.len(), 2, "{rects:?}");
  for (strips, cell) in [(&wallpapers, 0), (&panels, 0)]
    .into_iter()
    .chain([(&wallpapers, 1), (&panels, 1)])
  {
    let rect = strips[cell].1;
    assert_eq!((rect.x, rect.y), (cells[cell].x, cells[cell].y));
    assert_eq!(rect.width, cells[cell].width);
  }
  // Wallpaper below the window, panel above it; the unselected cell's
  // copies dimmed.
  let window = rects
    .iter()
    .position(|(rect, textured)| *textured && rect.height > 300)
    .expect("the thumbnail");
  assert!(wallpapers[1].0 < window && panels[0].0 > window);
  assert_eq!(looks[wallpapers[0].0].0, [1.0; 4]);
  let dim = looks[wallpapers[1].0].0;
  assert!((dim[0] - 0.7).abs() < 1e-6 && dim[3] == 1.0, "{dim:?}");
  // Each cell is one fill: no border pieces.
  let solid = rects.iter().filter(|(_, textured)| !textured).count();
  assert_eq!(solid, 2, "{rects:?}");
}
