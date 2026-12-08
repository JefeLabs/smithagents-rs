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
];

/// The words of `text` that name a provider: split on what is not a letter or a digit,
/// each word in lower case, `gh` or one holding `github`.
fn provider_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w == "gh" || w.contains("github"))
        .collect()
}

#[test]
fn the_word_check_finds_what_it_must() {
    assert_eq!(provider_words("runs gh pr create"), ["gh"]);
    assert_eq!(
        provider_words("GitHub.com and api.github.com"),
        ["github", "github"]
    );
    assert!(provider_words("through enough high ghost").is_empty());
}

#[test]
fn the_host_code_names_no_provider() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for file in FILES {
        let text =
            std::fs::read_to_string(root.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert_eq!(provider_words(&text), Vec::<String>::new(), "{file}");
    }
}
