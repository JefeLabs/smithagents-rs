use std::collections::BTreeMap;

use serde_json::json;
use smithagents_plugin_protocol::*;

const SAMPLE: &str = r#"
id = "github"
name = "GitHub"
version = "0.1.0"
contract = 1
host = "wasm"
entry = "smithagents_plugin_github_wasm.wasm"
hosts = ["api.github.com"]

[[secrets]]
key = "token"
label = "Personal access token"

[[settings]]
key = "repositories"
label = "Repositories (owner/name)"
kind = "list"
required = true

[[resources]]
kind = "issue"
label = "Issues"
interval_secs = 300
"#;

fn with(extra_top: &str, tail: &str) -> String {
    format!(
        "id = \"github\"\nname = \"GitHub\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n{extra_top}\n{tail}"
    )
}

fn err(text: &str) -> ManifestError {
    Manifest::parse(text).unwrap_err()
}

/// A part of a manifest, made the way code outside the crate makes one: by
/// reading it. The declaration types can gain fields, so they cannot be
/// written out as literals here.
fn decl<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> T {
    serde_json::from_value(value).unwrap()
}

#[test]
fn sample_parses() {
    let m = Manifest::parse(SAMPLE).unwrap();
    assert_eq!(m.id().to_string(), "github");
    assert_eq!(m.name(), "GitHub");
    assert_eq!(m.version(), &semver::Version::new(0, 1, 0));
    assert_eq!(m.contract(), 1);
    assert_eq!(m.host(), HostMode::Wasm);
    assert_eq!(m.entry(), Some("smithagents_plugin_github_wasm.wasm"));
    assert_eq!(m.hosts(), vec!["api.github.com"]);
    let secret: SecretDecl = decl(json!({
        "key": "token",
        "label": "Personal access token",
        "hosts": ["api.github.com"],
    }));
    assert_eq!(m.secrets(), vec![secret]);
    assert_eq!(m.secrets()[0].help, None);
    assert_eq!(m.secrets()[0].from_command, None);
    assert_eq!(m.settings().len(), 1);
    assert_eq!(m.settings()[0].kind, SettingKind::List);
    assert!(m.settings()[0].required);
    let resource: ResourceDecl = decl(json!({
        "kind": "issue",
        "label": "Issues",
        "interval_secs": 300,
    }));
    assert_eq!(m.resources(), vec![resource]);
}

#[test]
fn unknown_keys_are_noted_in_forward_compat_and_rejected_in_strict() {
    let cases = [
        (with("bogus = 1", ""), "bogus"),
        (
            with(
                "hosts = [\"api.github.com\"]",
                "[[secrets]]\nkey = \"t\"\nlabel = \"T\"\nbogus = 1\n",
            ),
            "secrets[0].bogus",
        ),
        (
            AGENT.replace("default_model = ", "bogus = 1\ndefault_model = "),
            "provides.agent.bogus",
        ),
        (
            AGENT.replace("adapter = \"agy\"\n", "adapter = \"agy\"\nbogus = 1\n"),
            "provides.agent.command.bogus",
        ),
        (with("", "[provides.runtime]\n"), "provides.runtime"),
    ];
    for (text, expected_path) in cases {
        let m = Manifest::parse(&text).unwrap();
        assert!(
            m.notes()
                .iter()
                .any(|n| matches!(n, ManifestNote::UnknownField { path } if path == expected_path)),
            "{text}\nnotes: {:?}",
            m.notes()
        );
        assert_eq!(
            Manifest::parse_strict(&text).unwrap_err(),
            ManifestError::UnknownField {
                path: expected_path.into()
            },
            "{text}"
        );
    }
}

#[test]
fn bad_ids() {
    for id in ["GitHub", "a", &"a".repeat(33), "git--hub", "github-"] {
        let text = SAMPLE.replace("id = \"github\"", &format!("id = \"{id}\""));
        assert!(matches!(err(&text), ManifestError::Toml { .. }), "{id}");
    }
    assert!("ab".parse::<PluginId>().is_ok());
    assert!("a".repeat(32).parse::<PluginId>().is_ok());
    assert!("a".parse::<PluginId>().is_err());
}

#[test]
fn plugin_id_rules() {
    for ok in ["ab", "a-b", "a1", "github-api", "a-1-b", &"a".repeat(32)] {
        assert!(ok.parse::<PluginId>().is_ok(), "{ok:?}");
    }
    for bad in [
        "a",
        "a--b",
        "ab-",
        "-ab",
        "1ab",
        "Ab",
        "a_b",
        "a.b",
        &"a".repeat(33),
    ] {
        assert!(bad.parse::<PluginId>().is_err(), "{bad:?}");
    }
}

#[test]
fn secret_key_rules() {
    let long = "k".repeat(65);
    for key in [
        "Token", "1token", "to--ken", "token-", "-token", "to_ken", "to.ken", "", &long,
    ] {
        let text = SAMPLE.replace("key = \"token\"", &format!("key = \"{key}\""));
        assert_eq!(
            err(&text),
            ManifestError::BadSecretKey(key.into()),
            "{key:?}"
        );
    }
    let longest = "k".repeat(64);
    for key in ["t", "api-key", "k2", "a-b-c", &longest] {
        let text = SAMPLE.replace("key = \"token\"", &format!("key = \"{key}\""));
        assert_eq!(Manifest::parse(&text).unwrap().secrets()[0].key, key);
    }
}

#[test]
fn setting_keys_and_resource_kinds() {
    let long = "k".repeat(65);
    for name in ["Repos", "1repos", "re pos", "re.pos", "_repos", "", &long] {
        let text = SAMPLE.replace("key = \"repositories\"", &format!("key = \"{name}\""));
        assert_eq!(
            err(&text),
            ManifestError::BadSettingKey(name.into()),
            "{name:?}"
        );
        let text = SAMPLE.replace("kind = \"issue\"", &format!("kind = \"{name}\""));
        assert_eq!(
            err(&text),
            ManifestError::BadResourceKind(name.into()),
            "{name:?}"
        );
    }
    let longest = "k".repeat(64);
    for name in ["r", "pull_request", "pull-request", "k9", "a__b", &longest] {
        let text = SAMPLE.replace("key = \"repositories\"", &format!("key = \"{name}\""));
        Manifest::parse(&text).unwrap();
        let text = SAMPLE.replace("kind = \"issue\"", &format!("kind = \"{name}\""));
        Manifest::parse(&text).unwrap();
    }
}

#[test]
fn a_secret_without_hosts_is_bound_to_the_only_host() {
    let m = Manifest::parse(SAMPLE).unwrap();
    assert_eq!(m.secrets()[0].hosts, vec!["api.github.com"]);
}

#[test]
fn a_secret_must_name_its_hosts_unless_there_is_exactly_one() {
    let two = SAMPLE.replace(
        r#"hosts = ["api.github.com"]"#,
        r#"hosts = ["api.github.com", "uploads.github.com"]"#,
    );
    assert_eq!(
        err(&two),
        ManifestError::SecretHostsRequired("token".into())
    );
    let none = SAMPLE.replace("hosts = [\"api.github.com\"]\n", "");
    assert_eq!(
        err(&none),
        ManifestError::SecretHostsRequired("token".into())
    );
    let empty = two.replace(
        "label = \"Personal access token\"",
        "label = \"Personal access token\"\nhosts = []",
    );
    assert_eq!(
        err(&empty),
        ManifestError::SecretHostsRequired("token".into())
    );

    let bound = two.replace(
        "label = \"Personal access token\"",
        "label = \"Personal access token\"\nhosts = [\"API.github.com\"]",
    );
    let m = Manifest::parse(&bound).unwrap();
    assert_eq!(m.secrets()[0].hosts, vec!["api.github.com"]);
}

#[test]
fn a_secret_host_must_be_a_manifest_host() {
    let stray = SAMPLE.replace(
        "label = \"Personal access token\"",
        "label = \"Personal access token\"\nhosts = [\"api.github.com\", \"evil.example\"]",
    );
    assert_eq!(
        err(&stray),
        ManifestError::SecretHostNotDeclared {
            key: "token".into(),
            host: "evil.example".into()
        }
    );
    let malformed = SAMPLE.replace(
        "label = \"Personal access token\"",
        "label = \"Personal access token\"\nhosts = [\"*github.com\"]",
    );
    assert_eq!(
        err(&malformed),
        ManifestError::BadHost("*github.com".into())
    );
}

#[test]
fn contract_must_be_supported() {
    let zero = SAMPLE.replace("contract = 1", "contract = 0");
    assert_eq!(err(&zero), ManifestError::UnsupportedContract(0));
    let two = SAMPLE.replace("contract = 1", "contract = 2");
    assert!(Manifest::parse(&two).is_ok());
    let three = SAMPLE.replace("contract = 1", "contract = 3");
    assert!(Manifest::parse(&three).is_ok());
    let four = SAMPLE.replace("contract = 1", "contract = 4");
    assert_eq!(err(&four), ManifestError::UnsupportedContract(4));
}

#[test]
fn entry_rules() {
    let no_entry = SAMPLE.replace("entry = \"smithagents_plugin_github_wasm.wasm\"\n", "");
    assert_eq!(err(&no_entry), ManifestError::EntryRequired(HostMode::Wasm));
    let slash = SAMPLE.replace("smithagents_plugin_github_wasm.wasm", "sub/plugin.wasm");
    assert!(matches!(err(&slash), ManifestError::BadEntry(_)));
    let dots = SAMPLE.replace("smithagents_plugin_github_wasm.wasm", "..");
    assert!(matches!(err(&dots), ManifestError::BadEntry(_)));
}

#[test]
fn legacy_and_unknown_hosts_yield_explicit_diagnostics() {
    let dylib = SAMPLE.replace("host = \"wasm\"", "host = \"dylib\"");
    let dylib_err = err(&dylib);
    assert_eq!(
        dylib_err,
        ManifestError::UnsupportedHost {
            host: "dylib".into(),
            hint: "native dylib plugins were retired; build as host = \"wasm\"",
        }
    );
    assert_eq!(dylib_err.rule(), "native dylib plugins are not supported");

    let process = SAMPLE.replace("host = \"wasm\"", "host = \"process\"");
    let process_err = err(&process);
    assert_eq!(
        process_err,
        ManifestError::UnsupportedHost {
            host: "process".into(),
            hint: "process plugins are not supported in this build",
        }
    );
    assert_eq!(process_err.rule(), "this host mode is not supported");

    let unknown = SAMPLE.replace("host = \"wasm\"", "host = \"secret-host-text\"");
    let unknown_err = err(&unknown);
    assert_eq!(
        unknown_err,
        ManifestError::UnknownHost("secret-host-text".into())
    );
    assert_eq!(unknown_err.rule(), "the host mode is not known");
    assert!(!unknown_err.rule().contains("secret-host-text"));
}

#[test]
fn bad_hosts() {
    for h in [
        "https://api.github.com",
        "api.github.com:443",
        "*.com",
        "*github.com",
        "a.*.com",
        "*",
        "127.0.0.1",
        "[::1]",
        "api.github.com.",
        "",
        // No dot, or a last label that does not start with a letter: names a
        // resolver or URL parser may read as an address.
        "localhost",
        "0x7f.0x0.0x0.0x1",
        "127.1",
        "a.0x1",
        "a.1b",
        "a..com",
        "-a.com",
        "a-.com",
        "a.com-",
        "a_b.com",
    ] {
        let text = SAMPLE.replace("api.github.com", h);
        assert_eq!(err(&text), ManifestError::BadHost(h.to_string()), "{h:?}");
    }
}

#[test]
fn good_hosts() {
    for h in [
        "api.github.com",
        "*.github.com",
        "*.s3.us-east-1.amazonaws.com",
        "fixture.invalid",
        "a.b",
        "x1.example",
        "a-b.c-d.org",
        "1password.com",
        "example.xn--p1ai",
    ] {
        let text = SAMPLE.replace("api.github.com", h);
        assert_eq!(Manifest::parse(&text).unwrap().hosts(), vec![h], "{h:?}");
    }
}

#[test]
fn hosts_are_lower_cased() {
    let text = SAMPLE.replace("api.github.com", "API.GitHub.com");
    assert_eq!(
        Manifest::parse(&text).unwrap().hosts(),
        vec!["api.github.com"]
    );
}

#[test]
fn duplicates() {
    let secrets = format!("{SAMPLE}\n[[secrets]]\nkey = \"token\"\nlabel = \"Again\"\n");
    assert_eq!(
        err(&secrets),
        ManifestError::DuplicateSecret("token".into())
    );
    let settings = format!(
        "{SAMPLE}\n[[settings]]\nkey = \"repositories\"\nlabel = \"Again\"\nkind = \"bool\"\n"
    );
    assert_eq!(
        err(&settings),
        ManifestError::DuplicateSetting("repositories".into())
    );
    let resources = format!(
        "{SAMPLE}\n[[resources]]\nkind = \"issue\"\nlabel = \"Again\"\ninterval_secs = 60\n"
    );
    assert_eq!(
        err(&resources),
        ManifestError::DuplicateResource("issue".into())
    );
}

#[test]
fn interval_bounds() {
    for secs in [59, 86_401] {
        let text = SAMPLE.replace("interval_secs = 300", &format!("interval_secs = {secs}"));
        assert_eq!(
            err(&text),
            ManifestError::BadInterval {
                kind: "issue".into(),
                secs
            }
        );
    }
    for secs in [60, 86_400] {
        let text = SAMPLE.replace("interval_secs = 300", &format!("interval_secs = {secs}"));
        Manifest::parse(&text).unwrap();
    }
}

#[test]
fn default_of_wrong_kind_is_rejected() {
    let text = SAMPLE.replace(
        "required = true",
        "required = true\ndefault = \"owner/name\"",
    );
    assert_eq!(err(&text), ManifestError::BadDefault("repositories".into()));
    let ok = SAMPLE.replace("required = true", "required = true\ndefault = [\"a/b\"]");
    Manifest::parse(&ok).unwrap();
}

// ------------------------------------------------------------- shown text

/// The error for `field` holding text that cannot be shown as it is.
fn bad_text(field: &str, max: usize) -> ManifestError {
    ManifestError::BadText {
        field: field.into(),
        max,
    }
}

#[test]
fn names_labels_and_help_are_plain_short_text() {
    let long = "x".repeat(129);
    let long_help = "x".repeat(513);
    // (text replaced in COMMANDS_SAMPLE, the field the error names, its cap)
    let fields = [
        ("name = \"GitHub\"", "name = \"{}\"", "name", 128),
        (
            "label = \"GitHub CLI\"",
            "label = \"{}\"",
            "command \"gh\" label",
            128,
        ),
        (
            "label = \"GitHub sign-in\"",
            "label = \"{}\"",
            "secret \"token\" label",
            128,
        ),
        (
            "help = \"Run: gh auth login\"",
            "help = \"{}\"",
            "secret \"token\" help",
            512,
        ),
    ];
    for (from, to, field, max) in fields {
        let too_long = if max == 512 { &long_help } else { &long };
        for bad in [
            "",
            "   ",
            too_long.as_str(),
            "two\\nlines",
            "tab\\there",
            "esc \\u001b[31m",
            "bidi \\u202e",
            "sep \\u2028",
            "zero\\u200bwidth",
            "joined 👩\\u200d💻",
            "filler \\u3164",
        ] {
            let text = COMMANDS_SAMPLE.replace(from, &to.replace("{}", bad));
            assert_eq!(err(&text), bad_text(field, max), "{field}: {bad:?}");
        }
        // The cap itself is fine, counted in characters, not bytes.
        let at_cap = "é".repeat(max);
        let text = COMMANDS_SAMPLE.replace(from, &to.replace("{}", &at_cap));
        Manifest::parse(&text).unwrap();
    }

    let setting = SAMPLE.replace("label = \"Repositories (owner/name)\"", "label = \"a\\rb\"");
    assert_eq!(
        err(&setting),
        bad_text("setting \"repositories\" label", 128)
    );
    let resource = SAMPLE.replace("label = \"Issues\"", "label = \"\"");
    assert_eq!(err(&resource), bad_text("resource \"issue\" label", 128));
}

#[test]
fn a_refused_text_is_said_to_hold_hidden_characters() {
    // A zero-width space is no control character, and is refused all the same.
    let text = with(
        "",
        "[[resources]]\nkind = \"issue\"\nlabel = \"Issues\"\ninterval_secs = 300\n\n\
         [[tools]]\nid = \"issues\"\nlabel = \"Iss\\u200bues\"\nresource = \"issue\"\n",
    );
    let e = err(&text);
    assert_eq!(e, bad_text("tool \"issues\" label", 128));
    assert!(e.to_string().contains("hidden characters"), "{e}");
    assert!(e.rule().contains("hidden characters"), "{}", e.rule());
}

#[test]
fn a_bad_text_error_never_quotes_the_text() {
    let text = COMMANDS_SAMPLE.replace("name = \"GitHub\"", "name = \"SECRET-ish\\u0007\"");
    let e = err(&text);
    assert!(!e.to_string().contains("SECRET-ish"), "{e}");
    assert!(!format!("{e:?}").contains("SECRET-ish"), "{e:?}");
}

// --------------------------------------------------------------- commands

const COMMANDS_SAMPLE: &str = r#"
id = "github"
name = "GitHub"
version = "0.1.0"
contract = 1
host = "wasm"
entry = "smithagents_plugin_github_wasm.wasm"
hosts = ["api.github.com"]

[[commands]]
name = "gh"
label = "GitHub CLI"
min_version = "2.40.0"
install_url = "https://cli.github.com"
install = { mise = "gh", brew = "gh" }

[[secrets]]
key = "token"
label = "GitHub sign-in"
help = "Run: gh auth login"
from_command = { command = "gh", args = ["auth", "token"] }
"#;

#[test]
fn the_commands_sample_parses() {
    let m = Manifest::parse(COMMANDS_SAMPLE).unwrap();
    let command: CommandDecl = decl(json!({
        "name": "gh",
        "label": "GitHub CLI",
        "min_version": "2.40.0",
        // Stored in its normal form.
        "install_url": "https://cli.github.com/",
        "install": { "brew": "gh", "mise": "gh" },
    }));
    assert_eq!(m.commands(), vec![command]);
    assert_eq!(
        m.commands()[0].min_version,
        Some(semver::Version::new(2, 40, 0))
    );
    let source: CommandSource = decl(json!({ "command": "gh", "args": ["auth", "token"] }));
    assert_eq!(m.secrets()[0].from_command, Some(source));
    assert_eq!(m.secrets()[0].help.as_deref(), Some("Run: gh auth login"));
}

#[test]
fn commands_are_optional_and_so_are_their_details() {
    let m = Manifest::parse(SAMPLE).unwrap();
    assert!(m.commands().is_empty());
    assert_eq!(m.secrets()[0].from_command, None);

    let bare = with("", "[[commands]]\nname = \"jq\"\nlabel = \"jq\"\n");
    let m = Manifest::parse(&bare).unwrap();
    assert_eq!(m.commands()[0].min_version, None);
    assert_eq!(m.commands()[0].install_url, None);
    assert!(m.commands()[0].install.is_empty());

    let no_args = COMMANDS_SAMPLE.replace(", args = [\"auth\", \"token\"]", "");
    let m = Manifest::parse(&no_args).unwrap();
    assert_eq!(
        m.secrets()[0].from_command.as_ref().unwrap().args,
        Vec::<String>::new()
    );
}

#[test]
fn from_command_must_name_a_declared_command() {
    let text = COMMANDS_SAMPLE.replace("command = \"gh\"", "command = \"hub\"");
    assert_eq!(
        err(&text),
        ManifestError::UnknownCommand {
            key: "token".into(),
            command: "hub".into()
        }
    );
    let undeclared =
        COMMANDS_SAMPLE.replace("[[commands]]\nname = \"gh\"", "[[commands]]\nname = \"jq\"");
    assert!(matches!(
        err(&undeclared),
        ManifestError::UnknownCommand { .. }
    ));
}

#[test]
fn a_command_name_is_a_bare_executable_name() {
    let long = "g".repeat(33);
    for name in [
        "bin/gh",
        "/usr/bin/gh",
        "../gh",
        "gh.exe",
        "GH",
        "1gh",
        "-gh",
        "g h",
        "",
        &long,
    ] {
        let text = COMMANDS_SAMPLE
            .replace("name = \"gh\"", &format!("name = {name:?}"))
            .replace("command = \"gh\"", &format!("command = {name:?}"));
        assert_eq!(
            err(&text),
            ManifestError::BadCommandName(name.into()),
            "{name:?}"
        );
    }
    let longest = "g".repeat(32);
    for name in ["g", "gh", "my_cmd-2", "a-", "a__b", &longest] {
        let text = COMMANDS_SAMPLE
            .replace("name = \"gh\"", &format!("name = {name:?}"))
            .replace("command = \"gh\"", &format!("command = {name:?}"));
        assert_eq!(Manifest::parse(&text).unwrap().commands()[0].name, name);
    }
}

#[test]
fn command_names_are_unique() {
    let text = format!("{COMMANDS_SAMPLE}\n[[commands]]\nname = \"gh\"\nlabel = \"Again\"\n");
    assert_eq!(err(&text), ManifestError::DuplicateCommand("gh".into()));
}

#[test]
fn a_bad_min_version_is_refused() {
    for v in ["2.40", "latest", "v2.40.0", ""] {
        let text =
            COMMANDS_SAMPLE.replace("min_version = \"2.40.0\"", &format!("min_version = {v:?}"));
        assert!(matches!(err(&text), ManifestError::Toml { .. }), "{v:?}");
    }
}

#[test]
fn install_specs_are_plain_package_names() {
    let long = "a".repeat(129);
    for spec in [
        "-g",
        "--global",
        "gh; rm -rf ~",
        "gh rm",
        " gh",
        "gh\n",
        "$(id)",
        "`id`",
        "",
        "@gh",
        &long,
    ] {
        for installer in ["mise", "brew"] {
            let text = COMMANDS_SAMPLE.replace(
                "install = { mise = \"gh\", brew = \"gh\" }",
                &format!("install = {{ {installer} = {spec:?} }}"),
            );
            let e = err(&text);
            assert_eq!(
                e,
                ManifestError::BadInstall("gh".into()),
                "{installer} {spec:?}"
            );
            // The refused value is not repeated: it is file text.
            if !spec.is_empty() {
                assert!(!e.to_string().contains(spec), "{e}");
            }
        }
    }
    let longest = "a".repeat(128);
    for spec in [
        "gh",
        "github-cli@2.40.1",
        "aqua:cli/cli",
        "cargo:ripgrep@latest",
        "npm:prettier@3",
        "GitHub.cli",
        "A1._:/@-",
        &longest,
    ] {
        let text = COMMANDS_SAMPLE.replace(
            "install = { mise = \"gh\", brew = \"gh\" }",
            &format!("install = {{ mise = {spec:?} }}"),
        );
        assert_eq!(
            Manifest::parse(&text).unwrap().commands()[0].install["mise"],
            spec,
            "{spec:?}"
        );
    }
    for installer in ["Brew", "1brew", "br ew", "\"\""] {
        let text = COMMANDS_SAMPLE.replace("brew = \"gh\"", &format!("{installer} = \"gh\""));
        assert!(
            matches!(
                Manifest::parse(&text),
                Err(ManifestError::BadInstall(_) | ManifestError::Toml { .. })
            ),
            "{installer}"
        );
    }
}

#[test]
fn an_install_url_is_an_https_url() {
    for url in [
        "http://cli.github.com",
        "javascript:alert(1)",
        "cli.github.com",
        "https://",
        "file:///etc/passwd",
        "",
        // Whitespace or control characters anywhere, even where a URL
        // parser would strip or encode them (TOML escapes, so the value
        // reaches the manifest check rather than the TOML parser).
        " https://cli.github.com",
        "https://cli.github.com/a b",
        "https://cli.github.com/\\t",
        "https://cli.github.com/\\u007F",
        "https://cli.github.com/\\n",
        "https://cli.github.com\\r",
    ] {
        let text = COMMANDS_SAMPLE.replace("https://cli.github.com", url);
        assert_eq!(
            err(&text),
            ManifestError::BadInstallUrl("gh".into()),
            "{url:?}"
        );
    }
    let long = format!("https://cli.github.com/{}", "a".repeat(2048));
    let text = COMMANDS_SAMPLE.replace("https://cli.github.com", &long);
    assert_eq!(err(&text), ManifestError::BadInstallUrl("gh".into()));
    for (given, stored) in [
        (
            "https://cli.github.com/manual/installation",
            "https://cli.github.com/manual/installation",
        ),
        ("HTTPS://CLI.GitHub.com", "https://cli.github.com/"),
        (
            "https://cli.github.com/a/../b?x=1",
            "https://cli.github.com/b?x=1",
        ),
    ] {
        let ok = COMMANDS_SAMPLE.replace("https://cli.github.com", given);
        assert_eq!(
            Manifest::parse(&ok).unwrap().commands()[0]
                .install_url
                .as_deref(),
            Some(stored),
            "{given:?}"
        );
    }
}

#[test]
fn unknown_keys_are_noted_in_commands_and_from_command() {
    let command = COMMANDS_SAMPLE.replace(
        "label = \"GitHub CLI\"",
        "label = \"GitHub CLI\"\npath = \"/bin/gh\"",
    );
    assert!(Manifest::parse(&command)
        .unwrap()
        .notes()
        .iter()
        .any(|n| matches!(n, ManifestNote::UnknownField { path } if path == "commands[0].path")));
    assert_eq!(
        Manifest::parse_strict(&command).unwrap_err(),
        ManifestError::UnknownField {
            path: "commands[0].path".into()
        }
    );
    let source = COMMANDS_SAMPLE.replace("command = \"gh\",", "command = \"gh\", shell = true,");
    assert!(Manifest::parse(&source)
        .unwrap()
        .notes()
        .iter()
        .any(|n| matches!(
            n,
            ManifestNote::UnknownField { path } if path == "secrets[0].from_command.shell"
        )));
    assert_eq!(
        Manifest::parse_strict(&source).unwrap_err(),
        ManifestError::UnknownField {
            path: "secrets[0].from_command.shell".into()
        }
    );
}

/// The smallest valid manifest with one host, for a test to add tables to.
const BASE: &str = "id = \"github\"\nname = \"GitHub\"\nversion = \"0.1.0\"\ncontract = 1\n\
                    host = \"in-process\"\nhosts = [\"api.github.com\"]\n\n";

#[test]
fn commands_are_declared_with_commands_and_the_old_key_is_refused() {
    let new = BASE.to_owned()
        + "[[commands]]\nname = \"gh\"\nlabel = \"GitHub CLI\"\n\n\
           [[secrets]]\nkey = \"token\"\nlabel = \"Sign-in\"\n\
           from_command = { command = \"gh\", args = [\"auth\", \"token\"] }\n";
    let m = Manifest::parse(&new).unwrap();
    assert_eq!(m.commands()[0].name, "gh");
    assert_eq!(m.secrets()[0].from_command.as_ref().unwrap().command, "gh");

    let old = BASE.to_owned() + "[[tools]]\nname = \"gh\"\nlabel = \"GitHub CLI\"\n";
    assert!(matches!(
        Manifest::parse(&old),
        Err(ManifestError::Toml { .. })
    ));
}

fn settings_manifest() -> Manifest {
    let text = with(
        "",
        r#"
[[settings]]
key = "repositories"
label = "Repos"
kind = "list"
required = true

[[settings]]
key = "title"
label = "Title"
kind = "text"
default = "hello"

[[settings]]
key = "archived"
label = "Archived"
kind = "bool"
"#,
    );
    Manifest::parse(&text).unwrap()
}

#[test]
fn settings_fill_defaults() {
    let m = settings_manifest();
    let out = m
        .validate_settings(&json!({"repositories": ["a/b"]}))
        .unwrap();
    assert_eq!(out, json!({"repositories": ["a/b"], "title": "hello"}));
    let out = m
        .validate_settings(&json!({"repositories": [], "title": "x", "archived": true}))
        .unwrap();
    assert_eq!(
        out,
        json!({"repositories": [], "title": "x", "archived": true})
    );
}

#[test]
fn settings_errors() {
    let m = settings_manifest();
    assert_eq!(
        m.validate_settings(&json!({})).unwrap_err(),
        SettingsError::Missing("repositories".into())
    );
    assert_eq!(
        m.validate_settings(&json!({"repositories": "a/b"}))
            .unwrap_err(),
        SettingsError::WrongKind {
            key: "repositories".into(),
            expected: SettingKind::List
        }
    );
    assert_eq!(
        m.validate_settings(&json!({"repositories": [1]}))
            .unwrap_err(),
        SettingsError::WrongKind {
            key: "repositories".into(),
            expected: SettingKind::List
        }
    );
    assert_eq!(
        m.validate_settings(&json!({"repositories": [], "archived": "yes"}))
            .unwrap_err(),
        SettingsError::WrongKind {
            key: "archived".into(),
            expected: SettingKind::Bool
        }
    );
    assert_eq!(
        m.validate_settings(&json!({"repositories": [], "extra": 1}))
            .unwrap_err(),
        SettingsError::Unknown("extra".into())
    );
    assert_eq!(
        m.validate_settings(&json!([])).unwrap_err(),
        SettingsError::NotAnObject
    );
}

#[test]
fn a_rule_sentence_quotes_nothing_from_the_file() {
    // `Display` names the offending host, key or entry, which is text from
    // the file; `rule` is for where that must not be shown.
    let cases = [
        with("hosts = [\"bad_host_from_the_file\"]", ""),
        with("entry = \"../from-the-file\"", ""),
        with(
            "",
            "[[settings]]\nkey = \"From The File\"\nlabel = \"L\"\nkind = \"text\"\n",
        ),
    ];
    for text in cases {
        let e = err(&text);
        let shown = e.to_string().to_lowercase();
        assert!(shown.contains("from") && shown.contains("the"), "{shown}");
        let rule = e.rule();
        assert!(!rule.to_lowercase().contains("from"), "{rule}");
        assert!(!rule.contains('"'), "{rule}");
    }
    assert_eq!(
        err(&with("hosts = [\"bad_host_from_the_file\"]", "")).rule(),
        "a host name is not valid"
    );
}

#[test]
fn a_setting_kind_is_named_as_a_manifest_writes_it() {
    for kind in [SettingKind::Text, SettingKind::List, SettingKind::Bool] {
        assert_eq!(serde_json::to_value(kind).unwrap(), json!(kind.name()));
    }
}

// ------------------------------------------- command variables and providers

/// The fake vault: a command given a secret as a variable, the secret it
/// needs, and the secrets role with its command binding.
const VAULT: &str = r#"
id = "fake-vault"
name = "Fake Vault"
version = "0.1.0"
contract = 1
host = "in-process"

[[commands]]
name = "fake-vault"
label = "Fake Vault CLI"
env = { FAKE_VAULT_CONFIG = "config" }

[[secrets]]
key = "config"
label = "Device configuration"
help = "Set FAKE_VAULT_CONFIG where the daemon starts."

[provides.secrets]
reference_label = "Path"
reference_example = "team/github-token"

[provides.secrets.command]
name = "fake-vault"
args = ["get", "{reference}"]
timeout_secs = 10
not_found_exit = [3]
signed_out_exit = [4]
"#;

/// `text` without its `[provides.secrets.command]` table, the last one.
fn no_binding(text: &str) -> String {
    let (head, _) = text.split_once("[provides.secrets.command]").unwrap();
    head.to_owned()
}

/// `text` with a manifest `hosts` line, after its `host` line.
fn with_hosts(text: &str, hosts: &str) -> String {
    text.replace(
        "host = \"in-process\"\n",
        &format!("host = \"in-process\"\nhosts = {hosts}\n"),
    )
}

/// `text` with `table` added before its `[provides.secrets]`.
fn before_role(text: &str, table: &str) -> String {
    text.replace(
        "[provides.secrets]\n",
        &format!("{table}\n[provides.secrets]\n"),
    )
}

/// The binding of a manifest that declares the secrets role.
fn binding(m: &Manifest) -> &SecretsCommand {
    m.provides()
        .secrets
        .as_ref()
        .unwrap()
        .command
        .as_ref()
        .unwrap()
}

#[test]
fn the_fake_vault_manifest_parses() {
    let m = Manifest::parse(VAULT).unwrap();
    assert_eq!(
        m.commands()[0].env,
        BTreeMap::from([("FAKE_VAULT_CONFIG".into(), "config".into())])
    );
    assert!(
        m.secrets()[0].hosts.is_empty(),
        "named by a command's env: no hosts"
    );
    let role = m.provides().secrets.as_ref().unwrap();
    assert_eq!(
        (
            role.reference_label.as_str(),
            role.reference_example.as_deref()
        ),
        ("Path", Some("team/github-token"))
    );
    let cmd = role.command.as_ref().unwrap();
    assert_eq!((cmd.name.as_str(), cmd.timeout_secs), ("fake-vault", 10));
    assert_eq!(
        (
            cmd.not_found_exit.as_slice(),
            cmd.signed_out_exit.as_slice()
        ),
        (&[3][..], &[4][..])
    );
    assert_eq!(cmd.args_for("team/x").unwrap(), ["get", "team/x"]);
    assert_eq!(cmd.args, ["get", REFERENCE_PLACEHOLDER], "args are kept");

    let bare = VAULT
        .replace("reference_label = \"Path\"", "")
        .replace("reference_example = \"team/github-token\"", "")
        .replace("timeout_secs = 10", "")
        .replace("not_found_exit = [3]", "")
        .replace("signed_out_exit = [4]", "");
    let m = Manifest::parse(&bare).unwrap();
    let role = m.provides().secrets.as_ref().unwrap();
    assert_eq!(role.reference_label, "Reference");
    assert_eq!(role.reference_example, None);
    let cmd = binding(&m);
    assert_eq!(cmd.timeout_secs, 10);
    assert!(cmd.not_found_exit.is_empty() && cmd.signed_out_exit.is_empty());
}

#[test]
fn a_manifest_without_the_new_declarations_has_none() {
    let m = Manifest::parse(COMMANDS_SAMPLE).unwrap();
    assert!(m.commands()[0].env.is_empty());
    assert_eq!(m.provides(), &Provides::default());
    assert_eq!(m.provides().secrets, None);
    assert_eq!(m.provides().agent, None);
    // An empty `[provides]` declares no role.
    let m = Manifest::parse(&format!("{COMMANDS_SAMPLE}\n[provides]\n")).unwrap();
    assert_eq!(m.provides().secrets, None);
    assert_eq!(m.provides().agent, None);
    // And an empty `env` is no variable at all.
    let empty =
        COMMANDS_SAMPLE.replace("label = \"GitHub CLI\"", "label = \"GitHub CLI\"\nenv = {}");
    assert!(Manifest::parse(&empty).unwrap().commands()[0]
        .env
        .is_empty());
}

#[test]
fn a_secret_only_a_command_uses_may_leave_its_hosts_out() {
    for hosts in [r#"["a.example", "b.example"]"#, r#"["a.example"]"#, "[]"] {
        let m = Manifest::parse(&with_hosts(VAULT, hosts)).unwrap();
        // Also with exactly one manifest host (Decision 1).
        assert!(m.secrets()[0].hosts.is_empty(), "{hosts}");
    }

    // A secret no command names keeps the rule it had.
    let token = "[[secrets]]\nkey = \"token\"\nlabel = \"Token\"\n";
    let two = before_role(&with_hosts(VAULT, r#"["a.example", "b.example"]"#), token);
    assert_eq!(
        err(&two),
        ManifestError::SecretHostsRequired("token".into())
    );
    let one = before_role(&with_hosts(VAULT, r#"["a.example"]"#), token);
    let m = Manifest::parse(&one).unwrap();
    assert!(m.secrets()[0].hosts.is_empty());
    assert_eq!(m.secrets()[1].hosts, ["a.example"]);

    // A secret a command names may still list hosts, checked as any are.
    let listed = |hosts: &str| {
        with_hosts(VAULT, r#"["a.example", "b.example"]"#).replace(
            "label = \"Device configuration\"",
            &format!("label = \"Device configuration\"\nhosts = {hosts}"),
        )
    };
    let m = Manifest::parse(&listed(r#"["B.example"]"#)).unwrap();
    assert_eq!(m.secrets()[0].hosts, ["b.example"]);
    assert_eq!(
        err(&listed(r#"["evil.example"]"#)),
        ManifestError::SecretHostNotDeclared {
            key: "config".into(),
            host: "evil.example".into()
        }
    );
}

#[test]
fn each_broken_rule_is_refused_with_its_sentence() {
    for (text, want) in [
        (
            VAULT.replace("FAKE_VAULT_CONFIG = ", "\"1BAD\" = "),
            ManifestError::BadCommandEnvName {
                command: "fake-vault".into(),
                name: "1BAD".into(),
            },
        ),
        (
            VAULT.replace("FAKE_VAULT_CONFIG", "SMITHAGENTS_X"),
            ManifestError::ReservedCommandEnvName {
                command: "fake-vault".into(),
                name: "SMITHAGENTS_X".into(),
            },
        ),
        (
            VAULT.replace("FAKE_VAULT_CONFIG", "DYLD_INSERT_LIBRARIES"),
            ManifestError::ReservedCommandEnvName {
                command: "fake-vault".into(),
                name: "DYLD_INSERT_LIBRARIES".into(),
            },
        ),
        (
            VAULT.replace("FAKE_VAULT_CONFIG", "PATH"),
            ManifestError::ReservedCommandEnvName {
                command: "fake-vault".into(),
                name: "PATH".into(),
            },
        ),
        (
            VAULT.replace("= \"config\" }", "= \"nope\" }"),
            ManifestError::UnknownCommandEnvSecret {
                command: "fake-vault".into(),
                key: "nope".into(),
            },
        ),
        (
            VAULT.replace("args = [\"get\", \"{reference}\"]", "args = [\"get\"]"),
            ManifestError::ProviderReferenceArg,
        ),
        (
            VAULT.replace("args = [\"get\", \"{reference}\"]\n", ""),
            ManifestError::ProviderReferenceArg,
        ),
        (
            VAULT.replace("\"{reference}\"]", "\"{reference}\", \"{reference}\"]"),
            ManifestError::ProviderReferenceArg,
        ),
        (
            VAULT.replace("\"{reference}\"]", "\"--ref={reference}\"]"),
            ManifestError::ProviderReferenceArg,
        ),
        (
            VAULT.replace("\"{reference}\"]", "\"{reference}{reference}\"]"),
            ManifestError::ProviderReferenceArg,
        ),
        (
            VAULT.replace("\"{reference}\"]", "\"{reference}\", \"x{reference}\"]"),
            ManifestError::ProviderReferenceArg,
        ),
        (
            VAULT.replace("timeout_secs = 10", "timeout_secs = 61"),
            ManifestError::ProviderTimeout(61),
        ),
        (
            VAULT.replace("timeout_secs = 10", "timeout_secs = 0"),
            ManifestError::ProviderTimeout(0),
        ),
        (
            VAULT.replace("signed_out_exit = [4]", "signed_out_exit = [3]"),
            ManifestError::ProviderExitCodes,
        ),
        (
            VAULT.replace("not_found_exit = [3]", "not_found_exit = [0]"),
            ManifestError::ProviderExitCodes,
        ),
        (
            VAULT.replace("not_found_exit = [3]", "not_found_exit = [256]"),
            ManifestError::ProviderExitCodes,
        ),
        (
            VAULT.replace(
                "[provides.secrets.command]\nname = \"fake-vault\"",
                "[provides.secrets.command]\nname = \"other\"",
            ),
            ManifestError::ProviderUnknownCommand("other".into()),
        ),
        (no_binding(VAULT), ManifestError::ProviderNeedsCommand),
    ] {
        let e = err(&text);
        assert_eq!(e, want, "{text}");
        let rule = e.rule();
        assert!(!rule.contains('"'), "{rule}");
        for quoted in [
            "fake-vault",
            "1BAD",
            "SMITHAGENTS",
            "DYLD",
            "PATH",
            "nope",
            "other",
        ] {
            assert!(!rule.contains(quoted), "{rule}");
        }
    }

    // 17 variables on one command; 16 is the most.
    let variables = |n: usize| {
        let names: Vec<String> = (0..n).map(|i| format!("V{i} = \"config\"")).collect();
        VAULT.replace("FAKE_VAULT_CONFIG = \"config\"", &names.join(", "))
    };
    assert_eq!(
        err(&variables(17)),
        ManifestError::TooManyCommandEnv("fake-vault".into())
    );
    let m = Manifest::parse(&variables(MAX_COMMAND_ENV)).unwrap();
    assert_eq!(m.commands()[0].env.len(), 16);

    // A secret printed by a command that needs secrets itself; a command
    // whose `env` is empty needs none.
    let printed = VAULT.replace(
        "help = \"Set FAKE_VAULT_CONFIG where the daemon starts.\"",
        "from_command = { command = \"fake-vault\", args = [\"config\"] }",
    );
    assert_eq!(
        err(&printed),
        ManifestError::CommandWithEnvAsSource {
            key: "config".into(),
            command: "fake-vault".into()
        }
    );
    let second = "[[commands]]\nname = \"acme-cli\"\nlabel = \"Acme CLI\"\nenv = {}\n\n\
                  [[secrets]]\nkey = \"token\"\nlabel = \"Token\"\n\
                  from_command = { command = \"acme-cli\", args = [\"token\"] }\n";
    let m = Manifest::parse(&before_role(&with_hosts(VAULT, r#"["a.example"]"#), second)).unwrap();
    assert_eq!(
        m.secrets()[1].from_command.as_ref().unwrap().command,
        "acme-cli"
    );

    // An unknown role or key is noted under `parse` and refused under `parse_strict`.
    let unknown_role = format!("{VAULT}\n[provides.hosts]\nlabel = \"Hosts\"\n");
    assert!(Manifest::parse(&unknown_role)
        .unwrap()
        .notes()
        .iter()
        .any(|n| matches!(n, ManifestNote::UnknownField { path } if path == "provides.hosts")));
    assert_eq!(
        Manifest::parse_strict(&unknown_role).unwrap_err(),
        ManifestError::UnknownField {
            path: "provides.hosts".into()
        }
    );
    for (from, to, expected_path) in [
        (
            "[provides.secrets]\n",
            "[provides.secrets]\nstore = true\n",
            "provides.secrets.store",
        ),
        (
            "timeout_secs = 10",
            "timeout_secs = 10\nshell = true",
            "provides.secrets.command.shell",
        ),
    ] {
        let text = VAULT.replace(from, to);
        assert!(
            Manifest::parse(&text)
                .unwrap()
                .notes()
                .iter()
                .any(|n| matches!(n, ManifestNote::UnknownField { path } if path == expected_path)),
            "{to}"
        );
        assert_eq!(
            Manifest::parse_strict(&text).unwrap_err(),
            ManifestError::UnknownField {
                path: expected_path.into()
            },
            "{to}"
        );
    }
    let provides = VAULT.replace(
        "[provides.secrets]\n",
        "[provides]\nagent_env = true\n\n[provides.secrets]\n",
    );
    assert!(Manifest::parse(&provides)
        .unwrap()
        .notes()
        .iter()
        .any(|n| matches!(n, ManifestNote::UnknownField { path } if path == "provides.agent_env")));
    assert_eq!(
        Manifest::parse_strict(&provides).unwrap_err(),
        ManifestError::UnknownField {
            path: "provides.agent_env".into()
        }
    );

    // The two texts.
    for (from, field, max) in [
        (
            "reference_label = \"Path\"",
            "provides.secrets reference_label",
            64,
        ),
        (
            "reference_example = \"team/github-token\"",
            "provides.secrets reference_example",
            128,
        ),
    ] {
        let name = from.split(" = ").next().unwrap();
        let too_long = "x".repeat(max + 1);
        for bad in ["", "   ", too_long.as_str(), "two\\nlines", "bidi \\u202e"] {
            let text = VAULT.replace(from, &format!("{name} = \"{bad}\""));
            assert_eq!(err(&text), bad_text(field, max), "{field}: {bad:?}");
        }
        let at_cap = VAULT.replace(from, &format!("{name} = \"{}\"", "é".repeat(max)));
        Manifest::parse(&at_cap).unwrap();
    }

    assert_eq!(
        err(&no_binding(VAULT)).rule(),
        "a secrets provider fulfilled by code needs a newer contract"
    );
}

#[test]
fn a_provider_binding_is_bounded() {
    // The timeout: 1 to 60, and a number that does not fit is not a manifest.
    for secs in [1, 60] {
        let text = VAULT.replace("timeout_secs = 10", &format!("timeout_secs = {secs}"));
        assert_eq!(binding(&Manifest::parse(&text).unwrap()).timeout_secs, secs);
    }
    for secs in [0, 61, u32::MAX] {
        let text = VAULT.replace("timeout_secs = 10", &format!("timeout_secs = {secs}"));
        assert_eq!(err(&text), ManifestError::ProviderTimeout(secs), "{secs}");
    }
    for secs in ["4294967296", "-1", "1.5", "\"10\""] {
        let text = VAULT.replace("timeout_secs = 10", &format!("timeout_secs = {secs}"));
        assert!(matches!(err(&text), ManifestError::Toml { .. }), "{secs}");
    }

    // Exit codes: 1 to 255, each listed once, so 255 at most.
    let codes = |not_found: &str, signed_out: &str| {
        VAULT
            .replace(
                "not_found_exit = [3]",
                &format!("not_found_exit = {not_found}"),
            )
            .replace(
                "signed_out_exit = [4]",
                &format!("signed_out_exit = {signed_out}"),
            )
    };
    let list = |r: std::ops::RangeInclusive<i32>| {
        let codes: Vec<String> = r.map(|c| c.to_string()).collect();
        format!("[{}]", codes.join(", "))
    };
    let m = Manifest::parse(&codes(&list(1..=200), &list(201..=255))).unwrap();
    assert_eq!(
        binding(&m).not_found_exit.len() + binding(&m).signed_out_exit.len(),
        255
    );
    Manifest::parse(&codes("[]", "[1, 255]")).unwrap();
    for (not_found, signed_out) in [
        ("[0]", "[]"),
        ("[]", "[256]"),
        ("[-1]", "[4]"),
        ("[3, 3]", "[4]"),
        ("[3]", "[4, 4]"),
        ("[3, 4]", "[4]"),
        ("[1]", "[255, 1]"),
    ] {
        assert_eq!(
            err(&codes(not_found, signed_out)),
            ManifestError::ProviderExitCodes,
            "{not_found} {signed_out}"
        );
    }
    for too_big in ["[2147483648]", "[\"3\"]"] {
        assert!(matches!(
            err(&codes(too_big, "[]")),
            ManifestError::Toml { .. }
        ));
    }

    // Arguments: at most 16, each 1 to 128 characters with no control
    // character.
    let args = |args: &[&str]| {
        let quoted: Vec<String> = args.iter().map(|a| format!("\"{a}\"")).collect();
        VAULT.replace(
            "args = [\"get\", \"{reference}\"]",
            &format!("args = [{}]", quoted.join(", ")),
        )
    };
    let mut sixteen = vec!["x"; 15];
    sixteen.push(REFERENCE_PLACEHOLDER);
    assert_eq!(
        binding(&Manifest::parse(&args(&sixteen)).unwrap())
            .args
            .len(),
        16
    );
    let mut seventeen = sixteen.clone();
    seventeen.insert(0, "x");
    assert_eq!(err(&args(&seventeen)), ManifestError::ProviderTooManyArgs);
    let longest = "é".repeat(128);
    Manifest::parse(&args(&["get", &longest, REFERENCE_PLACEHOLDER])).unwrap();
    let too_long = "x".repeat(129);
    for bad in [
        "",
        " ",
        too_long.as_str(),
        "a\\u0000b",
        "a\\nb",
        "\\u001b[31m",
    ] {
        assert_eq!(
            err(&args(&["get", bad, REFERENCE_PLACEHOLDER])),
            bad_text("provides.secrets.command arg 2", 128),
            "{bad:?}"
        );
    }
}

#[test]
fn a_reference_is_one_whole_argument_whatever_it_holds() {
    let plain = Manifest::parse(VAULT).unwrap();
    let ended = Manifest::parse(&VAULT.replace(
        "args = [\"get\", \"{reference}\"]",
        "args = [\"get\", \"--\", \"{reference}\"]",
    ))
    .unwrap();
    for reference in [
        "{reference}",
        "a b  c",
        "\"double\" and 'single'",
        "$(touch pwned)",
        "`id`; rm -rf x",
        "x -y --z",
        "@file",
    ] {
        // Never split, joined or read again: the very text, as one argument.
        assert_eq!(
            binding(&plain).args_for(reference).unwrap(),
            ["get", reference]
        );
        assert_eq!(
            binding(&ended).args_for(reference).unwrap(),
            ["get", "--", reference]
        );
    }

    // Only an argument that IS the placeholder is replaced. `parse` refuses
    // the others; a binding made without it keeps them as they are.
    let unchecked: SecretsCommand = decl(json!({
        "name": "fake-vault",
        "args": ["--ref={reference}", "{reference}{reference}", "{reference}", "{REFERENCE}", "{reference} "],
    }));
    assert_eq!(unchecked.timeout_secs, 10);
    assert_eq!(
        unchecked.args_for("team/x").unwrap(),
        [
            "--ref={reference}",
            "{reference}{reference}",
            "team/x",
            "{REFERENCE}",
            "{reference} "
        ]
    );
    // An argument that merely looks like the placeholder is an argument.
    let lookalike = VAULT.replace("\"{reference}\"]", "\"{REFERENCE}\", \"{reference}\"]");
    let m = Manifest::parse(&lookalike).unwrap();
    assert_eq!(
        binding(&m).args_for("r").unwrap(),
        ["get", "{REFERENCE}", "r"]
    );
}

// The one rule for a reference, which the daemon checks where it reads one
// and `args_for` checks again: what could be read as an option, or is not
// one line of text, is never given to the command, `--` or not.
#[test]
fn args_for_refuses_what_the_reference_rule_refuses() {
    let plain = Manifest::parse(VAULT).unwrap();
    let ended = Manifest::parse(&VAULT.replace(
        "args = [\"get\", \"{reference}\"]",
        "args = [\"get\", \"--\", \"{reference}\"]",
    ))
    .unwrap();
    let too_long = "r".repeat(1025);
    for refused in [
        "",
        "-x",
        "--help",
        "-",
        "line\nbreak",
        "tab\there",
        "nul\0here",
        "esc\u{1b}[31m",
        "del\u{7f}",
        too_long.as_str(),
    ] {
        assert!(!SecretsCommand::is_reference(refused), "{refused:?}");
        assert_eq!(binding(&plain).args_for(refused), None, "{refused:?}");
        assert_eq!(binding(&ended).args_for(refused), None, "{refused:?}");
    }
    // Characters are counted, not bytes; a `-` inside is not a prefix.
    for given in ["r".repeat(1024), "é".repeat(1024), "a-b".into(), "x".into()] {
        assert!(SecretsCommand::is_reference(&given), "{given:?}");
        assert_eq!(
            binding(&plain).args_for(&given).unwrap(),
            ["get", given.as_str()]
        );
    }
}

#[test]
fn a_variable_name_is_a_letter_or_underscore_then_letters_digits_or_underscores() {
    let long = "A".repeat(129);
    for bad in [
        "",
        "1BAD",
        "A-B",
        "A B",
        "A=B",
        "A.B",
        "É",
        "A\u{0}",
        long.as_str(),
    ] {
        assert!(!CommandDecl::is_valid_env_name(bad), "{bad:?}");
    }
    for bad in ["", "1BAD", "A-B", "A B", "A=B", "A.B", "É", long.as_str()] {
        let text = VAULT.replace("FAKE_VAULT_CONFIG = ", &format!("{bad:?} = "));
        assert_eq!(
            err(&text),
            ManifestError::BadCommandEnvName {
                command: "fake-vault".into(),
                name: bad.into()
            },
            "{bad:?}"
        );
    }
    let longest = "A".repeat(128);
    for good in [
        "A",
        "_",
        "_a1",
        "fake_vault_config",
        "Ab9_",
        longest.as_str(),
    ] {
        assert!(CommandDecl::is_valid_env_name(good), "{good:?}");
        let text = VAULT.replace("FAKE_VAULT_CONFIG = ", &format!("{good} = "));
        assert!(Manifest::parse(&text).unwrap().commands()[0]
            .env
            .contains_key(good));
    }
}

#[test]
fn a_reserved_name_is_matched_on_its_exact_bytes() {
    for name in [
        "PATH",
        "HOME",
        "LD_PRELOAD",
        "LD_LIBRARY_PATH",
        "LD_",
        "DYLD_INSERT_LIBRARIES",
        "DYLD_",
        "SMITHAGENTS_TOKEN",
        "SMITHAGENTS_",
    ] {
        assert!(CommandDecl::is_reserved_env_name(name), "{name}");
        let text = VAULT.replace("FAKE_VAULT_CONFIG = ", &format!("{name} = "));
        assert_eq!(
            err(&text),
            ManifestError::ReservedCommandEnvName {
                command: "fake-vault".into(),
                name: name.into()
            }
        );
    }
    // Names are case-sensitive on macOS and Linux: `Path` is not the `PATH`
    // a program is looked up in, and the loaders read only `LD_*` and
    // `DYLD_*` as written.
    for name in [
        "Path",
        "path",
        "Home",
        "ld_preload",
        "Ld_PRELOAD",
        "dyld_insert_libraries",
        "smithagents_token",
        "SMITHAGENTS",
        "LD",
        "PATHS",
        "MY_PATH",
        "HOMEBREW_PREFIX",
        "XLD_PRELOAD",
    ] {
        assert!(!CommandDecl::is_reserved_env_name(name), "{name}");
        let text = VAULT.replace("FAKE_VAULT_CONFIG = ", &format!("{name} = "));
        assert_eq!(
            Manifest::parse(&text).unwrap().commands()[0].env[name],
            "config"
        );
    }
}

// --------------------------------------------------- agent providers

const AGENT: &str = r#"
id = "example-agent"
name = "Example Agent"
version = "0.1.0"
contract = 1
host = "in-process"

[[commands]]
name = "example"
label = "Example CLI"
min_version = "1.0.0"

[provides.agent]
sign_in_variables = ["EXAMPLE_API_KEY", "EXAMPLE_BASE_URL"]
sign_in_folder = "EXAMPLE_HOME"
default_model = "example-1.5-fast"
plan_windows = "own_run"

[provides.agent.command]
adapter = "agy"
command = "example"
plan_windows_args = ["-p", "/usage"]
fixed_env = { EXAMPLE_NO_UPDATE = "true" }
"#;

#[test]
fn an_agent_provider_declares_what_it_provides_and_binds_it_to_a_command() {
    let m = Manifest::parse(AGENT).unwrap();
    let role = m.provides().agent.as_ref().unwrap();
    assert_eq!(
        role.sign_in_variables,
        ["EXAMPLE_API_KEY", "EXAMPLE_BASE_URL"]
    );
    assert_eq!(role.sign_in_folder.as_deref(), Some("EXAMPLE_HOME"));
    assert_eq!(role.default_model.as_deref(), Some("example-1.5-fast"));
    assert_eq!(role.windows(), PlanWindows::OwnRun);
    assert_eq!(
        role.sign_in_names().collect::<Vec<_>>(),
        ["EXAMPLE_API_KEY", "EXAMPLE_BASE_URL", "EXAMPLE_HOME"]
    );
    let b = role.command.as_ref().unwrap();
    assert_eq!((b.adapter.as_str(), b.command.as_str()), ("agy", "example"));
    assert_eq!(
        b.plan_windows_args.as_deref(),
        Some(&["-p".to_owned(), "/usage".to_owned()][..])
    );
    assert_eq!(
        b.fixed_env,
        BTreeMap::from([("EXAMPLE_NO_UPDATE".to_owned(), "true".to_owned())])
    );
    assert!(m.notes().is_empty());
    assert_eq!(m.provides().secrets, None);

    // Beside the binding's two keys, everything may be left out.
    let bare = Manifest::parse(&agent_only_binding(
        "adapter = \"codex\"\ncommand = \"example\"\n",
    ))
    .unwrap();
    let role = bare.provides().agent.as_ref().unwrap();
    assert!(role.sign_in_variables.is_empty() && role.sign_in_folder.is_none());
    assert_eq!(
        (role.default_model.as_deref(), role.windows()),
        (None, PlanWindows::NotRead)
    );
    let b = role.command.as_ref().unwrap();
    assert!(b.plan_windows_args.is_none() && b.fixed_env.is_empty());

    assert_eq!(
        PlanWindows::ALL.map(PlanWindows::name),
        ["in_turn", "own_run", "none"]
    );
    for w in PlanWindows::ALL {
        assert_eq!(PlanWindows::parse(w.name()), Some(w));
    }
    assert_eq!(PlanWindows::parse("In_Turn"), None);
}

/// AGENT's head (through its `[[commands]]`) with only `[provides.agent]`
/// and a binding of the lines given.
fn agent_only_binding(binding: &str) -> String {
    let (head, _) = AGENT.split_once("[provides.agent]").unwrap();
    format!("{head}[provides.agent]\n\n[provides.agent.command]\n{binding}")
}

#[test]
fn each_rule_of_an_agent_provider_refuses_with_its_sentence() {
    use ManifestError as E;
    let many = |n: usize| {
        (0..n)
            .map(|i| format!("\"V{i}\""))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let args = |n: usize| (0..n).map(|_| "\"a\"").collect::<Vec<_>>().join(", ");
    let envs = |n: usize| {
        (0..n)
            .map(|i| format!("E{i} = \"1\""))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let with_env_command = AGENT.replace(
        "min_version = \"1.0.0\"\n",
        "min_version = \"1.0.0\"\nenv = { EXAMPLE_TOKEN = \"token\" }\n\n[[secrets]]\nkey = \"token\"\nlabel = \"Token\"\n",
    );
    let cases: Vec<(String, E)> = vec![
        (
            AGENT
                .split("[provides.agent.command]")
                .next()
                .unwrap()
                .to_owned(),
            E::AgentNeedsCommand,
        ),
        (
            AGENT.replace("\"EXAMPLE_BASE_URL\"]", "\"EXAMPLE_API_KEY\"]"),
            E::AgentSignInVariable,
        ),
        (
            AGENT.replace("EXAMPLE_BASE_URL", "1BAD"),
            E::AgentSignInVariable,
        ),
        (
            AGENT.replace("EXAMPLE_BASE_URL", "PATH"),
            E::AgentSignInVariable,
        ),
        (
            AGENT.replace("EXAMPLE_BASE_URL", "LD_PRELOAD"),
            E::AgentSignInVariable,
        ),
        (
            AGENT.replace("EXAMPLE_BASE_URL", "DYLD_INSERT_LIBRARIES"),
            E::AgentSignInVariable,
        ),
        (
            AGENT.replace("EXAMPLE_BASE_URL", "SMITHAGENTS_HOME"),
            E::AgentSignInVariable,
        ),
        (
            AGENT.replace("\"EXAMPLE_API_KEY\", \"EXAMPLE_BASE_URL\"", &many(33)),
            E::AgentSignInVariable,
        ),
        (
            AGENT.replace(
                "sign_in_folder = \"EXAMPLE_HOME\"",
                "sign_in_folder = \"EXAMPLE_API_KEY\"",
            ),
            E::AgentSignInVariable,
        ),
        (
            AGENT.replace(
                "sign_in_folder = \"EXAMPLE_HOME\"",
                "sign_in_folder = \"HOME\"",
            ),
            E::AgentSignInVariable,
        ),
        (
            AGENT.replace(
                "sign_in_folder = \"EXAMPLE_HOME\"",
                "sign_in_folder = \"bad name\"",
            ),
            E::AgentSignInVariable,
        ),
        (
            AGENT.replace("example-1.5-fast", "-fast"),
            E::AgentDefaultModel,
        ),
        (AGENT.replace("example-1.5-fast", ""), E::AgentDefaultModel),
        (
            AGENT.replace("example-1.5-fast", "two words"),
            E::AgentDefaultModel,
        ),
        (
            AGENT.replace("example-1.5-fast", &"m".repeat(101)),
            E::AgentDefaultModel,
        ),
        (
            AGENT.replace("command = \"example\"", "command = \"nope\""),
            E::AgentUnknownCommand,
        ),
        (with_env_command, E::AgentUnknownCommand),
        (
            AGENT.replace("plan_windows = \"own_run\"", "plan_windows = \"in_turn\""),
            E::AgentPlanWindowsArgs,
        ),
        (
            AGENT.replace("plan_windows = \"own_run\"", "plan_windows = \"nightly\""),
            E::AgentPlanWindowsArgs,
        ),
        (
            AGENT.replace("plan_windows_args = [\"-p\", \"/usage\"]\n", ""),
            E::AgentPlanWindowsArgs,
        ),
        (
            AGENT.replace("[\"-p\", \"/usage\"]", "[]"),
            E::AgentPlanWindowsArgs,
        ),
        (
            AGENT.replace("[\"-p\", \"/usage\"]", &format!("[{}]", args(17))),
            E::AgentPlanWindowsArgs,
        ),
        (AGENT.replace("\"/usage\"", "\"\""), E::AgentPlanWindowsArgs),
        (
            AGENT.replace("\"/usage\"", &format!("\"{}\"", "u".repeat(129))),
            E::AgentPlanWindowsArgs,
        ),
        (
            AGENT.replace("\"/usage\"", "\"/us\\nage\""),
            E::AgentPlanWindowsArgs,
        ),
        (
            AGENT.replace("EXAMPLE_NO_UPDATE = \"true\"", &envs(9)),
            E::AgentFixedEnv,
        ),
        (AGENT.replace("EXAMPLE_NO_UPDATE", "PATH"), E::AgentFixedEnv),
        (
            AGENT.replace("EXAMPLE_NO_UPDATE", "\"1BAD\""),
            E::AgentFixedEnv,
        ),
        (
            AGENT.replace("EXAMPLE_NO_UPDATE", "EXAMPLE_API_KEY"),
            E::AgentFixedEnv,
        ),
        (
            AGENT.replace("EXAMPLE_NO_UPDATE", "EXAMPLE_HOME"),
            E::AgentFixedEnv,
        ),
        (AGENT.replace("\"true\"", "\"\""), E::AgentFixedEnv),
        (
            AGENT.replace("\"true\"", &format!("\"{}\"", "t".repeat(257))),
            E::AgentFixedEnv,
        ),
        (AGENT.replace("\"true\"", "\"tr\\tue\""), E::AgentFixedEnv),
    ];
    for (text, want) in cases {
        let got = err(&text);
        assert_eq!(got, want, "{text}");
        assert_eq!(got.to_string(), got.rule(), "Display is the rule");
    }
    for (e, sentence) in [
        (E::AgentNeedsCommand, "an agent provider fulfilled by code needs a newer contract"),
        (E::AgentSignInVariable, "an agent provider's sign-in variable is not a valid, unreserved name, or is named twice"),
        (E::AgentDefaultModel, "an agent provider's default_model is not a model name"),
        (E::AgentUnknownCommand, "[provides.agent.command] names a command the manifest does not declare, or one with env"),
        (E::AgentPlanWindowsArgs, "[provides.agent.command] plan_windows_args must be given with plan_windows = \"own_run\" only, as 1 to 16 plain arguments"),
        (E::AgentFixedEnv, "[provides.agent.command] fixed_env holds a name or a value that is not allowed"),
    ] {
        assert_eq!(e.rule(), sentence);
    }
    // The limits themselves are allowed: 32 variables, 16 arguments, 8 variables
    // of 256 characters, a model of 100.
    for text in [
        AGENT.replace("\"EXAMPLE_API_KEY\", \"EXAMPLE_BASE_URL\"", &many(32)),
        AGENT.replace("[\"-p\", \"/usage\"]", &format!("[{}]", args(16))),
        AGENT.replace("EXAMPLE_NO_UPDATE = \"true\"", &envs(8)),
        AGENT.replace("\"true\"", &format!("\"{}\"", "t".repeat(256))),
        AGENT.replace("example-1.5-fast", &"m".repeat(100)),
    ] {
        Manifest::parse(&text).unwrap();
    }
}

#[test]
fn a_plan_windows_word_this_build_does_not_know_loads_and_is_noted() {
    let text = AGENT
        .replace("plan_windows = \"own_run\"", "plan_windows = \"nightly\"")
        .replace("plan_windows_args = [\"-p\", \"/usage\"]\n", "");
    let m = Manifest::parse(&text).unwrap();
    assert_eq!(
        m.provides().agent.as_ref().unwrap().windows(),
        PlanWindows::NotRead
    );
    assert_eq!(
        m.notes(),
        [ManifestNote::UnknownPlanWindows {
            word: "nightly".into()
        }]
    );
    assert_eq!(
        m.notes()[0].to_string(),
        "[provides.agent] plan_windows is \"nightly\", which this build does not know, so no plan windows are read"
    );
}

/// AGENT with `modes = <list>` in its `[provides.agent]`.
fn agent_with_modes(list: &str) -> String {
    AGENT.replace(
        "plan_windows = \"own_run\"\n",
        &format!("plan_windows = \"own_run\"\nmodes = {list}\n"),
    )
}

#[test]
fn an_agent_provider_declares_its_modes() {
    let m = Manifest::parse(&agent_with_modes(r#"["ask", "plan", "agent"]"#)).unwrap();
    assert_eq!(
        m.provides().agent.as_ref().unwrap().mode_words(),
        ["ask", "plan", "agent"]
    );
    assert!(m.notes().is_empty(), "{:?}", m.notes());
    // In the manifest's order.
    let m = Manifest::parse(&agent_with_modes(r#"["agent", "ask"]"#)).unwrap();
    assert_eq!(
        m.provides().agent.as_ref().unwrap().mode_words(),
        ["agent", "ask"]
    );

    // Left out: Agent alone.
    let m = Manifest::parse(AGENT).unwrap();
    let role = m.provides().agent.as_ref().unwrap();
    assert_eq!(role.modes, None);
    assert_eq!(role.mode_words(), ["agent"]);

    // A word this build does not know is skipped, with one note that names
    // the key.
    let m = Manifest::parse(&agent_with_modes(r#"["agent", "review"]"#)).unwrap();
    assert_eq!(m.provides().agent.as_ref().unwrap().mode_words(), ["agent"]);
    assert_eq!(
        m.notes(),
        [ManifestNote::UnknownAgentMode {
            word: "review".into()
        }]
    );
    assert_eq!(
        m.notes()[0].to_string(),
        "[provides.agent] modes holds \"review\", which this build does not know, so it is ignored"
    );

    // The note keeps at most 32 characters of the word.
    let long = "r".repeat(40);
    let m = Manifest::parse(&agent_with_modes(&format!(r#"["agent", "{long}"]"#))).unwrap();
    assert_eq!(m.provides().agent.as_ref().unwrap().mode_words(), ["agent"]);
    let [ManifestNote::UnknownAgentMode { word }] = m.notes() else {
        panic!("one note of the unknown mode: {:?}", m.notes());
    };
    assert_eq!(word.chars().count(), 32);
    assert!(word.starts_with(&"r".repeat(31)), "{word}");
    assert!(
        !m.notes()[0].to_string().contains(&"r".repeat(32)),
        "{}",
        m.notes()[0]
    );

    // The noted word is one line, whatever the manifest's word holds.
    let m = Manifest::parse(&agent_with_modes(r#"["agent", "re\nview"]"#)).unwrap();
    assert_eq!(m.provides().agent.as_ref().unwrap().mode_words(), ["agent"]);
    let [ManifestNote::UnknownAgentMode { word }] = m.notes() else {
        panic!("one note of the unknown mode: {:?}", m.notes());
    };
    assert!(!word.contains('\n'), "{word:?}");
    assert!(!m.notes()[0].to_string().contains('\n'), "{}", m.notes()[0]);
}

#[test]
fn a_modes_list_without_agent_or_with_a_word_twice_is_refused() {
    use ManifestError as E;
    let others = |n: usize| {
        (1..=n)
            .map(|i| format!("\"later{i}\""))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let nine = format!("[\"agent\", {}]", others(8));
    for list in [
        r#"["ask"]"#,
        r#"["ask", "plan"]"#,
        r#"["agent", "agent"]"#,
        r#"["ask", "agent", "ask"]"#,
        r#"["agent", "plan", "plan"]"#,
        "[]",
        nine.as_str(),
    ] {
        let got = Manifest::parse(&agent_with_modes(list)).err();
        assert_eq!(got, Some(E::AgentModes), "{list}");
    }
    assert_eq!(
        E::AgentModes.rule(),
        "an agent provider's modes must be 1 to 8 words, name agent, and name each of ask, plan and agent at most once"
    );
    assert_eq!(
        E::AgentModes.to_string(),
        E::AgentModes.rule(),
        "Display is the rule"
    );

    // The limits themselves load: eight words, each known word once, and a
    // word this build does not know written twice is noted once.
    let eight = format!("[\"ask\", \"plan\", \"agent\", {}]", others(5));
    let m = Manifest::parse(&agent_with_modes(&eight)).unwrap();
    assert_eq!(
        m.provides().agent.as_ref().unwrap().mode_words(),
        ["ask", "plan", "agent"]
    );
    assert_eq!(m.notes().len(), 5, "{:?}", m.notes());
    let m = Manifest::parse(&agent_with_modes(r#"["agent", "review", "review"]"#)).unwrap();
    assert_eq!(m.notes().len(), 1, "{:?}", m.notes());

    // `parse_strict` refuses no manifest for the key itself.
    for list in [r#"["ask", "plan", "agent"]"#, r#"["agent"]"#] {
        let m = Manifest::parse_strict(&agent_with_modes(list)).unwrap();
        assert!(m.notes().is_empty(), "{list}: {:?}", m.notes());
    }
}

#[test]
fn a_model_name_is_letters_digits_and_a_few_marks() {
    for ok in [
        "gemini-3.8-flash-medium",
        "claude-sonnet-5-5[1m]",
        "gpt-5.1-codex",
        "models/x@2:y_z",
        &"m".repeat(100),
    ] {
        assert!(AgentRole::is_model_name(ok), "{ok}");
    }
    for bad in ["", "-m", "a b", "modèle", "a\nb", &"m".repeat(101)] {
        assert!(!AgentRole::is_model_name(bad), "{bad:?}");
    }
}

#[test]
fn an_agent_provider_with_two_faults_is_refused_for_the_first_in_the_check_order() {
    use ManifestError as E;
    let no_binding = AGENT.split("[provides.agent.command]").next().unwrap();
    let args17 = (0..17).map(|_| "\"a\"").collect::<Vec<_>>().join(", ");
    let cases = [
        (
            no_binding.replace("EXAMPLE_BASE_URL", "1BAD"),
            E::AgentNeedsCommand,
        ),
        (
            AGENT
                .replace("example-1.5-fast", "-fast")
                .replace("command = \"example\"", "command = \"nope\""),
            E::AgentDefaultModel,
        ),
        (
            agent_with_modes("[\"ask\"]").replace("example-1.5-fast", "-fast"),
            E::AgentDefaultModel,
        ),
        (
            agent_with_modes("[\"ask\"]").replace("command = \"example\"", "command = \"nope\""),
            E::AgentModes,
        ),
        (
            AGENT
                .replace("command = \"example\"", "command = \"nope\"")
                .replace("[\"-p\", \"/usage\"]", &format!("[{args17}]")),
            E::AgentUnknownCommand,
        ),
        (
            AGENT
                .replace("plan_windows = \"own_run\"", "plan_windows = \"in_turn\"")
                .replace("EXAMPLE_NO_UPDATE", "PATH"),
            E::AgentPlanWindowsArgs,
        ),
    ];
    for (text, want) in cases {
        assert_eq!(err(&text), want, "{text}");
    }
}

#[test]
fn the_accepted_side_of_an_agent_provider_s_limits() {
    // An argument of exactly 128 characters, and a single argument.
    let long = AGENT.replace("\"/usage\"", &format!("\"{}\"", "u".repeat(128)));
    let m = Manifest::parse(&long).unwrap();
    let args = m
        .provides()
        .agent
        .as_ref()
        .and_then(|r| r.command.as_ref())
        .and_then(|b| b.plan_windows_args.as_ref())
        .unwrap();
    assert_eq!(args[1].chars().count(), 128);
    let single = AGENT.replace("[\"-p\", \"/usage\"]", "[\"-p\"]");
    Manifest::parse(&single).unwrap();

    // A 1-character model.
    let m = Manifest::parse(&AGENT.replace("example-1.5-fast", "m")).unwrap();
    assert_eq!(
        m.provides()
            .agent
            .as_ref()
            .unwrap()
            .default_model
            .as_deref(),
        Some("m")
    );

    // `in_turn` and `none` need no arguments, and add no note.
    for (word, want) in [
        ("in_turn", PlanWindows::InTurn),
        ("none", PlanWindows::NotRead),
    ] {
        let text = AGENT
            .replace(
                "plan_windows = \"own_run\"",
                &format!("plan_windows = \"{word}\""),
            )
            .replace("plan_windows_args = [\"-p\", \"/usage\"]\n", "");
        let m = Manifest::parse(&text).unwrap();
        assert_eq!(
            m.provides().agent.as_ref().unwrap().windows(),
            want,
            "{word}"
        );
        assert!(m.notes().is_empty(), "{word}");
    }
}

/// The guide's command plugin manifest example is the fenced `host = "command"`
/// block of `docs/plugins.md`; a later edit of the guide that breaks it fails
/// here.
#[test]
fn the_guides_command_manifest_example_parses() {
    let guide = include_str!("../../../docs/plugins.md");
    let mut blocks = guide.split("```toml\n").skip(1).filter_map(|rest| {
        let block = rest.split("```").next()?;
        block.contains("host = \"command\"").then_some(block)
    });
    let example = blocks.next().expect("the guide has a command manifest");
    assert!(blocks.next().is_none(), "one command manifest example");
    let manifest = Manifest::parse(example).unwrap();
    assert_eq!(format!("{}", manifest.id()), "efforts");
    assert!(manifest.notes().is_empty(), "{:?}", manifest.notes());
}

#[test]
fn hosts_from_settings_requires_text_or_list_setting() {
    let base = r#"
id = "jira"
name = "Jira"
version = "0.1.0"
contract = 3
host = "wasm"
entry = "jira.wasm"
hosts_from_settings = ["site_url", "extra_sites"]

[[settings]]
key = "site_url"
label = "Site URL"
kind = "text"

[[settings]]
key = "extra_sites"
label = "Extra sites"
kind = "list"
"#;
    let m = Manifest::parse(base).unwrap();
    assert_eq!(m.hosts_from_settings(), ["site_url", "extra_sites"]);

    // Missing setting key fails.
    let missing = base.replace(
        "hosts_from_settings = [\"site_url\", \"extra_sites\"]",
        "hosts_from_settings = [\"nope\"]",
    );
    assert!(matches!(
        Manifest::parse(&missing),
        Err(ManifestError::UnknownHostsSetting(k)) if k == "nope"
    ));

    // Non-text/list setting kind fails.
    let wrong_kind = base.replace("kind = \"list\"", "kind = \"bool\"");
    assert!(matches!(
        Manifest::parse(&wrong_kind),
        Err(ManifestError::UnknownHostsSetting(k)) if k == "extra_sites"
    ));

    // Command host mode cannot declare hosts_from_settings.
    let cmd = base
        .replace("host = \"wasm\"", "host = \"command\"")
        .replace("entry = \"jira.wasm\"\n", "");
    assert!(matches!(
        Manifest::parse(&cmd),
        Err(ManifestError::CommandHostHosts)
    ));
}

#[test]
fn sync_post_rules_validate_host_prefix_and_targets() {
    let base = r#"
id = "aws-cost"
name = "AWS Cost"
version = "0.1.0"
contract = 3
host = "wasm"
entry = "cost.wasm"
hosts = ["ce.us-east-1.amazonaws.com", "*.execute-api.us-east-1.amazonaws.com"]
allow_public_get = true

[[sync_post]]
host = "CE.us-east-1.amazonaws.com"
path_prefix = "/v1/query"
allowed_targets = ["AWSInsightsIndexService.GetCostAndUsage"]

[[sync_post]]
host = "*.execute-api.us-east-1.amazonaws.com"
path_prefix = "/prod"
"#;
    let m = Manifest::parse(base).unwrap();
    assert!(m.allow_public_get());
    assert_eq!(m.sync_post().len(), 2);
    assert_eq!(m.sync_post()[0].host, "ce.us-east-1.amazonaws.com");
    assert_eq!(m.sync_post()[0].path_prefix, "/v1/query");
    assert_eq!(
        m.sync_post()[0].allowed_targets,
        ["AWSInsightsIndexService.GetCostAndUsage"]
    );

    for bad_prefix in [
        "v1/query",
        "/v1/../admin",
        "/v1/%2e%2e/admin",
        "/v1/%2f/admin",
        "/v1/%5c/admin",
        "/v1\\admin",
        "/v1?x=1",
        "/v1#frag",
        "/v1 bad",
    ] {
        let toml = base.replace(
            "path_prefix = \"/v1/query\"",
            &format!("path_prefix = {bad_prefix:?}"),
        );
        assert!(
            matches!(
                Manifest::parse(&toml),
                Err(ManifestError::BadSyncPost { .. })
            ),
            "expected BadSyncPost for {bad_prefix:?}"
        );
    }

    let bad_target = base.replace(
        "allowed_targets = [\"AWSInsightsIndexService.GetCostAndUsage\"]",
        "allowed_targets = [\"bad target\"]",
    );
    assert!(matches!(
        Manifest::parse(&bad_target),
        Err(ManifestError::BadSyncPost { .. })
    ));

    let cmd = base
        .replace("host = \"wasm\"", "host = \"command\"")
        .replace("entry = \"cost.wasm\"\n", "");
    assert!(matches!(
        Manifest::parse(&cmd),
        Err(ManifestError::CommandHostHosts)
    ));
}

#[test]
fn wildcard_host_matches_checks_at_least_one_label_and_suffix() {
    use smithagents_plugin_protocol::host_matches;
    assert!(host_matches("*.github.com", "api.github.com"));
    assert!(host_matches("*.github.com", "a.b.github.com"));
    assert!(!host_matches("*.github.com", "github.com"));
    assert!(!host_matches("*.github.com", "evilgithub.com"));
    assert!(!host_matches("*.github.com", ".github.com"));
    assert!(!host_matches("*.github.com", "a..github.com"));
    assert!(host_matches("api.github.com", "API.GITHUB.COM"));
}

/// A contract-1 manifest with the fake vault's command, its secret `config`
/// (no hosts: a command's `env` names it) and a second secret `token` with
/// hosts, then `table`.
fn vault(table: &str) -> String {
    "id = \"fake-vault\"\nname = \"Fake Vault\"\nversion = \"0.1.0\"\ncontract = 1\n\
     host = \"in-process\"\nhosts = [\"vault.example\"]\n\n\
     [[commands]]\nname = \"fake-vault\"\nlabel = \"Fake Vault CLI\"\n\
     env = { FAKE_VAULT_CONFIG = \"config\" }\n\n\
     [[secrets]]\nkey = \"config\"\nlabel = \"Device configuration\"\n\n\
     [[secrets]]\nkey = \"token\"\nlabel = \"Token\"\nhosts = [\"vault.example\"]\n\n"
        .to_owned()
        + table
}

const FAKE_VAULT_SIGN_IN: &str = "[sign_in]\nlabel = \"Fake Vault\"\nsecrets = []\n\
    help = \"Sign in with the Fake Vault CLI where the daemon runs.\"\n\n\
    [sign_in.command]\ncommand = \"fake-vault\"\nsign_in = [\"login\"]\nsign_out = [\"logout\"]\n\
    check = [\"status\"]\nsigned_out_exit = [4]\n";

#[test]
fn the_fake_vault_s_sign_in_reads_as_written() {
    let m = Manifest::parse_strict(&vault(FAKE_VAULT_SIGN_IN)).unwrap();
    let s = m.sign_in().unwrap();
    assert_eq!(s.label.as_deref(), Some("Fake Vault"));
    assert_eq!(s.secrets.as_deref(), Some(&[][..]));
    assert_eq!(
        s.help.as_deref(),
        Some("Sign in with the Fake Vault CLI where the daemon runs.")
    );
    let c = s.command.as_ref().unwrap();
    assert_eq!(
        (c.command.as_str(), c.sign_in.as_slice()),
        ("fake-vault", &["login".to_owned()][..])
    );
    assert_eq!(c.check.as_deref(), Some(&["status".to_owned()][..]));
    assert_eq!(c.signed_out_exit, [4]);
    assert!(s.secret_keys(m.secrets()).is_empty());
}

#[test]
fn without_secrets_a_sign_in_is_every_secret_with_hosts() {
    let m = Manifest::parse(&vault(
        "[sign_in.command]\ncommand = \"fake-vault\"\nsign_in = [\"login\"]\n",
    ))
    .unwrap();
    assert_eq!(m.sign_in().unwrap().secret_keys(m.secrets()), ["token"]);
    assert_eq!(Manifest::parse(&vault("")).unwrap().sign_in(), None);
}

#[test]
fn each_sign_in_rule_refuses_with_its_own_error() {
    let seventeen = format!(
        "[sign_in.command]\ncommand = \"fake-vault\"\nsign_in = [{}]\n",
        ["\"a\""; 17].join(", ")
    );
    let cases: [(&str, ManifestError, &str); 9] = [
        (
            "[sign_in]\nsecrets = [\"nope\"]\n",
            ManifestError::SignInUnknownSecret,
            "a sign-in names a secret the plugin does not declare",
        ),
        (
            "[sign_in]\nsecrets = [\"token\", \"token\"]\n",
            ManifestError::SignInRepeatedSecret,
            "a sign-in names a secret twice",
        ),
        (
            "[sign_in]\nsecrets = []\n",
            ManifestError::SignInNothingToCheck,
            "a sign-in with no secrets needs a check command",
        ),
        (
            "[sign_in.command]\ncommand = \"gh\"\nsign_in = [\"auth\"]\n",
            ManifestError::SignInUnknownCommand,
            "a sign-in's command is not one the plugin declares",
        ),
        (
            "[sign_in.command]\ncommand = \"fake-vault\"\nsign_in = [\"\"]\n",
            ManifestError::SignInBadArgument,
            "a sign-in's command has an argument that is empty, too long or holds a control character, or more than 16",
        ),
        (
            "[sign_in.command]\ncommand = \"fake-vault\"\nsign_in = [\"log\\nin\"]\n",
            ManifestError::SignInBadArgument,
            "",
        ),
        (&seventeen, ManifestError::SignInBadArgument, ""),
        (
            "[sign_in.command]\ncommand = \"fake-vault\"\nsign_in = [\"login\"]\nsigned_out_exit = [4]\n",
            ManifestError::SignInExitWithoutCheck,
            "a sign-in's signed_out_exit needs a check command",
        ),
        (
            "[sign_in.command]\ncommand = \"fake-vault\"\nsign_in = [\"login\"]\ncheck = [\"status\"]\nsigned_out_exit = [256]\n",
            ManifestError::SignInBadExit,
            "a sign-in's exit codes must be 1 to 255",
        ),
    ];
    for (table, error, rule) in cases {
        let refused = Manifest::parse(&vault(table)).unwrap_err();
        assert_eq!(refused, error, "{table}");
        if !rule.is_empty() {
            assert_eq!((refused.rule(), refused.to_string().as_str()), (rule, rule));
        }
    }
}

#[test]
fn the_label_and_the_help_are_bounded() {
    let long = |field: &str, n: usize| {
        vault(&format!(
            "[sign_in]\n{field} = \"{}\"\n[sign_in.command]\ncommand = \"fake-vault\"\nsign_in = [\"login\"]\n",
            "x".repeat(n)
        ))
    };
    assert_eq!(
        Manifest::parse(&long("label", 65)).unwrap_err(),
        ManifestError::BadText {
            field: "sign_in label".into(),
            max: 64
        }
    );
    assert_eq!(
        Manifest::parse(&long("help", 301)).unwrap_err(),
        ManifestError::BadText {
            field: "sign_in help".into(),
            max: 300
        }
    );
    assert!(
        Manifest::parse(&long("label", 64)).is_ok() && Manifest::parse(&long("help", 300)).is_ok()
    );
}

#[test]
fn a_binding_this_build_does_not_know_is_a_note_and_refused_strictly() {
    let text = vault("[sign_in.code]\nfunction = \"check\"\n");
    assert!(Manifest::parse(&text).unwrap().notes().iter().any(|n| *n
        == ManifestNote::UnknownField {
            path: "sign_in.code".into()
        }));
    assert_eq!(
        Manifest::parse_strict(&text).unwrap_err(),
        ManifestError::UnknownField {
            path: "sign_in.code".into()
        }
    );
}
