//! What a turn found of the sign-in, and what a program's hold makes of it:
//! the design's table, as pure functions. No clock, no store, no task, no
//! logging; nothing here holds anything, the service does with what these
//! say.

use smithagents_core::agent::AgentProgram;
use smithagents_core::program::HoldReason;
use smithagents_core::sign_ins::{SignInChoice, TurnFound};

use super::assignment::parse_under;
use super::claude::{expected_method, AuthMethod, Expected};
use super::turn::{TurnEnded, TurnRefusal, TurnSignal};
use crate::harness::KeySource;
use crate::program_hold::HoldRecord;

/// The `apiKeySource` the assignment expects of a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpectedSource {
    /// No one source is expected: any the program names is the assigned one.
    Any,
    /// This one.
    Is(KeySource),
}

/// What one turn showed of the sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// The program refused the sign-in, in this category.
    Refused(TurnRefusal),
    /// Claude Code named another source than the expected one.
    Other(KeySource),
    /// Claude Code completed and named the expected source.
    Assigned,
    /// agy or Codex completed: signed in with something.
    Ran,
    /// Claude Code failed for another reason than the sign-in.
    NotSignIn,
    /// The turn said nothing of the sign-in.
    Nothing,
}

impl Found {
    /// The word the row's `last_turn` carries.
    pub fn word(self) -> TurnFound {
        match self {
            Found::Refused(_) => TurnFound::Refused,
            Found::Other(_) => TurnFound::Other,
            Found::Assigned => TurnFound::Assigned,
            Found::Ran => TurnFound::Ran,
            Found::NotSignIn => TurnFound::NotSignIn,
            Found::Nothing => TurnFound::Nothing,
        }
    }
}

/// The design's table. `expected` is the `apiKeySource` the assignment
/// expects.
///
/// Claude Code: a refusal first; then an `apiKeySource` other than the
/// expected one; a turn that completed with the source present and as
/// expected, `Assigned`; completed without it, `Nothing`; failed with its
/// status key and no refusal, `NotSignIn`. agy and Codex name no source:
/// completed is `Ran`, anything else with no refusal `Nothing`.
pub fn found_of(signal: &TurnSignal, expected: ExpectedSource, program: AgentProgram) -> Found {
    if let Some(refusal) = signal.refusal {
        return Found::Refused(refusal);
    }
    if program != AgentProgram::ClaudeCode {
        return match signal.ended {
            TurnEnded::Completed => Found::Ran,
            TurnEnded::Failed { .. } => Found::Nothing,
        };
    }
    if let (Some(named), ExpectedSource::Is(wanted)) = (signal.key_source, expected) {
        if named != wanted {
            return Found::Other(named);
        }
    }
    match (signal.ended, signal.key_source) {
        (TurnEnded::Completed, Some(_)) => Found::Assigned,
        (TurnEnded::Failed { status_key: true }, _) => Found::NotSignIn,
        (TurnEnded::Completed, None) | (TurnEnded::Failed { status_key: false }, _) => {
            Found::Nothing
        }
    }
}

/// The source a set of sign-in variables makes Claude Code print, from the
/// names in effect and whether the daemon's own folder is assigned: the same
/// table as [`expected_method`], read as an `apiKeySource` (a login, a token
/// and a cloud provider all print `none`).
pub fn expected_source<'a>(
    in_effect: impl IntoIterator<Item = &'a str>,
    own_folder: bool,
) -> ExpectedSource {
    match expected_method(in_effect, own_folder) {
        Expected::Any => ExpectedSource::Any,
        Expected::Method(AuthMethod::ApiKey) => ExpectedSource::Is(KeySource::AnthropicApiKey),
        Expected::Method(AuthMethod::ApiKeyHelper) => ExpectedSource::Is(KeySource::ApiKeyHelper),
        Expected::Method(
            AuthMethod::Nothing
            | AuthMethod::ClaudeAi
            | AuthMethod::OauthToken
            | AuthMethod::ThirdParty,
        ) => ExpectedSource::Is(KeySource::None),
    }
}

/// The design's sentence for a turn that used another source than the one
/// assigned, with the source's words. `None` for `none`: the design names no
/// words for it, and the hold's own sentence says what is wrong.
pub fn other_source_sentence(source: KeySource) -> Option<String> {
    let used = match source {
        KeySource::AnthropicApiKey => "an API key (ANTHROPIC_API_KEY)",
        KeySource::ApiKeyHelper => "an API key from apiKeyHelper",
        KeySource::LoginManagedKey => "an API key saved by a Console login",
        KeySource::None => return None,
    };
    Some(format!(
        "The agents' last turn used {used}, not the sign-in assigned to them."
    ))
}

/// The hold reason of a refusal's category.
fn reason_of(category: TurnRefusal) -> HoldReason {
    match category {
        TurnRefusal::Refused => HoldReason::Refused,
        TurnRefusal::AccountOnHold => HoldReason::AccountOnHold,
        TurnRefusal::Organization => HoldReason::Organization,
    }
}

/// The reason a turn's finding holds its program with, if it does: the
/// turn's own decision, before any lock is taken.
///
/// `current` is the hold in place, `digest` the digest of what is assigned
/// now. A hold E1 set for a limit or for runs that failed stays (its own
/// reaction is the last word on it). A plain refusal never replaces what an
/// owned hold of the same assignment says more specifically (an account on
/// hold, an organization that does not allow it, a sign-out, another
/// sign-in, a pointer that is gone). Another source under the
/// daemon's own folder holds only while its switch is on.
pub fn hold_for(
    found: Found,
    current: Option<&HoldRecord>,
    digest: &str,
    choice: SignInChoice,
    hold_on_other_key_under_own_folder: bool,
) -> Option<HoldReason> {
    let reason = match found {
        Found::Refused(category) => reason_of(category),
        Found::Other(_)
            if choice == SignInChoice::OwnFolder && !hold_on_other_key_under_own_folder =>
        {
            return None;
        }
        Found::Other(_) => HoldReason::OtherSignIn,
        Found::Assigned | Found::Ran | Found::NotSignIn | Found::Nothing => return None,
    };
    let Some(current) = current else {
        return Some(reason);
    };
    let stands = match current.reason {
        HoldReason::Limit | HoldReason::Failing => true,
        // A sign-out ends in `signed_out`, and a turn that ends refused
        // after the logout says less: it stands, as these do. So do
        // `other_sign_in` and `gone`: a plain refusal that lands while one
        // stands must not hand it to Try again.
        HoldReason::AccountOnHold
        | HoldReason::Organization
        | HoldReason::SignedOut
        | HoldReason::OtherSignIn
        | HoldReason::Gone => {
            reason == HoldReason::Refused && parse_under(current.under.as_deref()).1 == Some(digest)
        }
        _ => false,
    };
    (!stands).then_some(reason)
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use super::*;
    use crate::sign_ins::assignment::{under, Origin};

    fn signal(
        key: Option<KeySource>,
        refusal: Option<TurnRefusal>,
        ended: TurnEnded,
    ) -> TurnSignal {
        TurnSignal {
            key_source: key,
            refusal,
            ended,
            credential_expires_at: None,
        }
    }

    #[test]
    fn the_designs_table_one_cell_at_a_time() {
        use Found::*;
        let cc = AgentProgram::ClaudeCode;
        let none = ExpectedSource::Is(KeySource::None);
        assert_eq!(
            found_of(
                &signal(Some(KeySource::None), None, TurnEnded::Completed),
                none,
                cc
            ),
            Assigned
        );
        assert_eq!(
            found_of(
                &signal(Some(KeySource::ApiKeyHelper), None, TurnEnded::Completed),
                none,
                cc
            ),
            Other(KeySource::ApiKeyHelper)
        );
        // A version that prints no apiKeySource.
        assert_eq!(
            found_of(&signal(None, None, TurnEnded::Completed), none, cc),
            Nothing
        );
        assert_eq!(
            found_of(
                &signal(Some(KeySource::AnthropicApiKey), None, TurnEnded::Completed),
                ExpectedSource::Any,
                cc
            ),
            Assigned
        );
        assert_eq!(
            found_of(
                &signal(
                    Some(KeySource::ApiKeyHelper),
                    Some(TurnRefusal::Refused),
                    TurnEnded::Failed { status_key: true }
                ),
                none,
                cc
            ),
            Refused(TurnRefusal::Refused)
        );
        assert_eq!(
            found_of(
                &signal(None, None, TurnEnded::Failed { status_key: true }),
                none,
                cc
            ),
            NotSignIn
        );
        assert_eq!(
            found_of(
                &signal(None, None, TurnEnded::Failed { status_key: false }),
                none,
                cc
            ),
            Nothing
        );
        assert_eq!(
            found_of(
                &signal(None, None, TurnEnded::Completed),
                ExpectedSource::Any,
                AgentProgram::Codex
            ),
            Ran
        );
        assert_eq!(
            found_of(
                &signal(None, None, TurnEnded::Failed { status_key: false }),
                ExpectedSource::Any,
                AgentProgram::Agy
            ),
            Nothing
        );
    }

    #[test]
    fn a_failed_turn_that_used_another_source_still_found_it_and_agy_and_codex_never_name_one() {
        use Found::*;
        let cc = AgentProgram::ClaudeCode;
        let none = ExpectedSource::Is(KeySource::None);
        let failed = TurnEnded::Failed { status_key: true };
        assert_eq!(
            found_of(
                &signal(Some(KeySource::LoginManagedKey), None, failed),
                none,
                cc
            ),
            Other(KeySource::LoginManagedKey)
        );
        // Expecting the daemon's own API key and reading `none` is another
        // source too.
        assert_eq!(
            found_of(
                &signal(Some(KeySource::None), None, TurnEnded::Completed),
                ExpectedSource::Is(KeySource::AnthropicApiKey),
                cc
            ),
            Other(KeySource::None)
        );
        // A refusal is read for every program; a source never is for agy and
        // Codex, and neither is the status key.
        let refused = signal(None, Some(TurnRefusal::Organization), failed);
        assert_eq!(
            found_of(&refused, ExpectedSource::Any, AgentProgram::Codex),
            Refused(TurnRefusal::Organization)
        );
        assert_eq!(
            found_of(
                &signal(Some(KeySource::ApiKeyHelper), None, TurnEnded::Completed),
                ExpectedSource::Any,
                AgentProgram::Agy
            ),
            Ran
        );
        assert_eq!(
            found_of(
                &signal(None, None, failed),
                ExpectedSource::Any,
                AgentProgram::Agy
            ),
            Nothing
        );
    }

    #[test]
    fn what_the_assignment_expects_follows_the_designs_table_for_the_auth_method() {
        let none = ExpectedSource::Is(KeySource::None);
        let key = ExpectedSource::Is(KeySource::AnthropicApiKey);
        let case = |names: &[&str], own: bool| expected_source(names.iter().copied(), own);
        // The daemon's own folder, or only the folder variable: a login.
        assert_eq!(case(&[], true), none);
        assert_eq!(case(&["CLAUDE_CONFIG_DIR"], false), none);
        // Whatever else is in effect beside the daemon's own folder.
        assert_eq!(case(&["ANTHROPIC_API_KEY"], true), none);
        assert_eq!(case(&["CLAUDE_CODE_OAUTH_TOKEN"], false), none);
        assert_eq!(case(&["ANTHROPIC_API_KEY"], false), key);
        // A provider switch outranks every token.
        assert_eq!(
            case(&["CLAUDE_CODE_USE_BEDROCK", "ANTHROPIC_API_KEY"], false),
            none
        );
        // Nothing in effect, a token that says nothing of its source, a
        // credential Claude Code resolves itself, other names: any.
        assert_eq!(case(&[], false), ExpectedSource::Any);
        assert_eq!(case(&["ANTHROPIC_AUTH_TOKEN"], false), ExpectedSource::Any);
        assert_eq!(case(&["ANTHROPIC_PROFILE"], false), ExpectedSource::Any);
        assert_eq!(case(&["ANTHROPIC_BASE_URL"], false), ExpectedSource::Any);
    }

    #[test]
    fn the_sentence_for_another_source_names_it_in_the_designs_words() {
        let said = other_source_sentence;
        assert_eq!(
            said(KeySource::AnthropicApiKey).as_deref(),
            Some("The agents' last turn used an API key (ANTHROPIC_API_KEY), not the sign-in assigned to them.")
        );
        assert_eq!(
            said(KeySource::ApiKeyHelper).as_deref(),
            Some("The agents' last turn used an API key from apiKeyHelper, not the sign-in assigned to them.")
        );
        assert_eq!(
            said(KeySource::LoginManagedKey).as_deref(),
            Some("The agents' last turn used an API key saved by a Console login, not the sign-in assigned to them.")
        );
        assert_eq!(said(KeySource::None), None);
    }

    fn held(reason: HoldReason, digest: Option<&str>) -> HoldRecord {
        HoldRecord {
            reason,
            since: Utc.with_ymd_and_hms(2026, 12, 6, 10, 0, 0).unwrap(),
            until: None,
            backoff_mins: 15,
            probing: false,
            under: digest.map(|digest| under(Origin::Turn, digest)),
        }
    }

    #[test]
    fn a_turns_hold_is_the_categorys_reason_and_never_downgrades_or_overrides_e1s_own() {
        let (d1, d2) = ("a".repeat(64), "b".repeat(64));
        let refuse = |category| Found::Refused(category);
        let ask = |found, current: Option<&HoldRecord>, digest: &str| {
            hold_for(found, current, digest, SignInChoice::Secrets, true)
        };
        // Nothing held: the category's reason.
        for (category, reason) in [
            (TurnRefusal::Refused, HoldReason::Refused),
            (TurnRefusal::AccountOnHold, HoldReason::AccountOnHold),
            (TurnRefusal::Organization, HoldReason::Organization),
        ] {
            assert_eq!(ask(refuse(category), None, &d1), Some(reason));
        }
        assert_eq!(
            ask(Found::Other(KeySource::ApiKeyHelper), None, &d1),
            Some(HoldReason::OtherSignIn)
        );
        // E1's refusal (no digest) is made the more specific reason.
        let e1 = held(HoldReason::Refused, None);
        assert_eq!(
            ask(refuse(TurnRefusal::AccountOnHold), Some(&e1), &d1),
            Some(HoldReason::AccountOnHold)
        );
        // E1's limit and failing runs stand.
        for reason in [HoldReason::Limit, HoldReason::Failing] {
            let current = held(reason, None);
            assert_eq!(ask(refuse(TurnRefusal::Refused), Some(&current), &d1), None);
            assert_eq!(
                ask(Found::Other(KeySource::ApiKeyHelper), Some(&current), &d1),
                None
            );
        }
        // A plain refusal does not downgrade the more specific reason of the
        // same assignment; another assignment's is replaced.
        for reason in [HoldReason::AccountOnHold, HoldReason::Organization] {
            let current = held(reason, Some(&d1));
            assert_eq!(ask(refuse(TurnRefusal::Refused), Some(&current), &d1), None);
            assert_eq!(
                ask(refuse(TurnRefusal::Refused), Some(&current), &d2),
                Some(HoldReason::Refused)
            );
        }
        // The same reason again is the caller's no-op, not a downgrade.
        let account = held(HoldReason::AccountOnHold, Some(&d1));
        assert_eq!(
            ask(refuse(TurnRefusal::AccountOnHold), Some(&account), &d1),
            Some(HoldReason::AccountOnHold)
        );
        // Another source is a different finding, not a plainer refusal: it
        // replaces a standing account on hold of the same assignment.
        assert_eq!(
            ask(Found::Other(KeySource::ApiKeyHelper), Some(&account), &d1),
            Some(HoldReason::OtherSignIn)
        );
        // A word this build does not know is replaced by a known one.
        let newer = held(HoldReason::Unrecognised, None);
        assert_eq!(
            ask(refuse(TurnRefusal::Refused), Some(&newer), &d1),
            Some(HoldReason::Refused)
        );
        // Findings that hold nothing.
        for found in [
            Found::Assigned,
            Found::Ran,
            Found::NotSignIn,
            Found::Nothing,
        ] {
            assert_eq!(ask(found, None, &d1), None, "{found:?}");
        }
    }

    #[test]
    fn a_signed_out_hold_of_the_same_assignment_stands_against_a_plain_refusal() {
        let (d1, d2) = ("a".repeat(64), "b".repeat(64));
        let ask = |found, current: &HoldRecord, digest: &str| {
            hold_for(found, Some(current), digest, SignInChoice::OwnFolder, true)
        };
        // The check made it (a sign-out ends in one) and a turn that ends
        // refused afterwards says less than it does.
        let mut signed_out = held(HoldReason::SignedOut, Some(&d1));
        signed_out.under = Some(under(Origin::Check, &d1));
        let plain = Found::Refused(TurnRefusal::Refused);
        assert_eq!(ask(plain, &signed_out, &d1), None);
        // Another assignment's is replaced, as for an account on hold.
        assert_eq!(ask(plain, &signed_out, &d2), Some(HoldReason::Refused));
        // A refusal that says more still replaces it.
        let account = Found::Refused(TurnRefusal::AccountOnHold);
        assert_eq!(
            ask(account, &signed_out, &d1),
            Some(HoldReason::AccountOnHold)
        );
    }

    #[test]
    fn another_key_under_the_daemons_own_folder_holds_only_while_its_switch_is_on() {
        let digest = "c".repeat(64);
        let other = Found::Other(KeySource::AnthropicApiKey);
        let ask = |choice, switch| hold_for(other, None, &digest, choice, switch);
        assert_eq!(
            ask(SignInChoice::OwnFolder, true),
            Some(HoldReason::OtherSignIn)
        );
        assert_eq!(ask(SignInChoice::OwnFolder, false), None);
        // The switch is about the own folder only.
        assert_eq!(
            ask(SignInChoice::Secrets, false),
            Some(HoldReason::OtherSignIn)
        );
        assert_eq!(
            ask(SignInChoice::Machine, false),
            Some(HoldReason::OtherSignIn)
        );
        // A refusal is never switched off.
        assert_eq!(
            hold_for(
                Found::Refused(TurnRefusal::Refused),
                None,
                &digest,
                SignInChoice::OwnFolder,
                false
            ),
            Some(HoldReason::Refused)
        );
    }
}
