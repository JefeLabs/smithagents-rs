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

use chrono::{DateTime, FixedOffset, TimeDelta, Utc};
use sign_ins_fixture::{claude_row, held, now, overview, sign_ins_overview};
use smithagents_app::secrets_vm::{StateTone, CHECKING_LABEL, CHECK_NOW_LABEL};
use smithagents_app::sign_ins_vm::*;
use smithagents_core::agent::AgentProgram;
use smithagents_core::sign_ins::{
    Account, AgentsSignIn, EndsBy, HowToSignIn, LastTurn, SignIn, SignInChoice, SignInHoldReason,
    SignInKind, SignInState, SignInsOverview, TurnFound,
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
        ["Claude Code's agents wait until its sign-in is fixed."]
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
