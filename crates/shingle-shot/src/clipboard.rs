//! Serving the copied PNG: the image is encoded in a thread while the
//! selection is already set, and each paste is written from a thread of
//! its own, so that a slow reader never stalls the tool
//! (docs/design/screenshot.md, section 6).

use std::{
  fs::File,
  io::Write,
  os::fd::OwnedFd,
  sync::{Arc, Condvar, Mutex},
  thread::JoinHandle,
};

/// The MIME types the selection offers, best first.
pub const MIME_TYPES: [&str; 2] = ["image/png", "image/x-png"];

/// Whether a paste of `mime` can be served.
pub fn offered(mime: &str) -> bool {
  MIME_TYPES.contains(&mime)
}

/// The encoded bytes, or why there are none.
type Encoded = Result<Arc<Vec<u8>>, String>;

/// The PNG, once it is encoded; shared by the saver and every paste.
#[derive(Clone, Default)]
pub struct Image {
  inner: Arc<(Mutex<Option<Encoded>>, Condvar)>,
}

impl Image {
  /// Stores the encoded bytes, or why there are none, and wakes whoever
  /// waits.
  pub fn set(&self, result: Result<Vec<u8>, String>) {
    let (lock, ready) = &*self.inner;
    let mut slot = lock.lock().unwrap_or_else(|error| error.into_inner());
    *slot = Some(result.map(Arc::new));
    ready.notify_all();
  }

  /// Waits for the bytes.
  pub fn wait(&self) -> Encoded {
    let (lock, ready) = &*self.inner;
    let mut slot = lock.lock().unwrap_or_else(|error| error.into_inner());
    loop {
      if let Some(result) = slot.as_ref() {
        return result.clone();
      }
      slot = ready.wait(slot).unwrap_or_else(|error| error.into_inner());
    }
  }

  /// Encodes with `encode` in a thread into this image.
  pub fn encode_in_thread(
    &self,
    encode: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static,
  ) -> std::io::Result<JoinHandle<()>> {
    let image = self.clone();
    std::thread::Builder::new()
      .name("encode".to_owned())
      .spawn(move || image.set(encode()))
  }
}

/// Writes `image` to `fd` from a thread once it is encoded, then closes
/// it; a reader that goes away only ends that thread.
pub fn serve(image: &Image, fd: OwnedFd) -> std::io::Result<JoinHandle<()>> {
  let image = image.clone();
  std::thread::Builder::new()
    .name("paste".to_owned())
    .spawn(move || {
      let mut file = File::from(fd);
      match image.wait() {
        Ok(bytes) => {
          if let Err(error) = file.write_all(&bytes) {
            eprintln!("shingle-shot: a paste ended early: {error}");
          }
        }
        Err(error) => eprintln!("shingle-shot: nothing to paste: {error}"),
      }
    })
}

#[cfg(test)]
mod tests {
  use std::io::Read;

  use super::*;

  #[test]
  fn pastes_wait_for_the_image_and_get_all_of_it() {
    let image = Image::default();
    let (reader, writer) = rustix::pipe::pipe().unwrap();
    let paste = serve(&image, writer).unwrap();
    // Larger than a pipe's buffer, so that the writer blocks on the reader.
    let bytes = (0..300_000).map(|index| index as u8).collect::<Vec<_>>();
    let expected = bytes.clone();
    image.encode_in_thread(move || Ok(bytes)).unwrap();
    let mut read = Vec::new();
    File::from(reader).read_to_end(&mut read).unwrap();
    paste.join().unwrap();
    assert_eq!(read, expected);
    // A second paste gets the same bytes at once.
    let (reader, writer) = rustix::pipe::pipe().unwrap();
    let paste = serve(&image, writer).unwrap();
    let mut again = Vec::new();
    File::from(reader).read_to_end(&mut again).unwrap();
    paste.join().unwrap();
    assert_eq!(again, expected);
  }

  #[test]
  fn a_failed_encoding_closes_the_paste_empty() {
    let image = Image::default();
    image.set(Err("no".into()));
    let (reader, writer) = rustix::pipe::pipe().unwrap();
    serve(&image, writer).unwrap().join().unwrap();
    let mut read = Vec::new();
    File::from(reader).read_to_end(&mut read).unwrap();
    assert!(read.is_empty());
    assert!(offered("image/png") && !offered("text/plain"));
  }
}
