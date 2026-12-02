//! The app home's lock ([`AppLock`]): one app process per app home may
//! change the list of Workspaces. Every test passes a scratch app home; none
//! touches the real one.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use smithagents_app::app_lock::{AppLock, LockState, APP_LOCK_FILE};

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_second_lock_on_one_home_is_refused_until_the_first_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();

    let first = AppLock::take(home);
    assert!(matches!(first, AppLock::Mine(_)), "{first:?}");
    assert!(!first.list_read_only());
    assert!(!first.unavailable());
    assert_eq!(first.state(), LockState::Held);

    let second = AppLock::take(home);
    assert!(matches!(second, AppLock::Elsewhere), "{second:?}");
    assert!(second.list_read_only());
    assert!(!second.unavailable());
    assert_eq!(second.state(), LockState::Elsewhere);

    drop(first);
    let third = AppLock::take(home);
    assert!(matches!(third, AppLock::Mine(_)), "free again: {third:?}");
    // Another home is another lock.
    let other = tempfile::tempdir().unwrap();
    assert!(matches!(AppLock::take(other.path()), AppLock::Mine(_)));
}

#[test]
fn the_lock_file_is_private_and_a_missing_home_is_made() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");

    let lock = AppLock::take(&home);

    assert!(matches!(lock, AppLock::Mine(_)), "{lock:?}");
    assert_eq!(APP_LOCK_FILE, "app.lock");
    assert_eq!(mode(&home), 0o700);
    assert_eq!(mode(&home.join(APP_LOCK_FILE)), 0o600);
    assert_eq!(
        fs::read(home.join(APP_LOCK_FILE)).unwrap(),
        b"",
        "it holds nothing"
    );
}

#[test]
fn a_lock_that_cannot_be_taken_guards_nothing_and_refuses_nothing() {
    let dir = tempfile::tempdir().unwrap();
    // The app home is a file: the lock file cannot be opened.
    let home = dir.path().join("home");
    fs::write(&home, "").unwrap();

    let lock = AppLock::take(&home);

    assert!(matches!(lock, AppLock::Unavailable), "{lock:?}");
    assert!(!lock.list_read_only());
    assert!(lock.unavailable(), "it holds no lock: it changes no daemon");
    assert_eq!(lock.state(), LockState::Unavailable);
}
