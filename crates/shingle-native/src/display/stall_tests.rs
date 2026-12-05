//! Slow and held page flips through a fake card that blocks as NVIDIA's
//! driver does ([`FakeKms::nvidia_blocking`]): a flip that times out is
//! waited for without blocking, a commit refused with `EBUSY` meanwhile
//! keeps zero-copy scanout, and only a second timeout in a row makes a
//! blocking modeset.

use std::{cell::RefCell, rc::Rc, time::Duration};

use super::*;
use crate::{
  kms::{
    FORMAT_XRGB8888, MODIFIER_LINEAR,
    fake::{FakeKms, NVIDIA_FLIP_WAIT, connector_info, mode},
    in_formats::tests::blob,
  },
  pacing::FLIP_TIMEOUT,
  scanout::tests::FakeImporter,
};

type Card = Rc<RefCell<FakeKms>>;

const FLIP: CommitFlags =
  CommitFlags(CommitFlags::NONBLOCK.0 | CommitFlags::PAGE_FLIP_EVENT.0);

/// The three outputs of the workstation the stall was seen on, each on
/// zero-copy scanout with render fences, on a card that blocks as
/// NVIDIA's does.
fn workstation() -> (Card, Display, Vec<String>) {
  let mut fake = FakeKms::single_output().nvidia_blocking();
  let in_formats = blob(&[FORMAT_XRGB8888], &[(1, 0, MODIFIER_LINEAR)]);
  fake.in_formats = Some(in_formats.clone());
  for (index, name) in ["DP-1", "HDMI-A-2"].into_iter().enumerate() {
    let mut info = connector_info(20 + index as u32, name);
    info.modes = vec![mode(1920, 1080, 60, true)];
    let (crtc, plane) = fake.add_crtc();
    info.possible_crtcs = vec![crtc];
    fake.add_connector(info);
    fake.plane_in_formats.insert(plane, in_formats.clone());
  }
  let card = fake.shared();
  let mut display =
    Display::prepare(Box::new(Rc::clone(&card)), OutputPolicy::default())
      .expect("the display starts");
  display.start().expect("the modeset is accepted");
  display.set_scanout_choice(ScanoutChoice::Auto);
  let importer = FakeImporter::rendering(&[MODIFIER_LINEAR]);
  let names = display.outputs();
  assert_eq!(names.len(), 3);
  for name in &names {
    display.upgrade_scanout(name, &mut Rc::clone(&importer));
    assert!(matches!(
      display.scanout_status(name),
      Some(ScanoutStatus::ZeroCopy(_))
    ));
  }
  assert_eq!(card.borrow().blocked, Duration::ZERO);
  (card, display, names)
}

/// A fence that has signalled: an eventfd that is readable.
fn fence() -> Drawn {
  let fd = rustix::event::eventfd(1, rustix::event::EventfdFlags::CLOEXEC)
    .expect("an eventfd");
  Drawn::Fenced(RenderFence::new(fd))
}

/// Draws and flips a fenced frame on every output at `now`.
fn flip_all(display: &mut Display, names: &[String], now: Instant) {
  for name in names {
    assert!(display.begin_frame_on(name), "{name} is ready");
    display.present_on(name, &fence(), now);
  }
}

/// The flags and acceptance of the commits since the `since`th.
fn flags_since(card: &Card, since: usize) -> Vec<(CommitFlags, bool)> {
  card.borrow().commits[since..]
    .iter()
    .map(|(_, flags, accepted)| (*flags, *accepted))
    .collect()
}

#[test]
fn held_first_flips_time_out_without_a_blocking_modeset() {
  let (card, mut display, names) = workstation();
  let start = Instant::now();
  flip_all(&mut display, &names, start);
  // The kernel holds the three flips: no event comes.
  let before = card.borrow().commits.len();
  assert_eq!(display.check_timeout(start + FLIP_TIMEOUT), Ok(()));
  assert!(
    flags_since(&card, before).is_empty(),
    "nothing is committed at the timeout"
  );
  assert_eq!(card.borrow().blocked, Duration::ZERO, "nothing blocked");
  let mut redraws = display.take_redraws();
  redraws.sort();
  let mut expected = names.clone();
  expected.sort();
  assert_eq!(redraws, expected, "every output draws again");
  assert_eq!(
    display.fences_allowed(),
    Err("a page flip with IN_FENCE_FD on HDMI-A-1 did not complete".to_owned()),
    "fenced flips that never completed turn fences off"
  );
  // The next frames are refused with EBUSY: the kernel still holds the
  // old flips. They wait for those, keeping zero-copy scanout.
  let busy = start + FLIP_TIMEOUT + Duration::from_millis(5);
  let before = card.borrow().commits.len();
  flip_all(&mut display, &names, busy);
  assert_eq!(flags_since(&card, before), [(FLIP, false); 3]);
  for name in &names {
    assert!(!display.ready_on(name), "{name} waits for the held flip");
    assert!(display.flip_overdue(name));
    assert!(matches!(
      display.scanout_status(name),
      Some(ScanoutStatus::ZeroCopy(_))
    ));
  }
  assert_eq!(display.deadline(), Some(busy + FLIP_TIMEOUT));
  // Asking for zero-copy again changes nothing while a flip is held.
  let importer = FakeImporter::rendering(&[MODIFIER_LINEAR]);
  let before = card.borrow().commits.len();
  for name in &names {
    display.upgrade_scanout(name, &mut Rc::clone(&importer));
  }
  assert!(flags_since(&card, before).is_empty());
  // The held flips complete late, half a second on.
  let crtcs: Vec<CrtcId> = card.borrow().pending.iter().copied().collect();
  assert_eq!(crtcs.len(), 3);
  for (sequence, crtc) in crtcs.into_iter().enumerate() {
    card.borrow_mut().complete_flip_on(
      crtc,
      Duration::from_millis(1500),
      sequence as u32,
    );
  }
  assert!(
    display.dispatch_flips().is_empty(),
    "the late flips presented none of our frames"
  );
  for name in &names {
    assert!(display.ready_on(name));
    assert!(!display.flip_overdue(name));
  }
  assert_eq!(display.take_redraws().len(), 3);
  // Frames flip again, with the plane on zero-copy and no fence.
  let later = busy + Duration::from_millis(600);
  let before = card.borrow().commits.len();
  flip_all(&mut display, &names, later);
  assert_eq!(flags_since(&card, before), [(FLIP, true); 3]);
  let crtcs: Vec<CrtcId> = card.borrow().pending.iter().copied().collect();
  for crtc in crtcs {
    card
      .borrow_mut()
      .complete_flip_on(crtc, Duration::from_secs(2), 9);
  }
  let presented = display.dispatch_flips();
  assert_eq!(presented.len(), 3);
  assert!(
    presented
      .iter()
      .all(|(_, info)| info.flags.contains(PresentationFlags::ZeroCopy))
  );
  assert_eq!(card.borrow().blocked, Duration::ZERO, "never blocked");
}

#[test]
fn a_flip_held_past_a_second_timeout_is_recovered_with_a_modeset() {
  let (card, mut display, names) = workstation();
  let name = &names[0];
  let start = Instant::now();
  assert!(display.begin_frame_on(name));
  display.present_on(name, &fence(), start);
  assert_eq!(display.check_timeout(start + FLIP_TIMEOUT), Ok(()));
  let busy = start + FLIP_TIMEOUT;
  assert!(display.begin_frame_on(name));
  display.present_on(name, &fence(), busy);
  assert!(display.flip_overdue(name));
  // The held flip never completes: the second timeout makes the modeset
  // that the driver blocks on until it lets go of the flip.
  let before = card.borrow().commits.len();
  assert_eq!(display.check_timeout(busy + FLIP_TIMEOUT), Ok(()));
  assert_eq!(
    flags_since(&card, before),
    [
      (CommitFlags::TEST_ONLY | CommitFlags::ALLOW_MODESET, true),
      (CommitFlags::ALLOW_MODESET, true),
    ]
  );
  assert_eq!(card.borrow().blocked, NVIDIA_FLIP_WAIT);
  assert!(display.ready_on(name));
  assert!(!display.flip_overdue(name));
  // The event the driver sent while letting go is stale.
  assert!(display.dispatch_flips().is_empty());
  assert!(display.begin_frame_on(name));
  display.present_on(name, &fence(), busy + FLIP_TIMEOUT);
  assert_eq!(
    flags_since(&card, before + 2),
    [(FLIP, true)],
    "zero-copy flips go on"
  );
  assert!(matches!(
    display.scanout_status(name),
    Some(ScanoutStatus::ZeroCopy(_))
  ));
}

#[test]
fn the_old_recovery_blocked_for_seconds_on_this_card() {
  // What the previous recovery did at the first timeout: a blocking
  // modeset of each output while the kernel still held its flip.
  let (card, mut display, names) = workstation();
  flip_all(&mut display, &names, Instant::now());
  for index in 0..names.len() {
    display.modeset_one(index).expect("the driver accepts it");
  }
  assert_eq!(card.borrow().blocked, NVIDIA_FLIP_WAIT * 3);
}
