//! The daemon's line for a panic, in a test binary of its own: a panic hook
//! is the whole process's, so in a binary shared with other tests it would
//! take their failure messages too.

use std::panic;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use smithagents_server::lifecycle::{write_panic_line, PANIC_MESSAGE_WITHHELD};

/// Made up: what a message the code formatted could hold.
const HELD: &str = "a1-made-up-panic-5ecret";
/// A message fixed in the code.
const LITERAL: &str = "a text fixed in the code";

#[test]
fn a_panic_s_line_has_its_place_and_a_literal_message_and_never_a_formatted_one() {
    let written = Arc::new(Mutex::new(Vec::<u8>::new()));
    let into = Arc::clone(&written);
    panic::set_hook(Box::new(move |info| {
        let mut buffer = into.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = write_panic_line(info, &mut *buffer);
    }));
    let held = HELD.to_owned();
    // One after the other, so the lines come in this order; each panics on
    // the line after the one its place is taken from.
    let formatted_at = line!() + 1;
    let formatted = thread::spawn(move || panic!("the source panicked holding {held}")).join();
    let literal_at = line!() + 1;
    let literal = thread::spawn(|| panic!("a text fixed in the code")).join();
    // The default hook again before anything is asserted, so that a failure
    // here says why.
    let _ = panic::take_hook();

    assert!(formatted.is_err() && literal.is_err());
    let text = String::from_utf8(written.lock().unwrap().clone()).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "one line per panic: {text:?}");
    for (line, at, message) in [
        (lines[0], formatted_at, PANIC_MESSAGE_WITHHELD),
        (lines[1], literal_at, LITERAL),
    ] {
        let place = format!("smithagentsd: a thread panicked at {}:{at}:", file!());
        let rest = line
            .strip_prefix(&place)
            .unwrap_or_else(|| panic!("{line:?} does not begin with {place:?}"));
        let (column, said) = rest
            .split_once(": ")
            .unwrap_or_else(|| panic!("{line:?} has no message"));
        assert!(column.parse::<u32>().is_ok(), "{line:?}");
        assert_eq!(said, message, "{line:?}");
    }
    assert_eq!(PANIC_MESSAGE_WITHHELD, "(message withheld)");
    for held in [HELD, "5ecret", "the source panicked"] {
        assert!(!text.contains(held), "{held:?} is in {text:?}");
    }
}
