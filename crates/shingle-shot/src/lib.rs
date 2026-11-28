//! shingle-shot: an annotating screenshot tool for Shingle and other
//! wlroots-style compositors (docs/design/screenshot.md).
//!
//! The library holds everything that needs no compositor, so that it is
//! unit-tested: rectangles and handles ([`geometry`]), annotations and
//! their undo ([`annotation`]), what keys and the pointer do ([`model`]),
//! the toolbar's layout ([`toolbar`]) and icons ([`icons`]), drawing and
//! the PNG ([`render`], [`text`]), where saves go ([`save`]), serving the
//! copy ([`clipboard`], [`daemon`]), window rectangles from Wayfire IPC
//! ([`views`]), the buffers ([`shm`]) and the command line ([`cli`]). The
//! binary adds the Wayland client.

pub mod annotation;
pub mod cli;
pub mod clipboard;
pub mod daemon;
pub mod geometry;
pub mod icons;
pub mod model;
pub mod render;
pub mod save;
pub mod shm;
pub mod text;
pub mod toolbar;
pub mod views;
