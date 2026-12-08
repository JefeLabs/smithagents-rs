//! A boxed turn: the arguments of its `box run`, and its stderr sorted.
//!
//! Box's stderr names host paths and grants over several lines, so it is
//! sorted line by line with what came before: box's own lines and their
//! indented continuations are never kept, its first error line is the turn's
//! sentence (masked and cut), and the line that names the turn's box names it
//! for the turn's after-steps. Nothing here is logged.

use std::path::PathBuf;
use std::sync::Arc;

use smithagents_core::ids::AgentId;

use super::profile::{box_line_text, profile_name};
use crate::sandbox::{SandboxRun, StderrLine, StderrSorter};

/// The longest sentence a failure takes from box's error line.
const SENTENCE_MAX: usize = 300;

/// The program's switch that box's own permission handling replaces.
const SKIP_PERMISSIONS: &str = "--dangerously-skip-permissions";

/// Whether `text` is a box ID: `b-` and 16 lower-case hex digits.
#[must_use]
pub fn is_box_id(text: &str) -> bool {
    text.strip_prefix("b-").is_some_and(|digits| {
        digits.len() == 16
            && digits
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// `run sa-<id12> --no-banner -- <args without --dangerously-skip-permissions>`.
/// Everything the program is given follows `--`, so none of it is an option of
/// box's.
#[must_use]
pub fn run_args(id: AgentId, program_args: Vec<String>) -> Vec<String> {
    let mut args = vec![
        "run".to_owned(),
        profile_name(id),
        "--no-banner".to_owned(),
        "--".to_owned(),
    ];
    args.extend(
        program_args
            .into_iter()
            .filter(|arg| arg != SKIP_PERMISSIONS),
    );
    args
}

/// The box ID that `box: running profile <profile> with box ID <id> (…`
/// names, when the line names `profile` and the ID is one.
#[must_use]
pub fn box_id_of<'a>(line: &'a str, profile: &str) -> Option<&'a str> {
    let rest = line.strip_prefix("box: running profile ")?;
    let (named, after) = rest.split_once(" with box ID ")?;
    if named != profile {
        return None;
    }
    let id = after.split_whitespace().next()?;
    is_box_id(id).then_some(id)
}

/// What follows box's prefix, when `line` begins with one.
fn after_prefix(line: &str) -> Option<&str> {
    ["box:", "strands-box:"]
        .iter()
        .find_map(|prefix| line.strip_prefix(prefix))
        .map(str::trim_start)
}

/// Whether `line` is an error line with a code and no prefix: `error[`, one
/// capital letter, four digits and `]:`.
fn is_coded_error(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("error[") else {
        return false;
    };
    let code = rest.as_bytes();
    code.len() >= 5
        && code[0].is_ascii_uppercase()
        && code[1..5].iter().all(u8::is_ascii_digit)
        && rest.get(5..).is_some_and(|tail| tail.starts_with("]:"))
}

/// Sorts one boxed turn's stderr: box's lines and their indented
/// continuations are box's; box's error lines are the sentence (the first;
/// masked later with the failure, the home as `~`, at most 300 characters);
/// the first line naming the box sets `run.run_id`.
pub struct BoxSorter {
    run: Arc<SandboxRun>,
    user_home: Option<PathBuf>,
    /// The turn's profile: the only name a line may give a box ID for.
    profile: String,
    /// Whether the line before was box's, or a continuation of one.
    in_box: bool,
    /// Whether any line of the program's own has been seen: after one, a
    /// coded error with no prefix is the program's.
    program_seen: bool,
    error: Option<String>,
}

impl BoxSorter {
    /// A sorter for the turn `run`; the person's home is written `~`.
    #[must_use]
    pub fn new(run: Arc<SandboxRun>, user_home: Option<PathBuf>) -> BoxSorter {
        let profile = profile_name(run.agent.id);
        BoxSorter {
            run,
            user_home,
            profile,
            in_box: false,
            program_seen: false,
            error: None,
        }
    }

    /// What `line` is when it is box's, or a continuation of box's line.
    fn box_kind(&self, line: &str) -> Option<StderrLine> {
        if let Some(rest) = after_prefix(line) {
            let is_error = rest.starts_with("error:") || rest.starts_with("error[");
            return Some(if is_error {
                StderrLine::ToolError
            } else {
                StderrLine::Dropped
            });
        }
        if !self.program_seen && is_coded_error(line) {
            return Some(StderrLine::ToolError);
        }
        (self.in_box && line.starts_with("  ")).then_some(StderrLine::Dropped)
    }
}

impl StderrSorter for BoxSorter {
    fn line(&mut self, line: &str) -> StderrLine {
        let Some(kind) = self.box_kind(line) else {
            self.in_box = false;
            self.program_seen = true;
            return StderrLine::Program;
        };
        self.in_box = true;
        if kind == StderrLine::ToolError && self.error.is_none() {
            let text = box_line_text(line, self.user_home.as_deref(), SENTENCE_MAX);
            self.error = Some(text).filter(|text| !text.is_empty());
        }
        if let Some(id) = box_id_of(line, &self.profile) {
            // Set once: the first line that names the box is box's own.
            let _ = self.run.run_id.set(id.to_owned());
        }
        kind
    }

    fn sentence(&self) -> Option<String> {
        self.error.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_id_is_b_and_16_hex_digits() {
        assert!(is_box_id("b-0123456789abcdef"));
        for not in [
            "b-0123456789ABCDEF",
            "b-0123",
            "x-0123456789abcdef",
            "b-0123456789abcdef0",
            "../b-0123456789abcdef",
        ] {
            assert!(!is_box_id(not), "{not}");
        }
    }

    #[test]
    fn the_turn_runs_the_profile_without_box_s_own_permission_switch() {
        let id = AgentId::new();
        let args = vec![
            "-p".to_owned(),
            "--dangerously-skip-permissions".to_owned(),
            "--output-format".to_owned(),
            "stream-json".to_owned(),
        ];
        let want = [
            "run".to_owned(),
            profile_name(id),
            "--no-banner".to_owned(),
            "--".to_owned(),
            "-p".to_owned(),
            "--output-format".to_owned(),
            "stream-json".to_owned(),
        ];
        assert_eq!(run_args(id, args), want);
        assert_eq!(
            box_id_of("box: running profile sa-0123456789ab with box ID b-0000000000000001 (records: /path/to/r)", "sa-0123456789ab"),
            Some("b-0000000000000001")
        );
        assert_eq!(
            box_id_of(
                "box: running profile sa-0123456789ab with box ID ../x (records: /path/to/r)",
                "sa-0123456789ab"
            ),
            None
        );
        assert_eq!(
            box_id_of("box: running profile sa-0123456789ab with box ID b-0000000000000001 (records: /path/to/r)", "sa-ba9876543210"),
            None
        );
    }
}
