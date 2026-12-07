//! The seam to the operating system's notifications.
//!
//! The app reaches the operating system through [`Notifier`] only. A shell
//! runs with [`NoNotifier`] unless it is given another (`ShellOptions::notifier`
//! is `None` by default); the production shell factory in `lib.rs` is the one
//! place the real one is built, beside the real capturer and file picker, and
//! tests bring a fake that records what it was asked. No test, check or gate
//! shows a notification or asks for permission to show one.
//!
//! The real one posts no action buttons: a click brings the app forward and
//! that is all. A notification's tag replaces an earlier one of the same tag.

use gpui_kit::{App, SystemNotification};

/// One notification as the app asks for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsNotice {
    pub tag: String,
    pub title: String,
    pub body: String,
}

/// Posts a notification to the operating system, or to whatever stands in for it.
pub trait Notifier {
    fn notify(&self, notice: OsNotice, cx: &mut App);
}

/// What a shell runs with unless given another: does nothing.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoNotifier;

impl Notifier for NoNotifier {
    fn notify(&self, _notice: OsNotice, _cx: &mut App) {}
}

/// The production one: the system call with no actions. Built only by the
/// production shell factory.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlatformNotifier;

impl Notifier for PlatformNotifier {
    fn notify(&self, notice: OsNotice, cx: &mut App) {
        cx.show_system_notification(system_notification(&notice));
    }
}

/// What [`PlatformNotifier`] posts for `notice`: its tag, title and body, and
/// no action buttons.
pub fn system_notification(notice: &OsNotice) -> SystemNotification {
    SystemNotification {
        tag: notice.tag.clone().into(),
        title: notice.title.clone().into(),
        body: notice.body.clone().into(),
        actions: Vec::new(),
    }
}
