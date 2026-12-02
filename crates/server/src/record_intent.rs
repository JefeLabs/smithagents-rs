//! An intent made from a plugin's ticket record (`POST
//! /v1/intents/from-record`).
//!
//! What a plugin stores is untrusted. A ticket's title and body are written
//! by whoever opened it (for the GitHub plugin, anyone can open an issue);
//! its repository, its reference and its address come from the plugin and
//! the service, not from the author. Here the ticket becomes an intent's
//! seed, the text the polish passes are given, so:
//!
//! - The request carries only the record's address ([`RecordRef`]). Each of
//!   its three members is bounded and checked by the plugin protocol's own
//!   rule before anything is looked up ([`check_record`]), and the record is
//!   then found by exact match in what the plugin stored
//!   ([`Store::get_item`], binds only): an address names a stored record of
//!   a resource whose shape is `ticket`, or nothing.
//! - The seed is plain text in a fixed layout ([`ticket_seed`]) made of the
//!   record's title, `reference`, `body` and `url`, and nothing else of it
//!   or of any other record: no other field, no text the app holds.
//! - It is at most [`MAX_SEED_BYTES`], cut on a character boundary.
//! - The seed is the agent program's input, not a line on screen, so it
//!   keeps line breaks. Every other control character, direction override
//!   and zero-width character (the shared rule,
//!   [`hidden`](smithagents_core::text::hidden)) is replaced:
//!   the title, the reference and the address are each one [`line`], and
//!   the body goes through [`keep_lines`], the rule the app's record detail
//!   shows a text by.
//! - Nothing here treats the record's text as an instruction. The route
//!   starts no agent, runs no plugin command and opens no address (the
//!   address in the seed is text); it runs `git` to read each source
//!   repository's remote ([`repo_identity`]).
//! - Making the intent starts the polish passes, as making any intent does.
//!   They run the agent program on the ticket's text, fenced as untrusted
//!   content, with the adapter's read-only tools (Claude Code's: Read, Grep,
//!   Glob) and no others:
//!   no command, no write, no web, no MCP server. Those tools read only
//!   inside the intent's repository folder, as every intent's polish passes
//!   do: a read anywhere else is refused
//!   ([`Harness::run_structured`](crate::harness::Harness::run_structured)).
//!   Real runs of Claude Code 2.1.332 showed such a read refused at once (a
//!   file outside the folder, a search of a folder outside it, and a plain
//!   file of the program's own configuration folder), and no MCP server and
//!   none of the owner's plugins or skills loaded. Nobody has tried a
//!   symbolic link inside the repository that points outside it, the files
//!   the program's documentation lists as its own (skills, plugins, rules,
//!   agents, commands, the configuration folder's `CLAUDE.md`), or a sign-in
//!   the daemon assigns ([`StructuredRequest`](crate::harness::StructuredRequest)).
//!   Outside the fences, the prompt says that the request is a ticket an
//!   outside author wrote ([`RECORD_SEED_NOTE`](crate::polish::RECORD_SEED_NOTE)).
//! - Their answer (a title, a description of the current behaviour,
//!   questions, then criteria and other items) is stored and shown for the
//!   owner to review and edit. It is what an agent started on the intent is
//!   later given, under a note that it was derived from an outside author's
//!   ticket ([`OUTSIDE_TICKET_NOTE`](crate::brief::OUTSIDE_TICKET_NOTE)), and
//!   what the brief of an intent that depends on it quotes of it is marked
//!   so ([`OUTSIDE_TICKET_MARK`](crate::brief::OUTSIDE_TICKET_MARK)); the
//!   ticket's own text is not given to that agent. A person starts it.

use smithagents_core::intent::{
    CreateIntentRequest, Intent, IntentOrigin, RecordIntentRequest, SeedInput,
};
use smithagents_core::plugin::RecordRef;
use smithagents_core::text::{keep_lines, line, ELLIPSIS};
use smithagents_plugin_protocol::{PluginId, ResourceDecl};

use crate::intents::{CreateExtras, IntentError, IntentService};
use crate::plugins::{ManagerError, PluginManager, Ticket};
use crate::polish::MAX_SEED_BYTES;
use crate::repo_identity;
use crate::store::Store;

/// The most bytes of a record's id: the plugin contract's bound on an
/// item's id (an `Item::id`, and so a `ref` value), so no stored record
/// has a longer one.
pub const MAX_RECORD_ID_BYTES: usize = 4096;
/// The most characters of the seed's title: the contract's bound on an
/// item's title.
pub const MAX_TITLE_CHARS: usize = 512;
/// The most characters of the seed's reference (`#7`), the bound the app
/// shows a name at.
pub const MAX_REFERENCE_CHARS: usize = 128;
/// The most characters of the seed's address: the contract's bound on an
/// item's `url` (4 KiB), so no stored address is cut.
pub const MAX_URL_CHARS: usize = 4096;

/// The refusal of a request that names no repository when no source
/// repository is the record's own.
pub const NO_REPOSITORY: &str =
    "a repository is required: the record's repository is not a source repository of this daemon";
/// The refusals of a record's address. Fixed: none quotes what it refuses.
pub const PLUGIN_ID_SENTENCE: &str = "record.plugin_id is not a plugin id";
pub const RESOURCE_SENTENCE: &str = "record.resource is not a resource kind";
pub const ID_SENTENCE: &str = "record.id must be 1 to 4096 bytes";

/// Why an intent was not made from a record.
#[derive(Debug, thiserror::Error)]
pub enum FromRecordError {
    /// The plugin, the resource or the record is not there, or the
    /// resource is not of tickets.
    #[error(transparent)]
    Plugin(#[from] ManagerError),
    /// The address or the repository is refused, or the intent service
    /// refused the intent.
    #[error(transparent)]
    Intent(#[from] IntentError),
}

/// Makes an intent from the ticket `req.record` names, in the source
/// repository whose `origin` is the record's own repository
/// ([`repo_identity::source_repo_for`]), else in `req.repo_id`, else
/// refuses with [`NO_REPOSITORY`]. The intent's origin is the record.
pub async fn create(
    plugins: &PluginManager,
    store: &Store,
    intents: &IntentService,
    req: RecordIntentRequest,
) -> Result<Intent, FromRecordError> {
    let RecordIntentRequest { record, repo_id } = req;
    check_record(&record).map_err(|sentence| IntentError::Invalid(sentence.into()))?;
    let ticket = plugins
        .ticket(&record.plugin_id, &record.resource, &record.id)
        .await?;
    let own = match &ticket.repository {
        // An identity is in lower case; a plugin that wrote one otherwise
        // still names the same repository.
        Some(identity) => repo_identity::source_repo_for(store, &identity.to_lowercase())
            .await
            .map_err(IntentError::Store)?,
        None => None,
    };
    let repo_id = own
        .map(|repo| repo.id)
        .or(repo_id)
        .ok_or_else(|| IntentError::Invalid(NO_REPOSITORY.into()))?;
    let req = CreateIntentRequest {
        repo_id: Some(repo_id),
        kind: None,
        seed: SeedInput::Text(ticket_seed(&ticket)),
    };
    let extras = CreateExtras {
        origin: Some(IntentOrigin::Record(record)),
        ..Default::default()
    };
    Ok(intents.create_with(req, extras).await?)
}

/// Whether `record`'s members can name a stored record, checked before
/// anything is looked up: the plugin id by the plugin protocol's rule for
/// one ([`PluginId`]), the resource by its rule for a resource kind
/// ([`ResourceDecl::is_valid_kind`]), and the id 1 to
/// [`MAX_RECORD_ID_BYTES`] bytes. An id is otherwise any text, as a
/// plugin's is: it is only ever compared whole. The refusal is a fixed
/// sentence.
pub fn check_record(record: &RecordRef) -> Result<(), &'static str> {
    if record.plugin_id.parse::<PluginId>().is_err() {
        return Err(PLUGIN_ID_SENTENCE);
    }
    if !ResourceDecl::is_valid_kind(&record.resource) {
        return Err(RESOURCE_SENTENCE);
    }
    if record.id.is_empty() || record.id.len() > MAX_RECORD_ID_BYTES {
        return Err(ID_SENTENCE);
    }
    Ok(())
}

/// The seed under the plan's layout, each part only when the record has
/// something to show for it, parts separated by one blank line:
/// `<reference>: <title>` (or the title alone), then the body, then the
/// URL. At most [`MAX_SEED_BYTES`]: the title line and the address are
/// bounded on their own (far below it), and the body is cut to the room
/// left, on a character boundary, ending in [`ELLIPSIS`].
pub fn ticket_seed(ticket: &Ticket) -> String {
    const GAP: &str = "\n\n";
    let shown = |text: &Option<String>, max: usize| {
        text.as_deref()
            .map(|text| line(text, max))
            .filter(|text| !text.is_empty())
    };
    let title = line(&ticket.title, MAX_TITLE_CHARS);
    let head = match shown(&ticket.reference, MAX_REFERENCE_CHARS) {
        Some(reference) if !title.is_empty() => format!("{reference}: {title}"),
        Some(reference) => reference,
        None => title,
    };
    let url = shown(&ticket.url, MAX_URL_CHARS);
    let body = ticket
        .body
        .as_deref()
        .map(body_text)
        .filter(|body| !body.is_empty());

    let mut parts: Vec<String> = Vec::with_capacity(3);
    if !head.is_empty() {
        parts.push(head);
    }
    let fixed: usize = parts.iter().chain(&url).map(|part| part.len()).sum();
    let gaps = (parts.len() + usize::from(url.is_some())) * GAP.len();
    if let Some(body) = body {
        let room = MAX_SEED_BYTES.saturating_sub(fixed + gaps);
        if let Some(body) = cut(body, room) {
            parts.push(body);
        }
    }
    parts.extend(url);
    let mut seed = parts.join(GAP);
    // Never reached: the title line and the address are bounded far below
    // the limit. Kept so the bound holds whatever the bounds above become.
    if seed.len() > MAX_SEED_BYTES {
        seed.truncate(floor_boundary(&seed, MAX_SEED_BYTES));
    }
    seed
}

/// A body as the seed holds it: [`keep_lines`] (its line breaks kept, every
/// other hidden character a space), the rule the app's record detail shows
/// a body by, and trimmed.
fn body_text(text: &str) -> String {
    keep_lines(text).trim().to_owned()
}

/// `text` in at most `room` bytes: whole when it fits, else cut on a
/// character boundary, trailing white space dropped, ending in
/// [`ELLIPSIS`]; `None` when not even that fits.
fn cut(mut text: String, room: usize) -> Option<String> {
    if text.len() <= room {
        return Some(text);
    }
    let keep = room.checked_sub(ELLIPSIS.len_utf8())?;
    text.truncate(floor_boundary(&text, keep));
    text.truncate(text.trim_end().len());
    text.push(ELLIPSIS);
    Some(text)
}

/// The largest character boundary of `text` at or before `at`.
fn floor_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

#[cfg(test)]
mod tests {
    use smithagents_core::text::hidden;

    use super::*;

    const URL: &str = "https://github.com/octo-org/widgets/issues/1";

    /// The GitHub fixture's issue 1.
    fn issue() -> Ticket {
        Ticket {
            title: "Widget does not spin".into(),
            reference: Some("#1".into()),
            body: Some("The widget stops after one turn.".into()),
            url: Some(URL.into()),
            repository: Some("github.com/octo-org/widgets".into()),
        }
    }

    #[test]
    fn a_ticket_seed_is_its_reference_title_body_and_address() {
        assert_eq!(
            ticket_seed(&issue()),
            "#1: Widget does not spin\n\nThe widget stops after one turn.\n\n\
             https://github.com/octo-org/widgets/issues/1"
        );
        let no_reference = Ticket {
            reference: None,
            ..issue()
        };
        assert_eq!(
            ticket_seed(&no_reference),
            format!("Widget does not spin\n\nThe widget stops after one turn.\n\n{URL}")
        );
        let title_only = Ticket {
            body: None,
            url: None,
            ..no_reference.clone()
        };
        assert_eq!(ticket_seed(&title_only), "Widget does not spin");
        let no_body = Ticket {
            body: None,
            ..issue()
        };
        assert_eq!(
            ticket_seed(&no_body),
            format!("#1: Widget does not spin\n\n{URL}")
        );
        let no_url = Ticket {
            url: None,
            ..issue()
        };
        assert_eq!(
            ticket_seed(&no_url),
            "#1: Widget does not spin\n\nThe widget stops after one turn."
        );
        // A part with nothing to show is left out, with its blank line.
        let blank = Ticket {
            reference: Some(" \u{200b} ".into()),
            body: Some("\n\u{202e}\t\n".into()),
            ..issue()
        };
        assert_eq!(
            ticket_seed(&blank),
            format!("Widget does not spin\n\n{URL}")
        );
        // The record's repository is not text of the seed.
        let elsewhere = Ticket {
            repository: Some("example.com/someone/else".into()),
            ..issue()
        };
        assert_eq!(ticket_seed(&elsewhere), ticket_seed(&issue()));
        // A ticket with nothing left to show is an empty seed, which the
        // intent service refuses (`seed text is empty`).
        let nothing = Ticket {
            title: " \u{200b}\n".into(),
            reference: Some("\t".into()),
            body: Some("\u{202e}\r\n".into()),
            url: None,
            repository: None,
        };
        assert_eq!(ticket_seed(&nothing), "");
    }

    #[test]
    fn a_ticket_seed_keeps_the_bodys_line_breaks_and_shows_no_hidden_character() {
        let ticket = Ticket {
            title: "Widget\ndoes\u{202e} not\u{200b}spin\u{1b}[31m".into(),
            reference: Some("#1\r\n".into()),
            body: Some(
                "First line.\r\nSecond\u{2028}third\rfourth\u{2029}\n\
                 \tTab\u{0}nul \u{202e}reversed\u{2066} zero\u{200b}width\u{feff}.\n\n\nLast."
                    .into(),
            ),
            url: Some(format!("{URL}\u{202e}")),
            repository: None,
        };
        assert_eq!(
            ticket_seed(&ticket),
            "#1: Widget does not spin [31m\n\n\
             First line.\nSecond\nthird\nfourth\n\n Tab nul  reversed  zero width .\n\n\nLast.\n\n\
             https://github.com/octo-org/widgets/issues/1"
        );
        let seed = ticket_seed(&ticket);
        assert!(seed.chars().all(|c| c == '\n' || !hidden(c)), "{seed:?}");
    }

    #[test]
    fn a_long_ticket_is_cut_on_a_character_boundary() {
        // Two bytes each, so an odd budget falls inside one.
        let ticket = Ticket {
            body: Some("é".repeat(MAX_SEED_BYTES)),
            ..issue()
        };
        let seed = ticket_seed(&ticket);
        assert!(seed.len() <= MAX_SEED_BYTES, "{}", seed.len());
        assert!(seed.len() > MAX_SEED_BYTES - 8, "{}", seed.len());
        assert!(seed.starts_with("#1: Widget does not spin\n\néé"));
        assert!(
            seed.ends_with(&format!("éé{ELLIPSIS}\n\n{URL}")),
            "{}",
            &seed[seed.len() - 80..]
        );
        // Of every length around the bound, whatever byte the cut falls on.
        for extra in 0..8 {
            let body = format!("{}{}", "a".repeat(extra), "€".repeat(MAX_SEED_BYTES / 3));
            let seed = ticket_seed(&Ticket {
                body: Some(body),
                ..issue()
            });
            assert!(seed.len() <= MAX_SEED_BYTES, "{extra}: {}", seed.len());
            assert!(seed.starts_with("#1: Widget does not spin\n\n"), "{extra}");
            assert!(seed.ends_with(&format!("{ELLIPSIS}\n\n{URL}")), "{extra}");
        }
        // A body that fits exactly is kept whole.
        let head = "#1: Widget does not spin\n\n".len();
        let tail = format!("\n\n{URL}").len();
        let body = "b".repeat(MAX_SEED_BYTES - head - tail);
        let seed = ticket_seed(&Ticket {
            body: Some(body.clone()),
            ..issue()
        });
        assert_eq!(seed.len(), MAX_SEED_BYTES);
        assert!(seed.contains(&format!("\n\n{body}\n\n")));
        // Every other part is bounded on its own, so the body is all that is
        // ever cut for room.
        let huge = Ticket {
            title: "t".repeat(MAX_SEED_BYTES),
            reference: Some("r".repeat(MAX_SEED_BYTES)),
            body: Some("b".repeat(MAX_SEED_BYTES)),
            url: Some(format!("{URL}{}", "u".repeat(MAX_SEED_BYTES))),
            repository: None,
        };
        let seed = ticket_seed(&huge);
        assert!(seed.len() <= MAX_SEED_BYTES);
        let first = seed.lines().next().unwrap();
        assert_eq!(
            first,
            format!(
                "{}{ELLIPSIS}: {}{ELLIPSIS}",
                "r".repeat(MAX_REFERENCE_CHARS - 1),
                "t".repeat(MAX_TITLE_CHARS - 1)
            )
        );
        let last = seed.lines().last().unwrap();
        assert_eq!(last.chars().count(), MAX_URL_CHARS);
        assert!(last.starts_with(URL));
    }

    fn record(plugin_id: &str, resource: &str, id: &str) -> RecordRef {
        RecordRef {
            plugin_id: plugin_id.into(),
            resource: resource.into(),
            id: id.into(),
        }
    }

    #[test]
    fn a_records_address_is_bounded_and_checked_before_anything_is_looked_up() {
        let long_id = "x".repeat(MAX_RECORD_ID_BYTES);
        for good in [
            record("github", "issue", "github.com/octo-org/widgets#1"),
            record("my-plugin", "pull_request", "a"),
            record("ab", "a", &long_id),
            // An id is any text the plugin gave: it is looked up as it is.
            record("github", "issue", ".."),
            record("github", "issue", "github.com%2Focto-org%2Fwidgets#1"),
            record("github", "issue", "a\u{0}b"),
        ] {
            assert_eq!(check_record(&good), Ok(()), "{good:?}");
        }
        let too_long = "x".repeat(MAX_RECORD_ID_BYTES + 1);
        let huge = "Q".repeat(1 << 20);
        for (bad, sentence) in [
            (record("GitHub", "issue", "1"), PLUGIN_ID_SENTENCE),
            (record("g", "issue", "1"), PLUGIN_ID_SENTENCE),
            (record("../github", "issue", "1"), PLUGIN_ID_SENTENCE),
            (record("github\u{0}", "issue", "1"), PLUGIN_ID_SENTENCE),
            (record(&"a".repeat(33), "issue", "1"), PLUGIN_ID_SENTENCE),
            (record(&huge, "issue", "1"), PLUGIN_ID_SENTENCE),
            (record("", "issue", "1"), PLUGIN_ID_SENTENCE),
            (record("github", "", "1"), RESOURCE_SENTENCE),
            (record("github", "Issue", "1"), RESOURCE_SENTENCE),
            (record("github", "../issue", "1"), RESOURCE_SENTENCE),
            (record("github", "issue%2F..", "1"), RESOURCE_SENTENCE),
            (record("github", &"a".repeat(65), "1"), RESOURCE_SENTENCE),
            (record("github", &huge, "1"), RESOURCE_SENTENCE),
            (record("github", "issue", ""), ID_SENTENCE),
            (record("github", "issue", &too_long), ID_SENTENCE),
            (record("github", "issue", &huge), ID_SENTENCE),
        ] {
            // A fixed sentence: none quotes what it refuses.
            assert_eq!(check_record(&bad), Err(sentence), "{bad:?}");
        }
    }
}
