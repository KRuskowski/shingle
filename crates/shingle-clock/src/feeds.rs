//! Calendar subscriptions: iCalendar files fetched by URL, as Google
//! Calendar ("secret address in iCal format") and Outlook ("Publish a
//! calendar", ICS link) offer them without OAuth
//! (docs/design/clock-widget.md, "Subscriptions"). The URLs are secrets:
//! they live in their own file, which is read only with mode 0600
//! ([`subscriptions`]), and never appear in logs, traces, the main
//! config, WCM or IPC. Each is fetched on a thread of its own
//! ([`worker`]) over HTTPS ([`fetch`]) on a schedule with back-off
//! ([`schedule`]) and kept for offline use ([`cache`]).

pub mod cache;
pub mod fetch;
pub mod schedule;
pub mod subscriptions;
pub mod worker;
