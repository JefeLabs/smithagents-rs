//! Masking: each value given to a turn or a polish pass, replaced by
//! `[NAME]` in what it prints, before any of it is stored, published or
//! logged.
//!
//! A [`Masker`] holds the values of one [`AgentEnv`] of
//! [`MIN_MASKED_BYTES`] or more, as `Secret`s, each with its variable's
//! name. [`Masker::mask`] replaces every exact occurrence of a value in a
//! text; [`Masker::mask_json`] does it in every string of a polish pass's
//! answer, object keys included; [`masked_events`] does it in a turn's
//! events as they stream.
//!
//! A text is read from its start, one character at a time. Where a value
//! starts, the longest value that does is replaced and the reading goes on
//! after it; so a value inside another is not cut. A turn's streamed text is
//! read the same way, so however it is cut into pieces it masks as the whole
//! text would: it is held back only from the first place where a value may
//! start once more text comes, which is a proper start of a value, so what
//! is held is always shorter than the longest value and ordinary text is
//! never held.
//!
//! Where the harness cut a text before it came here, the part of a value on
//! the kept side of the cut is masked too, when it is
//! [`MIN_CUT_FRAGMENT_BYTES`] or more. The mark of a cut is `…`, in two
//! places only: at the end of a tool's summary (its input's first 80
//! characters), where a proper start of a value just before the mark is
//! masked; and after the harness's words `; stderr: ` in a failure, where the
//! tail of the program's error output begins once its start was dropped, and
//! a proper end of a value just after the mark is masked. Where several
//! values fit, the longest fragment is masked, with the longer value's name
//! of two alike. A `…` anywhere else is no cut.
//!
//! What masking cannot do:
//! - Only an exact occurrence of a value is recognised. A value an agent
//!   prints transformed (in base64, reversed, one character per line, split
//!   by a tool across two tool lines, or split by a tool line between two
//!   pieces of text) is not.
//! - A value shorter than [`MIN_MASKED_BYTES`] is not masked at all.
//! - At a cut, up to 3 bytes of a value can show: a fragment shorter than
//!   [`MIN_CUT_FRAGMENT_BYTES`] is left, so that ordinary text that happens
//!   to end in the first letters of a value is not turned into a mask.
//! - The mask `[NAME]` tells a reader which variable was printed.
//! - Where two values overlap in a text (the end of one is the start of the
//!   other), the one that starts first is masked whole and what is left of
//!   the other is left: `aaa-5ecret-zzz-5ecret-aaa`, with the values
//!   `aaa-5ecret-zzz` and `zzz-5ecret-aaa`, shows the second one's last 11
//!   bytes.
//! - The `[NAME]` put in is not read again: a value that a mask and the text
//!   beside it would make up together is not masked.
//! - In an answer, a number, a boolean and null are not text and are left
//!   (the polish pass's schemas ask for strings only).
//!
//! A value's bytes are read here in three places only: [`Masker::new`] takes
//! each value's length and first byte, `Masker::next` compares a value with
//! the text, and `Masker::end_of_value_at_start` compares a value's ends with
//! the start of a cut text. Nothing here logs, and no error carries text.

use std::collections::{HashSet, VecDeque};
use std::fmt;

use futures::stream::{self, BoxStream, StreamExt};
use serde_json::{Map, Value};
use smithagents_plugin_host::Secret;

use super::AgentEnv;
use crate::harness::claude::STDERR_TAIL;
use crate::harness::HarnessEvent;

/// The shortest value masked, in bytes: a shorter one is too likely to be
/// ordinary text.
pub(crate) const MIN_MASKED_BYTES: usize = 8;
// An empty value would match everywhere without moving the reading on.
const _: () = assert!(MIN_MASKED_BYTES > 0);
/// The shortest part of a value masked where a text was cut, in bytes.
pub(crate) const MIN_CUT_FRAGMENT_BYTES: usize = 4;
/// The mark of a cut: the harness ends a tool's summary with it, and begins
/// a failure's stderr tail with it, where it cut the text.
const CUT: char = '…';
/// What a value is replaced by in a text for the log.
const LOGGED_MASK: &str = "[secret]";

/// The values given to one turn or pass, as `Secret`s, longest first. `Debug`
/// names only.
///
/// That `Debug` (the plan's) prints variables' names, which are keys of
/// `secrets.toml`: it is never logged. A text that is logged goes through
/// [`Masker::mask_for_log`], whose mask names nothing.
pub(crate) struct Masker {
    /// Each value of [`MIN_MASKED_BYTES`] or more with its variable's name:
    /// longest first, then by name.
    values: Vec<(String, Secret)>,
    /// Whether a value begins with this byte. Where the text's byte begins
    /// none, no value starts.
    starts: [bool; 256],
}

impl Masker {
    /// The values of `env` of [`MIN_MASKED_BYTES`] or more.
    pub(crate) fn new(env: &AgentEnv) -> Masker {
        let mut values: Vec<(String, Secret)> = env
            .iter()
            .filter(|(_, value)| value.expose().len() >= MIN_MASKED_BYTES)
            .map(|(name, value)| (name.to_owned(), value.clone()))
            .collect();
        values.sort_by(|(a, a_value), (b, b_value)| {
            let longer = b_value.expose().len().cmp(&a_value.expose().len());
            longer.then_with(|| a.cmp(b))
        });
        let mut starts = [false; 256];
        for (_, value) in &values {
            if let Some(&first) = value.expose().as_bytes().first() {
                starts[usize::from(first)] = true;
            }
        }
        Masker { values, starts }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Every exact occurrence of a value replaced by `[NAME]`; and where a
    /// failure's stderr tail was cut at its start, a proper end of a value
    /// just after the mark too.
    pub(crate) fn mask(&self, text: &str) -> String {
        self.masked(text, false, Mask::Name)
    }

    /// As [`Masker::mask`], but each value, and each part of one at a cut,
    /// becomes `[secret]`: for a text that is logged, which never names a
    /// variable.
    pub(crate) fn mask_for_log(&self, text: &str) -> String {
        self.masked(text, false, Mask::Log)
    }

    /// `text` masked as `mask` says. Where a stderr tail was cut at its
    /// start (the harness's [`STDERR_TAIL`], then the mark), a proper end of
    /// a value just after the mark is masked; when `cut_at_end` (a tool's
    /// summary) and the text ends with the mark, a proper start of a value
    /// just before it.
    fn masked(&self, text: &str, cut_at_end: bool, mask: Mask) -> String {
        if self.is_empty() {
            return text.to_owned();
        }
        let mut masked = String::with_capacity(text.len());
        let mut rest = text;
        if let Some((before, tail)) = cut_stderr_tail(text) {
            self.read(before, false, mask, &mut masked);
            masked.push_str(STDERR_TAIL);
            masked.push(CUT);
            rest = match self.end_of_value_at_start(tail) {
                Some((name, after)) => {
                    mask.put(&mut masked, name);
                    after
                }
                None => tail,
            };
        }
        match rest.strip_suffix(CUT).filter(|_| cut_at_end) {
            Some(kept) => {
                // What still waits at the end is a proper start of a value:
                // masked from MIN_CUT_FRAGMENT_BYTES on, else left (too short
                // to hold a whole value).
                match self.read(kept, true, mask, &mut masked) {
                    (start, Some(name)) if start.len() >= MIN_CUT_FRAGMENT_BYTES => {
                        mask.put(&mut masked, name);
                    }
                    (start, _) => masked.push_str(start),
                }
                masked.push(CUT);
            }
            None => {
                self.read(rest, false, mask, &mut masked);
            }
        }
        masked
    }

    /// Reads `text` from its start into `masked`, each value replaced as
    /// `mask` says: to its end, or with `more` to the first place where a
    /// value may start once more text comes. Returns the text from that
    /// place, a proper start of the value named with it (the longest such),
    /// or "" with no name.
    fn read<'t>(
        &self,
        text: &'t str,
        more: bool,
        mask: Mask,
        masked: &mut String,
    ) -> (&'t str, Option<&str>) {
        let mut rest = text;
        while let Some(next) = self.next(rest, more) {
            rest = match next {
                Next::Value(name, after) => {
                    mask.put(masked, name);
                    after
                }
                Next::Kept(c, after) => {
                    masked.push(c);
                    after
                }
                Next::Wait(name) => return (rest, Some(name)),
            };
        }
        (rest, None)
    }

    /// The longest start of `text`, of [`MIN_CUT_FRAGMENT_BYTES`] or more,
    /// that is a proper end of a value: that value's name (of two alike, the
    /// longer value's), and the text after it.
    fn end_of_value_at_start<'t>(&self, text: &'t str) -> Option<(&str, &'t str)> {
        // The fragment's length, its value's name and the text after it.
        let mut found: Option<(usize, &str, &'t str)> = None;
        for (name, value) in &self.values {
            let value = value.expose();
            // The value's proper ends, longest first, down to the shortest
            // masked and while longer than one found already.
            for (at, _) in value.char_indices().skip(1) {
                let Some(end) = value.get(at..) else { continue };
                if end.len() < MIN_CUT_FRAGMENT_BYTES
                    || found.is_some_and(|(len, _, _)| end.len() <= len)
                {
                    break;
                }
                if let Some(after) = text.strip_prefix(end) {
                    found = Some((end.len(), name, after));
                    break;
                }
            }
        }
        found.map(|(_, name, after)| (name, after))
    }

    /// Every string of `value`, object keys included.
    ///
    /// The strings are found with a stack of their own, not by recursion, so
    /// an answer nested however deep cannot overflow the thread's stack. A
    /// key with no value in it keeps itself; a masked key that comes out as
    /// a key already there takes the first of `KEY (2)`, `KEY (3)`, … that
    /// is not, so no entry is lost and the entries masked alike say so.
    pub(crate) fn mask_json(&self, value: &mut Value) {
        if self.is_empty() {
            return;
        }
        let mut stack = vec![value];
        while let Some(value) = stack.pop() {
            match value {
                Value::String(text) => *text = self.mask(text),
                Value::Array(items) => stack.extend(items.iter_mut()),
                Value::Object(entries) => {
                    self.mask_keys(entries);
                    stack.extend(entries.values_mut());
                }
                Value::Null | Value::Bool(_) | Value::Number(_) => {}
            }
        }
    }

    /// Masks each key of `entries`, as [`Masker::mask_json`] says, keeping
    /// the entries in their order.
    fn mask_keys(&self, entries: &mut Map<String, Value>) {
        let masked: Vec<Option<String>> = entries
            .keys()
            .map(|key| Some(self.mask(key)).filter(|masked| masked != key))
            .collect();
        if masked.iter().all(Option::is_none) {
            return;
        }
        let mut taken: HashSet<String> = entries
            .keys()
            .zip(&masked)
            .filter(|(_, masked)| masked.is_none())
            .map(|(key, _)| key.clone())
            .collect();
        for ((key, value), masked) in std::mem::take(entries).into_iter().zip(masked) {
            let key = match masked {
                None => key,
                Some(masked) => {
                    let mut free = masked.clone();
                    let mut n = 1;
                    while taken.contains(&free) {
                        n += 1;
                        free = format!("{masked} ({n})");
                    }
                    taken.insert(free.clone());
                    free
                }
            };
            entries.insert(key, value);
        }
    }

    /// What starts at the beginning of `rest`: the longest value that does;
    /// or, when more text may come after `rest` and `rest` is a proper start
    /// of a value, nothing decided yet (a longer value outranks a shorter
    /// one that is whole); else its first character, kept. `None` once
    /// `rest` is empty.
    ///
    /// The one place a value's text is compared with the text, beside
    /// [`Masker::end_of_value_at_start`] at a cut.
    fn next<'t>(&self, rest: &'t str, more: bool) -> Option<Next<'_, 't>> {
        let first = *rest.as_bytes().first()?;
        if self.starts[usize::from(first)] {
            for (name, value) in &self.values {
                let value = value.expose();
                if let Some(after) = rest.strip_prefix(value) {
                    return Some(Next::Value(name, after));
                }
                if more && value.starts_with(rest) {
                    return Some(Next::Wait(name));
                }
            }
        }
        let mut chars = rest.chars();
        chars.next().map(|c| Next::Kept(c, chars.as_str()))
    }
}

/// Where `text` holds a stderr tail cut at its start: the text before the
/// harness's [`STDERR_TAIL`], and the tail after the mark.
///
/// Only the FIRST `STDERR_TAIL` counts, and it is always the harness's own:
/// what comes before it is the harness's words and the exit status
/// (`claude exited with …`, `failed to wait for claude: …`), nothing an agent
/// controls. The same words with the mark further on are the program's own
/// output, and no cut.
fn cut_stderr_tail(text: &str) -> Option<(&str, &str)> {
    let (before, after) = text.split_once(STDERR_TAIL)?;
    Some((before, after.strip_prefix(CUT)?))
}

impl fmt::Debug for Masker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.values.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_tuple("Masker").field(&names).finish()
    }
}

/// What [`Masker::next`] found at the beginning of a text.
enum Next<'m, 't> {
    /// A value starts here: its variable's name, and the text after it.
    Value(&'m str, &'t str),
    /// No value starts here: the first character, kept, and the text after
    /// it.
    Kept(char, &'t str),
    /// A value may start here once more text comes: the longest such
    /// value's name. Never when no more can.
    Wait(&'m str),
}

/// What a value is replaced by.
#[derive(Clone, Copy)]
enum Mask {
    /// `[NAME]`, its variable's name.
    Name,
    /// `[secret]`, for the log, which never names a variable.
    Log,
}

impl Mask {
    /// Puts the mask of the variable `name` in `text`.
    fn put(self, text: &mut String, name: &str) {
        match self {
            Mask::Name => {
                text.push('[');
                text.push_str(name);
                text.push(']');
            }
            Mask::Log => text.push_str(LOGGED_MASK),
        }
    }
}

/// The turn's events with every value masked: assistant text is held back only
/// while its end could be the start of a value, and what is held is given out,
/// masked, before the next event of another kind and at the stream's end; an event
/// with nothing to give out yet is not sent. Tool names and summaries, result
/// text and failure messages are masked whole.
///
/// The assistant text of a turn is one text from its start to a tool line,
/// the turn's end (a completion or a failure) or the stream's end: there,
/// what is held is decided as the end of a text and given out before the
/// event. The events without text an agent wrote (a session's start, a text
/// block's start, the usage and a plan window's reading) do not end the text
/// (the service keeps the text on either side of them in one message, and
/// the chat streams it as one text): each goes out unchanged, after the text
/// that came before it; one that came while text was held waits for that
/// text, and one that came inside a value goes out right after the value's
/// mask.
///
/// A tool's summary that ends with the mark of a cut, and a failure whose
/// stderr tail begins with it, have the part of a value at the cut masked
/// too (the module's doc says how).
///
/// With an empty `masker`, `events` is given back as it is. The stream is
/// fused: after its end it answers its end again.
pub(crate) fn masked_events(
    events: BoxStream<'static, HarnessEvent>,
    masker: Masker,
) -> BoxStream<'static, HarnessEvent> {
    if masker.is_empty() {
        return events;
    }
    let state = (Some(events), TurnMasking::new(masker));
    stream::unfold(state, |(mut events, mut masking)| async move {
        loop {
            if let Some(event) = masking.ready.pop_front() {
                return Some((event, (events, masking)));
            }
            match events.as_mut()?.next().await {
                Some(event) => masking.take(event),
                None => {
                    masking.end();
                    events = None;
                }
            }
        }
    })
    .fuse()
    .boxed()
}

/// A turn's events on their way through a [`Masker`].
struct TurnMasking {
    masker: Masker,
    /// The assistant text not given out yet: from the first place where a
    /// value may start once more text comes. A proper start of a value, so
    /// shorter than the longest one.
    held: String,
    /// The events beside the text that came while text was held, each with
    /// how many bytes of `held` came before it.
    waiting: VecDeque<(usize, HarnessEvent)>,
    /// What can go out, in order.
    ready: VecDeque<HarnessEvent>,
}

impl TurnMasking {
    fn new(masker: Masker) -> TurnMasking {
        TurnMasking {
            masker,
            held: String::new(),
            waiting: VecDeque::new(),
            ready: VecDeque::new(),
        }
    }

    /// Takes the stream's next event. Every kind is named, with no arm for
    /// the rest: a new kind does not compile here until it is decided
    /// whether it holds text an agent wrote and whether it ends the text.
    fn take(&mut self, event: HarnessEvent) {
        match event {
            HarnessEvent::AssistantText { text } => {
                self.held.push_str(&text);
                self.give_out(true);
            }
            // What an agent wrote, masked whole; the text before it ends. The
            // summary may end with the mark of a cut; a failure's stderr tail
            // may begin with one (`mask` finds it).
            HarnessEvent::ToolUse { name, summary } => {
                let event = HarnessEvent::ToolUse {
                    name: self.masker.mask(&name),
                    summary: self.masker.masked(&summary, true, Mask::Name),
                };
                self.ends_text(event);
            }
            // The session id is the agent program's own, never what an agent
            // wrote, and the next turn resumes by it: left as it is.
            HarnessEvent::TurnCompleted {
                session_id,
                is_error,
                result_text,
            } => {
                let event = HarnessEvent::TurnCompleted {
                    session_id,
                    is_error,
                    result_text: result_text.map(|text| self.masker.mask(&text)),
                };
                self.ends_text(event);
            }
            HarnessEvent::Failed { message } => {
                let event = HarnessEvent::Failed {
                    message: self.masker.mask(&message),
                };
                self.ends_text(event);
            }
            // Beside the text, unchanged: a session id (as above), a block's
            // start, token counts and a cost, and a plan window's reading
            // (its status, times and share, and the window's name, which the
            // parser keeps only as `a-z`, `0-9` and `_` from the program's
            // own line) are not text an agent wrote.
            HarnessEvent::SessionStarted { session_id } => {
                self.beside(HarnessEvent::SessionStarted { session_id });
            }
            HarnessEvent::TextBlockStarted => self.beside(HarnessEvent::TextBlockStarted),
            HarnessEvent::Usage(usage) => self.beside(HarnessEvent::Usage(usage)),
            HarnessEvent::RateLimit(reading) => self.beside(HarnessEvent::RateLimit(reading)),
        }
    }

    /// The stream ended: what is held goes out.
    fn end(&mut self) {
        self.give_out(false);
    }

    /// An event that ends the text goes out after all of what is held.
    fn ends_text(&mut self, event: HarnessEvent) {
        self.give_out(false);
        self.ready.push_back(event);
    }

    /// An event beside the text goes out after the text that came before
    /// it: now, or behind what is held. It waits only while text is held:
    /// until the next text, tool line or end.
    fn beside(&mut self, event: HarnessEvent) {
        if self.held.is_empty() {
            self.ready.push_back(event);
        } else {
            self.waiting.push_back((self.held.len(), event));
        }
    }

    /// Gives out the held text, masked, as far as it is decided: all of it
    /// when no more text comes, else up to the first place a value may
    /// start. Each waiting event goes out once the text before it has: one
    /// that came inside a value, right after the value's mask.
    fn give_out(&mut self, more: bool) {
        let held = std::mem::take(&mut self.held);
        let mut rest = held.as_str();
        let mut text = String::new();
        loop {
            let decided = held.len() - rest.len();
            while self
                .waiting
                .front()
                .is_some_and(|(after, _)| *after <= decided)
            {
                put_text(&mut self.ready, &mut text);
                if let Some((_, event)) = self.waiting.pop_front() {
                    self.ready.push_back(event);
                }
            }
            rest = match self.masker.next(rest, more) {
                Some(Next::Value(name, after)) => {
                    Mask::Name.put(&mut text, name);
                    after
                }
                Some(Next::Kept(c, after)) => {
                    text.push(c);
                    after
                }
                Some(Next::Wait(_)) | None => break,
            };
        }
        put_text(&mut self.ready, &mut text);
        let decided = held.len() - rest.len();
        for (after, _) in &mut self.waiting {
            *after = after.saturating_sub(decided);
        }
        self.held = rest.to_owned();
    }
}

/// Puts `text` in `ready` as one assistant text, unless it is empty.
fn put_text(ready: &mut VecDeque<HarnessEvent>, text: &mut String) {
    if !text.is_empty() {
        ready.push_back(HarnessEvent::AssistantText {
            text: std::mem::take(text),
        });
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use futures::channel::mpsc;
    use futures::executor::block_on;
    use futures::stream::{self, BoxStream, StreamExt};
    use futures::FutureExt;
    use serde_json::{json, Map, Value};
    use smithagents_core::limits::{PlanStatus, RateLimitReading, TurnUsage};
    use smithagents_plugin_host::Secret;

    use super::*;
    use crate::harness::claude::{keep_line, tail_of, STDERR_TAIL};
    use crate::harness::claude_parser::parse_events;
    use crate::harness::HarnessEvent;
    use crate::secrets::AgentEnv;

    fn masker() -> Masker {
        Masker::new(&AgentEnv::new(vec![
            ("GH_TOKEN".into(), Secret::new("ghx-12345-5ecret")),
            ("SHORT".into(), Secret::new("7-bytes")),
            ("NPM_TOKEN".into(), Secret::new("npm-5ecret-longer")),
        ]))
    }

    fn env_of(vars: &[(&str, &str)]) -> AgentEnv {
        AgentEnv::new(
            vars.iter()
                .map(|(name, value)| ((*name).to_owned(), Secret::new(*value)))
                .collect(),
        )
    }

    fn text(text: &str) -> HarnessEvent {
        HarnessEvent::AssistantText { text: text.into() }
    }

    fn tool(name: &str, summary: &str) -> HarnessEvent {
        HarnessEvent::ToolUse {
            name: name.into(),
            summary: summary.into(),
        }
    }

    fn completed(result_text: Option<&str>) -> HarnessEvent {
        HarnessEvent::TurnCompleted {
            session_id: "session-1".into(),
            is_error: false,
            result_text: result_text.map(Into::into),
        }
    }

    fn failed(message: &str) -> HarnessEvent {
        HarnessEvent::Failed {
            message: message.into(),
        }
    }

    fn usage() -> HarnessEvent {
        HarnessEvent::Usage(TurnUsage {
            input_tokens: 12,
            output_tokens: 34,
            cache_creation_tokens: 5,
            cache_read_tokens: 6,
            cost_usd: Some(0.25),
        })
    }

    fn reading() -> HarnessEvent {
        HarnessEvent::RateLimit(RateLimitReading {
            status: PlanStatus::AllowedWarning,
            window: "five_hour".into(),
            resets_at: None,
            utilization: Some(0.5),
        })
    }

    /// The assistant text of `events`, joined.
    fn texts(events: &[HarnessEvent]) -> String {
        events
            .iter()
            .filter_map(|event| match event {
                HarnessEvent::AssistantText { text } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    fn send(tx: &mpsc::UnboundedSender<HarnessEvent>, event: HarnessEvent) {
        assert!(
            tx.unbounded_send(event).is_ok(),
            "the masked stream stopped reading"
        );
    }

    /// Every event the masked stream has ready now, without waiting.
    fn ready_now(out: &mut BoxStream<'static, HarnessEvent>) -> Vec<HarnessEvent> {
        let mut ready = Vec::new();
        while let Some(Some(event)) = out.next().now_or_never() {
            ready.push(event);
        }
        ready
    }

    #[test]
    fn every_occurrence_of_a_value_of_eight_bytes_or_more_is_masked() {
        let m = masker();
        assert_eq!(
            m.mask("a ghx-12345-5ecret b ghx-12345-5ecret"),
            "a [GH_TOKEN] b [GH_TOKEN]"
        );
        assert_eq!(m.mask("7-bytes stays"), "7-bytes stays");
        assert_eq!(m.mask("npm-5ecret-longer"), "[NPM_TOKEN]");
        let mut v = json!({
            "title": "ghx-12345-5ecret",
            "items": ["x npm-5ecret-longer"],
            "ghx-12345-5ecret": 1,
        });
        m.mask_json(&mut v);
        assert!(!v.to_string().contains("5ecret"), "{v}");
        assert_eq!(format!("{m:?}"), r#"Masker(["NPM_TOKEN", "GH_TOKEN"])"#); // longest first
        assert!(!format!("{m:#?}").contains("5ecret"));
    }

    #[test]
    fn a_value_of_eight_bytes_is_masked_and_a_shorter_one_is_not() {
        assert_eq!(MIN_MASKED_BYTES, 8);
        let m = Masker::new(&env_of(&[
            ("EIGHT", "8-bytes!"),
            ("SEVEN", "7-bytes"),
            ("EMPTY", ""),
        ]));
        assert!(!m.is_empty());
        assert_eq!(m.mask("8-bytes! 7-bytes"), "[EIGHT] 7-bytes");
        assert_eq!(format!("{m:?}"), r#"Masker(["EIGHT"])"#);
        // Bytes, not characters: four characters of two bytes each is eight.
        let m = Masker::new(&env_of(&[("WIDE", "éééé"), ("NARROW", "ééé")]));
        assert_eq!(m.mask("éééé ééé"), "[WIDE] ééé");
        // Of two values of one length, the first by name is tried first.
        let m = Masker::new(&env_of(&[
            ("B_SAME", "same-5ecret"),
            ("A_SAME", "same-5ecret"),
        ]));
        assert_eq!(format!("{m:?}"), r#"Masker(["A_SAME", "B_SAME"])"#);
        assert_eq!(m.mask("same-5ecret"), "[A_SAME]");
    }

    #[tokio::test]
    async fn a_value_split_across_two_pieces_is_masked_and_ordinary_text_is_not_held() {
        let events = vec![
            text("token: ghx-123"),
            text("45-5ecret done"),
            text("plain "),
            text("words"),
            tool("Bash", "echo ghx-12345-5ecret"),
            completed(Some("ghx-12345-5ecret")),
            failed("stderr: ghx-12345-5ecret"),
        ];
        let out: Vec<HarnessEvent> = masked_events(stream::iter(events).boxed(), masker())
            .collect()
            .await;
        let joined: String = texts(&out);
        assert_eq!(joined, "token: [GH_TOKEN] doneplain words");
        assert!(!format!("{out:?}").contains("5ecret"), "{out:?}");
        // "plain " came out before "words" arrived: the third event out is
        // AssistantText "plain "; the order of the other events is kept.
        assert_eq!(
            out,
            [
                text("token: "),
                text("[GH_TOKEN] done"),
                text("plain "),
                text("words"),
                tool("Bash", "echo [GH_TOKEN]"),
                completed(Some("[GH_TOKEN]")),
                failed("stderr: [GH_TOKEN]"),
            ]
        );
    }

    #[test]
    fn held_text_waits_only_for_the_next_piece_a_tool_line_or_the_end() {
        let (tx, rx) = mpsc::unbounded();
        let mut out = masked_events(rx.boxed(), masker());
        // Ordinary text goes out before anything more comes.
        send(&tx, text("plain "));
        assert_eq!(ready_now(&mut out), [text("plain ")]);
        // A text whose end is "gh", a value's start, gives out the rest...
        send(&tx, text("see gh"));
        assert_eq!(ready_now(&mut out), [text("see ")]);
        // ...and holds "gh" until a tool line, which it goes out before.
        send(&tx, tool("Bash", "ls"));
        assert_eq!(ready_now(&mut out), [text("gh"), tool("Bash", "ls")]);
        // A piece that may all be a value gives nothing out yet, and an
        // event with nothing to give out is not sent.
        send(&tx, text("ghx-12"));
        send(&tx, text(""));
        assert_eq!(ready_now(&mut out), []);
        // An event beside the text waits behind the text that came before
        // it; inside a value, it goes out right after the value's mask.
        send(&tx, usage());
        assert_eq!(ready_now(&mut out), []);
        send(&tx, text("345-5ecret!"));
        assert_eq!(
            ready_now(&mut out),
            [text("[GH_TOKEN]"), usage(), text("!")]
        );
        // A stream that ends while text is held gives it out, then the
        // events that waited behind it.
        send(&tx, text("and npm-5ec"));
        send(&tx, reading());
        assert_eq!(ready_now(&mut out), [text("and ")]);
        drop(tx);
        assert_eq!(ready_now(&mut out), [text("npm-5ec"), reading()]);
        // The end, and the end again: the stream is fused.
        assert_eq!(out.next().now_or_never(), Some(None));
        assert_eq!(out.next().now_or_never(), Some(None));
    }

    #[tokio::test]
    async fn every_kind_of_event_keeps_its_place_and_what_an_agent_wrote_is_masked() {
        let started = HarnessEvent::SessionStarted {
            session_id: "session-1".into(),
        };
        let events = vec![
            started.clone(),
            HarnessEvent::TextBlockStarted,
            text("my token is ghx-12345"),
            // Inside a value: out right after the value's mask.
            reading(),
            text("-5ec"),
            // A block's start inside a value: after the mask too, so the mask
            // ends the first block.
            HarnessEvent::TextBlockStarted,
            text("ret. npm-"),
            // After held text that is no value: out after that text.
            usage(),
            HarnessEvent::TextBlockStarted,
            text("gh"),
            // Behind held text that turns out to be ordinary: in its place.
            reading(),
            text("x-1 is not one"),
            tool("mcp__ghx-12345-5ecret", "echo npm-5ecret-longer"),
            usage(),
            HarnessEvent::TurnCompleted {
                session_id: "session-1".into(),
                is_error: true,
                result_text: Some("it printed npm-5ecret-longer".into()),
            },
            failed("exit status 1: ghx-12345-5ecret"),
            reading(),
            completed(None),
        ];
        let out: Vec<HarnessEvent> = masked_events(stream::iter(events).boxed(), masker())
            .collect()
            .await;
        assert_eq!(
            out,
            [
                started,
                HarnessEvent::TextBlockStarted,
                text("my token is "),
                text("[GH_TOKEN]"),
                reading(),
                HarnessEvent::TextBlockStarted,
                text(". "),
                text("npm-"),
                usage(),
                HarnessEvent::TextBlockStarted,
                text("gh"),
                reading(),
                text("x-1 is not one"),
                tool("mcp__[GH_TOKEN]", "echo [NPM_TOKEN]"),
                usage(),
                HarnessEvent::TurnCompleted {
                    session_id: "session-1".into(),
                    is_error: true,
                    result_text: Some("it printed [NPM_TOKEN]".into()),
                },
                failed("exit status 1: [GH_TOKEN]"),
                reading(),
                completed(None),
            ]
        );
    }

    #[tokio::test]
    async fn an_event_beside_the_text_keeps_its_place_while_held_text_is_decided_in_parts() {
        // "ghx-1" may start GH_TOKEN; with "a", "gh" is decided and "x-1a"
        // may still start X_TOKEN; with "q", the rest. The reading came after
        // "ghx-1", and goes out there.
        let env = env_of(&[("GH_TOKEN", "ghx-12345-5ecret"), ("X_TOKEN", "x-1abcdefg")]);
        let events = vec![text("ghx-1"), reading(), text("a"), text("q")];
        let out: Vec<HarnessEvent> = masked_events(stream::iter(events).boxed(), Masker::new(&env))
            .collect()
            .await;
        assert_eq!(out, [text("gh"), text("x-1"), reading(), text("aq")]);
    }

    #[test]
    fn with_no_value_to_mask_the_stream_is_given_back_as_it_is() {
        let none = Masker::new(&env_of(&[("SHORT", "7-bytes")]));
        assert!(none.is_empty());
        assert!(Masker::new(&AgentEnv::default()).is_empty());
        assert_eq!(format!("{none:?}"), "Masker([])");
        let events = vec![
            HarnessEvent::SessionStarted {
                session_id: "session-1".into(),
            },
            text(""),
            text("7-bytes and gh"),
            reading(),
            completed(Some("7-bytes")),
        ];
        let given = stream::iter(events.clone()).boxed();
        let at = std::ptr::from_ref(&*given).cast::<()>();
        let out = masked_events(given, none);
        assert_eq!(
            std::ptr::from_ref(&*out).cast::<()>(),
            at,
            "the same stream, not a wrapper"
        );
        assert_eq!(block_on(out.collect::<Vec<_>>()), events);
        let none = Masker::new(&AgentEnv::default());
        assert_eq!(none.mask("ghx-12345-5ecret"), "ghx-12345-5ecret");
        let mut v = json!({"ghx-12345-5ecret": ["ghx-12345-5ecret"]});
        none.mask_json(&mut v);
        assert_eq!(v, json!({"ghx-12345-5ecret": ["ghx-12345-5ecret"]}));
    }

    /// What `masked_events` gives for `whole` streamed in pieces cut at
    /// `cuts`, joined.
    fn streamed(env: &AgentEnv, whole: &str, cuts: &[usize]) -> String {
        let mut pieces = Vec::new();
        let mut from = 0;
        for &to in cuts.iter().chain([&whole.len()]) {
            pieces.push(text(&whole[from..to]));
            from = to;
        }
        let out = block_on(
            masked_events(stream::iter(pieces).boxed(), Masker::new(env)).collect::<Vec<_>>(),
        );
        texts(&out)
    }

    /// Every place `whole` can be cut between two pieces: each character
    /// boundary inside it. A piece is a `String`, so none ends inside a
    /// character; every cut a stream can make is here, before and after
    /// each multi-byte character, in a value and around it.
    fn cuts(whole: &str) -> Vec<usize> {
        whole
            .char_indices()
            .map(|(at, _)| at)
            .filter(|&at| at > 0)
            .collect()
    }

    /// `whole` masks to `want`, which holds no value; and so does `whole`
    /// streamed cut anywhere once, anywhere twice, and one character at a
    /// time.
    fn streams_as_whole(env: &AgentEnv, whole: &str, want: &str) {
        let m = Masker::new(env);
        assert_eq!(m.mask(whole), want);
        for (_, value) in env.iter() {
            let value = value.expose();
            if value.len() >= MIN_MASKED_BYTES {
                assert!(!want.contains(value), "{want}");
            }
        }
        let at = cuts(whole);
        for &cut in &at {
            assert_eq!(streamed(env, whole, &[cut]), want, "cut at {cut}");
        }
        for (i, &first) in at.iter().enumerate() {
            for &second in &at[i + 1..] {
                assert_eq!(
                    streamed(env, whole, &[first, second]),
                    want,
                    "cut at {first} and {second}"
                );
            }
        }
        assert_eq!(streamed(env, whole, &at), want, "one character at a time");
    }

    #[test]
    fn a_value_cut_anywhere_is_masked_as_in_the_whole_text() {
        let env = env_of(&[
            ("GH_TOKEN", "ghx-12345-5ecret"),
            ("NPM_TOKEN", "npm-5ecret-longer"),
            ("SHORT", "7-bytes"),
            ("CLE_TOKEN", "clé-ключ-5ecret"),
        ]);
        // A value repeated back to back.
        streams_as_whole(
            &env,
            "token: ghx-12345-5ecret, twice ghx-12345-5ecretghx-12345-5ecret.",
            "token: [GH_TOKEN], twice [GH_TOKEN][GH_TOKEN].",
        );
        // Multi-byte characters in the value and around it; a near miss.
        streams_as_whole(
            &env,
            "→ clé-ключ-5ecret ←clé-ключ-5ecretclé-ключ-5ecre é",
            "→ [CLE_TOKEN] ←[CLE_TOKEN]clé-ключ-5ecre é",
        );
        // A false start just before a value; a short value; a text that ends
        // with a value's start.
        streams_as_whole(
            &env,
            "ghghx-12345-5ecret npm-5ecret-longe 7-bytes gh",
            "gh[GH_TOKEN] npm-5ecret-longe 7-bytes gh",
        );
    }

    #[test]
    fn values_that_begin_contain_or_run_into_each_other_are_masked_as_in_the_whole_text() {
        // One is the start of the other: the longer is masked where it is
        // whole, the shorter where it is not.
        streams_as_whole(
            &env_of(&[("PRE", "pre-5ecret"), ("PRE_LONG", "pre-5ecret-and-more")]),
            "pre-5ecret-and-more pre-5ecret pre-5ecret-and-mor",
            "[PRE_LONG] [PRE] [PRE]-and-mor",
        );
        // One inside the other: the outer is masked whole, not cut by the
        // inner.
        streams_as_whole(
            &env_of(&[("INNER", "in-5ecret"), ("OUTER", "out-in-5ecret-out")]),
            "out-in-5ecret-out, in-5ecret, out-in-5ecret-ou",
            "[OUTER], [INNER], out-[INNER]-ou",
        );
        // A false start whose end is the value's start (`abcabcd` and
        // `abcd`).
        streams_as_whole(
            &env_of(&[("REPEAT", "abcabcabcd")]),
            "abcabcabcabcd abcabcabcd",
            "abc[REPEAT] [REPEAT]",
        );
        // One is the end of the other (`aab` and `ab`).
        streams_as_whole(
            &env_of(&[("AB", "ab-5ecret"), ("AAB", "aab-5ecret")]),
            "aaab-5ecret aab-5ecret ab-5ecret",
            "a[AAB] [AAB] [AB]",
        );
        // A value back to back with itself, then a part of it.
        streams_as_whole(
            &env_of(&[("SAME", "aaaaaaaa")]),
            "aaaaaaaaaaaaaaaaaaa",
            "[SAME][SAME]aaa",
        );
        // The end of one is the start of the other, overlapping in the text:
        // the one that starts first is masked whole, and what is left of the
        // other is left.
        streams_as_whole(
            &env_of(&[("FIRST", "aaa-5ecret-zzz"), ("SECOND", "zzz-5ecret-aaa")]),
            "aaa-5ecret-zzz-5ecret-aaa",
            "[FIRST]-5ecret-aaa",
        );
    }

    #[test]
    fn a_megabyte_of_a_values_first_byte_holds_back_less_than_the_value() {
        // The held part is a proper start of a value, so always shorter than
        // the longest value: here "zzzzzzzzzzzz", 12 bytes of the 19.
        let env = env_of(&[
            ("Z_TOKEN", "zzzzzzzzzzzz-5ecret"),
            ("GH_TOKEN", "ghx-12345-5ecret"),
        ]);
        for (byte, held) in [("z", 12), ("g", 1)] {
            let (tx, rx) = mpsc::unbounded();
            let mut out = masked_events(rx.boxed(), Masker::new(&env));
            let piece = byte.repeat(4096);
            let mut sent = 0;
            let mut given = 0;
            for _ in 0..256 {
                send(&tx, text(&piece));
                sent += piece.len();
                given += texts(&ready_now(&mut out)).len();
                assert_eq!(sent - given, held, "{byte}: {given} of {sent} given out");
            }
            drop(tx);
            let rest = texts(&ready_now(&mut out));
            assert_eq!(rest, byte.repeat(held));
            assert_eq!(given + rest.len(), 1 << 20);
        }
        // In one piece, the same.
        let whole = "z".repeat(1 << 20);
        let out = block_on(
            masked_events(stream::iter([text(&whole)]).boxed(), Masker::new(&env))
                .collect::<Vec<_>>(),
        );
        assert_eq!(out.len(), 2);
        assert_eq!(texts(&out[..1]).len(), (1 << 20) - 12);
        assert_eq!(texts(&out), whole);
    }

    #[test]
    fn every_string_of_an_answer_is_masked_keys_included() {
        let mut v = json!({
            "title": "fix ghx-12345-5ecret",
            "count": 12_345_678,
            "ok": true,
            "none": null,
            "items": [
                {"text": "npm-5ecret-longer", "labels": [{"label": "a ghx-12345-5ecret b"}]},
                "7-bytes",
            ],
            "key ghx-12345-5ecret": {"npm-5ecret-longer": "x"},
        });
        masker().mask_json(&mut v);
        assert_eq!(
            v,
            json!({
                "title": "fix [GH_TOKEN]",
                "count": 12_345_678,
                "ok": true,
                "none": null,
                "items": [
                    {"text": "[NPM_TOKEN]", "labels": [{"label": "a [GH_TOKEN] b"}]},
                    "7-bytes",
                ],
                "key [GH_TOKEN]": {"[NPM_TOKEN]": "x"},
            })
        );
    }

    #[test]
    fn keys_that_mask_alike_are_all_kept() {
        // A key with no value in it keeps itself; a masked key that comes out
        // as a key already there takes the first of ` (2)`, ` (3)`, … that is
        // not.
        let mut v = json!({
            "ghx-12345-5ecret": 1,
            "[GH_TOKEN]": 2,
            "[GH_TOKEN] (2)": 3,
            "other": 4,
        });
        masker().mask_json(&mut v);
        assert_eq!(
            v,
            json!({
                "[GH_TOKEN] (3)": 1,
                "[GH_TOKEN]": 2,
                "[GH_TOKEN] (2)": 3,
                "other": 4,
            })
        );
        // Two masked keys that come out alike are both kept. Which one keeps
        // the plain key follows the map's order, which depends on
        // serde_json's features.
        let mut v = json!({"[GH_TOKEN]ghx-12345-5ecret": 1, "ghx-12345-5ecret[GH_TOKEN]": 2});
        masker().mask_json(&mut v);
        let mut keys: Vec<&str> = v
            .as_object()
            .into_iter()
            .flat_map(Map::keys)
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["[GH_TOKEN][GH_TOKEN]", "[GH_TOKEN][GH_TOKEN] (2)"],
            "{v}"
        );
        let mut values: Vec<i64> = v
            .as_object()
            .into_iter()
            .flat_map(Map::values)
            .filter_map(Value::as_i64)
            .collect();
        values.sort_unstable();
        assert_eq!(values, [1, 2]);
    }

    #[test]
    fn an_answer_ten_thousand_deep_is_masked_without_recursion() {
        const DEPTH: usize = 10_000;
        let mut v = Value::String("ghx-12345-5ecret".into());
        for depth in 0..DEPTH {
            v = if depth % 2 == 0 {
                Value::Array(vec![v, Value::String("npm-5ecret-longer".into())])
            } else {
                Value::Object(Map::from_iter([("ghx-12345-5ecret".to_owned(), v)]))
            };
        }
        masker().mask_json(&mut v);
        // Walked down by reference, and nothing asserted until the value is
        // taken apart: a panic while it is whole would drop it by recursion.
        let mut level = &v;
        let mut levels = 0;
        let masked = loop {
            let inner = match level {
                Value::Array(items) if items.len() == 2 && items[1] == "[NPM_TOKEN]" => {
                    items.first()
                }
                Value::Object(entries) if entries.len() == 1 => entries.get("[GH_TOKEN]"),
                Value::String(innermost) => break innermost == "[GH_TOKEN]",
                _ => None,
            };
            let Some(inner) = inner else { break false };
            level = inner;
            levels += 1;
        };
        drop_flat(v);
        assert!(masked, "level {levels} is not masked as it should be");
        assert_eq!(levels, DEPTH);
    }

    /// `events` through a masked stream, read to its end.
    fn masked(m: Masker, events: Vec<HarnessEvent>) -> Vec<HarnessEvent> {
        block_on(masked_events(stream::iter(events).boxed(), m).collect())
    }

    /// The event the parser makes of a `Bash` call of `command`: its summary
    /// is the parser's own, cut after 80 characters with `…`.
    fn bash(command: &str) -> HarnessEvent {
        let line = json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "name": "Bash", "input": {"command": command}},
        ]}});
        let mut events = parse_events(&line.to_string()).unwrap_or_default();
        assert_eq!(events.len(), 1, "one tool call");
        events.remove(0)
    }

    /// A failure's message as the harness makes it, with the tail of `lines`.
    fn failure_with(lines: &VecDeque<String>) -> HarnessEvent {
        failed(&format!(
            "claude exited with exit status: 1{STDERR_TAIL}{}",
            tail_of(lines)
        ))
    }

    #[test]
    fn a_tool_summary_cut_through_a_long_value_shows_nothing_of_it() {
        // 93 bytes from character 20 of the command: the parser keeps 80
        // characters, so the summary holds the value's first 60 bytes only.
        let long = format!("ghx-long-{}", "5ecret-".repeat(12));
        assert_eq!(long.len(), 93);
        let event = bash(&format!("echo a-token-is-at: {long} --and-more"));
        let HarnessEvent::ToolUse { summary, .. } = &event else {
            panic!("not a tool line")
        };
        assert_eq!(summary.chars().count(), 81, "80 characters and the cut");
        let env = env_of(&[("LONG_TOKEN", long.as_str())]);
        assert_eq!(
            masked(Masker::new(&env), vec![event]),
            [tool("Bash", "echo a-token-is-at: [LONG_TOKEN]…")]
        );
    }

    #[test]
    fn at_the_end_of_a_cut_summary_a_values_start_of_four_bytes_or_more_is_masked() {
        assert_eq!(MIN_CUT_FRAGMENT_BYTES, 4);
        let x = |n: usize| "x".repeat(n);
        let value = "ghx-12345-5ecret";
        // The summary keeps 1, 2 or 3 bytes of the value before the cut: left.
        for kept in 1..MIN_CUT_FRAGMENT_BYTES {
            let event = bash(&format!("{}{value}", x(80 - kept)));
            let want = format!("{}{}…", x(80 - kept), &value[..kept]);
            assert_eq!(masked(masker(), vec![event]), [tool("Bash", &want)]);
        }
        // Four bytes or more: masked.
        for kept in [MIN_CUT_FRAGMENT_BYTES, 10, value.len() - 1] {
            let event = bash(&format!("{}{value}", x(80 - kept)));
            let want = format!("{}[GH_TOKEN]…", x(80 - kept));
            assert_eq!(masked(masker(), vec![event]), [tool("Bash", &want)]);
        }
        // The whole value, then the cut.
        let event = bash(&format!("{}{value} and more", x(64)));
        let want = format!("{}[GH_TOKEN]…", x(64));
        assert_eq!(masked(masker(), vec![event]), [tool("Bash", &want)]);
        // The start of two values gets the longer one's name, even where the
        // shorter one is whole.
        let env = env_of(&[("PRE", "pre-5ecret"), ("PRE_LONG", "pre-5ecret-and-more")]);
        for kept in [7, 10] {
            let event = bash(&format!("{}pre-5ecret-and-more", x(80 - kept)));
            let want = format!("{}[PRE_LONG]…", x(80 - kept));
            assert_eq!(
                masked(Masker::new(&env), vec![event]),
                [tool("Bash", &want)]
            );
        }
        // A `…` anywhere but at the end is no cut, and a summary not cut is
        // masked as before.
        let uncut = tool("Bash", "echo ghx-… and ghx-");
        assert_eq!(masked(masker(), vec![uncut.clone()]), [uncut]);
    }

    #[test]
    fn a_stderr_tail_cut_through_a_value_shows_nothing_of_it() {
        // The last 4,096 bytes begin inside the value: its last 6, `5ecret`.
        let line = format!(
            "{}ghx-12345-5ecret{}",
            "x".repeat(200),
            "z".repeat(4096 - 6)
        );
        let out = masked(masker(), vec![failure_with(&VecDeque::from([line]))]);
        let want = format!(
            "claude exited with exit status: 1; stderr: …[GH_TOKEN]{}",
            "z".repeat(4096 - 6)
        );
        assert_eq!(out, [failed(&want)]);
        // A key of three lines, whose first the line limit dropped.
        let key = "fake-key-line-1\nfake-key-line-2\nfake-key-line-3";
        let noise: Vec<String> = (1..=18).map(|n| format!("noise {n}")).collect();
        let mut lines = VecDeque::new();
        for line in key.lines().map(str::to_owned).chain(noise.iter().cloned()) {
            keep_line(&mut lines, line);
        }
        let env = env_of(&[("KEY_FILE", key)]);
        let out = masked(Masker::new(&env), vec![failure_with(&lines)]);
        let want = format!(
            "claude exited with exit status: 1; stderr: …[KEY_FILE]\n{}",
            noise.join("\n")
        );
        assert_eq!(out, [failed(&want)]);
        // A tail not cut is masked as before.
        let lines = VecDeque::from(["5ecret and ghx-12345-5ecret".to_owned()]);
        let out = masked(masker(), vec![failure_with(&lines)]);
        let want = "claude exited with exit status: 1; stderr: 5ecret and [GH_TOKEN]";
        assert_eq!(out, [failed(want)]);
    }

    #[test]
    fn only_the_harness_s_own_stderr_words_mark_a_cut() {
        // The program's own output holds the harness's words and the mark.
        let said = format!("said{STDERR_TAIL}…5ecret ok");
        // In a tail that was not cut, they are no cut.
        let out = masked(
            masker(),
            vec![failure_with(&VecDeque::from([said.clone()]))],
        );
        let want = format!("claude exited with exit status: 1; stderr: {said}");
        assert_eq!(out, [failed(&want)]);
        // In a tail that was cut, only the first, the harness's, is one.
        let rest = "z".repeat(4096 - 6 - said.len());
        let line = format!("{}ghx-12345-5ecret{said}{rest}", "x".repeat(200));
        let out = masked(masker(), vec![failure_with(&VecDeque::from([line]))]);
        let want = format!("claude exited with exit status: 1; stderr: …[GH_TOKEN]{said}{rest}");
        assert_eq!(out, [failed(&want)]);
    }

    #[test]
    fn at_the_start_of_a_cut_stderr_tail_the_longest_end_of_a_value_is_masked() {
        let env = env_of(&[
            ("A_TOKEN", "aaaa-5ecret"),
            ("B_TOKEN", "bbbbbbbbbbbb-5ecret"),
        ]);
        let m = Masker::new(&env);
        let cut = |tail: &str| m.mask(&format!("failed{STDERR_TAIL}…{tail}"));
        // `a-5ecret` ends A_TOKEN only: its 8 bytes beat B_TOKEN's 7.
        assert_eq!(cut("a-5ecret ok"), "failed; stderr: …[A_TOKEN] ok");
        // `-5ecret` ends both: the longer value's name.
        assert_eq!(cut("-5ecret ok"), "failed; stderr: …[B_TOKEN] ok");
        // Four bytes are masked; three are left.
        assert_eq!(cut("cret ok"), "failed; stderr: …[B_TOKEN] ok");
        assert_eq!(cut("ret ok"), "failed; stderr: …ret ok");
        // The rest of the tail is masked as any text.
        assert_eq!(
            cut("5ecret, then aaaa-5ecret"),
            "failed; stderr: …[B_TOKEN], then [A_TOKEN]"
        );
        // The longest fragment wins even when it ends the shorter value:
        // `-5ecret-x` (9 bytes, C_TOKEN) over `-5ecret` (7, D_TOKEN).
        let env = env_of(&[
            ("C_TOKEN", "cccc-5ecret-x"),
            ("D_TOKEN", "dddddddddddddddd-5ecret"),
        ]);
        let other = Masker::new(&env);
        assert_eq!(
            other.mask(&format!("failed{STDERR_TAIL}…-5ecret-x ok")),
            "failed; stderr: …[C_TOKEN] ok"
        );
        // No mark after the harness's words, or a mark anywhere else: no cut.
        assert_eq!(
            m.mask(&format!("failed{STDERR_TAIL}-5ecret ok")),
            "failed; stderr: -5ecret ok"
        );
        assert_eq!(m.mask("…-5ecret ok"), "…-5ecret ok");
        assert_eq!(m.mask("aaaa-5ecr…"), "aaaa-5ecr…");
    }

    #[test]
    fn what_is_logged_holds_no_value_and_no_variables_name() {
        let m = masker();
        let text =
            format!("a ghx-12345-5ecret b npm-5ecret-longer 7-bytes{STDERR_TAIL}…5ecret tail");
        assert_eq!(
            m.mask(&text),
            "a [GH_TOKEN] b [NPM_TOKEN] 7-bytes; stderr: …[GH_TOKEN] tail"
        );
        let logged = m.mask_for_log(&text);
        assert_eq!(
            logged,
            "a [secret] b [secret] 7-bytes; stderr: …[secret] tail"
        );
        for name in ["GH_TOKEN", "NPM_TOKEN", "5ecret"] {
            assert!(!logged.contains(name), "{logged}");
        }
        let none = Masker::new(&AgentEnv::default());
        assert_eq!(none.mask_for_log("ghx-12345-5ecret"), "ghx-12345-5ecret");
    }

    /// Drops `value` one level at a time.
    fn drop_flat(value: Value) {
        let mut stack = vec![value];
        while let Some(value) = stack.pop() {
            match value {
                Value::Array(items) => stack.extend(items),
                Value::Object(entries) => stack.extend(entries.into_iter().map(|(_, v)| v)),
                Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
            }
        }
    }
}
