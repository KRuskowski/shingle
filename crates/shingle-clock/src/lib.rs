//! `shingle-clock`, a desktop clock and calendar widget for Shingle and
//! Wayfire (docs/design/clock-widget.md): big digits with the date above
//! them and the month's calendar to their right, as tall as the digits,
//! on the bottom layer. Days with events from an iCalendar file and from
//! calendar subscriptions (Google, Outlook) get a dot, in each
//! subscription's colour. It draws once a minute (or second) and on
//! calendar changes, and sleeps in between.

pub mod civil;
pub mod client;
pub mod clock;
pub mod draw;
pub mod feeds;
pub mod font;
pub mod ics;
pub mod layout;
pub mod nav;
pub mod shm;
pub mod wake;
pub mod widget;
