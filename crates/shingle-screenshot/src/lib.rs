//! Screenshots of outputs taken with wlr-screencopy, for Shingle's own
//! clients: `shingle-lock` captures every output before it asks for the
//! lock (docs/design/lock-screen.md), and `shingle-launcher` captures
//! the output it opens on for its blurred backdrop
//! (docs/design/launcher.md).
//!
//! A [`Capture`] has its own event queue, so that it can be waited for
//! on the main thread or sent to another; its requests go out at once,
//! and the compositor copies while the client does something else, such
//! as opening the GPU.

use std::{
  collections::HashMap,
  os::fd::{AsFd, OwnedFd},
  time::{Duration, Instant},
};

use wayland_client::{
  Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
  globals::GlobalList,
  protocol::{wl_buffer, wl_output, wl_shm, wl_shm_pool},
};
use wayland_protocols_wlr::screencopy::v1::client::{
  zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
  zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};

/// How often [`Capture::wait_unless`] asks whether to stop.
const STOP_CHECK: Duration = Duration::from_millis(5);

/// One output's pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screenshot {
  /// The output's `wl_output` name, such as `DP-1`, if the compositor
  /// sent one (version 4) to the capture's own binding of the output.
  pub name: Option<String>,
  /// Width in pixels.
  pub width: u32,
  /// Height in pixels.
  pub height: u32,
  /// Tightly packed B, G, R, A rows from the top, alpha 255.
  pub bgra: Vec<u8>,
}

/// How the capture of one output ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
  /// Its pixels.
  Captured(Screenshot),
  /// The compositor refused it, or its buffer could not be made or read.
  Failed,
  /// It was not ready in time.
  TimedOut,
}

/// How one output's capture ended, with its output's name where it is
/// known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finished {
  /// The output's `wl_output` name, for outputs bound on the capture's
  /// own queue.
  pub name: Option<String>,
  /// The pixels, or why there are none.
  pub outcome: Outcome,
  /// When the copy was asked for, sent at once. A compositor copies what
  /// it shows after that request, so a client's surfaces committed after
  /// it are not in the copy, whenever the copy arrives.
  pub requested: Option<Instant>,
}

/// A frame's buffer as the compositor described it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shape {
  format: wl_shm::Format,
  width: u32,
  height: u32,
  stride: u32,
}

/// One output's capture in flight.
struct Pending {
  frame: ZwlrScreencopyFrameV1,
  version: u32,
  shape: Option<Shape>,
  memory: Option<(OwnedFd, wl_buffer::WlBuffer)>,
  y_invert: bool,
  done: Option<Option<Screenshot>>,
  /// When the copy into its buffer was asked for.
  requested: Option<Instant>,
}

/// The state of the capture queue.
pub struct Capturer {
  shm: wl_shm::WlShm,
  pending: HashMap<u32, Pending>,
  /// Each output's `wl_output` name by its global, for the outputs
  /// bound on this queue.
  names: HashMap<u32, String>,
}

/// Captures of outputs on their own event queue.
pub struct Capture {
  connection: Connection,
  queue: EventQueue<Capturer>,
  manager: ZwlrScreencopyManagerV1,
  capturer: Capturer,
  /// The outputs [`Capture::bind_outputs`] bound, released at the end.
  bound: Vec<wl_output::WlOutput>,
}

/// How a format's pixels are laid out in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
  /// Four bytes: B, G, R and alpha or padding.
  Bgrx,
  /// Four bytes: R, G, B and alpha or padding.
  Rgbx,
  /// Three bytes: B, G, R.
  Bgr,
  /// Three bytes: R, G, B.
  Rgb,
  /// A little-endian word of 2 bits of alpha or padding and 10 each of
  /// R, G and B from the top.
  Xrgb10,
  /// The same with B, G and R from the top.
  Xbgr10,
}

impl Layout {
  /// The layout of `format`, `None` for one it does not read.
  fn of(format: wl_shm::Format) -> Option<Self> {
    use wl_shm::Format;
    Some(match format {
      Format::Argb8888 | Format::Xrgb8888 => Self::Bgrx,
      Format::Abgr8888 | Format::Xbgr8888 => Self::Rgbx,
      // DRM's names count from the word's top: RGB888 is B, G, R in
      // memory, which wlroots' GLES2 renderer reads back on some drivers.
      Format::Rgb888 => Self::Bgr,
      Format::Bgr888 => Self::Rgb,
      Format::Argb2101010 | Format::Xrgb2101010 => Self::Xrgb10,
      Format::Abgr2101010 | Format::Xbgr2101010 => Self::Xbgr10,
      _ => return None,
    })
  }

  /// Bytes per pixel.
  fn size(self) -> usize {
    match self {
      Self::Bgr | Self::Rgb => 3,
      _ => 4,
    }
  }

  /// The B, G, R of the pixel at the start of `bytes`.
  fn bgr(self, bytes: &[u8]) -> [u8; 3] {
    let word = || u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let ten = |word: u32, shift: u32| ((word >> shift) & 0x3ff) as u16 >> 2;
    match self {
      Self::Bgrx | Self::Bgr => [bytes[0], bytes[1], bytes[2]],
      Self::Rgbx | Self::Rgb => [bytes[2], bytes[1], bytes[0]],
      Self::Xrgb10 => {
        let word = word();
        [ten(word, 0) as u8, ten(word, 10) as u8, ten(word, 20) as u8]
      }
      Self::Xbgr10 => {
        let word = word();
        [ten(word, 20) as u8, ten(word, 10) as u8, ten(word, 0) as u8]
      }
    }
  }
}

/// Converts `stride`-separated rows of `format` to [`Screenshot::bgra`],
/// flipping them with `y_invert`; `None` for a format it does not read.
fn convert(data: &[u8], shape: Shape, y_invert: bool) -> Option<Screenshot> {
  let layout = Layout::of(shape.format)?;
  let row = shape.width as usize * layout.size();
  let stride = shape.stride as usize;
  if stride < row || data.len() < stride * shape.height as usize {
    return None;
  }
  let mut bgra =
    Vec::with_capacity(shape.width as usize * 4 * shape.height as usize);
  for y in 0..shape.height as usize {
    let source = if y_invert {
      shape.height as usize - 1 - y
    } else {
      y
    };
    let line = &data[source * stride..source * stride + row];
    for pixel in line.chunks_exact(layout.size()) {
      let [b, g, r] = layout.bgr(pixel);
      bgra.extend_from_slice(&[b, g, r, 0xff]);
    }
  }
  Some(Screenshot {
    name: None,
    width: shape.width,
    height: shape.height,
    bgra,
  })
}

impl Capture {
  /// A capture queue on `connection` with the compositor's
  /// wlr-screencopy and `wl_shm` from `globals`; an error naming what is
  /// missing.
  pub fn new(
    connection: &Connection,
    globals: &GlobalList,
  ) -> Result<Self, String> {
    let queue = connection.new_event_queue::<Capturer>();
    let qh = queue.handle();
    let manager = globals
      .bind::<ZwlrScreencopyManagerV1, _, _>(&qh, 1..=3, ())
      .map_err(|error| {
        format!("the compositor has no wlr-screencopy: {error}")
      })?;
    let shm = globals
      .bind::<wl_shm::WlShm, _, _>(&qh, 1..=1, ())
      .map_err(|error| format!("no wl_shm: {error}"))?;
    Ok(Self {
      connection: connection.clone(),
      queue,
      manager,
      capturer: Capturer {
        shm,
        pending: HashMap::new(),
        names: HashMap::new(),
      },
      bound: Vec::new(),
    })
  }

  /// Binds every `wl_output` of `globals` on the capture's own queue,
  /// which learns their names; returns them by global. They are released
  /// when the capture ends.
  pub fn bind_outputs(
    &mut self,
    globals: &GlobalList,
  ) -> Vec<(u32, wl_output::WlOutput)> {
    let qh = self.queue.handle();
    let mut outputs = Vec::new();
    for global in globals.contents().clone_list() {
      if global.interface != "wl_output" {
        continue;
      }
      let output: wl_output::WlOutput = globals.registry().bind(
        global.name,
        global.version.min(4),
        &qh,
        global.name,
      );
      self.bound.push(output.clone());
      outputs.push((global.name, output));
    }
    outputs
  }

  /// Asks for a copy of each of `outputs`, by global, without the
  /// cursor, and sends the requests at once.
  pub fn request(&mut self, outputs: &[(u32, wl_output::WlOutput)]) {
    let qh = self.queue.handle();
    for (global, output) in outputs {
      let frame = self.manager.capture_output(0, output, &qh, *global);
      self.capturer.pending.insert(
        *global,
        Pending {
          frame,
          version: self.manager.version(),
          shape: None,
          memory: None,
          y_invert: false,
          done: None,
          requested: None,
        },
      );
    }
    let _ = self.connection.flush();
  }

  /// Dispatches the queue until `finished` holds for every pending frame,
  /// at most `timeout`.
  fn dispatch_until(
    &mut self,
    timeout: Duration,
    finished: impl Fn(&Pending) -> bool,
    stop: impl Fn() -> bool,
  ) {
    let deadline = Instant::now() + timeout;
    loop {
      if self.queue.dispatch_pending(&mut self.capturer).is_err() {
        break;
      }
      if self.capturer.pending.values().all(&finished) || stop() {
        break;
      }
      let now = Instant::now();
      if now >= deadline || self.queue.flush().is_err() {
        break;
      }
      let Some(guard) = self.queue.prepare_read() else {
        continue;
      };
      let left = (deadline - now).min(STOP_CHECK);
      let fd = guard.connection_fd();
      let mut fds = [rustix::event::PollFd::new(
        &fd,
        rustix::event::PollFlags::IN,
      )];
      let wait = rustix::event::Timespec {
        tv_sec: left.as_secs() as _,
        tv_nsec: left.subsec_nanos() as _,
      };
      let ready = rustix::event::poll(&mut fds, Some(&wait));
      if matches!(ready, Ok(count) if count > 0) {
        let _ = guard.read();
      }
    }
  }

  /// Waits at most `timeout` for every requested copy and returns how
  /// each ended, by global, with the output's name where it is known.
  pub fn wait(self, timeout: Duration) -> HashMap<u32, Finished> {
    self.wait_unless(timeout, || false)
  }

  /// [`Capture::wait`], which also ends once `stop` returns true; it is
  /// asked at least every few milliseconds. A thread that waits stops
  /// reading the connection then, so that the events it read for other
  /// queues are not held back from them for long.
  pub fn wait_unless(
    mut self,
    timeout: Duration,
    stop: impl Fn() -> bool,
  ) -> HashMap<u32, Finished> {
    self.dispatch_until(timeout, |pending| pending.done.is_some(), stop);
    let names = std::mem::take(&mut self.capturer.names);
    let outcomes = self
      .capturer
      .pending
      .drain()
      .map(|(global, pending)| {
        pending.frame.destroy();
        if let Some((_, buffer)) = &pending.memory {
          buffer.destroy();
        }
        let name = names.get(&global).cloned();
        let outcome = match pending.done {
          None => Outcome::TimedOut,
          Some(None) => Outcome::Failed,
          Some(Some(mut shot)) => {
            shot.name = name.clone();
            Outcome::Captured(shot)
          }
        };
        let finished = Finished {
          name,
          outcome,
          requested: pending.requested,
        };
        (global, finished)
      })
      .collect();
    for output in self.bound.drain(..) {
      if output.version() >= 3 {
        output.release();
      }
    }
    self.manager.destroy();
    let _ = self.connection.flush();
    outcomes
  }
}

impl Capturer {
  /// Gives frame `name` a buffer of its shape and asks for the copy.
  fn copy(&mut self, name: u32, qh: &QueueHandle<Self>) {
    let shm = self.shm.clone();
    let Some(pending) = self.pending.get_mut(&name) else {
      return;
    };
    let Some(shape) = pending.shape.filter(|_| pending.memory.is_none()) else {
      return;
    };
    let size = shape.stride as usize * shape.height as usize;
    let memory = rustix::fs::memfd_create(
      "shingle-capture",
      rustix::fs::MemfdFlags::CLOEXEC,
    )
    .and_then(|fd| rustix::fs::ftruncate(&fd, size as u64).map(|()| fd));
    let Ok(fd) = memory else {
      pending.done = Some(None);
      return;
    };
    let pool = shm.create_pool(fd.as_fd(), size as i32, qh, ());
    let buffer = pool.create_buffer(
      0,
      shape.width as i32,
      shape.height as i32,
      shape.stride as i32,
      shape.format,
      qh,
      (),
    );
    pool.destroy();
    pending.frame.copy(&buffer);
    pending.memory = Some((fd, buffer));
    pending.requested = Some(Instant::now());
  }

  /// Reads frame `name`'s pixels once it is ready.
  fn ready(&mut self, name: u32) {
    let Some(pending) = self.pending.get_mut(&name) else {
      return;
    };
    let shot = pending.shape.zip(pending.memory.as_ref()).and_then(
      |(shape, (fd, _))| {
        let mut data = vec![0; shape.stride as usize * shape.height as usize];
        rustix::io::pread(fd, &mut data, 0).ok()?;
        convert(&data, shape, pending.y_invert)
      },
    );
    pending.done = Some(shot);
  }
}

/// Which of `captures`, as (global, name, size), an output shows: its
/// own, by `global` or else by `name` (an output turned off and on
/// again comes back under a new global), otherwise the capture whose
/// aspect ratio is closest to `size`'s, the larger on a tie, then the
/// first. `None` without captures.
pub fn pick_capture(
  captures: &[(u32, Option<&str>, (u32, u32))],
  global: u32,
  name: Option<&str>,
  size: (u32, u32),
) -> Option<usize> {
  if let Some(own) = captures.iter().position(|capture| capture.0 == global) {
    return Some(own);
  }
  if let Some(name) = name
    && let Some(same) =
      captures.iter().position(|capture| capture.1 == Some(name))
  {
    return Some(same);
  }
  let aspect = |(width, height): (u32, u32)| {
    (f64::from(width.max(1)) / f64::from(height.max(1))).ln()
  };
  let wanted = aspect(size);
  let mut best: Option<(usize, f64, u64)> = None;
  for (index, (_, _, size)) in captures.iter().enumerate() {
    let distance = (aspect(*size) - wanted).abs();
    let area = u64::from(size.0) * u64::from(size.1);
    let better = best.is_none_or(|(_, best_distance, best_area)| {
      distance < best_distance - 1e-9
        || (distance <= best_distance + 1e-9 && area > best_area)
    });
    if better {
      best = Some((index, distance, area));
    }
  }
  best.map(|(index, _, _)| index)
}

impl Dispatch<ZwlrScreencopyFrameV1, u32> for Capturer {
  fn event(
    state: &mut Self,
    _: &ZwlrScreencopyFrameV1,
    event: zwlr_screencopy_frame_v1::Event,
    name: &u32,
    _: &Connection,
    qh: &QueueHandle<Self>,
  ) {
    match event {
      zwlr_screencopy_frame_v1::Event::Buffer {
        format: WEnum::Value(format),
        width,
        height,
        stride,
      } => {
        if let Some(pending) = state.pending.get_mut(name) {
          pending.shape = Some(Shape {
            format,
            width,
            height,
            stride,
          });
          // Before version 3 no buffer_done follows.
          if pending.version < 3 {
            state.copy(*name, qh);
          }
        }
      }
      zwlr_screencopy_frame_v1::Event::BufferDone => state.copy(*name, qh),
      zwlr_screencopy_frame_v1::Event::Flags {
        flags: WEnum::Value(flags),
      } => {
        if let Some(pending) = state.pending.get_mut(name) {
          pending.y_invert =
            flags.contains(zwlr_screencopy_frame_v1::Flags::YInvert);
        }
      }
      zwlr_screencopy_frame_v1::Event::Ready { .. } => state.ready(*name),
      zwlr_screencopy_frame_v1::Event::Failed => {
        if let Some(pending) = state.pending.get_mut(name) {
          pending.done = Some(None);
        }
      }
      _ => {}
    }
  }
}

macro_rules! ignore {
  ($($interface:ty),+ $(,)?) => {
    $(
      impl Dispatch<$interface, ()> for Capturer {
        fn event(
          _: &mut Self,
          _: &$interface,
          _: <$interface as wayland_client::Proxy>::Event,
          _: &(),
          _: &Connection,
          _: &QueueHandle<Self>,
        ) {
        }
      }
    )+
  };
}

impl Dispatch<wl_output::WlOutput, u32> for Capturer {
  fn event(
    state: &mut Self,
    _: &wl_output::WlOutput,
    event: wl_output::Event,
    global: &u32,
    _: &Connection,
    _: &QueueHandle<Self>,
  ) {
    if let wl_output::Event::Name { name } = event {
      state.names.insert(*global, name);
    }
  }
}

ignore!(
  ZwlrScreencopyManagerV1,
  wl_shm::WlShm,
  wl_shm_pool::WlShmPool,
  wl_buffer::WlBuffer,
);

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn captures_become_top_down_bgra_rows() {
    let shape = Shape {
      format: wl_shm::Format::Xrgb8888,
      width: 1,
      height: 2,
      stride: 8,
    };
    let data = [1, 2, 3, 0, 9, 9, 9, 9, 4, 5, 6, 0, 9, 9, 9, 9];
    let shot = convert(&data, shape, false).unwrap();
    assert_eq!(shot.bgra, [1, 2, 3, 255, 4, 5, 6, 255]);
    let flipped = convert(&data, shape, true).unwrap();
    assert_eq!(flipped.bgra, [4, 5, 6, 255, 1, 2, 3, 255]);
    let swapped = convert(
      &data,
      Shape {
        format: wl_shm::Format::Xbgr8888,
        ..shape
      },
      false,
    )
    .unwrap();
    assert_eq!(swapped.bgra, [3, 2, 1, 255, 6, 5, 4, 255]);
    // Three bytes a pixel: BGR888 is R, G, B in memory, RGB888 B, G, R.
    let packed = [1, 2, 3, 4, 5, 6, 9, 9];
    let shape24 = Shape {
      format: wl_shm::Format::Bgr888,
      width: 2,
      height: 1,
      stride: 8,
    };
    assert_eq!(
      convert(&packed, shape24, false).unwrap().bgra,
      [3, 2, 1, 255, 6, 5, 4, 255]
    );
    let rgb888 = Shape {
      format: wl_shm::Format::Rgb888,
      ..shape24
    };
    assert_eq!(
      convert(&packed, rgb888, false).unwrap().bgra,
      [1, 2, 3, 255, 4, 5, 6, 255]
    );
    // Ten bits a channel: R 1023, G 512, B 0 as XRGB2101010.
    let word = (1023_u32 << 20 | 512 << 10).to_le_bytes();
    let ten = Shape {
      format: wl_shm::Format::Xrgb2101010,
      width: 1,
      height: 1,
      stride: 4,
    };
    assert_eq!(convert(&word, ten, false).unwrap().bgra, [0, 128, 255, 255]);
    let other = Shape {
      format: wl_shm::Format::Rgb565,
      ..shape
    };
    assert_eq!(convert(&data, other, false), None);
    assert_eq!(convert(&data[..8], shape, false), None);
  }

  #[test]
  fn a_capture_is_picked_by_global_then_name_then_shape() {
    let captures = [
      (1, Some("DP-1"), (1920, 1080)),
      (2, Some("eDP-1"), (1200, 1920)),
      (3, None, (3840, 2160)),
    ];
    assert_eq!(pick_capture(&captures, 2, None, (1, 1)), Some(1));
    assert_eq!(pick_capture(&captures, 9, Some("DP-1"), (1, 1)), Some(0));
    // Same aspect ratio: the larger.
    assert_eq!(pick_capture(&captures, 9, None, (1920, 1080)), Some(2));
    assert_eq!(pick_capture(&captures, 9, None, (1000, 1600)), Some(1));
    assert_eq!(pick_capture(&[], 1, None, (1, 1)), None);
  }
}
