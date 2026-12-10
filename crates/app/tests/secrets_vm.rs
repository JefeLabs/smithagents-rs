//! What the Settings pane's Secrets section says, from the daemon's secrets
//! overview: every origin and state as the design names them, a row per
//! variable and per plugin's secret, the file's line while it cannot be
//! used, the sign-in line of each agent program a variable assigns, the
//! daemon's warning as it says it, the form's choices and what it sends,
//! and a refusal's sentence. Every text of the daemon is shown cleaned and
//! cut; what goes back to it is its text as it came.

mod common;

use common::secrets::{
    api_error, command, daemon_variable, design_overview, env, overview_with_container_git,
    plugin_command, prov, unusable_overview, variable, warned_overview, DAEMON_WARNING,
    FILE_SENTENCE,
};
use smithagents_app::link::LinkError;
use smithagents_app::secrets_vm::*;
use smithagents_client::ClientError;
use smithagents_core::agent::AgentProgram;
use smithagents_core::secrets::{FileState, PointerInput, SecretOrigin, SecretState, UnusedEntry};

#[test]
fn a_secret_given_to_git_says_so_on_its_row() {
    let mut overview = design_overview();
    let plugin = overview
        .plugins
        .iter()
        .position(|p| p.plugin_id == "github")
        .unwrap_or_else(|| panic!("no github group"));
    overview.plugins[plugin].secrets[0].git_hosts = vec!["github.com".into()];
    let vm = secrets_vm(&overview);
    let token = &vm.plugins[plugin].rows[0];
    assert_eq!(
        token.git_line.as_deref(),
        Some("Also given to git for github.com.")
    );
    assert!(vm
        .plugins
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != plugin)
        .flat_map(|(_, g)| &g.rows)
        .all(|r| r.git_line.is_none()));
    assert!(vm.variables.iter().all(|r| r.git_line.is_none()));
}

#[test]
fn the_section_s_texts_are_the_design_s_word_for_word() {
    for (text, design) in [
        (
            SECRETS_INTRO,
            "SmithAgents keeps no secret. Each row is a pointer the daemon follows when the secret \
             is needed: a variable, a command, or a reference a provider resolves.",
        ),
        (CHECK_NOW_LABEL, "Check now"),
        (CHECKING_LABEL, "Checking…"),
        (
            CHECK_GOES_ON_TEXT,
            "The daemon is still checking: each row changes as its state is found.",
        ),
        (FILE_UNUSABLE_TAIL, ". Nothing resolves until it is fixed."),
        (
            FILE_STOPS_AGENTS,
            "While it cannot be used, every agent's messages, starts and polish passes are \
             refused.",
        ),
        (
            NOT_SAID_YET_TEXT,
            "The daemon has not said where its secrets point yet.",
        ),
        (AGENT_ENV_CAPTION, "Agent environment"),
        (
            AGENT_ENV_HELP,
            "Variables every agent's process is given, on top of the daemon's own environment.",
        ),
        (
            INHERITED_NOT_MASKED,
            "A value an agent only inherited is not masked.",
        ),
        (
            NO_WALL,
            "Daemons on one computer are no wall between their agents.",
        ),
        (NO_VARIABLES_TEXT, "No variables."),
        (
            VARIABLES_UNREADABLE_TEXT,
            "The variables cannot be listed while secrets.toml cannot be used.",
        ),
        (ADD_VARIABLE_LABEL, "Add variable"),
        (NO_PLUGIN_SECRETS_TEXT, "No plugin declares a secret."),
        (PROVIDERS_CAPTION, "Providers"),
        (CHANGE_LABEL, "Change"),
        (REMOVE_LABEL, "Remove"),
        (NAME_LABEL, "Name"),
        (NAME_PLACEHOLDER, "GH_TOKEN"),
        (POINTS_TO_LABEL, "Points to"),
        (VARIABLE_CHOICE_LABEL, "A variable of the daemon"),
        (VARIABLE_NAME_LABEL, "Variable name"),
        (VARIABLE_NAME_PLACEHOLDER, "SMITHAGENTS_SECRET_WORK_NPM"),
        (
            COMMAND_BY_HAND_NOTE,
            "A command is written in secrets.toml on the daemon's machine.",
        ),
        (
            REMOTE_VARIABLE_NOTE,
            "This daemon runs on another machine: the variables you set for the app on this \
             computer do not reach it.",
        ),
        (SAVE_LABEL, "Save"),
        (CANCEL_LABEL, "Cancel"),
        (
            POINTER_NOT_AS_TYPED,
            "That text cannot be shown as typed: it holds a line break, a hidden character or \
             repeated spaces, or it is too long. Type it again.",
        ),
        (
            FIELD_NOTE,
            "Never the secret itself: Save writes this text in secrets.toml, and the row shows \
             it.",
        ),
        (
            REMOVE_SIGN_IN_TEXT,
            "Agents then run under the sign-in the daemon itself has.",
        ),
        (
            REMOVE_COMMAND_TEXT,
            "This entry runs a command, and the app cannot write a command pointer: to put it \
             back you edit secrets.toml on the daemon's machine by hand.",
        ),
    ] {
        assert_eq!(text, design);
    }
    // The texts built from a row's shown words.
    assert_eq!(remove_title("GH_TOKEN"), "Remove GH_TOKEN?");
    assert_eq!(
        remove_variable_text("GH_TOKEN"),
        "Agents will no longer be given GH_TOKEN."
    );
    assert_eq!(
        remove_plugin_secret_text("GitHub", "GitHub sign-in"),
        "GitHub will no longer get GitHub sign-in from this entry."
    );
    assert_eq!(
        name_taken_text("GH_TOKEN"),
        "GH_TOKEN is already a variable: use its Change."
    );
}

#[test]
fn removing_a_kept_sign_in_says_its_agents_wait() {
    let mut o = design_overview();
    o.agent_env = vec![
        variable("CLAUDE_CODE_OAUTH_TOKEN", env("SMITHAGENTS_SECRET_WORK")),
        variable("NPM_TOKEN", env("SMITHAGENTS_SECRET_WORK_NPM")),
    ];
    let text_of = |vm: &SecretsVm, row: usize| {
        vm.variables[row]
            .remove_question
            .as_ref()
            .map(|question| question.text.clone())
            .unwrap_or_default()
    };

    // Kept: what the app says is false, so the question says what happens.
    let vm = secrets_vm_kept(&o, &[AgentProgram::ClaudeCode]);
    let kept = text_of(&vm, 0);
    assert!(
        kept.ends_with(
            "Claude Code is assigned this sign-in in Sign-ins, so its agents then wait until it \
             is back or another is assigned."
        ),
        "{kept}"
    );
    assert!(!kept.contains(REMOVE_SIGN_IN_TEXT), "{kept}");
    assert_eq!(
        kept_sign_in_remove_text("Claude Code"),
        "Claude Code is assigned this sign-in in Sign-ins, so its agents then wait until it is \
         back or another is assigned."
    );
    // A variable no program's sign-in names has neither sentence.
    assert_eq!(text_of(&vm, 1), "Agents will no longer be given NPM_TOKEN.");

    // Not kept (another program kept, or none): the daemon's own sign-in.
    for kept in [&[][..], &[AgentProgram::Codex][..]] {
        let vm = secrets_vm_kept(&o, kept);
        assert!(text_of(&vm, 0).contains(REMOVE_SIGN_IN_TEXT));
        assert!(!text_of(&vm, 0).contains("Sign-ins"));
    }
    assert_eq!(secrets_vm(&o), secrets_vm_kept(&o, &[]));
}

/// The question a row's Remove asks first, or none when it removes at
/// once: every variable of the agent's environment asks, and a plugin's
/// secret asks only when its entry is a command, which the app cannot
/// write again.
#[test]
fn remove_asks_first_where_the_app_cannot_put_the_entry_back() {
    let question = |title: &str, text: &[&str]| {
        Some(RemoveQuestion {
            title: title.to_owned(),
            text: text.join(" "),
        })
    };
    let mut o = design_overview();
    o.agent_env = vec![
        variable("A1_FROM_COMMAND", command("/opt/a1/bin/token", 2)),
        variable("CLAUDE_CODE_OAUTH_TOKEN", prov("fake-vault", "team/claude")),
        variable("CLAUDE_CONFIG_DIR", command("/opt/a1/bin/config", 0)),
        variable("GH_TOKEN", prov("fake-vault", "team/github-token")),
        variable("NPM_TOKEN", env("SMITHAGENTS_SECRET_WORK_NPM")),
        variable("claude_code_oauth_token", env("SMITHAGENTS_SECRET_A1")),
    ];
    let vm = secrets_vm(&o);
    let asked: Vec<Option<RemoveQuestion>> = vm
        .variables
        .iter()
        .map(|row| row.remove_question.clone())
        .collect();
    let gone = |name: &str| format!("Agents will no longer be given {name}.");
    assert_eq!(
        asked,
        [
            question(
                "Remove A1_FROM_COMMAND?",
                &[&gone("A1_FROM_COMMAND"), REMOVE_COMMAND_TEXT]
            ),
            question(
                "Remove CLAUDE_CODE_OAUTH_TOKEN?",
                &[&gone("CLAUDE_CODE_OAUTH_TOKEN"), REMOVE_SIGN_IN_TEXT]
            ),
            question(
                "Remove CLAUDE_CONFIG_DIR?",
                &[
                    &gone("CLAUDE_CONFIG_DIR"),
                    REMOVE_SIGN_IN_TEXT,
                    REMOVE_COMMAND_TEXT
                ]
            ),
            question("Remove GH_TOKEN?", &[&gone("GH_TOKEN")]),
            question("Remove NPM_TOKEN?", &[&gone("NPM_TOKEN")]),
            // The sign-in rule is the daemon's, on the name as it came.
            question(
                "Remove claude_code_oauth_token?",
                &[&gone("claude_code_oauth_token")]
            ),
        ]
    );

    // A plugin's secret: a provider or a variable is removed at once (its
    // row stays, and Change puts one back); a command asks first; what is
    // no entry of the file has no Remove and no question.
    let mut o = design_overview();
    o.plugins[1].secrets[0].origin = command("/opt/homebrew/bin/gh", 2);
    let vm = secrets_vm(&o);
    let github = &vm.plugins[1].rows[0];
    assert!(github.removable);
    assert_eq!(
        github.remove_question,
        question(
            "Remove GitHub sign-in?",
            &[
                "GitHub will no longer get GitHub sign-in from this entry.",
                REMOVE_COMMAND_TEXT
            ]
        )
    );
    assert_eq!(
        vm.plugins[2].rows[0].remove_question, None,
        "Jira's provider"
    );
    assert_eq!(vm.plugins[0].rows[0].remove_question, None, "no entry");
    o.plugins[2].secrets[0].origin = env("SMITHAGENTS_SECRET_A1_JIRA");
    assert_eq!(secrets_vm(&o).plugins[2].rows[0].remove_question, None);

    // Each part is the row's shown text: cleaned and cut, never raw.
    let mut o = design_overview();
    o.plugins[1].name = "Git\nHub".into();
    o.plugins[1].secrets[0].label = "GitHub\u{202e}sign-in".into();
    o.plugins[1].secrets[0].origin = command("gh", 0);
    let long = format!("A1_{}", "N".repeat(200));
    o.agent_env = vec![variable(&long, command("/opt/a1/bin/token", 1))];
    let vm = secrets_vm(&o);
    assert_eq!(
        vm.plugins[1].rows[0].remove_question,
        question(
            "Remove GitHub sign-in?",
            &[
                "Git Hub will no longer get GitHub sign-in from this entry.",
                REMOVE_COMMAND_TEXT
            ]
        )
    );
    let cut = format!("{}…", &long[..127]);
    assert_eq!(
        vm.variables[0].remove_question,
        question(
            &format!("Remove {cut}?"),
            &[&gone(&cut), REMOVE_COMMAND_TEXT]
        )
    );
}

/// Add variable never replaces: a Name the overview already lists, compared
/// with the daemon's names exactly, keeps Save off and says why.
#[test]
fn a_new_variable_s_name_the_overview_lists_is_refused_before_save() {
    let o = design_overview();
    for typed in ["GH_TOKEN", " GH_TOKEN ", "\tNPM_TOKEN\n"] {
        let name = typed.trim();
        assert_eq!(
            name_problem(typed, &o),
            Some(format!("{name} is already a variable: use its Change.")),
            "{typed:?}"
        );
    }
    // Another case, another name, or nothing typed: no problem.
    for typed in ["gh_token", "GH_TOKEN_2", "GH", "", "   "] {
        assert_eq!(name_problem(typed, &o), None, "{typed:?}");
    }
    // The daemon's names as they came: a name only the cleaner makes alike
    // is another name, and a listed name is shown cleaned and cut.
    let long = format!("A1_{}", "N".repeat(200));
    let mut odd = design_overview();
    odd.agent_env = vec![
        variable("A1_ODD\u{200b}NAME", env("SMITHAGENTS_SECRET_A1_ODD")),
        variable(&long, env("SMITHAGENTS_SECRET_A1_LONG")),
    ];
    assert_eq!(name_problem("A1_ODD NAME", &odd), None);
    assert_eq!(
        name_problem("A1_ODD\u{200b}NAME", &odd).as_deref(),
        Some("A1_ODD NAME is already a variable: use its Change.")
    );
    assert_eq!(
        name_problem(&long, &odd),
        Some(format!(
            "{}… is already a variable: use its Change.",
            &long[..127]
        ))
    );
    // While the file cannot be used the daemon lists no variable: nothing
    // to compare with (Save is off then anyway).
    assert_eq!(name_problem("GH_TOKEN", &unusable_overview()), None);
}

#[test]
fn every_origin_and_state_reads_as_the_design_says() {
    let providers = design_overview().providers;
    for (origin, text) in [
        (SecretOrigin::None, "Nothing"),
        (
            env("SMITHAGENTS_SECRET_WORK_NPM"),
            "Variable SMITHAGENTS_SECRET_WORK_NPM",
        ),
        (
            command("/opt/homebrew/bin/gh", 2),
            "Command /opt/homebrew/bin/gh (2 arguments)",
        ),
        (command("/bin/x", 1), "Command /bin/x (1 argument)"),
        (command("/bin/x", 0), "Command /bin/x (no arguments)"),
        (
            prov("fake-vault", "team/jira-token"),
            "Fake Vault: team/jira-token",
        ),
        (prov("gone-vault", "team/x"), "gone-vault: team/x"),
        (
            daemon_variable("SMITHAGENTS_SECRET_GITHUB__TOKEN"),
            "Variable SMITHAGENTS_SECRET_GITHUB__TOKEN",
        ),
        (plugin_command("gh", "GitHub CLI"), "GitHub CLI (gh)"),
        // What the daemon says is cleaned: a hidden character is a space.
        (prov("fake-vault", "team/\u{202e}x"), "Fake Vault: team/ x"),
        (command("/bin/\u{200b}x", 1), "Command /bin/ x (1 argument)"),
    ] {
        assert_eq!(origin_text(&origin, &providers), text, "{origin:?}");
    }
    use SecretState::*;
    for (state, label, token) in [
        (Unchecked, "Not checked", "muted-foreground"),
        (Ok, "Resolves", "status-ok"),
        (NotSet, "Not set", "status-warn"),
        (Empty, "Empty", "status-warn"),
        (SignedOut, "Not signed in", "status-warn"),
        (Unavailable, "Unavailable", "status-error"),
        (Failed, "Failed", "status-error"),
    ] {
        assert_eq!(
            (state_label(state), state_tone(state).token()),
            (label, token)
        );
    }
}

#[test]
fn the_section_s_rows_and_lines_come_from_the_overview() {
    let vm = secrets_vm(&design_overview());
    assert_eq!((vm.file_line.as_deref(), vm.file_unusable), (None, false));
    assert_eq!(
        vm.unused_line.as_deref(),
        Some("secrets.toml has entries nothing uses: gihub.token.")
    );
    assert_eq!(vm.providers, ["Fake Vault: ready"]);
    let gh = &vm.variables[0];
    assert_eq!(
        (gh.title.as_str(), gh.origin.as_str(), gh.state, gh.tone),
        (
            "GH_TOKEN",
            "Fake Vault: team/github-token",
            "Not signed in",
            StateTone::Warn
        )
    );
    assert_eq!(gh.message.as_deref(), Some("Fake Vault is not signed in"));
    assert_eq!((gh.warning.as_deref(), gh.removable), (None, true));
    assert_eq!(
        gh.prefill,
        Some(PointerInput::Provider {
            provider: "fake-vault".into(),
            reference: "team/github-token".into()
        })
    );
    assert_eq!(
        gh.target,
        RowTarget::Variable {
            name: "GH_TOKEN".into()
        }
    );
    assert_eq!((gh.key.as_deref(), gh.providers_allowed), (None, true));
    let npm = &vm.variables[1];
    assert_eq!(
        (npm.origin.as_str(), npm.state),
        ("Variable SMITHAGENTS_SECRET_WORK_NPM", "Resolves")
    );
    assert_eq!(
        npm.prefill,
        Some(PointerInput::Env {
            name: "SMITHAGENTS_SECRET_WORK_NPM".into()
        })
    );
    assert_eq!(vm.variables_empty_text, None);
    assert!(
        vm.sign_in_lines.is_empty(),
        "GH_TOKEN and NPM_TOKEN assign no sign-in"
    );
    let names: Vec<&str> = vm.plugins.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, ["Fake Vault", "GitHub", "Jira"]);
    let config = &vm.plugins[0].rows[0];
    assert_eq!(
        (
            config.title.as_str(),
            config.key.as_deref(),
            config.removable,
            config.providers_allowed
        ),
        ("Device configuration", Some("config"), false, false)
    );
    assert_eq!(
        config.target,
        RowTarget::Plugin {
            plugin_id: "fake-vault".into(),
            key: "config".into()
        }
    );
    assert_eq!(config.warning, None, "a plugin's secret has no warning");
    let github = &vm.plugins[1].rows[0];
    assert_eq!(
        (
            github.origin.as_str(),
            github.removable,
            github.prefill.clone()
        ),
        ("GitHub CLI (gh)", false, None)
    );
    assert!(github.providers_allowed);
    assert!(vm.plugins[2].rows[0].removable, "Jira's provider entry");

    // A command is an entry of the file too, and is not filled in.
    let mut o = design_overview();
    o.agent_env = vec![variable("NPM_TOKEN", command("/bin/x", 1))];
    let row = &secrets_vm(&o).variables[0];
    assert_eq!((row.removable, row.prefill.clone()), (true, None));
    assert_eq!((row.state, row.tone), ("Not checked", StateTone::Neutral));
    // A provider that cannot be used is its own sentence; the entries nothing
    // uses are listed in the daemon's order.
    o.providers[0].usable = false;
    o.providers[0].message = Some("Fake Vault is turned off".into());
    o.unused.push(UnusedEntry {
        table: "jira".into(),
        key: "tokn".into(),
    });
    let vm = secrets_vm(&o);
    assert_eq!(vm.providers, ["Fake Vault is turned off"]);
    assert_eq!(
        vm.unused_line.as_deref(),
        Some("secrets.toml has entries nothing uses: gihub.token, jira.tokn.")
    );
    // A provider that cannot be used and says nothing.
    o.providers[0].message = None;
    assert_eq!(secrets_vm(&o).providers, ["Fake Vault: not ready"]);
    // Entries whose list is longer than a line shows: the list is cut at
    // 1024 characters (1023 and `…`), and the line still ends with its
    // period, so it ends `….`. Each entry is 102 characters and 2 more part
    // it from the next: nine entries and 87 characters of the tenth are kept.
    o.unused = (0..10)
        .map(|_| UnusedEntry {
            table: "a".repeat(100),
            key: "k".into(),
        })
        .collect();
    let entries = vec![format!("{}.k", "a".repeat(100)); 10].join(", ");
    assert_eq!(
        secrets_vm(&o).unused_line,
        Some(format!(
            "secrets.toml has entries nothing uses: {}….",
            &entries[..1023]
        ))
    );
    assert!(entries[..1023].ends_with(&"a".repeat(87)));

    // An overview with no plugin and no variable: empty lists, NO_VARIABLES_TEXT.
    let mut o = design_overview();
    o.plugins.clear();
    o.agent_env.clear();
    o.providers.clear();
    o.unused.clear();
    let vm = secrets_vm(&o);
    assert!(vm.variables.is_empty() && vm.plugins.is_empty() && vm.providers.is_empty());
    assert_eq!(vm.variables_empty_text, Some(NO_VARIABLES_TEXT));
    assert_eq!((vm.unused_line, vm.sign_in_lines.len()), (None, 0));
}

#[test]
fn the_daemon_s_warning_is_shown_as_it_says_it_and_is_not_a_state() {
    let vm = secrets_vm(&warned_overview());
    let gateway = vm
        .variables
        .iter()
        .find(|row| row.title == "GATEWAY_URL")
        .unwrap();
    assert_eq!(gateway.warning.as_deref(), Some(DAEMON_WARNING));
    assert_eq!((gateway.state, gateway.tone), ("Resolves", StateTone::Ok));
    assert!(vm
        .variables
        .iter()
        .filter(|row| row.title != "GATEWAY_URL")
        .all(|row| row.warning.is_none()));

    // A sentence and a warning with nothing left once cleaned draw no line.
    let mut o = warned_overview();
    o.agent_env[0].message = Some(" \n ".into());
    o.agent_env[0].warning = Some("\u{200b}".into());
    let row = &secrets_vm(&o).variables[0];
    assert_eq!(row.title, "GATEWAY_URL");
    assert_eq!((row.message.clone(), row.warning.clone()), (None, None));
}

#[test]
fn a_file_that_cannot_be_used_is_said_and_no_variable_is_claimed() {
    let vm = secrets_vm(&unusable_overview());
    assert_eq!(
        vm.file_line.as_deref(),
        Some(
            "secrets.toml cannot be used: it is writable by group or others. Nothing resolves \
             until it is fixed."
        )
    );
    assert!(vm.file_unusable);
    assert!(vm.variables.is_empty());
    assert_eq!(vm.variables_empty_text, Some(VARIABLES_UNREADABLE_TEXT));
    assert_eq!(vm.unused_line, None);
    assert_eq!(
        vm.plugins[1].rows[0].message.as_deref(),
        Some(FILE_SENTENCE)
    );
    assert_eq!(vm.plugins[2].rows[0].state, "Not checked");
    // The daemon gives no sentence, or one with nothing left once cleaned.
    let mut o = unusable_overview();
    for message in [None, Some(" \u{202e} ")] {
        o.file.message = message.map(Into::into);
        assert_eq!(
            secrets_vm(&o).file_line.as_deref(),
            Some("secrets.toml cannot be used. Nothing resolves until it is fixed."),
            "{message:?}"
        );
    }

    // A missing file: file_line None, NO_VARIABLES_TEXT.
    let mut o = design_overview();
    o.file.state = FileState::Missing;
    o.agent_env.clear();
    let vm = secrets_vm(&o);
    assert_eq!((vm.file_line, vm.file_unusable), (None, false));
    assert_eq!(vm.variables_empty_text, Some(NO_VARIABLES_TEXT));
}

#[test]
fn a_sign_in_line_shows_for_each_agent_program_a_variable_assigns() {
    assert_eq!(SIGN_IN_RULES.map(|(program, _)| program), ["Claude Code"]);
    let line = "Claude Code signs in with the variables above: none of the daemon's own Claude \
                Code sign-in variables reaches its agents.";
    assert_eq!(sign_in_line("Claude Code"), line);
    let mut o = design_overview();
    o.agent_env.push(variable(
        "CLAUDE_CODE_OAUTH_TOKEN",
        prov("fake-vault", "team/claude"),
    ));
    assert_eq!(secrets_vm(&o).sign_in_lines, [line]);

    // CLAUDE_CONFIG_DIR assigns too; claude_code_oauth_token (lower case)
    // does not. Two variables of one program give its line once.
    let mut o = design_overview();
    o.agent_env.push(variable(
        "CLAUDE_CONFIG_DIR",
        env("SMITHAGENTS_SECRET_A1_CONFIG"),
    ));
    assert_eq!(secrets_vm(&o).sign_in_lines, [line]);
    o.agent_env.push(variable(
        "ANTHROPIC_API_KEY",
        prov("fake-vault", "team/claude"),
    ));
    assert_eq!(secrets_vm(&o).sign_in_lines, [line]);
    let mut o = design_overview();
    o.agent_env.push(variable(
        "claude_code_oauth_token",
        prov("fake-vault", "team/claude"),
    ));
    assert!(secrets_vm(&o).sign_in_lines.is_empty());
}

#[test]
fn the_form_offers_what_the_daemon_accepts() {
    let o = design_overview();
    let vault = PointsTo::Provider {
        plugin_id: "fake-vault".into(),
    };
    assert_eq!(
        points_to_choices(&o, true),
        [
            (PointsTo::Variable, "A variable of the daemon".to_owned()),
            (vault.clone(), "Fake Vault".to_owned()),
        ]
    );
    assert_eq!(
        points_to_choices(&o, false),
        [(PointsTo::Variable, "A variable of the daemon".to_owned())]
    );
    assert_eq!(
        field_label(&PointsTo::Variable, &o, true),
        (
            "Variable name".to_owned(),
            Some("SMITHAGENTS_SECRET_WORK_NPM".to_owned())
        )
    );
    assert_eq!(
        field_label(&vault, &o, true),
        ("Path".to_owned(), Some("team/github-token".to_owned()))
    );
    // A provider that gives no example has no placeholder.
    let mut bare = design_overview();
    bare.providers[0].reference_example = None;
    assert_eq!(field_label(&vault, &bare, true), ("Path".to_owned(), None));
    let gh = secrets_vm(&o).variables[0].clone();
    assert_eq!(
        form_start(gh.prefill.as_ref(), &o, true),
        (vault.clone(), "team/github-token".to_owned())
    );
    assert_eq!(
        form_start(gh.prefill.as_ref(), &o, false),
        (PointsTo::Variable, String::new())
    );
    assert_eq!(
        form_start(None, &o, true),
        (PointsTo::Variable, String::new())
    );
    let npm = secrets_vm(&o).variables[1].clone();
    assert_eq!(
        form_start(npm.prefill.as_ref(), &o, false),
        (PointsTo::Variable, "SMITHAGENTS_SECRET_WORK_NPM".to_owned())
    );
    assert_eq!(
        pointer_of(&PointsTo::Variable, "  SMITHAGENTS_SECRET_A1_X \n"),
        Some(PointerInput::Env {
            name: "SMITHAGENTS_SECRET_A1_X".into()
        })
    );
    assert_eq!(
        pointer_of(&vault, "team/a1"),
        Some(PointerInput::Provider {
            provider: "fake-vault".into(),
            reference: "team/a1".into()
        })
    );
    assert_eq!(pointer_of(&PointsTo::Variable, "   "), None);
    assert_eq!(pointer_of(&vault, ""), None);
    assert_eq!(
        (new_variable_name(" GH_TOKEN "), new_variable_name("")),
        (Some("GH_TOKEN".to_owned()), None)
    );
    assert_eq!(new_variable_name(" \t "), None);

    // A provider origin whose reference holds U+202E prefills nothing.
    let mut odd = design_overview();
    odd.agent_env[0].origin = prov("fake-vault", "team/\u{202e}x");
    let row = secrets_vm(&odd).variables[0].clone();
    assert_eq!(row.prefill, None);
    assert_eq!(
        form_start(row.prefill.as_ref(), &odd, true),
        (PointsTo::Variable, String::new())
    );

    // A provider that is no longer listed: the form starts on the variable.
    let mut gone = design_overview();
    gone.providers.clear();
    assert_eq!(
        form_start(gh.prefill.as_ref(), &gone, true),
        (PointsTo::Variable, String::new())
    );
    assert_eq!(points_to_choices(&gone, true).len(), 1);
}

/// One rule decides the choice in effect, for the field's label and for
/// what Save sends: a provider no longer listed, or one a row may not
/// offer, is the variable for both.
#[test]
fn the_label_and_the_pointer_follow_the_same_choice() {
    let o = design_overview();
    let vault = PointsTo::Provider {
        plugin_id: "fake-vault".into(),
    };
    let variable_label = (
        "Variable name".to_owned(),
        Some("SMITHAGENTS_SECRET_WORK_NPM".to_owned()),
    );
    let env_pointer = Some(PointerInput::Env {
        name: "SMITHAGENTS_SECRET_A1_X".into(),
    });

    // Listed and allowed: both are the provider's.
    assert_eq!(chosen(&vault, &o, true), vault);
    assert_eq!(
        field_label(&vault, &o, true),
        ("Path".to_owned(), Some("team/github-token".to_owned()))
    );
    assert_eq!(
        pointer_of(&chosen(&vault, &o, true), "team/a1"),
        Some(PointerInput::Provider {
            provider: "fake-vault".into(),
            reference: "team/a1".into()
        })
    );

    // Gone from the overview while the form is open: both are the
    // variable's, the field's text kept.
    let mut gone = design_overview();
    gone.providers.clear();
    assert_eq!(chosen(&vault, &gone, true), PointsTo::Variable);
    assert_eq!(field_label(&vault, &gone, true), variable_label);
    assert_eq!(
        pointer_of(&chosen(&vault, &gone, true), "SMITHAGENTS_SECRET_A1_X"),
        env_pointer
    );

    // Not allowed for the row (a provider's own secret): the variable.
    assert_eq!(chosen(&vault, &o, false), PointsTo::Variable);
    assert_eq!(field_label(&vault, &o, false), variable_label);
    assert_eq!(
        pointer_of(&chosen(&vault, &o, false), "SMITHAGENTS_SECRET_A1_X"),
        env_pointer
    );

    // The variable is always itself.
    for (overview, allowed) in [(&o, true), (&o, false), (&gone, true)] {
        assert_eq!(
            chosen(&PointsTo::Variable, overview, allowed),
            PointsTo::Variable
        );
    }
}

/// A pointer is sent only as it will be shown: one the cleaner would show
/// otherwise is not sent, and the field says why.
#[test]
fn a_pointer_that_cannot_be_shown_as_typed_is_not_sent() {
    let vault = PointsTo::Provider {
        plugin_id: "fake-vault".into(),
    };
    let over = "x".repeat(1025);
    for field in [
        "team/a\u{200b}b",
        "team/a\u{202e}b",
        "team/a\nb",
        "team/a  b",
        over.as_str(),
    ] {
        assert_eq!(
            pointer_problem(field),
            Some(POINTER_NOT_AS_TYPED),
            "{field:?}"
        );
        assert_eq!(pointer_of(&vault, field), None, "{field:?}");
        assert_eq!(pointer_of(&PointsTo::Variable, field), None, "{field:?}");
    }

    // An ordinary name, an ordinary reference with one inner space, and a
    // reference at the bound are sent, trimmed.
    let at_bound = "x".repeat(1024);
    for (choice, field, pointer) in [
        (
            PointsTo::Variable,
            " SMITHAGENTS_SECRET_A1_X\n",
            PointerInput::Env {
                name: "SMITHAGENTS_SECRET_A1_X".into(),
            },
        ),
        (
            vault.clone(),
            "team/a b",
            PointerInput::Provider {
                provider: "fake-vault".into(),
                reference: "team/a b".into(),
            },
        ),
        (
            vault.clone(),
            at_bound.as_str(),
            PointerInput::Provider {
                provider: "fake-vault".into(),
                reference: at_bound.clone(),
            },
        ),
    ] {
        assert_eq!(pointer_problem(field), None, "{field:?}");
        assert_eq!(pointer_of(&choice, field), Some(pointer), "{field:?}");
    }
    // An empty field has no problem, and no pointer.
    for field in ["", " \t "] {
        assert_eq!(pointer_problem(field), None);
        assert_eq!(pointer_of(&vault, field), None);
    }
}

/// A name and a reference that hold a line break, a right-to-left override
/// or more characters than a row shows: the row shows each cleaned and cut,
/// sends back the daemon's text as it came, and offers none for editing.
#[test]
fn a_row_shows_the_daemon_s_text_cleaned_and_sends_it_back_as_it_came() {
    let long_name = format!("SMITHAGENTS_SECRET_{}", "A".repeat(200));
    let long_reference = format!("team/{}", "x".repeat(1100));
    let cut_name = format!("{}…", &long_name[..127]);
    let cut_reference = format!("{}…", &long_reference[..1023]);
    let names = [
        ("SMITHAGENTS_SECRET_A1\nX", "SMITHAGENTS_SECRET_A1 X"),
        ("SMITHAGENTS_SECRET_A1\u{202e}X", "SMITHAGENTS_SECRET_A1 X"),
        (long_name.as_str(), cut_name.as_str()),
    ];
    let references = [
        ("team/\na1", "team/ a1"),
        ("team/\u{202e}a1", "team/ a1"),
        (long_reference.as_str(), cut_reference.as_str()),
    ];
    let mut o = design_overview();
    o.agent_env = names
        .iter()
        .map(|(name, _)| variable(name, env(name)))
        .chain(
            references
                .iter()
                .map(|(reference, _)| variable("GH_TOKEN", prov("fake-vault", reference))),
        )
        .collect();
    let vm = secrets_vm(&o);
    for (row, (name, shown)) in vm.variables.iter().zip(names) {
        assert_eq!(row.title, shown);
        assert_eq!(row.origin, format!("Variable {shown}"));
        assert_eq!(row.target, RowTarget::Variable { name: name.into() });
        assert_eq!(row.prefill, None, "{name:?}");
    }
    for (row, (reference, shown)) in vm.variables[names.len()..].iter().zip(references) {
        assert_eq!(row.origin, format!("Fake Vault: {shown}"));
        assert_eq!(row.prefill, None, "{reference:?}");
        assert_eq!(
            form_start(row.prefill.as_ref(), &o, true),
            (PointsTo::Variable, String::new())
        );
    }
    assert_eq!(vm.variables.len(), names.len() + references.len());

    // A plugin's name, a secret's label and its key are shown cleaned; the
    // row's target is the daemon's id and key as they came.
    let mut o = design_overview();
    o.plugins[1].name = "Git\nHub".into();
    o.plugins[1].secrets[0].label = "GitHub\u{202e}sign-in".into();
    o.plugins[1].secrets[0].key = "to\nken".into();
    let group = &secrets_vm(&o).plugins[1];
    assert_eq!(
        (group.plugin_id.as_str(), group.name.as_str()),
        ("github", "Git Hub")
    );
    let row = &group.rows[0];
    assert_eq!(
        (row.title.as_str(), row.key.as_deref()),
        ("GitHub sign-in", Some("to ken"))
    );
    assert_eq!(
        row.target,
        RowTarget::Plugin {
            plugin_id: "github".into(),
            key: "to\nken".into()
        }
    );
}

#[test]
fn a_refusal_shows_the_daemon_s_own_sentence_on_one_clean_line() {
    let said = "A variable's name is a letter or _, then up to 127 letters, digits or _.";
    assert_eq!(
        secret_error_text(&api_error(400, "invalid_variable", said)),
        said
    );
    assert_eq!(
        secret_error_text(&api_error(409, "secrets_file_unusable", FILE_SENTENCE)),
        FILE_SENTENCE
    );
    let long = format!("one\ntwo {}", "é".repeat(400));
    let text = secret_error_text(&api_error(409, "secrets_file_unusable", &long));
    assert!(!text.contains('\n') && text.ends_with('…'));
    assert_eq!(text.chars().count(), 301);
    assert_eq!(
        secret_error_text(&api_error(400, "invalid_pointer", "a\u{202e}b")),
        "a b"
    );
    assert_eq!(
        secret_error_text(&api_error(502, "http_502", "<html>a proxy</html>")),
        "The daemon could not do that."
    );
    assert_eq!(
        secret_error_text(&api_error(400, "invalid_pointer", " \u{202e} ")),
        "The daemon could not do that.",
        "a sentence with nothing to show"
    );
    assert_eq!(
        secret_error_text(&LinkError::NotConnected),
        "Not connected to the daemon"
    );
    assert_eq!(
        secret_error_text(&LinkError::Stopped),
        "The daemon link has stopped"
    );
    // A transport failure is the shell's sentence: none of its detail (the
    // request's address can hold a variable's name).
    assert_eq!(
        secret_error_text(&LinkError::Client(ClientError::Transport(
            "http://127.0.0.1:1/v1/secrets/agent-env/SECRET".to_owned()
        ))),
        "Could not reach the daemon"
    );
    let ws = LinkError::Client(ClientError::WebSocket("connection closed".to_owned()));
    assert_eq!(secret_error_text(&ws), "Could not reach the daemon");
    let file = LinkError::Client(ClientError::File {
        path: "/path/to/file".into(),
        source: std::io::Error::other("gone"),
    });
    assert_eq!(
        secret_error_text(&file),
        "A file to upload could not be opened"
    );
}

#[test]
fn the_container_push_token_is_a_row_of_its_own() {
    let before = secrets_vm(&design_overview());
    assert_eq!(
        before.container_git, None,
        "a file without the table shows none"
    );
    let vm = secrets_vm(&overview_with_container_git(SecretState::Ok));
    assert_eq!(
        vm.container_git,
        Some(ContainerGitVm {
            origin: origin_text(&command("gh", 2), &[]),
            state: "Resolves",
            tone: StateTone::Ok,
            message: None,
            warning: None,
        })
    );
    assert_eq!(
        SecretsVm {
            container_git: None,
            ..vm
        },
        before,
        "nothing else changed"
    );
}

#[test]
fn the_push_token_s_sentence_is_shown_cleaned() {
    let mut o = overview_with_container_git(SecretState::SignedOut);
    if let Some(token) = o.container_git.as_mut() {
        token.message = Some("gh has no login on this computer\n".into());
        token.warning = Some("\u{200b}".into());
    }
    let row = secrets_vm(&o)
        .container_git
        .unwrap_or_else(|| panic!("the push token has a row"));
    assert_eq!((row.state, row.tone), ("Not signed in", StateTone::Warn));
    assert_eq!(
        row.message.as_deref(),
        Some("gh has no login on this computer")
    );
    assert_eq!(row.warning, None, "nothing left once cleaned draws no line");
}

#[test]
fn the_push_token_s_texts_are_the_design_s() {
    assert_eq!(CONTAINER_GIT_CAPTION, "Delivering from containers");
    assert_eq!(
        CONTAINER_GIT_HELP,
        "The token used to deliver a container agent's changes, from [container_git] in secrets.toml, given only to its host. A repository on another host is delivered with the sign-in of the plugin that serves that host on this runtime. No agent is given either. Edit secrets.toml to change it."
    );
}
