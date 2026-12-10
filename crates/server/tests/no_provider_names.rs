//! The daemon's host code names no provider: a provider's work lives in its plugin.

/// The files this test reads, from the crate's folder.
const FILES: &[&str] = &[
    "../plugin-protocol/src/hosts.rs",
    "../core/src/hosts.rs",
    "src/hosts.rs",
    "src/plugins/hosts.rs",
    "src/api/hosts.rs",
    "../client/src/api/hosts.rs",
    "tests/common/hosts.rs",
    "tests/host_plugins.rs",
    "tests/repo_hosts.rs",
    "tests/agent_pull_request.rs",
    "../plugin-protocol/tests/hosts.rs",
    "src/git/credential.rs",
    "tests/git_credential.rs",
    "src/git/clone.rs",
    "src/git/clone_tests.rs",
    "src/hosts/clone.rs",
    "src/hosts/compare.rs",
    "tests/clone_hosts.rs",
    "tests/clone.rs",
    "tests/common/clone.rs",
    "tests/clone_folders.rs",
    "tests/held_hosts.rs",
    "../app/src/hosts_vm.rs",
    "../app/src/link/hosts.rs",
    "../app/src/pull_request_vm.rs",
    "../app/src/views/hosts_watch.rs",
    "../app/src/views/pull_request_form.rs",
    "../app/src/views/record_pane/clone.rs",
    "../app/tests/common/hosts.rs",
    "../app/tests/common/steps.rs",
    "../app/tests/hosts_log.rs",
    "../app/tests/hosts_vm.rs",
    "../app/tests/hosts_watch.rs",
    "../app/tests/pull_request_form.rs",
    "../app/tests/pull_request_vm.rs",
    "../app/tests/record_clone.rs",
    "../app/tests/settings_clone.rs",
];

/// The words of `text` that name a provider: split on what is not a letter or a digit,
/// each word in lower case, `gh` or `glab`, or one holding `github`, `gitlab`, `bitbucket`
/// or `gitea`.
fn provider_words(text: &str) -> Vec<String> {
    const NAMES: [&str; 4] = ["github", "gitlab", "bitbucket", "gitea"];
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w == "gh" || w == "glab" || NAMES.iter().any(|n| w.contains(n)))
        .collect()
}

/// The provider words of one file's `text`; a file with nothing in it is a failure, since
/// an emptied file would pass every word check.
fn words_of_file(file: &str, text: &str) -> Vec<String> {
    assert!(!text.trim().is_empty(), "{file} is empty");
    provider_words(text)
}

#[test]
fn the_word_check_finds_what_it_must() {
    assert_eq!(provider_words("runs gh pr create"), ["gh"]);
    assert_eq!(
        provider_words("GitHub.com and api.github.com"),
        ["github", "github"]
    );
    assert_eq!(provider_words("glab mr create"), ["glab"]);
    assert_eq!(
        provider_words("GitLab and Bitbucket"),
        ["gitlab", "bitbucket"]
    );
    assert_eq!(provider_words("a gitea host"), ["gitea"]);
    assert!(provider_words("through enough high ghost").is_empty());
}

#[test]
#[should_panic(expected = "a.rs is empty")]
fn an_empty_file_fails_the_check() {
    words_of_file("a.rs", " \n\t\n");
}

#[test]
fn the_host_code_names_no_provider() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for file in FILES {
        let text =
            std::fs::read_to_string(root.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert_eq!(words_of_file(file, &text), Vec::<String>::new(), "{file}");
    }
}
