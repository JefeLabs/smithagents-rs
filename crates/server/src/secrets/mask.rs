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
//! A variable whose name holds a value masked here (another variable's, a
//! token pasted as a key, or its own) is marked `[secret]` in every form,
//! kept, published and logged: its `[NAME]` would put that value where
//! another was printed. [`Masker::new`] decides it once, for each name the
//! log's masking would change.
//!
//! A value is matched without the `\r` and `\n` at its end (a key pasted
//! into a file often keeps one, and a line of output never ends with one),
//! and masked only when what is left is [`MIN_MASKED_BYTES`] or more; a line
//! break after it is left as text.
//!
//! A text is read from its start, one character at a time. Where a value
//! starts, the longest value that does is replaced and the reading goes on
//! after it; so a value inside another is not cut. A turn's streamed text is
//! read the same way, so however it is cut into pieces it masks as
//! [`Masker::mask`] masks the whole text (`mask` also has the rules of a
//! failure's stderr tail below, which a turn's text does not hold): it is
//! held back only from the first place where a value may start once more
//! text comes, which is a proper start of a value, so what is held is always
//! shorter than the longest value and ordinary text is never held.
//!
//! Where the harness cut a text before it came here, the part of a value on
//! the kept side of the cut is masked too, when it is
//! [`MIN_CUT_FRAGMENT_BYTES`] or more. The mark of a cut is `…`, in two
//! places only: at the end of a tool's summary (its input's first 80
//! characters), where a proper start of a value just before the mark is
//! masked; and after the harness's words `; stderr: ` in a failure, where the
//! tail of the program's error output begins once its start was dropped, and
//! an end of a value (the whole value included), or a first line that is an
//! end of a line of a value, just after the mark is masked. Of what starts at
//! one place, the longest is masked, with the longer value's name of two
//! alike; so a whole value is never masked by less than itself. A `…`
//! anywhere else is no cut.
//!
//! In a failure's stderr tail (after the harness's `; stderr: `, cut or not),
//! each line equal to a whole line of [`MIN_MASKED_BYTES`] or more of a value
//! of several lines (compared without its `\r`) is masked too: so a tail that
//! is the middle of a long key, or a key stored with `\r\n` and printed with
//! `\n`, shows none of those lines. A turn's text keeps the whole-value rule
//! only.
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
//! - In a stderr tail that holds a value of several lines but not the whole
//!   of it, a line of that value shorter than [`MIN_MASKED_BYTES`] shows (a
//!   key's short last line can), and so does a line of it that the program
//!   printed with other text on the same line, and the part of a line the
//!   tail ends in. A whole key stored with `\r\n` and printed with `\n` is
//!   masked line by line, so its lines shorter than [`MIN_MASKED_BYTES`]
//!   show too. A tail that is only the middle of a value of one line, whose
//!   end was never read (the program stopped writing, or the harness stopped
//!   reading), shows that middle.
//! - A value is matched as it is stored, but for the line break at its end:
//!   one stored with a line break or white space at its start, or white
//!   space at its end, is masked only where it is printed with it.
//! - The mask `[NAME]` tells a reader which variable was printed. A
//!   variable whose name holds a value is `[secret]`, which does not.
//! - Where two values overlap in a text (the end of one is the start of the
//!   other), the one that starts first is masked whole and what is left of
//!   the other is left: `aaa-5ecret-zzz-5ecret-aaa`, with the values
//!   `aaa-5ecret-zzz` and `zzz-5ecret-aaa`, shows the second one's last 11
//!   bytes. So it is where a line of a value masked in a stderr tail, or a
//!   part of one masked at a cut, runs into another value: what is left of
//!   the other shows.
//! - The `[NAME]` put in is not read again: a value that a mask and the text
//!   beside it would make up together is not masked.
//! - In an answer, a number, a boolean and null are not text and are left
//!   (the polish pass's schemas ask for strings only).
//! - A value of several lines with a blank line in it, which an agent writes
//!   as two text blocks split at that blank line, is not masked: the
//!   masker reads the blocks as one text, with nothing between them, where
//!   the value is not; the message the daemon keeps joins them with a blank
//!   line, and so holds the value whole.
//! - In the log, a value that overlaps a mark's bracket without holding the
//!   whole mark breaks the mark, and what is left of it, a part of the name,
//!   shows beside the value's `[secret]`.
//!
//! A value's bytes are read through one function, `matched`, the only call
//! of `Secret::expose` here: [`Masker::new`] takes each value's length and
//! first byte (and masks each name once), `Masker::next` compares a value
//! with the text, and the stderr tail's rules (`Masker::line_at`,
//! `Masker::end_at_cut`) compare a value's lines and ends with the tail. Nothing here logs, and no error carries
//! text.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::sync::Arc;

use aho_corasick::{AhoCorasick, AhoCorasickKind, MatchKind};
use futures::stream::{self, BoxStream, StreamExt};
use serde_json::{Map, Value};
use smithagents_plugin_host::Secret;

use super::AgentEnv;
use crate::harness::run::STDERR_TAIL;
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
/// The name the mark of a variable shows when its own name holds a value:
/// its mark is then [`LOGGED_MASK`] in every form.
const HOLDS_A_VALUE: &str = "secret";

/// The values given to one turn or pass, as `Secret`s, longest first. `Debug`
/// prints the names the marks show, only.
///
/// That `Debug` (the plan's) prints variables' names, which are keys of
/// `secrets.toml`: it is never logged. A text that is logged goes through
/// [`Masker::mask_for_log`], whose mask names nothing.
pub(crate) struct Masker {
    /// Each value whose [`matched`] part is [`MIN_MASKED_BYTES`] or more,
    /// with the name its mark shows: longest first, then by its variable's
    /// name. That is the variable's name, or [`HOLDS_A_VALUE`] for a name
    /// that holds a value masked here (its own included): its mark `[NAME]`
    /// would put that value where another was printed, so its mark is
    /// `[secret]` in every form.
    values: Vec<(String, Secret)>,
    /// Leftmost-longest Aho-Corasick matcher over `values` in order.
    values_ac: Option<AhoCorasick>,
    /// Single-pass Aho-Corasick matcher over distinct `[NAME]` marks for logs.
    log_marks_ac: Option<AhoCorasick>,
    /// Prefix trie with failure links for O(1) amortized streaming hold-back.
    prefix_trie: PrefixTrie,
    /// Multiline secret lines (`>= MIN_MASKED_BYTES`) mapped to first index in `values`.
    multiline_lines: HashMap<String, usize>,
    /// Maximum byte length among `values`, or 0 when empty.
    max_len: usize,
}

fn build_ac<'a, I>(patterns: I) -> Option<AhoCorasick>
where
    I: IntoIterator<Item = &'a str> + Clone,
{
    let mut iter = patterns.clone().into_iter();
    iter.next()?;
    AhoCorasick::builder()
        .match_kind(MatchKind::LeftmostLongest)
        .kind(Some(AhoCorasickKind::DFA))
        .build(patterns.clone())
        .or_else(|_| {
            AhoCorasick::builder()
                .match_kind(MatchKind::LeftmostLongest)
                .build(patterns)
        })
        .ok()
}

/// Compact Aho-Corasick prefix trie used to track proper prefixes of secrets
/// during streaming (`TurnMasking::give_out`) and `read_more`.
struct PrefixTrie {
    root_next: [u32; 256],
    children: Vec<Vec<(u8, u32)>>,
    failure: Vec<u32>,
    depth: Vec<u32>,
    proper_prefix_pat: Vec<Option<u32>>,
    longest_proper_prefix: Vec<u32>,
    has_match: Vec<bool>,
}

impl Default for PrefixTrie {
    fn default() -> Self {
        Self {
            root_next: [0; 256],
            children: vec![Vec::new()],
            failure: vec![0],
            depth: vec![0],
            proper_prefix_pat: vec![None],
            longest_proper_prefix: vec![0],
            has_match: vec![false],
        }
    }
}

impl PrefixTrie {
    fn build(values: &[(String, Secret)]) -> Self {
        let mut trie = Self::default();
        for (pat_idx, (_, secret)) in values.iter().enumerate() {
            let Ok(pat_u32) = u32::try_from(pat_idx) else {
                continue;
            };
            trie.insert(matched(secret).as_bytes(), pat_u32);
        }
        trie.build_failure_links();
        trie
    }

    fn insert(&mut self, bytes: &[u8], pat_idx: u32) {
        let mut u = 0usize;
        for (i, &b) in bytes.iter().enumerate() {
            let next = match find_child(&self.children[u], b) {
                Some(child) => child as usize,
                None => {
                    let Ok(next_u32) = u32::try_from(self.children.len()) else {
                        return;
                    };
                    let Ok(depth_u32) = u32::try_from(i + 1) else {
                        return;
                    };
                    self.children.push(Vec::new());
                    self.failure.push(0);
                    self.depth.push(depth_u32);
                    self.proper_prefix_pat.push(None);
                    self.longest_proper_prefix.push(0);
                    self.has_match.push(false);
                    insert_child(&mut self.children[u], b, next_u32);
                    next_u32 as usize
                }
            };
            u = next;
            if i + 1 < bytes.len() {
                self.proper_prefix_pat[u].get_or_insert(pat_idx);
            }
        }
        if !bytes.is_empty() {
            self.has_match[u] = true;
        }
    }

    fn build_failure_links(&mut self) {
        let mut queue = VecDeque::new();
        for &(b, child_u32) in &self.children[0] {
            self.root_next[usize::from(b)] = child_u32;
            let c = child_u32 as usize;
            self.failure[c] = 0;
            self.longest_proper_prefix[c] = if self.proper_prefix_pat[c].is_some() {
                child_u32
            } else {
                0
            };
            queue.push_back(c);
        }
        while let Some(u) = queue.pop_front() {
            let f_u = self.failure[u] as usize;
            for idx in 0..self.children[u].len() {
                let (b, child_u32) = self.children[u][idx];
                let child = child_u32 as usize;
                let mut f = f_u;
                loop {
                    if let Some(target) = find_child(&self.children[f], b) {
                        self.failure[child] = target;
                        break;
                    }
                    if f == 0 {
                        self.failure[child] = 0;
                        break;
                    }
                    f = self.failure[f] as usize;
                }
                let fc = self.failure[child] as usize;
                if self.has_match[fc] {
                    self.has_match[child] = true;
                }
                self.longest_proper_prefix[child] = if self.proper_prefix_pat[child].is_some() {
                    child_u32
                } else {
                    self.longest_proper_prefix[fc]
                };
                queue.push_back(child);
            }
        }
    }

    fn step(&self, mut state: u32, b: u8) -> u32 {
        while state != 0 {
            if let Some(next) = find_child(&self.children[state as usize], b) {
                return next;
            }
            state = self.failure[state as usize];
        }
        self.root_next[usize::from(b)]
    }

    fn earliest_wait(&self, bytes: &[u8], max_len: usize) -> Option<(usize, usize)> {
        let tail_start = bytes.len().saturating_sub(max_len.saturating_sub(1));
        let mut state = 0u32;
        for &b in &bytes[tail_start..] {
            state = self.step(state, b);
        }
        let lpp = self.longest_proper_prefix[state as usize] as usize;
        if lpp == 0 {
            return None;
        }
        let keep_len = self.depth[lpp] as usize;
        let pat = self.proper_prefix_pat[lpp]? as usize;
        Some((bytes.len() - keep_len, pat))
    }
}

fn find_child(children: &[(u8, u32)], byte: u8) -> Option<u32> {
    if children.len() <= 8 {
        children
            .iter()
            .find(|&&(b, _)| b == byte)
            .map(|&(_, next)| next)
    } else {
        children
            .binary_search_by_key(&byte, |&(b, _)| b)
            .ok()
            .map(|idx| children[idx].1)
    }
}

fn insert_child(children: &mut Vec<(u8, u32)>, byte: u8, next: u32) {
    let pos = children.partition_point(|&(b, _)| b < byte);
    children.insert(pos, (byte, next));
}

impl Masker {
    /// The values of `env` of [`MIN_MASKED_BYTES`] or more, each without the
    /// line break at its end. Whether a name holds a value is decided here,
    /// once: a name that the log's masking would change.
    pub(crate) fn new(env: &AgentEnv) -> Masker {
        let mut values: Vec<(String, Secret)> = env
            .iter()
            .filter(|(_, value)| matched(value).len() >= MIN_MASKED_BYTES)
            .map(|(name, value)| (name.to_owned(), value.clone()))
            .collect();
        values.sort_by(|(a, a_value), (b, b_value)| {
            let longer = matched(b_value).len().cmp(&matched(a_value).len());
            longer.then_with(|| a.cmp(b))
        });
        let max_len = values.first().map_or(0, |(_, value)| matched(value).len());
        let values_ac = build_ac(values.iter().map(|(_, value)| matched(value)));
        let prefix_trie = PrefixTrie::build(&values);
        let mut masker = Masker {
            values,
            values_ac,
            log_marks_ac: None,
            prefix_trie,
            multiline_lines: HashMap::new(),
            max_len,
        };
        let holds: Vec<bool> = masker
            .values
            .iter()
            .map(|(name, _)| masker.masked(name, false, Mask::Log) != *name)
            .collect();
        for ((name, _), holds) in masker.values.iter_mut().zip(holds) {
            if holds {
                HOLDS_A_VALUE.clone_into(name);
            }
        }
        let mut multiline_lines = HashMap::new();
        for (idx, (_, value)) in masker.values.iter().enumerate() {
            for line in lines_of(matched(value)) {
                if line.len() >= MIN_MASKED_BYTES {
                    multiline_lines.entry(line.to_owned()).or_insert(idx);
                }
            }
        }
        masker.multiline_lines = multiline_lines;

        let mut seen_marks = HashSet::new();
        let mut marks = Vec::new();
        for (name, _) in &masker.values {
            if name != HOLDS_A_VALUE {
                let mut mark = String::with_capacity(name.len() + 2);
                Mask::Name.put(&mut mark, name);
                if seen_marks.insert(mark.clone()) {
                    marks.push(mark);
                }
            }
        }
        masker.log_marks_ac = build_ac(marks.iter().map(String::as_str));
        masker
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Every exact occurrence of a value replaced by `[NAME]`; and in a
    /// failure's stderr tail, the tail's rules too (the module's doc).
    pub(crate) fn mask(&self, text: &str) -> String {
        self.masked(text, false, Mask::Name)
    }

    /// As [`Masker::mask`], but each value, and each part of one, becomes
    /// `[secret]`: for a text that is logged, which never names a variable.
    /// A mark `[NAME]` that [`Masker::mask`] puts in for one of these values
    /// becomes `[secret]` too, so a text made from one masked already (an
    /// error that quotes a polish pass's masked answer) names none either.
    /// The values go first, so a value is masked whole whatever it holds;
    /// then each mark. A name that holds a value has the mark `[secret]`
    /// already.
    pub(crate) fn mask_for_log(&self, text: &str) -> String {
        let logged = self.masked(text, false, Mask::Log);
        let Some(ac) = &self.log_marks_ac else {
            return logged;
        };
        if ac.find(&logged).is_none() {
            return logged;
        }
        let mut out = String::with_capacity(logged.len());
        ac.replace_all_with(&logged, &mut out, |_, _, dst| {
            dst.push_str(LOGGED_MASK);
            true
        });
        out
    }

    /// `text` masked as `mask` says. A tool's summary (`summary`) that ends
    /// with the mark has a proper start of a value just before it masked
    /// too. Any other text that holds a failure's stderr tail has the tail's
    /// rules ([`Masker::read_tail`]).
    fn masked(&self, text: &str, summary: bool, mask: Mask) -> String {
        if self.is_empty() {
            return text.to_owned();
        }
        let mut masked = String::with_capacity(text.len());
        if summary {
            match text.strip_suffix(CUT) {
                Some(kept) => {
                    // What still waits at the end is a proper start of a
                    // value: masked from MIN_CUT_FRAGMENT_BYTES on, else left
                    // (too short to hold a whole value). A whole value before
                    // it was masked by the reading; one that is itself a
                    // start of a longer value waits, and so is inside it.
                    match self.read(kept, true, mask, &mut masked) {
                        (start, Some(name)) if start.len() >= MIN_CUT_FRAGMENT_BYTES => {
                            mask.put(&mut masked, name);
                        }
                        (start, _) => masked.push_str(start),
                    }
                    masked.push(CUT);
                }
                None => {
                    self.read(text, false, mask, &mut masked);
                }
            }
        } else if let Some((before, cut, tail)) = stderr_tail(text) {
            self.read(before, false, mask, &mut masked);
            masked.push_str(STDERR_TAIL);
            if cut {
                masked.push(CUT);
            }
            self.read_tail(tail, cut, mask, &mut masked);
        } else {
            self.read(text, false, mask, &mut masked);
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
        if more {
            return self.read_more(text, mask, masked);
        }
        let Some(ac) = &self.values_ac else {
            return self.read_slow(text, false, mask, masked);
        };
        let mut pos = 0usize;
        for mat in ac.find_iter(text) {
            masked.push_str(&text[pos..mat.start()]);
            let name = &self.values[mat.pattern().as_usize()].0;
            mask.put(masked, name);
            pos = mat.end();
        }
        masked.push_str(&text[pos..]);
        (&text[text.len()..], None)
    }

    fn read_more<'t>(
        &self,
        text: &'t str,
        mask: Mask,
        masked: &mut String,
    ) -> (&'t str, Option<&str>) {
        let Some(ac) = &self.values_ac else {
            return self.read_slow(text, true, mask, masked);
        };
        let mut pos = 0usize;
        let mut wait = self
            .prefix_trie
            .earliest_wait(text.as_bytes(), self.max_len);
        while let Some(mat) = ac.find(&text[pos..]) {
            let m_start = pos + mat.start();
            let m_end = pos + mat.end();
            if let Some((w, pat)) = wait {
                if m_start >= w {
                    masked.push_str(&text[pos..w]);
                    return (&text[w..], Some(&self.values[pat].0));
                }
            }
            masked.push_str(&text[pos..m_start]);
            let name = &self.values[mat.pattern().as_usize()].0;
            mask.put(masked, name);
            pos = m_end;
            if let Some((w, _)) = wait {
                if pos > w {
                    wait = self
                        .prefix_trie
                        .earliest_wait(&text.as_bytes()[pos..], self.max_len)
                        .map(|(rel_w, pat)| (pos + rel_w, pat));
                }
            }
        }
        if let Some((w, pat)) = wait {
            if pos <= w {
                masked.push_str(&text[pos..w]);
                return (&text[w..], Some(&self.values[pat].0));
            }
        }
        masked.push_str(&text[pos..]);
        (&text[text.len()..], None)
    }

    fn read_slow<'t>(
        &self,
        text: &'t str,
        more: bool,
        mask: Mask,
        masked: &mut String,
    ) -> (&'t str, Option<&str>) {
        let mut rest = text;
        while let Some(next) = self.next_slow(rest, more) {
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

    /// Reads a failure's stderr tail into `masked`: as any text, and
    /// besides, at each line's start, a line equal to a line of a value
    /// ([`Masker::line_at`]); at the start of a tail that was `cut`, an end
    /// of a value or of a value's line ([`Masker::end_at_cut`]). Of what
    /// starts at one place, the longest is masked (of two alike, a whole
    /// value first), so nothing is ever masked by less than a whole value
    /// that starts there.
    fn read_tail(&self, tail: &str, cut: bool, mask: Mask, masked: &mut String) {
        let mut pos = 0usize;
        let mut line_start = true;
        let mut at_cut = cut;
        while pos < tail.len() {
            let rest = &tail[pos..];
            let next_mat = self
                .values_ac
                .as_ref()
                .and_then(|ac| ac.find(rest))
                .map(|m| {
                    (
                        m.start(),
                        m.end(),
                        self.values[m.pattern().as_usize()].0.as_str(),
                    )
                });
            let val_at_pos = next_mat
                .filter(|(start, _, _)| *start == 0)
                .map(|(_, end, name)| (name, &rest[end..]));
            let mut found = val_at_pos;
            if line_start {
                found = longer(found, self.line_at(rest));
            }
            if at_cut {
                found = longer(found, self.end_at_cut(rest));
                at_cut = false;
            }
            if let Some((name, after)) = found {
                mask.put(masked, name);
                pos = tail.len() - after.len();
                line_start = false;
                continue;
            }
            let nl = rest.find('\n');
            match (next_mat, nl) {
                (Some((m_start, m_end, name)), Some(nl_pos)) if m_start < nl_pos => {
                    masked.push_str(&rest[..m_start]);
                    mask.put(masked, name);
                    pos += m_end;
                    line_start = false;
                }
                (Some((m_start, m_end, name)), None) => {
                    masked.push_str(&rest[..m_start]);
                    mask.put(masked, name);
                    pos += m_end;
                    line_start = false;
                }
                (_, Some(nl_pos)) => {
                    masked.push_str(&rest[..=nl_pos]);
                    pos += nl_pos + 1;
                    line_start = true;
                }
                (None, None) => {
                    masked.push_str(rest);
                    break;
                }
            }
        }
    }

    /// Where `rest` begins with a whole line (to its `\n` or its end) equal
    /// to a line of [`MIN_MASKED_BYTES`] or more of a value of several lines,
    /// each compared without its `\r`: that value's name, and the text after
    /// the line.
    fn line_at<'t>(&self, rest: &'t str) -> Option<(&str, &'t str)> {
        let line = first_line(rest);
        if line.len() < MIN_MASKED_BYTES {
            return None;
        }
        let &idx = self.multiline_lines.get(line)?;
        Some((&self.values[idx].0, rest.strip_prefix(line)?))
    }

    /// At the start of a tail that was cut: the longest start of `rest`, of
    /// [`MIN_CUT_FRAGMENT_BYTES`] or more, that is an end of a value (the
    /// whole value included), or that is `rest`'s first line and an end of a
    /// line of [`MIN_MASKED_BYTES`] or more of a value of several lines: that
    /// value's name (of two alike, the longer value's), and the text after
    /// it.
    fn end_at_cut<'t>(&self, rest: &'t str) -> Option<(&str, &'t str)> {
        // The fragment's length, its value's name and the text after it.
        let mut found: Option<(usize, &str, &'t str)> = None;
        for (name, value) in &self.values {
            let value = matched(value);
            // The value's ends, the whole value first, down to the shortest
            // masked and while longer than one found already.
            for (at, _) in value.char_indices() {
                let Some(end) = value.get(at..) else { continue };
                if end.len() < MIN_CUT_FRAGMENT_BYTES
                    || found.is_some_and(|(len, _, _)| end.len() <= len)
                {
                    break;
                }
                if let Some(after) = rest.strip_prefix(end) {
                    found = Some((end.len(), name, after));
                    break;
                }
            }
        }
        let line = first_line(rest);
        if line.len() >= MIN_CUT_FRAGMENT_BYTES && found.is_none_or(|(len, _, _)| line.len() > len)
        {
            let of_a_line = self.values.iter().find(|(_, value)| {
                lines_of(matched(value))
                    .any(|own| own.len() >= MIN_MASKED_BYTES && own.ends_with(line))
            });
            if let (Some((name, _)), Some(after)) = (of_a_line, rest.strip_prefix(line)) {
                found = Some((line.len(), name, after));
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

    /// Fallback character-at-a-time scan used only if `AhoCorasick` could not
    /// be built.
    fn next_slow<'t>(&self, rest: &'t str, more: bool) -> Option<Next<'_, 't>> {
        let first = *rest.as_bytes().first()?;
        for (name, value) in &self.values {
            let value = matched(value);
            if value.as_bytes().first().copied() != Some(first) {
                continue;
            }
            if let Some(after) = rest.strip_prefix(value) {
                return Some(Next::Value(name, after));
            }
            if more && value.starts_with(rest) {
                return Some(Next::Wait(name));
            }
        }
        let mut chars = rest.chars();
        chars.next().map(|c| Next::Kept(c, chars.as_str()))
    }
}

/// The part of a value that is matched: the value without the `\r` and `\n`
/// at its end, which a line of output never ends with. The only call of
/// `Secret::expose` here.
fn matched(value: &Secret) -> &str {
    value.expose().trim_end_matches(['\r', '\n'])
}

/// The lines of a value of several lines, each without its `\r`; none for a
/// value of one line.
fn lines_of(value: &str) -> impl Iterator<Item = &str> {
    value
        .contains('\n')
        .then(|| value.split('\n'))
        .into_iter()
        .flatten()
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
}

/// `text`'s first line, to its `\n` or its end, without a `\r` at its end.
fn first_line(text: &str) -> &str {
    let line = text.split('\n').next().unwrap_or(text);
    line.strip_suffix('\r').unwrap_or(line)
}

/// Of two matches that start at one place (each a name and the text after
/// it), the longer; of two alike, `found`.
fn longer<'m, 't>(
    found: Option<(&'m str, &'t str)>,
    other: Option<(&'m str, &'t str)>,
) -> Option<(&'m str, &'t str)> {
    match (found, other) {
        (Some((_, after)), Some((_, other_after))) if other_after.len() < after.len() => other,
        (None, other) => other,
        (found, _) => found,
    }
}

/// Where `text` holds a failure's stderr tail: the text before the harness's
/// [`STDERR_TAIL`], whether the tail was cut at its start (it begins with
/// the mark), and the tail after the words and the mark.
///
/// Only the FIRST `STDERR_TAIL` counts, and it is always the harness's own:
/// what comes before it is the harness's words and the exit status
/// (`claude exited with …`, `failed to wait for claude: …`), nothing an agent
/// controls. The same words further on are the program's own output: read
/// as part of the tail, and no cut.
fn stderr_tail(text: &str) -> Option<(&str, bool, &str)> {
    let (before, after) = text.split_once(STDERR_TAIL)?;
    Some(match after.strip_prefix(CUT) {
        Some(tail) => (before, true, tail),
        None => (before, false, after),
    })
}

impl fmt::Debug for Masker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.values.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_tuple("Masker").field(&names).finish()
    }
}

/// What [`Masker::next`] found at the beginning of a text.
#[derive(Clone, Copy)]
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
/// too; and in a failure's stderr tail, cut or not, each line that is a
/// whole line of a value of several lines is masked (the module's doc says
/// how).
///
/// `masker` is given whole, or shared (an `Arc`): a turn's one `Masker` also
/// masks the failures of the turn that do not come through its stream.
///
/// With an empty `masker`, `events` is given back as it is. The stream is
/// fused: after its end it answers its end again.
pub(crate) fn masked_events(
    events: BoxStream<'static, HarnessEvent>,
    masker: impl Into<Arc<Masker>>,
) -> BoxStream<'static, HarnessEvent> {
    let masker = masker.into();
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
    masker: Arc<Masker>,
    /// Buffer holding the active held suffix `&self.held[self.held_start..]`.
    held: String,
    /// Byte offset where the active proper prefix begins in `self.held`.
    held_start: usize,
    /// Incremental prefix-trie state after feeding `&self.held[self.held_start..]`.
    prefix_state: u32,
    /// Whether any complete secret ended inside `&self.held[self.held_start..]`.
    has_match_in_held: bool,
    /// The events beside the text that came while text was held, each with
    /// how many bytes of `&self.held[self.held_start..]` came before it.
    waiting: VecDeque<(usize, HarnessEvent)>,
    /// What can go out, in order.
    ready: VecDeque<HarnessEvent>,
}

impl TurnMasking {
    fn new(masker: Arc<Masker>) -> TurnMasking {
        TurnMasking {
            masker,
            held: String::new(),
            held_start: 0,
            prefix_state: 0,
            has_match_in_held: false,
            waiting: VecDeque::new(),
            ready: VecDeque::new(),
        }
    }

    fn held_len(&self) -> usize {
        self.held.len() - self.held_start
    }

    /// Takes the stream's next event. Every kind is named, with no arm for
    /// the rest: a new kind does not compile here until it is decided
    /// whether it holds text an agent wrote and whether it ends the text.
    fn take(&mut self, event: HarnessEvent) {
        match event {
            HarnessEvent::AssistantText { text } => {
                if text.is_empty() {
                    return;
                }
                let scan_from = self.held.len();
                self.held.push_str(&text);
                self.give_out_more(scan_from);
            }
            // What an agent wrote, masked whole; the text before it ends. The
            // summary may end with the mark of a cut, before which a part of
            // a value is masked too (`masked` with `summary`).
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
            // The harness's words and the program's stderr tail, masked
            // whole: the tail may begin with the mark of a cut, and has the
            // line rule (`mask` finds the tail and applies both).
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
            // A category word, no text: nothing to mask.
            HarnessEvent::Refusal(refusal) => self.beside(HarnessEvent::Refusal(refusal)),
            // A fixed word, a presence or a time, no text: nothing to mask.
            HarnessEvent::SignIn(reading) => self.beside(HarnessEvent::SignIn(reading)),
            // No text: nothing to mask.
            HarnessEvent::OptionRefused => self.beside(HarnessEvent::OptionRefused),
        }
    }

    /// The stream ended: what is held goes out.
    fn end(&mut self) {
        self.give_out_end();
    }

    /// An event that ends the text goes out after all of what is held.
    fn ends_text(&mut self, event: HarnessEvent) {
        self.give_out_end();
        self.ready.push_back(event);
    }

    /// An event beside the text goes out after the text that came before
    /// it: now, or behind what is held. It waits only while text is held:
    /// until the next text, tool line or end.
    fn beside(&mut self, event: HarnessEvent) {
        let len = self.held_len();
        if len == 0 {
            self.ready.push_back(event);
        } else {
            self.waiting.push_back((len, event));
        }
    }

    fn advance_held_window(&mut self, decided: usize) {
        for (after, _) in &mut self.waiting {
            *after = after.saturating_sub(decided);
        }
        self.held_start += decided;
        if self.held_start == self.held.len() {
            self.held.clear();
            self.held_start = 0;
        } else if self.held_start >= 4096 && self.held_start * 2 >= self.held.len() {
            self.held.drain(..self.held_start);
            self.held_start = 0;
        }
    }

    /// Incrementally advances `prefix_state` over the newly appended bytes
    /// starting at `scan_from` and emits decided text in O(1) amortized time
    /// per byte.
    fn give_out_more(&mut self, scan_from: usize) {
        let trie = &self.masker.prefix_trie;
        for &b in &self.held.as_bytes()[scan_from..] {
            self.prefix_state = trie.step(self.prefix_state, b);
            if trie.has_match[self.prefix_state as usize] {
                self.has_match_in_held = true;
            }
        }
        let active_len = self.held_len();
        let lpp = trie.longest_proper_prefix[self.prefix_state as usize] as usize;
        let new_keep = trie.depth[lpp] as usize;
        let popped = active_len - new_keep;
        if popped == 0 {
            return;
        }
        if !self.has_match_in_held {
            let active = &self.held[self.held_start..];
            let mut cursor = 0usize;
            let mut text = String::new();
            emit_plain_with_waiting(
                active,
                &mut cursor,
                popped,
                &mut self.waiting,
                &mut self.ready,
                &mut text,
            );
            put_text(&mut self.ready, &mut text);
            self.advance_held_window(popped);
            return;
        }
        let decided = emit_slice(
            &self.masker,
            &self.held[self.held_start..],
            true,
            &mut self.waiting,
            &mut self.ready,
        );
        self.advance_held_window(decided);
        self.recompute_prefix_state();
    }

    fn give_out_end(&mut self) {
        if self.held_len() > 0 {
            let decided = emit_slice(
                &self.masker,
                &self.held[self.held_start..],
                false,
                &mut self.waiting,
                &mut self.ready,
            );
            self.advance_held_window(decided);
        }
        while let Some((_, event)) = self.waiting.pop_front() {
            self.ready.push_back(event);
        }
        self.held.clear();
        self.held_start = 0;
        self.prefix_state = 0;
        self.has_match_in_held = false;
    }

    fn recompute_prefix_state(&mut self) {
        let trie = &self.masker.prefix_trie;
        let mut state = 0u32;
        let mut has_match = false;
        for &b in &self.held.as_bytes()[self.held_start..] {
            state = trie.step(state, b);
            if trie.has_match[state as usize] {
                has_match = true;
            }
        }
        self.prefix_state = state;
        self.has_match_in_held = has_match;
    }
}

fn emit_plain_with_waiting(
    slice: &str,
    cursor: &mut usize,
    end: usize,
    waiting: &mut VecDeque<(usize, HarnessEvent)>,
    ready: &mut VecDeque<HarnessEvent>,
    text_out: &mut String,
) {
    while let Some(&(after, _)) = waiting.front() {
        if after > end {
            break;
        }
        if after > *cursor {
            text_out.push_str(&slice[*cursor..after]);
            *cursor = after;
        }
        put_text(ready, text_out);
        if let Some((_, event)) = waiting.pop_front() {
            ready.push_back(event);
        }
    }
    if *cursor < end {
        text_out.push_str(&slice[*cursor..end]);
        *cursor = end;
    }
}

fn emit_slice(
    masker: &Masker,
    slice: &str,
    more: bool,
    waiting: &mut VecDeque<(usize, HarnessEvent)>,
    ready: &mut VecDeque<HarnessEvent>,
) -> usize {
    let Some(ac) = &masker.values_ac else {
        return emit_slice_slow(masker, slice, more, waiting, ready);
    };
    let mut wait = if more {
        masker
            .prefix_trie
            .earliest_wait(slice.as_bytes(), masker.max_len)
    } else {
        None
    };
    let mut pos = 0usize;
    let mut text = String::new();
    while let Some(mat) = ac.find(&slice[pos..]) {
        let m_start = pos + mat.start();
        let m_end = pos + mat.end();
        if let Some((w, _)) = wait {
            if m_start >= w {
                emit_plain_with_waiting(slice, &mut pos, w, waiting, ready, &mut text);
                put_text(ready, &mut text);
                return w;
            }
        }
        emit_plain_with_waiting(slice, &mut pos, m_start, waiting, ready, &mut text);
        Mask::Name.put(&mut text, &masker.values[mat.pattern().as_usize()].0);
        pos = m_end;
        if let Some((w, _)) = wait {
            if pos > w {
                wait = masker
                    .prefix_trie
                    .earliest_wait(&slice.as_bytes()[pos..], masker.max_len)
                    .map(|(rel_w, pat)| (pos + rel_w, pat));
            }
        }
    }
    let stop = match wait {
        Some((w, _)) if pos <= w => w,
        _ => slice.len(),
    };
    emit_plain_with_waiting(slice, &mut pos, stop, waiting, ready, &mut text);
    put_text(ready, &mut text);
    stop
}

fn emit_slice_slow(
    masker: &Masker,
    slice: &str,
    more: bool,
    waiting: &mut VecDeque<(usize, HarnessEvent)>,
    ready: &mut VecDeque<HarnessEvent>,
) -> usize {
    let mut rest = slice;
    let mut text = String::new();
    loop {
        let decided = slice.len() - rest.len();
        while waiting.front().is_some_and(|(after, _)| *after <= decided) {
            put_text(ready, &mut text);
            if let Some((_, event)) = waiting.pop_front() {
                ready.push_back(event);
            }
        }
        rest = match masker.next_slow(rest, more) {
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
    put_text(ready, &mut text);
    slice.len() - rest.len()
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
    use crate::harness::claude_parser::parse_events;
    use crate::harness::run::{keep_line, tail_of, STDERR_TAIL};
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

    #[test]
    fn a_refusal_passes_through_masking_unchanged() {
        let (tx, rx) = mpsc::unbounded();
        let mut out = masked_events(rx.boxed(), masker());
        let refusal = || HarnessEvent::Refusal(crate::harness::Refusal::NotSignedIn);
        send(&tx, refusal());
        assert_eq!(ready_now(&mut out), [refusal()]);
        // Behind text held for a possible value, it waits and keeps its place.
        send(&tx, text("see gh"));
        send(&tx, refusal());
        assert_eq!(ready_now(&mut out), [text("see ")]);
        drop(tx);
        assert_eq!(ready_now(&mut out), [text("gh"), refusal()]);
    }

    #[test]
    fn a_sign_in_reading_passes_through_masking_unchanged() {
        use crate::harness::{KeySource, SignInReading};
        let (tx, rx) = mpsc::unbounded();
        let mut out = masked_events(rx.boxed(), masker());
        let reading = || HarnessEvent::SignIn(SignInReading::KeySource(KeySource::None));
        send(&tx, reading());
        assert_eq!(ready_now(&mut out), [reading()]);
        // Behind text held for a possible value, it waits and keeps its place.
        send(&tx, text("see gh"));
        send(&tx, reading());
        send(
            &tx,
            HarnessEvent::SignIn(SignInReading::ResultCarriesStatus),
        );
        assert_eq!(ready_now(&mut out), [text("see ")]);
        drop(tx);
        assert_eq!(
            ready_now(&mut out),
            [
                text("gh"),
                reading(),
                HarnessEvent::SignIn(SignInReading::ResultCarriesStatus)
            ]
        );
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

    /// `whole` masks to `want`, which holds no value (as each is matched:
    /// without the line break at its end); and so does `whole` streamed cut
    /// anywhere once, anywhere twice, and one character at a time.
    fn streams_as_whole(env: &AgentEnv, whole: &str, want: &str) {
        let m = Masker::new(env);
        assert_eq!(m.mask(whole), want);
        for (_, value) in env.iter() {
            let value = matched(value);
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

    /// A made-up key in PEM form: its first line, `body` lines of 42 bytes,
    /// each its own, and its last, joined by `line_break`.
    fn fake_key(tag: &str, body: usize, line_break: &str) -> String {
        let mut lines = vec![format!("-----BEGIN FAKE {tag} KEY-----")];
        lines.extend((1..=body).map(|n| format!("FAKE{tag}LINE{n:02}{}", "A".repeat(29))));
        lines.push(format!("-----END FAKE {tag} KEY-----"));
        lines.join(line_break)
    }

    /// A failure's message with the tail of `printed`, kept as the harness
    /// keeps stderr's lines.
    fn failure_of<'a>(printed: impl IntoIterator<Item = &'a str>) -> String {
        let mut lines = VecDeque::new();
        for line in printed {
            keep_line(&mut lines, line.to_owned());
        }
        format!(
            "claude exited with exit status: 1{STDERR_TAIL}{}",
            tail_of(&lines)
        )
    }

    #[test]
    fn a_whole_value_at_the_start_of_a_cut_tail_is_masked_whole() {
        // A key's last `-----` is also every key's first: a whole key at the
        // start of a cut tail is masked whole, not by that end.
        let one = fake_key("ONE", 3, "\n");
        let two = fake_key("TWO", 3, "\n");
        let m = Masker::new(&env_of(&[
            ("KEY_ONE", one.as_str()),
            ("KEY_TWO", two.as_str()),
        ]));
        // The line limit dropped exactly the line before the key.
        let noise: Vec<String> = (1..=15).map(|n| format!("noise {n}")).collect();
        let printed = std::iter::once("noise 0")
            .chain(one.lines())
            .chain(noise.iter().map(String::as_str));
        let message = failure_of(printed);
        assert!(message.contains("; stderr: …-----BEGIN FAKE ONE KEY-----\n"));
        let rest = noise.join("\n");
        assert_eq!(
            m.mask(&message),
            format!("claude exited with exit status: 1; stderr: …[KEY_ONE]\n{rest}")
        );
        assert_eq!(
            m.mask_for_log(&message),
            format!("claude exited with exit status: 1; stderr: …[secret]\n{rest}")
        );
        // A value whose end is its own start.
        let m = Masker::new(&env_of(&[("SAME_ENDS", "abcd-5ecret-abcd")]));
        let cut = format!("failed{STDERR_TAIL}…abcd-5ecret-abcd ok");
        assert_eq!(m.mask(&cut), "failed; stderr: …[SAME_ENDS] ok");
        assert_eq!(m.mask_for_log(&cut), "failed; stderr: …[secret] ok");
    }

    #[test]
    fn a_value_is_matched_without_the_line_break_at_its_end() {
        let env = env_of(&[
            ("LF_TOKEN", "lf-5ecret-value\n"),
            ("CRLF_TOKEN", "crlf-5ecret-value\r\n"),
            ("SHORT_LINE", "7-bytes\n"),
        ]);
        let m = Masker::new(&env);
        // What is left must be 8 bytes or more: `7-bytes\n` is not masked.
        assert_eq!(format!("{m:?}"), r#"Masker(["CRLF_TOKEN", "LF_TOKEN"])"#);
        assert_eq!(m.mask("7-bytes"), "7-bytes");
        // The last thing of a text; a line break after a value is left as text.
        assert_eq!(m.mask("a lf-5ecret-value"), "a [LF_TOKEN]");
        assert_eq!(m.mask("b crlf-5ecret-value"), "b [CRLF_TOKEN]");
        assert_eq!(
            m.mask("c crlf-5ecret-value\r\nnext lf-5ecret-value\n"),
            "c [CRLF_TOKEN]\r\nnext [LF_TOKEN]\n"
        );
        // The last thing of a streamed text, cut anywhere.
        streams_as_whole(
            &env,
            "x lf-5ecret-value and crlf-5ecret-value",
            "x [LF_TOKEN] and [CRLF_TOKEN]",
        );
        // The last thing of a stderr tail that was not cut.
        assert_eq!(
            m.mask(&failure_of([
                "error",
                "crlf-5ecret-value",
                "lf-5ecret-value"
            ])),
            "claude exited with exit status: 1; stderr: error\n[CRLF_TOKEN]\n[LF_TOKEN]"
        );
    }

    #[test]
    fn a_tail_that_is_the_middle_of_a_long_key_shows_none_of_its_lines() {
        for line_break in ["\n", "\r\n"] {
            // 40 lines; the program printed the first 30, and the tail keeps
            // lines 11 to 30: neither a start nor an end of the key.
            let key = fake_key("BIG", 38, line_break);
            let m = Masker::new(&env_of(&[("BIG_KEY", key.as_str())]));
            let message = failure_of(key.lines().take(30));
            assert!(message.contains("; stderr: …FAKEBIGLINE10"), "{message}");
            assert_eq!(
                m.mask(&message),
                format!(
                    "claude exited with exit status: 1; stderr: …{}",
                    ["[BIG_KEY]"; 20].join("\n")
                )
            );
            assert_eq!(
                m.mask_for_log(&message),
                format!(
                    "claude exited with exit status: 1; stderr: …{}",
                    ["[secret]"; 20].join("\n")
                )
            );
            // Uncut, a part of the key is masked line by line, however it is
            // stored.
            let message = failure_of(key.lines().take(3));
            assert_eq!(
                m.mask(&message),
                "claude exited with exit status: 1; stderr: [BIG_KEY]\n[BIG_KEY]\n[BIG_KEY]"
            );
        }
        // An ordinary stderr of several lines is left as it is.
        let m = Masker::new(&env_of(&[("BIG_KEY", fake_key("BIG", 38, "\n").as_str())]));
        let ordinary = failure_of([
            "Error: the request failed",
            "  at step two of the plan",
            "AAAAAAAAAAAAAAAAAAAAAAAA",
        ]);
        assert_eq!(m.mask(&ordinary), ordinary);
        // A line of a value under 8 bytes is left; a longer one is masked,
        // as a whole line of the tail only.
        let m = Masker::new(&env_of(&[(
            "SHORT_LINES",
            "first-line-5ecret\nAB==\nlast-line-5ecret",
        )]));
        let message = failure_of(["AB==", "first-line-5ecret", "see first-line-5ecret"]);
        assert_eq!(
            m.mask(&message),
            "claude exited with exit status: 1; stderr: AB==\n[SHORT_LINES]\nsee first-line-5ecret"
        );
        // Streamed text keeps the whole-value rule only.
        assert_eq!(m.mask("first-line-5ecret"), "first-line-5ecret");
    }

    #[test]
    fn a_cut_summary_with_a_whole_value_and_a_fragment_masks_both() {
        let x = |n: usize| "x".repeat(n);
        // A whole value, then a fragment at the cut.
        let event = bash(&format!("echo ghx-12345-5ecret {}npm-5ecret-longer", x(52)));
        let want = format!("echo [GH_TOKEN] {}[NPM_TOKEN]…", x(52));
        assert_eq!(masked(masker(), vec![event]), [tool("Bash", &want)]);
        // The kept part ends with a whole value that is a proper start of a
        // longer one: masked from that value's start, under the longer one's
        // name, so the whole value is inside the mask.
        let env = env_of(&[("PRE", "pre-5ecret"), ("PRE_LONG", "pre-5ecret-and-more")]);
        let event = bash(&format!("echo pre-5ecret {}pre-5ecret-and-more", x(54)));
        let want = format!("echo [PRE] {}[PRE_LONG]…", x(54));
        assert_eq!(
            masked(Masker::new(&env), vec![event]),
            [tool("Bash", &want)]
        );
    }

    #[test]
    fn both_stderr_limits_at_once_give_one_mark() {
        // 25 lines of 300 bytes: lines are dropped, and then bytes.
        let lines: Vec<String> = (0..25)
            .map(|n| format!("{n:02}{}", "z".repeat(298)))
            .chain(["ghx-12345-5ecret".to_owned()])
            .collect();
        let message = failure_of(lines.iter().map(String::as_str));
        let tail = message.split_once(STDERR_TAIL).map_or("", |(_, tail)| tail);
        assert!(tail.starts_with('…'), "{tail}");
        assert_eq!(tail.matches('…').count(), 1);
        assert_eq!(tail.len(), '…'.len_utf8() + 4096);
        let masked = masker().mask(&message);
        assert!(masked.ends_with("\n[GH_TOKEN]"));
        assert_eq!(masked.matches('…').count(), 1);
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

    #[test]
    fn a_text_masked_already_is_logged_without_its_marks() {
        let m = masker();
        // An error made from a polish pass's masked answer quotes its marks.
        let quoted = format!("unknown kind {:?}", Some(m.mask("ghx-12345-5ecret")));
        assert_eq!(quoted, "unknown kind Some(\"[GH_TOKEN]\")");
        assert_eq!(m.mask_for_log(&quoted), "unknown kind Some(\"[secret]\")");
        // Masked once or twice, a text is logged alike.
        let text = format!("a ghx-12345-5ecret b npm-5ecret-longer{STDERR_TAIL}…5ecret tail");
        assert_eq!(m.mask_for_log(&m.mask(&text)), m.mask_for_log(&text));
        // A mark of a variable it masks no value of is text like any other:
        // the 7-byte value is too short to be masked, and no `[OTHER]` is put in.
        assert_eq!(
            m.mask_for_log("[SHORT] [OTHER] [GH_TOKEN"),
            "[SHORT] [OTHER] [GH_TOKEN"
        );
    }

    /// Variables whose names hold a value: one holds another's (a token
    /// pasted as a key), one its own; and two ordinary ones.
    fn names_that_hold_values() -> Masker {
        Masker::new(&env_of(&[
            ("TOKEN_ab12cd34ef", "zz-5ecret-token"),
            ("OTHER", "ab12cd34ef"),
            ("KEY_own5ecret99", "own5ecret99"),
            ("GH_TOKEN", "ghx-12345-5ecret"),
        ]))
    }

    // A variable whose name holds a value has the mark `[secret]` in every
    // form: `[NAME]` would put that value where another (or its own) was
    // printed. An ordinary name keeps its mark, byte for byte.
    #[test]
    fn a_name_that_holds_a_value_is_marked_secret_in_what_a_turn_keeps_and_publishes() {
        let m = names_that_hold_values();
        assert_eq!(
            format!("{m:?}"),
            r#"Masker(["GH_TOKEN", "secret", "secret", "OTHER"])"#
        );
        let out = masked(
            m,
            vec![
                text("printed zz-5ecret-token and ab12cd"),
                text("34ef, own5ecret99 too"),
                tool("Bash", "echo zz-5ecret-token ghx-12345-5ecret"),
                completed(Some("result own5ecret99")),
                failed(&format!(
                    "claude exited with exit status: 1{STDERR_TAIL}zz-5ecret-token"
                )),
            ],
        );
        assert_eq!(texts(&out), "printed [secret] and [OTHER], [secret] too");
        let others: Vec<&HarnessEvent> = out
            .iter()
            .filter(|event| !matches!(event, HarnessEvent::AssistantText { .. }))
            .collect();
        assert_eq!(
            others,
            [
                &tool("Bash", "echo [secret] [GH_TOKEN]"),
                &completed(Some("result [secret]")),
                &failed(&format!(
                    "claude exited with exit status: 1{STDERR_TAIL}[secret]"
                )),
            ]
        );
        let all = format!("{out:?}");
        for held in ["5ecret", "ab12cd34ef", "TOKEN_", "KEY_"] {
            assert!(!all.contains(held), "{held:?} in {all}");
        }
    }

    #[test]
    fn a_name_that_holds_a_value_is_marked_secret_in_a_polish_answer() {
        let m = names_that_hold_values();
        let mut answer = json!({
            "title": "Fix zz-5ecret-token",
            "kind": "own5ecret99",
            "items": ["ab12cd34ef and ghx-12345-5ecret"],
            "zz-5ecret-token": "a key",
        });
        m.mask_json(&mut answer);
        assert_eq!(
            answer.to_string(),
            json!({
                "title": "Fix [secret]",
                "kind": "[secret]",
                "items": ["[OTHER] and [GH_TOKEN]"],
                "[secret]": "a key",
            })
            .to_string()
        );
    }

    #[test]
    fn a_name_that_holds_a_value_is_marked_secret_in_the_log() {
        let m = names_that_hold_values();
        let printed = "a zz-5ecret-token b ab12cd34ef c own5ecret99 d ghx-12345-5ecret";
        let masked = m.mask(printed);
        assert_eq!(masked, "a [secret] b [OTHER] c [secret] d [GH_TOKEN]");
        let logged = "a [secret] b [secret] c [secret] d [secret]";
        assert_eq!(m.mask_for_log(printed), logged);
        assert_eq!(m.mask_for_log(&masked), logged);
        // A masker whose names hold no value marks each by its name, as it
        // always did.
        let ordinary = Masker::new(&env_of(&[
            ("OTHER", "ab12cd34ef"),
            ("GH_TOKEN", "ghx-12345-5ecret"),
        ]));
        assert_eq!(
            ordinary.mask("a ab12cd34ef b ghx-12345-5ecret"),
            "a [OTHER] b [GH_TOKEN]"
        );
        // The mark of such a name is the log's mask.
        let mut mark = String::new();
        Mask::Name.put(&mut mark, HOLDS_A_VALUE);
        assert_eq!(mark, LOGGED_MASK);
    }

    #[test]
    fn a_value_that_holds_another_variables_mark_is_logged_whole_as_a_secret() {
        let m = Masker::new(&env_of(&[
            ("GH_TOKEN", "ghx-12345-5ecret"),
            ("WRAPPED", "abc[GH_TOKEN]def"),
        ]));
        assert_eq!(m.mask("printed abc[GH_TOKEN]def"), "printed [WRAPPED]");
        assert_eq!(
            m.mask_for_log("printed abc[GH_TOKEN]def"),
            "printed [secret]"
        );
        assert_eq!(
            m.mask_for_log(&m.mask("printed abc[GH_TOKEN]def")),
            "printed [secret]"
        );
        assert_eq!(
            m.mask_for_log(&format!(
                "claude exited with exit status: 1{STDERR_TAIL}abc[GH_TOKEN]def\nnext"
            )),
            format!("claude exited with exit status: 1{STDERR_TAIL}[secret]\nnext")
        );
    }

    #[test]
    fn both_pairs_in_one_masker_and_one_text_are_logged_as_secrets() {
        let m = Masker::new(&env_of(&[
            ("TOKEN_ab12cd34ef", "zz-5ecret-token"),
            ("OTHER", "ab12cd34ef"),
            ("GH_TOKEN", "ghx-12345-5ecret"),
            ("WRAPPED", "abc[GH_TOKEN]def"),
        ]));
        let printed = "a zz-5ecret-token b abc[GH_TOKEN]def c ghx-12345-5ecret d ab12cd34ef";
        let masked = m.mask(printed);
        assert_eq!(masked, "a [secret] b [WRAPPED] c [GH_TOKEN] d [OTHER]");
        let logged = "a [secret] b [secret] c [secret] d [secret]";
        assert_eq!(m.mask_for_log(printed), logged);
        assert_eq!(m.mask_for_log(&masked), logged);
        // The name written out in brackets is no mark the masker puts in:
        // its value is masked as anywhere, and the rest is text.
        assert_eq!(
            m.mask_for_log("x [TOKEN_ab12cd34ef] y abc[GH_TOKEN]def"),
            "x [TOKEN_[secret]] y [secret]"
        );
    }

    #[test]
    fn an_ordinary_text_is_logged_as_before_with_its_marks_as_secrets() {
        let m = masker();
        assert_eq!(
            m.mask_for_log("a ghx-12345-5ecret b [GH_TOKEN] c [NPM_TOKEN] 7-bytes [SHORT] [OTHER]"),
            "a [secret] b [secret] c [secret] 7-bytes [SHORT] [OTHER]"
        );
        assert_eq!(
            m.mask_for_log(&format!(
                "x [GH_TOKEN]{STDERR_TAIL}…5ecret [NPM_TOKEN] npm-5ecret-longer"
            )),
            format!("x [secret]{STDERR_TAIL}…[secret] [secret] [secret]")
        );
    }

    #[test]
    fn a_name_that_is_another_variables_value_is_logged_as_one_secret() {
        let m = Masker::new(&env_of(&[
            ("OTHER", "AB12CD34EF"),
            ("AB12CD34EF", "zz-5ecret-other"),
        ]));
        let masked = m.mask("x zz-5ecret-other y");
        assert_eq!(masked, "x [secret] y");
        assert_eq!(m.mask_for_log(&masked), "x [secret] y");
        // `[secret]` is every form of its mark: nothing else is rewritten.
        assert_eq!(
            m.mask_for_log("a [secret] b [[secret]] c"),
            "a [secret] b [[secret]] c"
        );
    }

    #[test]
    fn a_text_with_no_mark_is_logged_as_its_values_alone_mask_it() {
        let m = masker();
        let texts = [
            "a ghx-12345-5ecret b npm-5ecret-longer 7-bytes".to_owned(),
            format!("failed{STDERR_TAIL}…5ecret tail"),
            format!("failed{STDERR_TAIL}ghx-12345-5ecret\nnext line"),
            "ghx-12345-5ecretghx-12345-5ecret".to_owned(),
            "half ghx-123 and [GH_TOKEN".to_owned(),
            String::new(),
        ];
        for text in &texts {
            assert_eq!(
                m.mask_for_log(text),
                m.masked(text, false, Mask::Log),
                "{text:?}"
            );
        }
    }

    #[test]
    fn sixty_four_secrets_one_mib_streamed_one_byte_at_a_time_is_fast() {
        let mut pairs = Vec::with_capacity(64);
        for i in 0..64 {
            let name = format!("SECRET_{i:02}");
            let value = if i % 4 == 0 {
                format!("zzzzzzzzzzzz-5ecret-{i:02}-{}", "x".repeat(i % 16 + 4))
            } else {
                format!("tok_{i:02}_abcdef0123456789_{}", "y".repeat(i % 12))
            };
            pairs.push((name, value));
        }
        let refs: Vec<(&str, &str)> = pairs
            .iter()
            .map(|(n, v)| (n.as_str(), v.as_str()))
            .collect();
        let env = env_of(&refs);
        let masker = Arc::new(Masker::new(&env));

        // Build 1 MiB mixing ordinary text, long near-miss prefixes, and all 64 secrets.
        let mut whole = String::with_capacity(1 << 20);
        let mut idx = 0usize;
        while whole.len() < (1 << 20) {
            whole.push_str("ordinary text chunk ");
            whole.push_str("zzzzzzzzzzzz");
            whole.push_str(" near miss ");
            whole.push_str(&pairs[idx % pairs.len()].1);
            whole.push('\n');
            idx += 1;
        }
        whole.truncate(1 << 20);
        while !whole.is_char_boundary(whole.len()) {
            whole.pop();
        }

        let start = std::time::Instant::now();
        let expected = masker.mask(&whole);
        let mask_elapsed = start.elapsed();

        let stream_start = std::time::Instant::now();
        let pieces: Vec<HarnessEvent> = whole
            .as_bytes()
            .iter()
            .map(|&b| text(std::str::from_utf8(&[b]).unwrap()))
            .collect();
        let out = block_on(
            masked_events(stream::iter(pieces).boxed(), Arc::clone(&masker)).collect::<Vec<_>>(),
        );
        let stream_elapsed = stream_start.elapsed();

        assert_eq!(texts(&out), expected);
        for (_, value) in &pairs {
            assert!(!expected.contains(value), "leaked secret in masked output");
        }

        // Log masking across 64 secrets in a single pass.
        let log_elapsed = {
            let t = std::time::Instant::now();
            let logged = masker.mask_for_log(&expected);
            assert!(!logged.contains("SECRET_"));
            t.elapsed()
        };

        // Generous upper bound for unoptimized debug CI, while catching O(N^2) regressions.
        assert!(
            mask_elapsed < std::time::Duration::from_secs(2)
                && stream_elapsed < std::time::Duration::from_secs(5)
                && log_elapsed < std::time::Duration::from_secs(2),
            "masker took too long: mask={mask_elapsed:?}, stream={stream_elapsed:?}, log={log_elapsed:?}"
        );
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
