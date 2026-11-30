//! A client of Shingle's Wayfire IPC: what Shingle made of the config
//! file after a change, and the outputs it drives (docs/design/wcm.md,
//! "Live apply" and "Monitors").
//!
//! The socket is `--ipc PATH` or `WAYFIRE_SOCKET`, which Shingle sets
//! for the programs it starts. Each call opens its own connection with
//! short timeouts, so a busy or gone compositor never stalls the window
//! for long.

use std::{
  ffi::OsString,
  io::{Read, Write},
  os::unix::net::UnixStream,
  path::PathBuf,
  time::Duration,
};

use serde_json::{Value, json};

/// How long a call may take.
const TIMEOUT: Duration = Duration::from_millis(400);

/// The IPC socket: the explicit one, or `WAYFIRE_SOCKET` from `env`.
pub fn socket(
  explicit: Option<PathBuf>,
  env: impl Fn(&str) -> Option<OsString>,
) -> Option<PathBuf> {
  explicit.or_else(|| {
    env("WAYFIRE_SOCKET")
      .filter(|value| !value.is_empty())
      .map(PathBuf::from)
  })
}

/// A Wayfire IPC frame: the body's length, little-endian, then the body.
pub fn frame(message: &Value) -> Vec<u8> {
  let body = message.to_string().into_bytes();
  let mut bytes = (body.len() as u32).to_le_bytes().to_vec();
  bytes.extend(body);
  bytes
}

/// A connection target.
#[derive(Clone, Debug)]
pub struct Ipc {
  /// The socket's path.
  pub path: PathBuf,
}

impl Ipc {
  /// One request and its reply; an `error` reply is an error.
  pub fn call(&self, method: &str, data: Value) -> Result<Value, String> {
    let fail = |error: std::io::Error| format!("IPC {method}: {error}");
    let mut stream = UnixStream::connect(&self.path).map_err(fail)?;
    stream.set_read_timeout(Some(TIMEOUT)).map_err(fail)?;
    stream.set_write_timeout(Some(TIMEOUT)).map_err(fail)?;
    stream
      .write_all(&frame(&json!({"method": method, "data": data})))
      .map_err(fail)?;
    let mut length = [0; 4];
    stream.read_exact(&mut length).map_err(fail)?;
    let mut body = vec![0; u32::from_le_bytes(length) as usize];
    stream.read_exact(&mut body).map_err(fail)?;
    let reply: Value = serde_json::from_slice(&body)
      .map_err(|error| format!("IPC {method}: {error}"))?;
    match reply.get("error").and_then(Value::as_str) {
      Some(error) => Err(format!("IPC {method}: {error}")),
      None => Ok(reply),
    }
  }

  /// `shingle/config-status`.
  pub fn config_status(&self) -> Result<ConfigStatus, String> {
    self
      .call("shingle/config-status", Value::Null)
      .map(|reply| ConfigStatus::from_json(&reply))
  }
}

/// What `shingle/config-status` says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConfigStatus {
  /// The file Shingle reads.
  pub path: Option<PathBuf>,
  /// Loads so far, failed ones included.
  pub generation: u64,
  /// Why the last load failed.
  pub error: Option<String>,
  /// The warnings of the last applied load.
  pub warnings: Vec<String>,
}

impl ConfigStatus {
  /// Reads a reply.
  pub fn from_json(reply: &Value) -> Self {
    Self {
      path: reply.get("path").and_then(Value::as_str).map(PathBuf::from),
      generation: reply.get("generation").and_then(Value::as_u64).unwrap_or(0),
      error: reply
        .get("last-error")
        .and_then(Value::as_str)
        .map(str::to_owned),
      warnings: reply
        .get("warnings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|warning| warning.as_str().map(str::to_owned))
        .collect(),
    }
  }
}

#[cfg(test)]
mod tests {
  use std::os::unix::net::UnixListener;

  use super::*;

  #[test]
  fn the_socket_is_explicit_or_from_the_environment() {
    let env = |name: &str| {
      (name == "WAYFIRE_SOCKET").then(|| OsString::from("/run/s/ipc"))
    };
    assert_eq!(socket(None, env), Some(PathBuf::from("/run/s/ipc")));
    assert_eq!(socket(Some("/x".into()), env), Some(PathBuf::from("/x")));
    assert_eq!(socket(None, |_| Some(OsString::new())), None);
    assert_eq!(socket(None, |_| None), None);
  }

  #[test]
  fn a_call_frames_the_request_and_reads_the_reply() {
    let directory = crate::test_directory("ipc");
    let path = directory.join("ipc");
    let listener = UnixListener::bind(&path).unwrap();
    let server = std::thread::spawn(move || {
      for reply in [
        json!({"path": "/c/s.yaml", "generation": 3, "loaded": false,
               "last-error": "bad", "warnings": ["line 3: odd"]}),
        json!({"error": "No such method"}),
      ] {
        let (mut stream, _) = listener.accept().unwrap();
        let mut length = [0; 4];
        stream.read_exact(&mut length).unwrap();
        let mut body = vec![0; u32::from_le_bytes(length) as usize];
        stream.read_exact(&mut body).unwrap();
        let request: Value = serde_json::from_slice(&body).unwrap();
        assert!(request["method"].as_str().unwrap().contains('/'));
        stream.write_all(&frame(&reply)).unwrap();
      }
    });
    let ipc = Ipc { path };
    let status = ipc.config_status().unwrap();
    assert_eq!(status.generation, 3);
    assert_eq!(status.error.as_deref(), Some("bad"));
    assert_eq!(status.warnings, ["line 3: odd"]);
    assert_eq!(status.path, Some(PathBuf::from("/c/s.yaml")));
    let error = ipc.call("nope/x", Value::Null).unwrap_err();
    assert!(error.contains("No such method"), "{error}");
    server.join().unwrap();
    std::fs::remove_dir_all(directory).unwrap();
  }
}
