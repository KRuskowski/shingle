//! Window rectangles from Wayfire IPC (`window-rules/list-views` on
//! `$WAYFIRE_SOCKET`), which Shingle and Wayfire both answer; the
//! foreign-toplevel protocols carry no geometry.

use std::{
  io::{Read, Write},
  os::unix::net::UnixStream,
  path::Path,
  time::Duration,
};

use serde_json::{Value, json};

/// How long the IPC may take.
const TIMEOUT: Duration = Duration::from_millis(500);

/// A view as the IPC lists it, in its output's logical coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
  /// Its title.
  pub title: String,
  /// Its output's name.
  pub output: String,
  /// Its geometry, frame included: x, y, width, height.
  pub geometry: (f64, f64, f64, f64),
  /// When it last had the focus; higher is more recent.
  pub focused: i64,
}

/// One Wayfire IPC request: a little-endian 32-bit length, then JSON.
pub fn request(stream: &mut UnixStream, method: &str) -> Result<Value, String> {
  let body = json!({"method": method, "data": {}}).to_string();
  let mut message = (body.len() as u32).to_le_bytes().to_vec();
  message.extend_from_slice(body.as_bytes());
  stream
    .write_all(&message)
    .map_err(|error| format!("IPC: {error}"))?;
  let mut length = [0; 4];
  stream
    .read_exact(&mut length)
    .map_err(|error| format!("IPC: {error}"))?;
  let mut reply = vec![0; u32::from_le_bytes(length) as usize];
  stream
    .read_exact(&mut reply)
    .map_err(|error| format!("IPC: {error}"))?;
  serde_json::from_slice(&reply).map_err(|error| format!("IPC: {error}"))
}

/// The toplevels of a `list-views` reply that can be picked: mapped, not
/// minimized, on an output; the most recently focused first.
pub fn parse_views(reply: &Value) -> Vec<View> {
  let Some(views) = reply.as_array() else {
    return Vec::new();
  };
  let number = |value: &Value| value.as_f64().unwrap_or(0.0);
  let mut found = views
    .iter()
    .filter(|view| {
      view["role"].as_str() == Some("toplevel")
        && view["mapped"].as_bool().unwrap_or(true)
        && !view["minimized"].as_bool().unwrap_or(false)
    })
    .filter_map(|view| {
      let output = view["output-name"].as_str()?.to_owned();
      let geometry = &view["geometry"];
      let width = number(&geometry["width"]);
      let height = number(&geometry["height"]);
      (width > 0.0 && height > 0.0 && output != "null").then(|| View {
        title: view["title"].as_str().unwrap_or_default().to_owned(),
        output,
        geometry: (
          number(&geometry["x"]),
          number(&geometry["y"]),
          width,
          height,
        ),
        focused: view["last-focus-timestamp"].as_i64().unwrap_or(0),
      })
    })
    .collect::<Vec<_>>();
  found.sort_by_key(|view| std::cmp::Reverse(view.focused));
  found
}

/// The views of the compositor listening on `socket`.
pub fn list_views(socket: &Path) -> Result<Vec<View>, String> {
  let mut stream = UnixStream::connect(socket)
    .map_err(|error| format!("IPC {}: {error}", socket.display()))?;
  let _ = stream.set_read_timeout(Some(TIMEOUT));
  let _ = stream.set_write_timeout(Some(TIMEOUT));
  let reply = request(&mut stream, "window-rules/list-views")?;
  if let Some(error) = reply.get("error") {
    return Err(format!("IPC: {error}"));
  }
  Ok(parse_views(&reply))
}

#[cfg(test)]
mod tests {
  use std::os::unix::net::UnixListener;

  use super::*;

  fn view(title: &str, focus: i64, x: f64) -> Value {
    json!({
      "title": title, "role": "toplevel", "mapped": true,
      "minimized": false, "output-name": "DP-1",
      "geometry": {"x": x, "y": 10, "width": 300, "height": 200},
      "last-focus-timestamp": focus,
    })
  }

  #[test]
  fn views_are_filtered_and_ordered_by_focus() {
    let mut minimized = view("minimized", 9, 0.0);
    minimized["minimized"] = json!(true);
    let mut panel = view("panel", 8, 0.0);
    panel["role"] = json!("desktop-environment");
    let mut nowhere = view("nowhere", 7, 0.0);
    nowhere["output-name"] = json!("null");
    let reply = json!([
      view("old", 1, 5.0),
      minimized,
      panel,
      nowhere,
      view("new", 5, 50.0)
    ]);
    let views = parse_views(&reply);
    let titles = views
      .iter()
      .map(|view| view.title.as_str())
      .collect::<Vec<_>>();
    assert_eq!(titles, ["new", "old"]);
    assert_eq!(views[0].geometry, (50.0, 10.0, 300.0, 200.0));
    assert!(parse_views(&json!({"error": "x"})).is_empty());
  }

  #[test]
  fn the_ipc_frames_requests_and_replies() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("ipc");
    let listener = UnixListener::bind(&socket).unwrap();
    let server = std::thread::spawn(move || {
      let (mut stream, _) = listener.accept().unwrap();
      let mut length = [0; 4];
      stream.read_exact(&mut length).unwrap();
      let mut body = vec![0; u32::from_le_bytes(length) as usize];
      stream.read_exact(&mut body).unwrap();
      let request: Value = serde_json::from_slice(&body).unwrap();
      assert_eq!(request["method"], "window-rules/list-views");
      let reply = json!([view("a", 1, 0.0)]).to_string();
      stream
        .write_all(&(reply.len() as u32).to_le_bytes())
        .unwrap();
      stream.write_all(reply.as_bytes()).unwrap();
    });
    let views = list_views(&socket).unwrap();
    server.join().unwrap();
    assert_eq!(views.len(), 1);
    assert!(list_views(&directory.path().join("missing")).is_err());
  }
}
