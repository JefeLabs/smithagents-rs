//! What the sign-ins' rows, the card's button and the held lines say, from
//! the daemon's sign-ins overview: every state's word and tone, how long ago
//! a row was checked, each assignment's line and each last turn's, when a
//! token or a login ends, which buttons a row has and the held line of a
//! program. Every text of the daemon is shown cleaned and cut.

// The sign-ins fixture alone, not the whole shared tree (gpui, the daemon's
// helpers): this binary tests pure view models and stays light.
#[path = "common/sign_ins.rs"]
#[allow(dead_code)]
mod sign_ins_fixture;

use std::collections::BTreeMap;

use chrono::{DateTime, FixedOffset, TimeDelta, Utc};
use sign_ins_fixture::{claude_row, held, now, overview, sign_ins_overview};
use smithagents_app::link::AssignStep;
use smithagents_app::secrets_vm::{StateTone, CHECKING_LABEL, CHECK_NOW_LABEL};
use smithagents_app::sign_ins_vm::*;
use smithagents_core::agent::AgentProgram;
use smithagents_core::secrets::PointerInput;
use smithagents_core::sign_ins::{
    Account, AgentsSignIn, EndsBy, HowToSignIn, HowToSignOut, LastTurn, SignIn, SignInChoice,
    SignInHoldReason, SignInKind, SignInState, SignInsOverview, TurnFound,
};

fn zone() -> FixedOffset {
    FixedOffset::east_opt(0).unwrap_or_else(|| panic!("no zone"))
}

fn at(text: &str) -> DateTime<Utc> {
    text.parse()
        .unwrap_or_else(|e| panic!("{text} is not a time: {e}"))
}

fn agents(choice: SignInChoice, variables: &[&str]) -> AgentsSignIn {
    match claude_row(choice, variables).agents {
        Some(agents) => agents,
        None => panic!("the fixture's agents row has no agents"),
    }
}

fn overview_of(rows: Vec<SignIn>) -> SignInsOverview {
    SignInsOverview {
        sign_ins: rows,
        ..overview(15)
    }
}

/// A plugin row in `state`, with no message and no way to sign in or out.
fn plugin_row(name: &str, state: SignInState) -> SignIn {
    SignIn {
        id: format!("plugin:{name}"),
        kind: SignInKind::Plugin,
        program: None,
        plugin_id: Some(name.into()),
        name: name.into(),
        state,
        checking: false,
        message: None,
        checked_at: None,
        sign_in: None,
        sign_out: None,
        agents: None,
    }
}

/// `row`'s agents, changed by `change`.
fn with_agents(mut row: SignIn, change: impl FnOnce(&mut AgentsSignIn)) -> SignIn {
    match row.agents.as_mut() {
        Some(agents) => change(agents),
        None => panic!("the row has no agents"),
    }
    row
}

fn agents_program_row(program: AgentProgram, choice: SignInChoice, variables: &[&str]) -> SignIn {
    let mut row = claude_row(choice, variables);
    row.id = format!("agents:{}", program.adapter());
    row.program = Some(program);
    row.name = program.name().into();
    row
}

#[test]
fn the_texts_are_the_designs() {
    for (text, design) in [
        (SIGN_INS_TITLE, "Sign-ins"),
        (
            SIGN_IN_CHECK_GOES_ON_TEXT,
            "The daemon is still working on it: the row changes when it is done.",
        ),
        (
            SIGN_INS_NOT_SAID_TEXT,
            "The daemon has not said what it is signed in to yet.",
        ),
        (CHECK_ALL_LABEL, "Check all"),
        (SETTINGS_LABEL, "Settings…"),
        (SIGN_IN_LABEL, "Sign in"),
        (SIGN_OUT_LABEL, "Sign out"),
        (TRY_AGAIN_LABEL, "Try again"),
        (ASSIGN_LABEL, "Assign…"),
        (CHANGE_LABEL, "Change…"),
        (RENEW_LABEL, "Renew…"),
        (KEEP_IT_LABEL, "Keep it"),
        (COPY_LABEL, "Copy"),
        (
            AGY_FAQ_TEXT,
            "Google's Antigravity FAQ says that running agy inside another application is not \
             supported on consumer plans. A Gemini API key (GEMINI_API_KEY in Secrets) keeps \
             within it.",
        ),
    ] {
        assert_eq!(text, design);
    }
    assert_eq!(CHECK_NOW_LABEL, "Check now");
}

#[test]
fn each_state_has_its_word_and_tone_and_checking_reads_in_its_place() {
    use SignInState::*;
    let cases = [
        (SignedIn, "Signed in", StateTone::Ok),
        (SignedOut, "Signed out", StateTone::Warn),
        (Refused, "Refused", StateTone::Error),
        (OtherSignIn, "Another sign-in", StateTone::Error),
        (Unknown, "Cannot tell", StateTone::Neutral),
        (Unchecked, "Not checked", StateTone::Neutral),
    ];
    for (state, word, tone) in cases {
        assert_eq!(
            (state_word(state, false), state_tone(state, false)),
            (word, tone)
        );
        assert_eq!(
            (state_word(state, true), state_tone(state, true)),
            (CHECKING_LABEL, StateTone::Neutral)
        );
        assert_eq!(CHECKING_LABEL, "Checking…");
    }
}

#[test]
fn the_time_says_how_long_ago_it_was_checked() {
    let ago = |s: i64| checked_text(Some(now() - TimeDelta::seconds(s)), now());
    assert_eq!(ago(12), "checked 12 s ago");
    assert_eq!(ago(4 * 60), "checked 4 min ago");
    assert_eq!(ago(3 * 3600), "checked 3 h ago");
    assert_eq!(ago(86_400), "checked 1 day ago");
    assert_eq!(ago(2 * 86_400), "checked 2 days ago");
    assert_eq!(ago(-5), "checked 0 s ago");
    assert_eq!(checked_text(None, now()), "never checked");
}

#[test]
fn the_card_counts_what_is_signed_out() {
    let button = |overview: &SignInsOverview, app: &[SignIn]| {
        card_button(Some(overview), app, true)
            .unwrap_or_else(|| panic!("a connected card with an overview has a button"))
    };
    let shown = |b: CardButtonVm| (b.text, b.tone, b.a11y_label);

    // GitHub is signed out.
    let one = sign_ins_overview();
    assert_eq!(
        shown(button(&one, &[])),
        (
            "1 signed out".into(),
            StateTone::Warn,
            "Sign-ins: 1 signed out".into()
        )
    );
    assert_eq!(signed_out_count(&one, &[]), 1);

    // GitHub refused and a Claude Code row on another sign-in.
    let mut two = sign_ins_overview();
    two.sign_ins[2].state = SignInState::Refused;
    two.sign_ins[0].state = SignInState::OtherSignIn;
    assert_eq!(
        shown(button(&two, &[])),
        (
            "2 signed out".into(),
            StateTone::Warn,
            "Sign-ins: 2 signed out".into()
        )
    );

    // Every row signed in.
    let mut all = sign_ins_overview();
    all.sign_ins[2].state = SignInState::SignedIn;
    assert_eq!(
        shown(button(&all, &[])),
        (
            "Signed in".into(),
            StateTone::Neutral,
            "Sign-ins: all signed in".into()
        )
    );

    // One that cannot tell, none signed out.
    let mut unknown = sign_ins_overview();
    unknown.sign_ins[2].state = SignInState::Unknown;
    assert_eq!(
        shown(button(&unknown, &[])),
        ("Sign-ins".into(), StateTone::Neutral, "Sign-ins".into())
    );

    // No row.
    assert_eq!(
        shown(button(&overview(15), &[])),
        ("Sign-ins".into(), StateTone::Neutral, "Sign-ins".into())
    );

    // Not connected, or no overview.
    assert_eq!(card_button(Some(&one), &[], false), None);
    assert_eq!(card_button(None, &[], true), None);

    // An app row counts too.
    let app = [plugin_row("coder", SignInState::SignedOut)];
    assert_eq!(button(&one, &app).text, "2 signed out");
    assert_eq!(signed_out_count(&one, &app), 2);
}

#[test]
fn an_agents_row_reads_its_name_account_assignment_and_last_turn() {
    let vm = sign_ins_vm(&sign_ins_overview(), &[], now(), &zone());
    let row = &vm.agents[0];
    assert_eq!(row.id, "agents:claude_code");
    assert_eq!(row.program, Some(AgentProgram::ClaudeCode));
    assert_eq!(row.name, "Claude Code · Max (personal)");
    assert_eq!(
        row.account.as_deref(),
        Some("Account: owner@example.com · Example Org · max")
    );
    assert_eq!(
        row.assignment.as_deref(),
        Some("Assigned: this runtime's own Claude Code folder")
    );
    assert_eq!(row.time, "checked 4 min ago");
    assert_eq!((row.word, row.tone), ("Signed in", StateTone::Ok));
    assert_eq!(
        row.last_turn.as_deref(),
        Some("The last turn, Dec 7 at 9:50 AM, used the assigned sign-in.")
    );
    assert_eq!(
        (
            row.sign_in,
            row.sign_out,
            row.try_again,
            row.assign,
            row.renew
        ),
        (false, true, false, Some(AssignButton::Change), false)
    );
    assert_eq!(
        vm.others
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        ["Fake Vault", "GitHub"]
    );
    assert!(vm.others[1].sign_in, "signed out with a way to sign in");
    assert!(!vm.others[0].sign_in);
    assert_eq!(vm.others[1].assign, None);
    assert_eq!(
        vm.others[1].message.as_deref(),
        Some("GitHub CLI is not signed in.")
    );

    // An account with only an email; with none.
    assert_eq!(
        account_line(&Account {
            email: Some("owner@example.com".into()),
            organization: None,
            subscription: None,
        })
        .as_deref(),
        Some("Account: owner@example.com")
    );
    assert_eq!(
        account_line(&Account {
            email: None,
            organization: None,
            subscription: None,
        }),
        None
    );
    assert_eq!(
        account_line(&Account {
            email: Some("  ".into()),
            organization: Some("Example Org".into()),
            subscription: None,
        })
        .as_deref(),
        Some("Account: Example Org")
    );
}

#[test]
fn a_row_without_a_label_has_its_own_name_and_a_label_is_cleaned() {
    let mut row = claude_row(SignInChoice::Machine, &[]);
    let vm = sign_ins_vm(&overview_of(vec![row.clone()]), &[], now(), &zone());
    assert_eq!(vm.agents[0].name, "Claude Code");
    row = with_agents(row, |a| a.label = Some("Max\n(work)\u{202e}".into()));
    let vm = sign_ins_vm(&overview_of(vec![row]), &[], now(), &zone());
    assert_eq!(vm.agents[0].name, "Claude Code · Max (work)");
}

#[test]
fn every_assignment_has_its_line() {
    let line = |program, choice, vars: &[&str]| assignment_line(program, &agents(choice, vars));
    use AgentProgram::*;
    use SignInChoice::*;
    assert_eq!(
        line(ClaudeCode, Secrets, &["CLAUDE_CODE_OAUTH_TOKEN"]),
        "Assigned: a token in Secrets (CLAUDE_CODE_OAUTH_TOKEN)"
    );
    assert_eq!(
        line(Codex, Secrets, &["CODEX_API_KEY"]),
        "Assigned: an OpenAI API key in Secrets (CODEX_API_KEY)"
    );
    assert_eq!(
        line(Agy, Secrets, &["GEMINI_API_KEY"]),
        "Assigned: a Gemini API key in Secrets (GEMINI_API_KEY)"
    );
    assert_eq!(
        line(ClaudeCode, Secrets, &["CLAUDE_CONFIG_DIR"]),
        "Assigned: a configuration folder in Secrets (CLAUDE_CONFIG_DIR)"
    );
    assert_eq!(
        line(ClaudeCode, Secrets, &["ANTHROPIC_API_KEY"]),
        "Assigned: an API key in Secrets (ANTHROPIC_API_KEY)"
    );
    assert_eq!(
        line(ClaudeCode, Secrets, &["SOME_OTHER_VARIABLE"]),
        "Assigned: sign-in variables in Secrets (SOME_OTHER_VARIABLE)"
    );
    assert_eq!(
        line(
            ClaudeCode,
            Secrets,
            &["CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_API_KEY"]
        ),
        "Assigned: sign-in variables in Secrets (ANTHROPIC_API_KEY, CLAUDE_CODE_OAUTH_TOKEN)"
    );
    assert_eq!(
        line(ClaudeCode, Secrets, &[]),
        "Assigned, but gone from Secrets"
    );
    assert_eq!(
        line(ClaudeCode, Machine, &[]),
        "Not assigned: the machine's own sign-in"
    );
    assert_eq!(
        line(ClaudeCode, Machine, &["CLAUDE_CODE_OAUTH_TOKEN"]),
        "In Secrets (CLAUDE_CODE_OAUTH_TOKEN), not kept: if it is removed there, Claude Code uses \
         the machine's own sign-in."
    );
    assert_eq!(
        line(Codex, OwnFolder, &[]),
        "Assigned: this runtime's own Codex folder"
    );

    // The buttons: Keep it for a machine choice with a variable, Assign… for
    // a machine choice, Change… for the others.
    let buttons = |choice, vars: &[&str]| {
        let vm = sign_ins_vm(
            &overview_of(vec![claude_row(choice, vars)]),
            &[],
            now(),
            &zone(),
        );
        (vm.agents[0].keep_it, vm.agents[0].assign)
    };
    assert_eq!(
        buttons(Machine, &["CLAUDE_CODE_OAUTH_TOKEN"]),
        (true, Some(AssignButton::Assign))
    );
    assert_eq!(buttons(Machine, &[]), (false, Some(AssignButton::Assign)));
    assert_eq!(buttons(OwnFolder, &[]), (false, Some(AssignButton::Change)));
    assert_eq!(
        buttons(Secrets, &["CLAUDE_CODE_OAUTH_TOKEN"]),
        (false, Some(AssignButton::Change))
    );
}

#[test]
fn every_last_turn_has_its_line() {
    let turn = |program, choice, vars: &[&str], found| {
        let mut agents = agents(choice, vars);
        agents.last_turn = Some(LastTurn {
            at: now() - TimeDelta::minutes(10),
            found,
        });
        last_turn_line(program, &agents, now(), &zone())
    };
    use AgentProgram::*;
    use SignInChoice::*;
    use TurnFound::*;
    assert_eq!(
        turn(ClaudeCode, OwnFolder, &[], Assigned).as_deref(),
        Some("The last turn, Dec 7 at 9:50 AM, used the assigned sign-in.")
    );
    assert_eq!(
        turn(ClaudeCode, Secrets, &["CLAUDE_CODE_OAUTH_TOKEN"], Assigned).as_deref(),
        Some("The last turn, Dec 7 at 9:50 AM, used the assigned sign-in.")
    );
    assert_eq!(
        turn(ClaudeCode, Machine, &[], Assigned).as_deref(),
        Some("The last turn, Dec 7 at 9:50 AM, signed in.")
    );
    assert_eq!(
        turn(Agy, Machine, &[], Ran).as_deref(),
        Some(
            "The last turn, Dec 7 at 9:50 AM, ran, so agy is signed in. It does not say with \
             which account."
        )
    );
    assert_eq!(turn(ClaudeCode, OwnFolder, &[], Other), None);
    assert_eq!(turn(ClaudeCode, OwnFolder, &[], Refused), None);
    assert_eq!(
        turn(ClaudeCode, OwnFolder, &[], NotSignIn).as_deref(),
        Some(
            "The last turn, Dec 7 at 9:50 AM, failed for another reason than the sign-in. Its \
             chat shows Claude Code's message."
        )
    );
    assert_eq!(
        turn(Codex, OwnFolder, &[], NotSignIn).as_deref(),
        Some(
            "The last turn, Dec 7 at 9:50 AM, failed for another reason than the sign-in. Its \
             chat shows Codex's message."
        )
    );
    assert_eq!(
        turn(Codex, OwnFolder, &[], Nothing).as_deref(),
        Some(
            "The last turn, Dec 7 at 9:50 AM, did not say which sign-in it used or why it \
             failed, so the daemon cannot tell whether it used the assigned one. This version \
             of Codex may not print it."
        )
    );
    assert_eq!(
        last_turn_line(ClaudeCode, &agents(OwnFolder, &[]), now(), &zone()),
        None
    );
}

#[test]
fn a_token_and_a_login_say_when_they_end() {
    let token = |now: &str| {
        let mut agents = agents(SignInChoice::Secrets, &["CLAUDE_CODE_OAUTH_TOKEN"]);
        agents.assigned_on = "2026-11-29".parse().ok();
        agents.ends_at = Some(at("2027-11-29T00:00:00Z"));
        agents.ends_by = Some(EndsBy::TokenYear);
        ends_line(&agents, at(now), &zone())
    };
    assert_eq!(
        token("2026-12-07T10:00:00Z").as_deref(),
        Some("Token made on 29 Nov 2026; it ends about 29 Nov 2027.")
    );
    assert_eq!(
        token("2027-11-10T10:00:00Z").as_deref(),
        Some("The token ends about 29 Nov 2027. Renew it before then.")
    );
    assert_eq!(
        token("2027-12-01T10:00:00Z").as_deref(),
        Some("The token was made over a year ago and has likely ended. Renew it.")
    );

    // A token whose day is not known.
    let unknown = agents(SignInChoice::Secrets, &["CLAUDE_CODE_OAUTH_TOKEN"]);
    assert_eq!(
        ends_line(&unknown, now(), &zone()).as_deref(),
        Some("When the token was made is not known. Renew… lets you say.")
    );

    // A login.
    let login = |ends: &str| {
        let mut agents = agents(SignInChoice::OwnFolder, &[]);
        agents.ends_at = Some(at(ends));
        agents.ends_by = Some(EndsBy::Login);
        ends_line(&agents, now(), &zone())
    };
    assert_eq!(
        login("2026-12-20T10:00:00Z").as_deref(),
        Some("The login ends by 20 Dec 2026, perhaps up to three days earlier.")
    );
    assert_eq!(
        login("2026-12-15T10:00:00Z").as_deref(),
        Some(
            "The login ends by 15 Dec 2026, perhaps up to three days earlier. Sign in again \
             before then."
        )
    );

    // Neither, as for agy and Codex.
    assert_eq!(
        ends_line(&agents(SignInChoice::OwnFolder, &[]), now(), &zone()),
        None
    );
    assert_eq!(
        ends_line(
            &agents(SignInChoice::Secrets, &["CODEX_API_KEY"]),
            now(),
            &zone()
        ),
        None
    );

    // Renew… is offered for Claude Code's token alone.
    let renew = |program, choice, vars: &[&str]| {
        let vm = sign_ins_vm(
            &overview_of(vec![agents_program_row(program, choice, vars)]),
            &[],
            now(),
            &zone(),
        );
        vm.agents[0].renew
    };
    use AgentProgram::*;
    use SignInChoice::*;
    assert!(renew(ClaudeCode, Secrets, &["CLAUDE_CODE_OAUTH_TOKEN"]));
    assert!(!renew(ClaudeCode, Secrets, &["ANTHROPIC_API_KEY"]));
    assert!(!renew(ClaudeCode, Machine, &["CLAUDE_CODE_OAUTH_TOKEN"]));
    assert!(!renew(Codex, Secrets, &["CODEX_API_KEY"]));
}

#[test]
fn a_held_program_says_so_and_try_again_is_offered_only_where_it_lifts() {
    use SignInHoldReason::*;
    for reason in [Refused, AccountOnHold, Organization] {
        assert!(try_again_offered(reason));
    }
    for reason in [SignedOut, OtherSignIn, Gone, Limit, Failing, Unrecognised] {
        assert!(!try_again_offered(reason));
    }
    let token = ["CLAUDE_CODE_OAUTH_TOKEN"];
    let held_with = |reason| {
        overview_of(vec![held(
            claude_row(SignInChoice::Secrets, &token),
            reason,
        )])
    };
    let vm = sign_ins_vm(&held_with(SignedOut), &[], now(), &zone());
    assert_eq!(
        vm.held,
        [HeldLineVm {
            program: AgentProgram::ClaudeCode,
            text: "Claude Code's agents wait until its sign-in is fixed.".into(),
        }]
    );
    assert!(!vm.agents[0].try_again);
    assert_eq!(
        sign_in_hold(&held_with(SignedOut), AgentProgram::ClaudeCode),
        Some(SignedOut)
    );

    // A limit or a failing hold is not a sign-in's.
    for reason in [Limit, Failing, Unrecognised] {
        let overview = held_with(reason);
        let vm = sign_ins_vm(&overview, &[], now(), &zone());
        assert!(vm.held.is_empty(), "{reason:?}");
        assert!(!vm.agents[0].try_again);
        assert_eq!(sign_in_hold(&overview, AgentProgram::ClaudeCode), None);
    }

    // A hold Try again lifts. One the program hold set alone arrives the
    // same way: the wire has no `under`.
    for reason in [Refused, AccountOnHold, Organization] {
        let vm = sign_ins_vm(&held_with(reason), &[], now(), &zone());
        assert_eq!(vm.held.len(), 1, "{reason:?}");
        assert!(vm.agents[0].try_again, "{reason:?}");
    }
    for reason in [OtherSignIn, Gone] {
        let vm = sign_ins_vm(&held_with(reason), &[], now(), &zone());
        assert_eq!(vm.held.len(), 1, "{reason:?}");
        assert!(!vm.agents[0].try_again, "{reason:?}");
    }

    // The program is the held one's, not another's.
    assert_eq!(sign_in_hold(&held_with(Refused), AgentProgram::Codex), None);
    assert_eq!(
        held_line(AgentProgram::Codex),
        "Codex's agents wait until its sign-in is fixed."
    );
    assert_eq!(
        probing_text(AgentProgram::Codex),
        "Codex is being tried again with one intent."
    );
}

#[test]
fn the_programs_that_keep_a_variable_are_the_kept_ones() {
    let overview = overview_of(vec![
        claude_row(SignInChoice::Secrets, &["CLAUDE_CODE_OAUTH_TOKEN"]),
        agents_program_row(
            AgentProgram::Agy,
            SignInChoice::Machine,
            &["GEMINI_API_KEY"],
        ),
        agents_program_row(
            AgentProgram::Codex,
            SignInChoice::Secrets,
            &["CODEX_API_KEY"],
        ),
    ]);
    assert_eq!(
        kept_programs(&overview),
        [AgentProgram::ClaudeCode, AgentProgram::Codex]
    );
    assert_eq!(kept_programs(&sign_ins_overview()), []);
}

#[test]
fn agys_row_carries_the_faq_sentence_and_a_row_of_a_daemon_says_what_it_says() {
    let mut agy = agents_program_row(AgentProgram::Agy, SignInChoice::Machine, &[]);
    agy.message = Some("This daemon cannot run agy yet.".into());
    agy.state = SignInState::Unknown;
    let vm = sign_ins_vm(&overview_of(vec![agy]), &[], now(), &zone());
    let row = &vm.agents[0];
    assert!(row.agy_faq);
    assert_eq!(
        row.message.as_deref(),
        Some("This daemon cannot run agy yet.")
    );
    assert_eq!(row.assign, Some(AssignButton::Assign));
    assert!(!vm.agents[0].renew);
    let claude = sign_ins_vm(&sign_ins_overview(), &[], now(), &zone());
    assert!(!claude.agents[0].agy_faq);

    // A message with a line break and 2000 characters: one line, cut.
    let mut long = plugin_row("long", SignInState::Unknown);
    long.message = Some(format!("first\nsecond {}", "x".repeat(2000)));
    let vm = sign_ins_vm(&overview_of(vec![long]), &[], now(), &zone());
    let shown = vm.others[0]
        .message
        .as_deref()
        .unwrap_or_else(|| panic!("no message"));
    assert!(!shown.contains('\n'));
    assert!(shown.starts_with("first second x"));
    assert_eq!(shown.chars().count(), 1024);
    assert!(shown.ends_with('…'));

    // A daemon's row of kind App is dropped; an app row passed in is the
    // last of the others.
    let mut app = plugin_row("sneaky", SignInState::SignedOut);
    app.kind = SignInKind::App;
    let own = plugin_row("coder", SignInState::SignedIn);
    let vm = sign_ins_vm(
        &overview_of(vec![
            app.clone(),
            plugin_row("github", SignInState::SignedIn),
        ]),
        std::slice::from_ref(&own),
        now(),
        &zone(),
    );
    assert_eq!(
        vm.others
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        ["github", "coder"]
    );
    assert_eq!(
        signed_out_count(&overview_of(vec![app]), &[]),
        0,
        "a daemon's app row counts for nothing"
    );

    // How to sign in: a token or a pointer is no button of the row's own.
    let mut with_token = plugin_row("service", SignInState::SignedOut);
    with_token.sign_in = Some(HowToSignIn::Secrets { help: None });
    let vm = sign_ins_vm(&overview_of(vec![with_token]), &[], now(), &zone());
    assert!(vm.others[0].sign_in);
}

#[test]
fn the_default_programs_label_is_the_cards() {
    assert_eq!(
        default_label(Some(&sign_ins_overview()), AgentProgram::ClaudeCode).as_deref(),
        Some("Max (personal)")
    );
    assert_eq!(
        default_label(Some(&sign_ins_overview()), AgentProgram::Codex),
        None
    );
    assert_eq!(default_label(None, AgentProgram::ClaudeCode), None);
    let blank = overview_of(vec![with_agents(
        claude_row(SignInChoice::Machine, &[]),
        |a| a.label = Some(" \n ".into()),
    )]);
    assert_eq!(default_label(Some(&blank), AgentProgram::ClaudeCode), None);
}

// Signing in and out, and the Assign form (Task 4).

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

fn env_of(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

fn ssh(destination: &str, port: Option<u16>) -> Where {
    Where::Ssh {
        destination: destination.to_owned(),
        port,
    }
}

fn strings(lines: &[&str]) -> Vec<String> {
    args(lines)
}

const HOME: &str = "/path/to/home/claude-config";

/// A program's row signed out, with `how` to sign in and `out` to sign out.
fn program_row(
    program: AgentProgram,
    choice: SignInChoice,
    variables: &[&str],
    how: Option<HowToSignIn>,
    out: Option<HowToSignOut>,
) -> SignIn {
    let mut row = agents_program_row(program, choice, variables);
    row.state = SignInState::SignedOut;
    row.sign_in = how;
    row.sign_out = out;
    row
}

fn run_in(label: &str, run: &[&str], env: &[(&str, &str)], help: Option<&str>) -> HowToSignIn {
    HowToSignIn::Run {
        label: label.into(),
        run: args(run),
        env: env_of(env),
        help: help.map(str::to_owned),
    }
}

fn out_of(
    label: &str,
    run: Option<&[&str]>,
    env: &[(&str, &str)],
    by_daemon: bool,
) -> HowToSignOut {
    HowToSignOut {
        label: label.into(),
        run: run.map(args),
        env: env_of(env),
        by_daemon,
        help: None,
    }
}

fn steps_vm(
    before: &[&str],
    where_line: Option<&str>,
    command: Option<&str>,
    after: &[&str],
    open_secrets: bool,
) -> SignInStepsVm {
    SignInStepsVm {
        before: strings(before),
        where_line: where_line.map(str::to_owned),
        command: command.map(str::to_owned),
        after: strings(after),
        open_secrets,
    }
}

// Review Focus 4
#[test]
fn a_command_is_quoted_for_a_posix_shell() {
    assert_eq!(shell_quoted("claude"), "claude");
    assert_eq!(
        shell_quoted("/path/to/home/claude-config"),
        "/path/to/home/claude-config"
    );
    assert_eq!(
        shell_quoted("cli_auth_credentials_store=file"),
        "cli_auth_credentials_store=file"
    );
    assert_eq!(
        shell_quoted("/path/to/my home/claude-config"),
        "'/path/to/my home/claude-config'"
    );
    assert_eq!(
        shell_quoted("/path/to/it's/claude-config"),
        r"'/path/to/it'\''s/claude-config'"
    );
    assert_eq!(shell_quoted("$HOME"), "'$HOME'");
    assert_eq!(shell_quoted(""), "''");
    let env = env_of(&[("CLAUDE_CONFIG_DIR", "/path/to/my home/claude-config")]);
    assert_eq!(
        command_line(&args(&["claude", "auth", "login"]), &env).as_deref(),
        Some("CLAUDE_CONFIG_DIR='/path/to/my home/claude-config' claude auth login")
    );
    // Name order, then the arguments.
    let env = env_of(&[("B_ONE", "2"), ("A_ONE", "1")]);
    assert_eq!(
        command_line(&args(&["run"]), &env).as_deref(),
        Some("A_ONE=1 B_ONE=2 run")
    );
}

// A name that is not a shell variable's would break the line a person copies:
// no line is given, and the steps keep their help.
#[test]
fn a_copied_line_is_never_broken_by_a_variables_name() {
    let here = Where::ThisComputer;
    for name in ["BAD NAME", "1ST", "A;B", "", "A=B", "NAME$"] {
        let env = env_of(&[(name, "x")]);
        assert_eq!(command_line(&args(&["run"]), &env), None, "{name:?}");
    }
    assert!(command_line(&args(&["run"]), &env_of(&[("_ok_1", "x")])).is_some());
    // One good name beside a bad one still gives no line.
    assert_eq!(
        command_line(
            &args(&["run"]),
            &env_of(&[("GOOD", "1"), ("BAD NAME", "x")])
        ),
        None
    );
    // A sign-in: the help stays, nothing is run.
    let how = run_in(
        "Example CLI",
        &["example", "login"],
        &[("BAD NAME", "x")],
        Some("Sign in at example.com first."),
    );
    let mut plugin = plugin_row("example", SignInState::SignedOut);
    plugin.sign_in = Some(how);
    assert_eq!(
        sign_in_steps(&plugin, &here),
        Some(steps_vm(
            &[],
            None,
            None,
            &["Sign in at example.com first.", THEN_CHECK],
            false
        ))
    );
    // A sign-out: the help alone, or nothing.
    let mut out = out_of(
        "Example CLI",
        Some(&["example", "logout"]),
        &[("BAD NAME", "x")],
        false,
    );
    plugin.sign_out = Some(out.clone());
    assert_eq!(sign_out_vm(&plugin, &here), None);
    out.help = Some("Sign out at example.com.".into());
    plugin.sign_out = Some(out);
    assert_eq!(
        sign_out_vm(&plugin, &here),
        Some(SignOutVm::Steps(steps_vm(
            &[],
            None,
            None,
            &["Sign out at example.com."],
            false
        )))
    );
}

// A sign-out with nothing to run and nothing to say offers no Sign out.
#[test]
fn a_sign_out_with_nothing_to_show_is_not_offered() {
    let here = Where::ThisComputer;
    let mut plugin = plugin_row("example", SignInState::SignedIn);
    plugin.sign_out = Some(out_of("Example CLI", None, &[], false));
    assert_eq!(sign_out_vm(&plugin, &here), None);
    plugin.sign_out = Some(HowToSignOut {
        help: Some("  ".into()),
        ..out_of("Example CLI", None, &[], false)
    });
    assert_eq!(sign_out_vm(&plugin, &here), None);
    plugin.sign_out = Some(HowToSignOut {
        help: Some("Sign out at example.com.".into()),
        ..out_of("Example CLI", None, &[], false)
    });
    assert_eq!(
        sign_out_vm(&plugin, &here),
        Some(SignOutVm::Steps(steps_vm(
            &[],
            None,
            None,
            &["Sign out at example.com."],
            false
        )))
    );
    // An agy row with no run and no help has its own rule: the sentence of
    // how agy signs out (a blank help changes nothing), not nothing.
    let agy_sentence = "To sign agy out, run agy there, then type /logout. That signs out agy for your whole user there, every runtime that uses its stored sign-in, and Antigravity's own app.";
    let agy_steps = Some(SignOutVm::Steps(steps_vm(
        &[],
        None,
        None,
        &[agy_sentence],
        false,
    )));
    let agy = program_row(
        AgentProgram::Agy,
        SignInChoice::Machine,
        &[],
        None,
        Some(out_of("agy", None, &[], false)),
    );
    assert_eq!(sign_out_vm(&agy, &here), agy_steps);
    let mut with_blank_help = agy.clone();
    with_blank_help.sign_out = Some(HowToSignOut {
        help: Some(String::new()),
        ..out_of("agy", None, &[], false)
    });
    assert_eq!(sign_out_vm(&with_blank_help, &here), agy_steps);
    // A row that is no agy's has no such rule.
    let mut other = plugin_row("example", SignInState::SignedIn);
    other.sign_out = Some(out_of("Example CLI", None, &[], false));
    assert_eq!(sign_out_vm(&other, &here), None);
}

// A row with no program is no agents' form: nothing is sent for Claude Code
// or any other program.
#[test]
fn a_row_with_no_program_has_no_form_and_sends_nothing() {
    let plugin = plugin_row("example", SignInState::SignedIn);
    assert_eq!(smithagents_app::sign_ins_vm::assign_start(&plugin), None);
    assert_eq!(
        smithagents_app::sign_ins_vm::assign_form(&plugin, AssignChoice::Machine),
        None
    );
    let ask = AssignWanted {
        choice: AssignChoice::OwnFolder,
        label: Some("Work".into()),
        made_on: None,
        pointer: None,
    };
    assert_eq!(assign_steps(&plugin, &ask), []);
    assert_eq!(keep_it_steps(&plugin, Some("Work".into()), None), []);
    assert_eq!(renew_steps(&plugin, "2026-12-07".into()), []);
}

#[test]
fn the_where_line_says_where_to_run_it() {
    assert_eq!(
        where_line(&Where::ThisComputer),
        "In a terminal on this computer, run:"
    );
    assert_eq!(
        where_line(&ssh("dev@build.example", None)),
        "In a terminal, run ssh dev@build.example, then:"
    );
    assert_eq!(
        where_line(&ssh("dev@build.example", Some(2222))),
        "In a terminal, run ssh -p 2222 dev@build.example, then:"
    );
}

#[test]
fn the_runtimes_place_gives_the_where() {
    use smithagents_app::workspaces::{Place, Runtime, RuntimeId, SshRuntime};
    use smithagents_client::remote::Destination;

    assert_eq!(where_of(None), Where::ThisComputer);
    let runtime = |place| Runtime {
        id: RuntimeId::random(),
        name: None,
        connect: true,
        place,
        isolation: None,
    };
    assert_eq!(
        where_of(Some(&runtime(Place::ThisComputer))),
        Where::ThisComputer
    );
    let mut far = SshRuntime::new(
        Destination::parse("dev@build.example").unwrap_or_else(|e| panic!("destination: {e:?}")),
    );
    assert_eq!(
        where_of(Some(&runtime(Place::Ssh(far.clone())))),
        ssh("dev@build.example", None)
    );
    far.port = Some(2222);
    assert_eq!(
        where_of(Some(&runtime(Place::Ssh(far)))),
        ssh("dev@build.example", Some(2222))
    );
}

const OWN_FOLDER_SIGN_IN: &str = "Sign in with the account of the subscription this runtime's agents should use. If no browser opens there, copy the address it shows into a browser here, and paste back the code it gives you.";
const THEN_CHECK: &str = "Then Check now.";
const KEEP_THE_TOKEN: &str = "Keep the token where the daemon can reach it and nobody else can: in your vault or password manager, or in a file only you can read on the daemon's machine. Never in secrets.toml itself.";
const KEEP_THE_KEY: &str = "Keep the key where the daemon can reach it and nobody else can: in your vault or password manager, or in a file only you can read on the daemon's machine. Never in secrets.toml itself.";

fn point_at(variable: &str) -> String {
    format!("Point {variable} at it: in Settings, Secrets for a variable or a provider, or by hand in secrets.toml under [agent_env] for a command.")
}

// Codex's own folder reads the same first sentence as Claude Code's: the
// agents' folder's.
#[test]
fn codexs_own_folder_has_the_agents_folder_sentence() {
    let codex_own = program_row(
        AgentProgram::Codex,
        SignInChoice::OwnFolder,
        &[],
        Some(run_in(
            "Codex",
            &["codex", "login"],
            &[("CODEX_HOME", "/path/to/home/codex-home")],
            None,
        )),
        None,
    );
    assert_eq!(
        sign_in_steps(&codex_own, &Where::ThisComputer),
        Some(steps_vm(
            &[OWN_FOLDER_SIGN_IN],
            Some("In a terminal on this computer, run:"),
            Some("CODEX_HOME=/path/to/home/codex-home codex login"),
            &[THEN_CHECK],
            false
        ))
    );
    // An agy row has no own folder: it gets agy's sentence, never the
    // agents' folder's. The machine's own sign-in of Claude Code, with no
    // `CLAUDE_CONFIG_DIR` in its command, gets none either.
    let agy = program_row(
        AgentProgram::Agy,
        SignInChoice::Machine,
        &[],
        Some(run_in("agy", &["agy"], &[], None)),
        None,
    );
    let before = sign_in_steps(&agy, &Where::ThisComputer).map(|vm| vm.before);
    assert_eq!(before.as_deref().map(<[String]>::len), Some(1));
    assert!(!before
        .iter()
        .flatten()
        .any(|sentence| sentence == OWN_FOLDER_SIGN_IN));
    let machine = program_row(
        AgentProgram::ClaudeCode,
        SignInChoice::Machine,
        &[],
        Some(run_in(
            "Claude Code",
            &["claude", "auth", "login"],
            &[],
            None,
        )),
        None,
    );
    assert_eq!(
        sign_in_steps(&machine, &Where::ThisComputer).map(|vm| vm.before),
        Some(Vec::new())
    );
}

#[test]
fn each_how_has_its_steps() {
    use AgentProgram::*;
    let here = Where::ThisComputer;
    let claude = |choice, how| program_row(ClaudeCode, choice, &[], Some(how), None);

    // The program's own folder.
    let own = claude(
        SignInChoice::OwnFolder,
        run_in(
            "Claude Code",
            &["claude", "auth", "login"],
            &[("CLAUDE_CONFIG_DIR", HOME)],
            None,
        ),
    );
    assert_eq!(
        sign_in_steps(&own, &here),
        Some(steps_vm(
            &[OWN_FOLDER_SIGN_IN],
            Some("In a terminal on this computer, run:"),
            Some("CLAUDE_CONFIG_DIR=/path/to/home/claude-config claude auth login"),
            &[THEN_CHECK],
            false
        ))
    );
    // Over SSH, the SSH where line.
    let far = ssh("dev@build.example", Some(2222));
    assert_eq!(
        sign_in_steps(&own, &far)
            .and_then(|vm| vm.where_line)
            .as_deref(),
        Some("In a terminal, run ssh -p 2222 dev@build.example, then:")
    );
    // The machine's own.
    let machine = claude(
        SignInChoice::Machine,
        run_in("Claude Code", &["claude", "auth", "login"], &[], None),
    );
    assert_eq!(
        sign_in_steps(&machine, &here),
        Some(steps_vm(
            &[],
            Some("In a terminal on this computer, run:"),
            Some("claude auth login"),
            &[THEN_CHECK],
            false
        ))
    );
    // agy has no login command.
    let agy = program_row(
        Agy,
        SignInChoice::Machine,
        &[],
        Some(run_in("agy", &["agy"], &[], None)),
        None,
    );
    assert_eq!(
        sign_in_steps(&agy, &here),
        Some(steps_vm(
            &["Run agy once in that terminal and sign in with Google when it asks, then quit it. agy has no login command."],
            Some("In a terminal on this computer, run:"),
            Some("agy"),
            &[THEN_CHECK],
            false
        ))
    );
    // A plugin's own help comes before Check now.
    let mut plugin = plugin_row("example", SignInState::SignedOut);
    plugin.sign_in = Some(run_in(
        "Example CLI",
        &["example", "login"],
        &[],
        Some("Sign in at example.com first."),
    ));
    assert_eq!(
        sign_in_steps(&plugin, &here),
        Some(steps_vm(
            &[],
            Some("In a terminal on this computer, run:"),
            Some("example login"),
            &["Sign in at example.com first.", THEN_CHECK],
            false
        ))
    );
    // A pointer in Secrets: nothing to run.
    let mut provider = plugin_row("vault", SignInState::SignedOut);
    provider.sign_in = Some(HowToSignIn::Secrets {
        help: Some("Sign in to the vault first.".into()),
    });
    assert_eq!(
        sign_in_steps(&provider, &here),
        Some(steps_vm(
            &[],
            None,
            None,
            &[
                "Set where it points in Settings, Secrets.",
                "Sign in to the vault first."
            ],
            true
        ))
    );
    // A row with no way to sign in.
    assert_eq!(
        sign_in_steps(&plugin_row("none", SignInState::SignedOut), &here),
        None
    );
}

#[test]
fn a_token_or_a_key_made_by_hand_has_its_steps() {
    use AgentProgram::*;
    let here = Where::ThisComputer;
    let token = |program, variable: &str| {
        program_row(
            program,
            SignInChoice::Machine,
            &[],
            Some(HowToSignIn::Token {
                variable: variable.into(),
            }),
            None,
        )
    };
    assert_eq!(
        sign_in_steps(&token(ClaudeCode, "CLAUDE_CODE_OAUTH_TOKEN"), &here),
        Some(steps_vm(
            &[],
            None,
            None,
            &[
                "On a computer with a browser, run claude setup-token and sign in with the account of the subscription these agents should use. It prints a token that lasts a year.",
                KEEP_THE_TOKEN,
                &point_at("CLAUDE_CODE_OAUTH_TOKEN"),
                THEN_CHECK,
            ],
            true
        ))
    );
    assert_eq!(
        sign_in_steps(&token(Codex, "CODEX_API_KEY"), &here),
        Some(steps_vm(
            &[],
            None,
            None,
            &[
                "Create an API key for these agents in your OpenAI account's API settings. It is billed at API prices, not by your ChatGPT plan.",
                KEEP_THE_KEY,
                &point_at("CODEX_API_KEY"),
                "Then send a message: codex login status does not check a key, and the first turn says whether it works.",
            ],
            true
        ))
    );
    assert_eq!(
        sign_in_steps(&token(Agy, "GEMINI_API_KEY"), &here),
        Some(steps_vm(
            &[],
            None,
            None,
            &[
                "Create a Gemini API key for these agents in Google AI Studio. It is billed by AI Studio, not by your Google AI plan.",
                KEEP_THE_KEY,
                &point_at("GEMINI_API_KEY"),
                "Then send a message: agy's check does not see a key, and the first turn says whether it works.",
            ],
            true
        ))
    );
    assert_eq!(
        sign_in_steps(&token(ClaudeCode, "ANTHROPIC_API_KEY"), &here),
        Some(steps_vm(
            &[],
            None,
            None,
            &["Set where it points in Settings, Secrets."],
            true
        ))
    );
}

#[test]
fn each_sign_out_says_what_it_ends() {
    let here = Where::ThisComputer;
    let far = ssh("dev@build.example", None);
    let far_port = ssh("dev@build.example", Some(2222));

    // The daemon runs Claude Code's own-folder sign-out, after a question.
    let claude = &sign_ins_overview().sign_ins[0];
    assert_eq!(
        sign_out_vm(claude, &here),
        Some(SignOutVm::Confirm {
            title: "Sign this runtime's Claude Code agents out?".into(),
            text: "Claude Code forgets the login kept in this runtime's own folder. Its queued intents wait until you sign in again.".into(),
        })
    );
    // A plugin's command, shown.
    let github = &sign_ins_overview().sign_ins[2];
    let after = &["That signs out every program of yours that uses GitHub CLI there, not only SmithAgents. Then Check now."];
    assert_eq!(
        sign_out_vm(github, &here),
        Some(SignOutVm::Steps(steps_vm(
            &["To sign GitHub CLI out, run on this computer:"],
            None,
            Some("gh auth logout"),
            after,
            false
        )))
    );
    assert_eq!(
        sign_out_vm(github, &far),
        Some(SignOutVm::Steps(steps_vm(
            &["To sign GitHub CLI out, in a terminal, run ssh dev@build.example, then:"],
            None,
            Some("gh auth logout"),
            after,
            false
        )))
    );
    assert_eq!(
        sign_out_vm(github, &far_port),
        Some(SignOutVm::Steps(steps_vm(
            &["To sign GitHub CLI out, in a terminal, run ssh -p 2222 dev@build.example, then:"],
            None,
            Some("gh auth logout"),
            after,
            false
        )))
    );
}

#[test]
fn a_programs_sign_out_is_its_own_command() {
    use AgentProgram::*;
    let here = Where::ThisComputer;
    let far = ssh("dev@build.example", None);
    // The machine's own Claude Code.
    let machine = program_row(
        ClaudeCode,
        SignInChoice::Machine,
        &[],
        None,
        Some(out_of(
            "Claude Code",
            Some(&["claude", "auth", "logout"]),
            &[],
            false,
        )),
    );
    let machine_after = &["That signs out your own Claude Code there, and every runtime there without a sign-in of its own. Then Check now."];
    assert_eq!(
        sign_out_vm(&machine, &here),
        Some(SignOutVm::Steps(steps_vm(
            &["To sign Claude Code out, run on this computer:"],
            None,
            Some("claude auth logout"),
            machine_after,
            false
        )))
    );
    assert_eq!(
        sign_out_vm(&machine, &far).and_then(|vm| match vm {
            SignOutVm::Steps(steps) => steps.before.first().cloned(),
            SignOutVm::Confirm { .. } => None,
        }),
        Some("To sign Claude Code out, in a terminal, run ssh dev@build.example, then:".into())
    );
    // Codex's own folder, shown as the daemon sends it.
    let codex = program_row(
        Codex,
        SignInChoice::OwnFolder,
        &[],
        None,
        Some(out_of(
            "Codex",
            Some(&["codex", "logout"]),
            &[("CODEX_HOME", "/path/to/home/codex-home")],
            false,
        )),
    );
    assert_eq!(
        sign_out_vm(&codex, &here),
        Some(SignOutVm::Steps(steps_vm(
            &["To sign Codex out, run on this computer:"],
            None,
            Some("CODEX_HOME=/path/to/home/codex-home codex logout"),
            &[THEN_CHECK],
            false
        )))
    );
    // agy has no command: its own words.
    let agy = program_row(
        Agy,
        SignInChoice::Machine,
        &[],
        None,
        Some(out_of("agy", None, &[], false)),
    );
    assert_eq!(
        sign_out_vm(&agy, &here),
        Some(SignOutVm::Steps(steps_vm(
            &[],
            None,
            None,
            &["To sign agy out, run agy there, then type /logout. That signs out agy for your whole user there, every runtime that uses its stored sign-in, and Antigravity's own app."],
            false
        )))
    );
    // No way to sign out.
    assert_eq!(
        sign_out_vm(&plugin_row("none", SignInState::SignedIn), &here),
        None
    );
}

fn form_row(program: AgentProgram, choice: SignInChoice, variables: &[&str]) -> SignIn {
    agents_program_row(program, choice, variables)
}

// The forms of the rows below are those of an agents row: these stand in for
// the library's, which answer none for a row with no program.
fn assign_form(row: &SignIn, chosen: AssignChoice) -> AssignFormVm {
    match smithagents_app::sign_ins_vm::assign_form(row, chosen) {
        Some(form) => form,
        None => panic!("the row has no program, so no form"),
    }
}

fn assign_start(row: &SignIn) -> AssignChoice {
    match smithagents_app::sign_ins_vm::assign_start(row) {
        Some(choice) => choice,
        None => panic!("the row has no program, so no start"),
    }
}

const CLAUDE_OWN_FOLDER_HELP_2: &str = "Agents with this runtime's own sign-in folder do not use your own Claude Code settings, plugins, skills, memory or connected (MCP) servers: those stay in ~/.claude and ~/.claude.json, and these agents start from an empty folder. What a repository keeps in its own .claude folder and .mcp.json still applies.";
const CLAUDE_NEW_SESSION: &str = "Each agent's next message starts a new Claude Code session: what the agents remember of earlier turns stays with the folder they used before. Their chats are kept.";
const SHARED_MACHINE: &str =
    "Shared with every runtime on that machine that has no sign-in of its own.";

#[test]
fn the_assign_form_says_what_each_choice_does() {
    use smithagents_app::secrets_vm::COMMAND_BY_HAND_NOTE;
    use AgentProgram::*;
    use AssignChoice::*;

    assert_eq!(
        assign_choices(ClaudeCode),
        [
            (OwnFolder, "This runtime's own sign-in folder"),
            (Pointer, "A token from claude setup-token"),
            (Machine, "The machine's own sign-in")
        ]
    );
    assert_eq!(
        assign_choices(Codex),
        [
            (OwnFolder, "This runtime's own Codex folder"),
            (Pointer, "An OpenAI API key (CODEX_API_KEY)"),
            (Machine, "The machine's own sign-in")
        ]
    );
    assert_eq!(
        assign_choices(Agy),
        [
            (Pointer, "A Gemini API key (GEMINI_API_KEY)"),
            (Machine, "The machine's own sign-in")
        ]
    );
    assert_eq!(pointer_variable(ClaudeCode), "CLAUDE_CODE_OAUTH_TOKEN");
    assert_eq!(pointer_variable(Codex), "CODEX_API_KEY");
    assert_eq!(pointer_variable(Agy), "GEMINI_API_KEY");

    // Claude Code, on the machine's own sign-in, choosing its own folder.
    let machine = form_row(ClaudeCode, SignInChoice::Machine, &[]);
    let form = assign_form(&machine, OwnFolder);
    assert_eq!(form.caption, "Assign a Claude Code sign-in");
    assert_eq!(form.first_line, "This runtime's Claude Code agents use the account you sign in with here. Other runtimes and programs are not changed.");
    assert_eq!(
        form.choice_help,
        strings(&[
            "You sign in once with claude auth login. Claude Code keeps the login in claude-config in the daemon's home folder and renews it.",
            CLAUDE_OWN_FOLDER_HELP_2,
            CLAUDE_NEW_SESSION,
        ])
    );
    assert_eq!(form.label_help, "A name for the subscription, shown on the card. Claude Code may also name the account once it is checked; when it does not, the label is all there is.");
    assert!(!form.made_on && !form.agy_faq);
    assert_eq!((form.leaving_note, form.removes), (None, None));
    // The same, once the daemon made the folder.
    let own = with_agents(form_row(ClaudeCode, SignInChoice::OwnFolder, &[]), |a| {
        a.folder = Some(HOME.into());
    });
    assert_eq!(
        assign_form(&own, OwnFolder).choice_help[0],
        "You sign in once with claude auth login. Claude Code keeps the login in /path/to/home/claude-config and renews it."
    );
    // The token: it lasts a year, and has a date.
    let form = assign_form(&machine, Pointer);
    assert_eq!(
        form.choice_help,
        strings(&[
            "It lasts a year, and is found through a pointer: a variable of the daemon or a provider.",
            COMMAND_BY_HAND_NOTE
        ])
    );
    assert!(form.made_on);
    // The machine's own.
    let form = assign_form(&machine, Machine);
    assert_eq!(form.choice_help, strings(&[SHARED_MACHINE]));
    assert!(!form.made_on);
    // Leaving an own folder says what happens to the sessions.
    for chosen in [Pointer, Machine] {
        assert_eq!(
            assign_form(&own, chosen).leaving_note.as_deref(),
            Some(CLAUDE_NEW_SESSION)
        );
    }
    assert_eq!(assign_form(&own, OwnFolder).leaving_note, None);
}

#[test]
fn the_form_of_codex_and_agy_says_what_each_choice_does() {
    use smithagents_app::secrets_vm::COMMAND_BY_HAND_NOTE;
    use AgentProgram::*;
    use AssignChoice::*;

    // Codex.
    let codex = form_row(Codex, SignInChoice::Machine, &[]);
    assert_eq!(
        assign_form(&codex, OwnFolder).choice_help,
        strings(&[
            "You sign in once with codex login. Codex keeps the login in codex-home in the daemon's home folder.",
            "Agents with this runtime's own Codex folder do not use your own Codex settings, MCP servers or skills: those stay in ~/.codex, and these agents start from an empty folder.",
            "Each agent's next message starts a new Codex session: what the agents remember of earlier turns stays with the folder they used before. Their chats are kept.",
        ])
    );
    assert_eq!(
        assign_form(&codex, Pointer).choice_help,
        strings(&[
            "Billed at API prices, not by your ChatGPT plan, and found through a pointer: a variable of the daemon or a provider.",
            COMMAND_BY_HAND_NOTE
        ])
    );
    assert!(!assign_form(&codex, Pointer).made_on);
    // agy.
    let agy = form_row(Agy, SignInChoice::Machine, &[]);
    assert_eq!(
        assign_form(&agy, Pointer).choice_help,
        strings(&[
            "Billed by Google AI Studio, not by your Google AI plan, found through a pointer. The only way to give this runtime an agy sign-in of its own.",
            COMMAND_BY_HAND_NOTE
        ])
    );
    let form = assign_form(&agy, Machine);
    assert_eq!(form.choice_help, strings(&[SHARED_MACHINE]));
    assert!(form.agy_faq);
    assert!(!assign_form(&agy, Pointer).agy_faq);
    // The label's help for the two that do not name the account.
    assert_eq!(
        assign_form(&codex, Pointer).label_help,
        "A name for the account, shown on the card. Codex does not name it, so the label is all there is."
    );
    assert_eq!(
        assign_form(&agy, Pointer).label_help,
        "A name for the account, shown on the card. agy does not name it, so the label is all there is."
    );
}

#[test]
fn a_form_says_what_it_removes_and_where_it_starts() {
    use AgentProgram::*;
    use AssignChoice::*;

    // A token in Secrets that is not kept goes when another choice is saved.
    let token = form_row(
        ClaudeCode,
        SignInChoice::Machine,
        &["CLAUDE_CODE_OAUTH_TOKEN"],
    );
    for chosen in [OwnFolder, Machine] {
        assert_eq!(
            assign_form(&token, chosen).removes.as_deref(),
            Some("Save removes CLAUDE_CODE_OAUTH_TOKEN from Secrets.")
        );
    }
    assert_eq!(assign_form(&token, Pointer).removes, None);
    let two = form_row(ClaudeCode, SignInChoice::Secrets, &["A2_TWO", "A2_ONE"]);
    assert_eq!(
        assign_form(&two, Machine).removes.as_deref(),
        Some("Save removes A2_ONE, A2_TWO from Secrets.")
    );

    // Where the form starts.
    let machine = form_row(ClaudeCode, SignInChoice::Machine, &[]);
    let own = form_row(ClaudeCode, SignInChoice::OwnFolder, &[]);
    assert_eq!(assign_start(&machine), OwnFolder);
    assert_eq!(
        assign_start(&form_row(Codex, SignInChoice::Machine, &[])),
        OwnFolder
    );
    assert_eq!(
        assign_start(&form_row(Agy, SignInChoice::Machine, &[])),
        Pointer
    );
    assert_eq!(assign_start(&own), OwnFolder);
    assert_eq!(assign_start(&two), Pointer);
}

fn wanted(choice: AssignChoice, label: Option<&str>) -> AssignWanted {
    AssignWanted {
        choice,
        label: label.map(str::to_owned),
        made_on: None,
        pointer: None,
    }
}

fn put(choice: SignInChoice, label: Option<&str>, date: Option<&str>) -> AssignStep {
    AssignStep::Choice {
        program: AgentProgram::ClaudeCode,
        choice,
        label: label.map(str::to_owned),
        assigned_on: date.map(str::to_owned),
    }
}

fn delete(name: &str) -> AssignStep {
    AssignStep::RemoveVariable { name: name.into() }
}

fn token_pointer() -> PointerInput {
    PointerInput::Env {
        name: "SMITHAGENTS_SECRET_WORK".into(),
    }
}

fn set_token() -> AssignStep {
    AssignStep::SetVariable {
        name: "CLAUDE_CODE_OAUTH_TOKEN".into(),
        pointer: token_pointer(),
    }
}

// Review Focus 2
#[test]
fn the_steps_go_through_a_held_state() {
    use AssignChoice::*;
    let with_pointer = |label: Option<&str>| AssignWanted {
        pointer: Some(token_pointer()),
        ..wanted(Pointer, label)
    };
    // Machine, no variable, to a token: the choice, then the variable.
    let machine = form_row(AgentProgram::ClaudeCode, SignInChoice::Machine, &[]);
    assert_eq!(
        assign_steps(&machine, &with_pointer(Some("Work"))),
        [put(SignInChoice::Secrets, Some("Work"), None), set_token()]
    );
    // Machine with the token, not kept, to its own folder: kept first, then
    // gone, then the new choice.
    let with_token = form_row(
        AgentProgram::ClaudeCode,
        SignInChoice::Machine,
        &["CLAUDE_CODE_OAUTH_TOKEN"],
    );
    assert_eq!(
        assign_steps(&with_token, &wanted(OwnFolder, Some("Work"))),
        [
            put(SignInChoice::Secrets, Some("Work"), None),
            delete("CLAUDE_CODE_OAUTH_TOKEN"),
            put(SignInChoice::OwnFolder, Some("Work"), None),
        ]
    );
    // Kept, two variables, to the machine's own: no first choice.
    let kept = form_row(
        AgentProgram::ClaudeCode,
        SignInChoice::Secrets,
        &["A2_ONE", "A2_TWO"],
    );
    assert_eq!(
        assign_steps(&kept, &wanted(Machine, None)),
        [
            delete("A2_ONE"),
            delete("A2_TWO"),
            put(SignInChoice::Machine, None, None)
        ]
    );
    // Own folder to the machine's own.
    let own = form_row(AgentProgram::ClaudeCode, SignInChoice::OwnFolder, &[]);
    assert_eq!(
        assign_steps(&own, &wanted(Machine, None)),
        [put(SignInChoice::Machine, None, None)]
    );
    // Kept and gone, to a token: Save again after a half-done token flow.
    let gone = form_row(AgentProgram::ClaudeCode, SignInChoice::Secrets, &[]);
    assert_eq!(
        assign_steps(&gone, &with_pointer(None)),
        [put(SignInChoice::Secrets, None, None), set_token()]
    );
    // A label alone.
    assert_eq!(
        assign_steps(&own, &wanted(OwnFolder, Some("New"))),
        [put(SignInChoice::OwnFolder, Some("New"), None)]
    );
    // A token with no pointer typed: nothing to send.
    assert_eq!(assign_steps(&machine, &wanted(Pointer, Some("Work"))), []);
    // Another program's variable.
    let codex = form_row(AgentProgram::Codex, SignInChoice::Machine, &[]);
    let steps = assign_steps(&codex, &with_pointer(None));
    assert_eq!(
        steps,
        [
            AssignStep::Choice {
                program: AgentProgram::Codex,
                choice: SignInChoice::Secrets,
                label: None,
                assigned_on: None,
            },
            AssignStep::SetVariable {
                name: "CODEX_API_KEY".into(),
                pointer: token_pointer(),
            },
        ]
    );
}

// Review Focus 1
#[test]
fn every_put_resends_the_label_and_the_date() {
    use AssignChoice::*;
    let kept = with_agents(
        form_row(
            AgentProgram::ClaudeCode,
            SignInChoice::Secrets,
            &["CLAUDE_CODE_OAUTH_TOKEN"],
        ),
        |a| {
            a.label = Some("Max (personal)".into());
            a.assigned_on = "2026-11-29".parse().ok();
        },
    );
    assert_eq!(
        renew_steps(&kept, "2026-12-07".into()),
        [put(
            SignInChoice::Secrets,
            Some("Max (personal)"),
            Some("2026-12-07")
        )]
    );
    // The label is sent trimmed, as Keep it sends it; a blank one clears.
    let padded = with_agents(kept.clone(), |a| a.label = Some("  Max (personal) ".into()));
    assert_eq!(
        renew_steps(&padded, "2026-12-07".into()),
        [put(
            SignInChoice::Secrets,
            Some("Max (personal)"),
            Some("2026-12-07")
        )]
    );
    let blank = with_agents(kept.clone(), |a| a.label = Some("   ".into()));
    assert_eq!(
        renew_steps(&blank, "2026-12-07".into()),
        [put(SignInChoice::Secrets, None, Some("2026-12-07"))]
    );
    let on_machine = form_row(
        AgentProgram::ClaudeCode,
        SignInChoice::Machine,
        &["CLAUDE_CODE_OAUTH_TOKEN"],
    );
    assert_eq!(
        keep_it_steps(&on_machine, Some("Work".into()), Some("2026-12-01".into())),
        [put(SignInChoice::Secrets, Some("Work"), Some("2026-12-01"))]
    );
    // A blank label clears, as the person asked.
    assert_eq!(
        keep_it_steps(&on_machine, Some("  ".into()), None),
        [put(SignInChoice::Secrets, None, None)]
    );
    // The token flow starts with the label and the date it was given.
    let wanted = AssignWanted {
        choice: Pointer,
        label: Some("Max (personal)".into()),
        made_on: Some("2026-11-29".into()),
        pointer: Some(token_pointer()),
    };
    assert_eq!(
        assign_steps(&kept, &wanted),
        [
            put(
                SignInChoice::Secrets,
                Some("Max (personal)"),
                Some("2026-11-29")
            ),
            set_token()
        ]
    );
    // A blank label, or a label around spaces, is cleaned.
    for blank in ["", "  \n "] {
        let mut asks = wanted.clone();
        asks.label = Some(blank.into());
        assert_eq!(
            assign_steps(&kept, &asks)[0],
            put(SignInChoice::Secrets, None, Some("2026-11-29"))
        );
    }
    let mut asks = wanted.clone();
    asks.label = Some("  Work ".into());
    assert_eq!(
        assign_steps(&kept, &asks)[0],
        put(SignInChoice::Secrets, Some("Work"), Some("2026-11-29"))
    );
    // The date is Claude Code's token's alone.
    let codex = form_row(AgentProgram::Codex, SignInChoice::Machine, &[]);
    assert!(matches!(
        &assign_steps(&codex, &wanted)[0],
        AssignStep::Choice {
            assigned_on: None,
            ..
        }
    ));
}

#[test]
fn keep_it_is_offered_only_where_the_form_has_a_program() {
    let on_the_machine = claude_row(SignInChoice::Machine, &["CLAUDE_CODE_OAUTH_TOKEN"]);
    assert!(keep_it_offered(&on_the_machine));
    // A row with agents and no program has no form to open.
    let mut no_program = on_the_machine.clone();
    no_program.program = None;
    assert!(!keep_it_offered(&no_program));
    // Nor has a row that is not a program's.
    let mut other = on_the_machine;
    other.kind = SignInKind::Plugin;
    assert!(!keep_it_offered(&other));
}

#[test]
fn today_is_a_day() {
    let day = "2026-12-07"
        .parse()
        .unwrap_or_else(|e| panic!("not a day: {e}"));
    assert_eq!(today_text(day), "2026-12-07");
    assert_eq!(
        HALF_DONE_TEXT,
        "Part of the change was made, not all of it. Save again to finish it."
    );
    assert_eq!(
        (
            LABEL_LABEL,
            LABEL_PLACEHOLDER,
            MADE_ON_LABEL,
            HOW_LABEL,
            RENEW_CAPTION
        ),
        (
            "Label",
            "Max (personal)",
            "Made on",
            "How",
            "Renew the token"
        )
    );
}
