//! The one rule for the characters a text from a plugin may not show as they
//! are ([`hidden`]), and the line every such text is shown as ([`line`]).
//!
//! A plugin's labels, names, messages and record values are drawn by the app
//! and written into the daemon's answers and logs. A hidden character there
//! could start a line of its own, reorder the words around it, or draw
//! nothing at all, so that a label reads as blank or as another one. The
//! daemon refuses a manifest's text that holds one, and every text the daemon
//! and the app show takes [`line`]'s form, or [`keep_lines`]'s where a text
//! keeps its line breaks (the app's record detail, the seed of an intent made
//! from a record).

/// Whether `c` is hidden: a control character (tabs and line breaks among
/// them), or one that draws nothing, or nothing but a blank, or reorders or
/// breaks the text around it. These are the soft hyphen U+00AD, the
/// combining grapheme joiner U+034F, the Arabic letter mark U+061C, the
/// Hangul fillers U+115F, U+1160, U+3164 and U+FFA0, the Khmer vowels
/// U+17B4 and U+17B5, the Mongolian variation selectors and vowel separator
/// U+180B to U+180F, the zero-width spaces, joiners and direction marks
/// U+200B to U+200F, the line and paragraph separators and the embeddings
/// and overrides U+2028 to U+202E, the word joiner, the invisible operators,
/// the isolates and the other format characters U+2060 to U+206F, the
/// Braille blank U+2800, the variation selectors U+FE00 to U+FE0F, the byte
/// order mark U+FEFF, the specials U+FFF0 to U+FFFB, the Egyptian
/// hieroglyph format controls U+13430 to U+1343F, the Khitan small script
/// filler U+16FE4, the shorthand format controls U+1BCA0 to U+1BCA3, the
/// musical null notehead U+1D159, the musical format controls U+1D173 to
/// U+1D17A, and the tags and variation selectors U+E0000 to U+E0FFF.
///
/// The zero-width joiner U+200D and the variation selector U+FE0F are hidden
/// like the rest, so a joined emoji is shown as its parts.
pub fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00ad}'
                | '\u{034f}'
                | '\u{061c}'
                | '\u{115f}'..='\u{1160}'
                | '\u{17b4}'..='\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{2800}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff0}'..='\u{fffb}'
                | '\u{13430}'..='\u{1343f}'
                | '\u{16fe4}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d159}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0000}'..='\u{e0fff}'
        )
}

/// `text` with its line breaks kept and nothing else [`hidden`]: `\n`,
/// `\r\n`, a lone `\r`, U+2028 and U+2029 each become one `\n`, and every
/// other hidden character becomes a space, as in a [`line`]. Nothing is
/// trimmed, collapsed or cut, and the whole text is read: a caller bounds
/// it.
pub fn keep_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                chars.next_if_eq(&'\n');
                out.push('\n');
            }
            '\n' | '\u{2028}' | '\u{2029}' => out.push('\n'),
            c if hidden(c) => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// What a cut [`line`] ends with.
pub const ELLIPSIS: char = '…';

/// The most characters of a text `line` reads, whatever they are.
pub const MAX_READ_CHARS: usize = 65_536;

/// `text` as one line: each [`hidden`] character a space, each run of white
/// space one space, trimmed, and cut to `max` characters, the last of them
/// [`ELLIPSIS`] when cut.
///
/// It reads no further into `text` than the first character it does not
/// keep, so a long text costs what is kept of it, not its length, and never
/// more than [`MAX_READ_CHARS`] characters, whatever they are. A run of
/// white space or hidden characters, which only what follows it could end,
/// is read up to that bound: a text that goes on past it is cut there as at
/// `max`, what was kept and then [`ELLIPSIS`], so one whose first
/// [`MAX_READ_CHARS`] characters show nothing reads as `…`. As at `max`, it
/// reads the one character after them that says the text goes on, so a
/// text of exactly [`MAX_READ_CHARS`] characters is not cut.
pub fn line(text: &str, max: usize) -> String {
    line_of(text.chars(), max)
}

/// [`line`] of the characters `chars` gives, read one at a time.
fn line_of(chars: impl Iterator<Item = char>, max: usize) -> String {
    let mut out = String::new();
    // The characters in `out`.
    let mut kept = 0usize;
    // A run of white space lies between the last kept character and the
    // next one; it is dropped at the start and at the end.
    let mut space = false;
    for (read, c) in chars.enumerate() {
        if read == MAX_READ_CHARS {
            // The text goes on past what is read of it.
            return cut(out, kept, max);
        }
        if hidden(c) || c.is_whitespace() {
            space = kept > 0;
            continue;
        }
        if kept + usize::from(space) + 1 > max {
            return cut(out, kept, max);
        }
        if space {
            out.push(' ');
            kept += 1;
            space = false;
        }
        out.push(c);
        kept += 1;
    }
    out
}

/// `out`, which holds `kept` characters of a line longer than `max`, cut:
/// at most `max - 1` of them, any trailing space dropped, and the ellipsis.
fn cut(mut out: String, kept: usize, max: usize) -> String {
    if kept == max && max > 0 {
        out.pop();
    }
    out.truncate(out.trim_end().len());
    out.push(ELLIPSIS);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each range of the rule by its first and last character, with the
    /// characters just outside it.
    const RANGES: &[(char, char)] = &[
        ('\u{00ad}', '\u{00ad}'),
        ('\u{034f}', '\u{034f}'),
        ('\u{061c}', '\u{061c}'),
        ('\u{115f}', '\u{1160}'),
        ('\u{17b4}', '\u{17b5}'),
        ('\u{180b}', '\u{180f}'),
        ('\u{200b}', '\u{200f}'),
        ('\u{2028}', '\u{202e}'),
        ('\u{2060}', '\u{206f}'),
        ('\u{2800}', '\u{2800}'),
        ('\u{3164}', '\u{3164}'),
        ('\u{fe00}', '\u{fe0f}'),
        ('\u{feff}', '\u{feff}'),
        ('\u{ffa0}', '\u{ffa0}'),
        ('\u{fff0}', '\u{fffb}'),
        ('\u{13430}', '\u{1343f}'),
        ('\u{16fe4}', '\u{16fe4}'),
        ('\u{1bca0}', '\u{1bca3}'),
        ('\u{1d159}', '\u{1d159}'),
        ('\u{1d173}', '\u{1d17a}'),
        ('\u{e0000}', '\u{e0fff}'),
    ];

    fn before(c: char) -> char {
        char::from_u32(u32::from(c) - 1).unwrap()
    }

    fn after(c: char) -> char {
        char::from_u32(u32::from(c) + 1).unwrap()
    }

    #[test]
    fn each_range_is_hidden_and_its_neighbours_are_not() {
        for &(first, last) in RANGES {
            assert!(hidden(first), "{first:?}");
            assert!(hidden(last), "{last:?}");
            assert!(!hidden(before(first)), "{:?} is shown", before(first));
            assert!(!hidden(after(last)), "{:?} is shown", after(last));
        }
        // The control characters: C0, DEL and C1.
        for c in [
            '\u{0}', '\t', '\n', '\r', '\u{1f}', '\u{7f}', '\u{80}', '\u{9f}',
        ] {
            assert!(hidden(c), "{c:?}");
        }
        for c in [' ', '~', '\u{a0}', 'a', 'é', '😀'] {
            assert!(!hidden(c), "{c:?} is shown");
        }
        // A joined emoji loses its joiner and its variation selector.
        assert_eq!(line("👩\u{200d}💻 ❤\u{fe0f}", 10), "👩 💻 ❤");
    }

    #[test]
    fn a_line_has_no_hidden_character_and_one_space_between_words() {
        assert_eq!(line("plain text é", 100), "plain text é");
        assert_eq!(line("  a\nb\r\tc\u{1b}[0m\u{7f}\u{85}  ", 100), "a b c [0m");
        assert_eq!(line("x\u{2028}y\u{202e}z\u{2066}", 100), "x y z");
        assert_eq!(line("zero\u{200b}width\u{feff}", 100), "zero width");
        assert_eq!(line("\u{3164}\u{200b} \u{2800}", 100), "");
        assert_eq!(line("a\u{3000}\u{a0}b", 100), "a b", "any white space");
    }

    #[test]
    fn a_text_keeps_its_line_breaks_and_nothing_else_hidden() {
        // Each kind of line break is one `\n`; a lone `\r` too.
        assert_eq!(
            keep_lines("a\r\nb\rc\nd\u{2028}e\u{2029}f"),
            "a\nb\nc\nd\ne\nf"
        );
        assert_eq!(keep_lines("\r\r\n\n"), "\n\n\n");
        // Every other hidden character is a space: nothing is trimmed,
        // collapsed or cut.
        assert_eq!(
            keep_lines("\t x\u{0}\u{1b}[0m\u{202e}y\u{200b}z\u{feff}\u{85}"),
            "  x  [0m y z  "
        );
        assert_eq!(keep_lines("  a  \n\n  "), "  a  \n\n  ");
        assert_eq!(keep_lines(""), "");
        assert_eq!(keep_lines("plain é 😀"), "plain é 😀");
        for &(first, last) in RANGES {
            for c in [first, last] {
                let expected = if matches!(c, '\u{2028}' | '\u{2029}') {
                    "\n"
                } else {
                    " "
                };
                assert_eq!(keep_lines(&c.to_string()), expected, "{c:?}");
            }
        }
        for c in ('\u{0}'..='\u{1f}').chain('\u{7f}'..='\u{9f}') {
            let expected = if matches!(c, '\n' | '\r') { "\n" } else { " " };
            assert_eq!(keep_lines(&c.to_string()), expected, "{c:?}");
        }
        // A joined emoji loses its joiner and its variation selector, as a
        // line does.
        assert_eq!(keep_lines("👩\u{200d}💻 ❤\u{fe0f}"), "👩 💻 ❤ ");
    }

    #[test]
    fn a_long_line_is_cut_with_an_ellipsis() {
        assert_eq!(line("abcd", 4), "abcd");
        assert_eq!(line("abcde", 4), "abc…");
        assert_eq!(line("ab cd", 4), "ab…", "no space before the ellipsis");
        assert_eq!(line("abc d", 4), "abc…");
        assert_eq!(
            line("abcd   ", 4),
            "abcd",
            "trailing white space is not kept"
        );
        assert_eq!(line("ab\u{200b}\u{200b}\u{200b}c", 4), "ab c");
        assert_eq!(line("abc", 0), "…");
        assert_eq!(line("", 0), "");
        let cut = line(&"é".repeat(500), 128);
        assert_eq!(cut.chars().count(), 128);
        assert!(cut.ends_with(ELLIPSIS));
    }

    #[test]
    fn a_long_text_is_not_read_past_its_bound() {
        // A 1 MiB text read through a counter: what is read past the bound is
        // the one character that says the line is cut.
        let text = "x".repeat(1 << 20);
        let mut read = 0usize;
        let shown = line_of(text.chars().inspect(|_| read += 1), 4096);
        assert_eq!(shown.chars().count(), 4096);
        assert!(shown.ends_with(ELLIPSIS));
        assert_eq!(read, 4097);
    }

    #[test]
    fn a_megabyte_of_spaces_or_zero_width_characters_is_not_read_to_its_end() {
        for filler in [" ", "\u{200b}"] {
            let text = filler.repeat(1 << 20);
            let mut read = 0usize;
            let shown = line_of(text.chars().inspect(|_| read += 1), 128);
            assert_eq!(shown, "…", "{filler:?}");
            assert_eq!(read, MAX_READ_CHARS + 1, "{filler:?}");
        }
        // What was kept, then the ellipsis.
        let text = format!("x{}", " ".repeat(1 << 20));
        let mut read = 0usize;
        assert_eq!(line_of(text.chars().inspect(|_| read += 1), 128), "x…");
        assert_eq!(read, MAX_READ_CHARS + 1);
        // At `max` as well, the ellipsis takes the last place.
        let text = format!("abcd{}", " ".repeat(1 << 20));
        assert_eq!(line(&text, 4), "abc…");
        // Exactly MAX_READ_CHARS characters: not cut.
        assert_eq!(line(&" ".repeat(MAX_READ_CHARS), 128), "");
        let whole = "x".repeat(MAX_READ_CHARS);
        assert_eq!(line(&whole, MAX_READ_CHARS), whole);
        let text = format!("{}y", " ".repeat(MAX_READ_CHARS - 1));
        assert_eq!(line(&text, 128), "y");
    }

    /// Every character of `first..=last` is hidden, and a line or a text
    /// shows each as a space between its neighbours, which are shown.
    fn hidden_range(first: char, last: char) {
        for c in first..=last {
            assert!(hidden(c), "{c:?}");
            assert_eq!(line(&format!("a{c}b"), 10), "a b", "{c:?}");
            assert_eq!(keep_lines(&format!("a{c}b")), "a b", "{c:?}");
        }
        assert!(!hidden(before(first)), "{:?} is shown", before(first));
        assert!(!hidden(after(last)), "{:?} is shown", after(last));
    }

    #[test]
    fn the_egyptian_hieroglyph_format_controls_are_hidden() {
        // They arrange the signs around them: U+1342F is a sign, U+13440
        // a mark.
        hidden_range('\u{13430}', '\u{1343f}');
    }

    #[test]
    fn the_khitan_small_script_filler_is_hidden() {
        // It draws nothing.
        hidden_range('\u{16fe4}', '\u{16fe4}');
    }

    #[test]
    fn the_musical_null_notehead_is_hidden() {
        // It draws nothing; the noteheads beside it draw one.
        hidden_range('\u{1d159}', '\u{1d159}');
    }

    #[test]
    fn an_accented_letter_an_emoji_and_cjk_text_are_kept() {
        for text in [
            "é",
            "Ångström",
            "😀",
            "漢字",
            "かなカナ",
            "한국어",
            "中文 日本語",
        ] {
            assert!(!text.chars().any(hidden), "{text:?}");
            assert_eq!(line(text, 100), text);
            assert_eq!(keep_lines(text), text);
        }
    }
}
