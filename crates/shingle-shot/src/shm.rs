//! `wl_shm` buffers of an output's physical size, `ARGB8888`, which is
//! B, G, R, A in memory like the capture and the pixmaps.

use std::{
  fs::File,
  io,
  os::fd::AsFd,
  ptr::{self, NonNull},
  slice,
};

use rustix::{
  fs::{MemfdFlags, memfd_create},
  mm::{MapFlags, ProtFlags, mmap, munmap},
};
use wayland_client::{
  Dispatch, QueueHandle,
  protocol::{wl_buffer, wl_shm, wl_shm_pool},
};

use crate::geometry::Rect;

/// One buffer, its mapping, and what of it is out of date.
pub struct ShmBuffer {
  /// The buffer.
  pub buffer: wl_buffer::WlBuffer,
  /// Whether the compositor holds it.
  pub busy: bool,
  /// What changed since it was last drawn, to draw again before it is
  /// shown.
  pub stale: Vec<Rect>,
  /// Its width in pixels.
  pub width: u32,
  /// Its height in pixels.
  pub height: u32,
  pool: wl_shm_pool::WlShmPool,
  _file: File,
  mapping: NonNull<std::ffi::c_void>,
  len: usize,
}

impl ShmBuffer {
  /// A `width` × `height` buffer whose `wl_buffer` carries `data`; all of
  /// it is stale.
  pub fn new<State, Data>(
    shm: &wl_shm::WlShm,
    qh: &QueueHandle<State>,
    width: u32,
    height: u32,
    data: Data,
  ) -> io::Result<Self>
  where
    State: Dispatch<wl_buffer::WlBuffer, Data>
      + Dispatch<wl_shm_pool::WlShmPool, ()>
      + 'static,
    Data: Send + Sync + 'static,
  {
    let invalid =
      |what: &str| io::Error::new(io::ErrorKind::InvalidInput, what);
    let stride = width.checked_mul(4).ok_or_else(|| invalid("stride"))?;
    let len = (stride as usize)
      .checked_mul(height as usize)
      .filter(|len| *len > 0)
      .ok_or_else(|| invalid("size"))?;
    let protocol = |value: usize| {
      i32::try_from(value).map_err(|_| invalid("buffer too large"))
    };
    let file = File::from(memfd_create(
      "shingle-shot",
      MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
    )?);
    file.set_len(len as u64)?;
    // SAFETY: the file has `len` bytes; the shared mapping is owned by
    // this buffer alone and unmapped once, in Drop.
    let mapping = unsafe {
      mmap(
        ptr::null_mut(),
        len,
        ProtFlags::READ | ProtFlags::WRITE,
        MapFlags::SHARED,
        file.as_fd(),
        0,
      )?
    };
    let mapping = NonNull::new(mapping)
      .ok_or_else(|| io::Error::new(io::ErrorKind::OutOfMemory, "mmap"))?;
    let pool = shm.create_pool(file.as_fd(), protocol(len)?, qh, ());
    let buffer = pool.create_buffer(
      0,
      protocol(width as usize)?,
      protocol(height as usize)?,
      protocol(stride as usize)?,
      wl_shm::Format::Argb8888,
      qh,
      data,
    );
    Ok(Self {
      buffer,
      busy: false,
      stale: vec![Rect::new(0, 0, width as i32, height as i32)],
      width,
      height,
      pool,
      _file: file,
      mapping,
      len,
    })
  }

  /// The buffer's bytes, rows from the top.
  pub fn pixels(&mut self) -> &mut [u8] {
    // SAFETY: the mapping is valid for `len` bytes, and only this client
    // writes it, while the compositor does not hold the buffer.
    unsafe { slice::from_raw_parts_mut(self.mapping.as_ptr().cast(), self.len) }
  }
}

impl Drop for ShmBuffer {
  fn drop(&mut self) {
    self.buffer.destroy();
    self.pool.destroy();
    // SAFETY: the unique mapping from `new`, with no slice of it alive.
    if let Err(error) = unsafe { munmap(self.mapping.as_ptr(), self.len) } {
      eprintln!("shingle-shot: cannot unmap a buffer: {error}");
    }
  }
}
