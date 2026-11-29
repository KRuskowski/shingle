//! Shingle's interactive frontend, shared by the nested and native hosts.
//!
//! It knows nothing about winit, DRM or libinput. A host binary creates a
//! [`Frontend`], registers its seat devices with the compositor, feeds it
//! [`host::InputEvent`]s and implements [`host::Host`] for the few things
//! only it can do; see docs/design/native-backend.md, "Frontend split".

#![warn(missing_docs)]

pub mod animate;
pub mod bindings;
pub mod clock_widget;
mod dmabuf;
mod drag_effects;
pub mod expo;
pub mod expo_float;
pub mod extra_gestures;
mod focus_highlight;
pub mod frame_raster;
mod frontend;
pub mod host;
pub mod icon_theme;
pub mod keyboard;
pub mod recorder;
pub mod render_target;
pub mod scale;
pub mod scale_title;
mod shm;
pub mod straddle;
mod switcher_view;
#[cfg(test)]
mod test_client;
#[cfg(test)]
mod test_gpu;
pub mod turn_trace;
pub mod vswipe;
pub mod workspace_transition;

pub use frontend::{CursorImage, CursorPlane, Frontend};

/// The longest a host's loop sleeps between two turns when nothing is
/// due. Every source of work wakes the loop by a descriptor or a deadline
/// ([`Frontend::next_deadline`], [`shingle::Compositor::next_deadline`]),
/// so an idle loop wakes only at this cap, once a second
/// (docs/design/native-backend.md, "Sleeping when idle"). It is a safety
/// net for what has no descriptor on a host: a config file whose
/// directory inotify cannot watch, or a child the kernel gives no pidfd.
pub const MAX_SLEEP: std::time::Duration = std::time::Duration::from_secs(1);
