//! The compare page of a branch, from the address template the plugin holding the remote's
//! host declares. It names no provider.

use std::fmt::Write as _;

/// `template` (a `[provides.host] compare` address) filled for `remote` (an https `origin`,
/// its user information already dropped), `base` and `head`: `{path}` is the remote's path
/// in its own spelling, its trailing `/` and then one `.git` dropped; each filled value is
/// percent-encoded but for `A-Za-z0-9-._~/`. `None` for a path of fewer than two parts, a
/// part that is empty, `.` or `..`, a `?` or `#` in it, a remote that is not https, or a
/// `base` or `head` with a `/`-separated part that is empty, `.` or `..`.
#[must_use]
pub fn fill_compare(template: &str, remote: &str, base: &str, head: &str) -> Option<String> {
    let (scheme, rest) = remote.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let (_, path) = rest.split_once('/')?;
    let path = path.strip_suffix('/').unwrap_or(path);
    let path = path.strip_suffix(".git").unwrap_or(path);
    let plain_path = path.split('/').count() >= 2
        && path.split('/').all(plain_part)
        && !path.contains(['?', '#']);
    let plain_branch = |name: &str| name.split('/').all(plain_part);
    if !(plain_path && plain_branch(base) && plain_branch(head)) {
        return None;
    }
    Some(
        template
            .replace("{path}", &percent_encoded(path))
            .replace("{base}", &percent_encoded(base))
            .replace("{head}", &percent_encoded(head)),
    )
}

/// Whether `part`, one `/`-separated part of a path or a branch name, names something: it is
/// not empty, `.` or `..`.
fn plain_part(part: &str) -> bool {
    !matches!(part, "" | "." | "..")
}

/// `text` with every byte but `A-Za-z0-9-._~/` as `%XX`.
fn percent_encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "https://git.example.com/{path}/compare/{base}...{head}?expand=1";

    #[test]
    fn the_page_keeps_the_remote_s_spelling() {
        let want =
            "https://git.example.com/Octo/Alpha/compare/main...agent/mercury-1a2b3c4d?expand=1";
        for remote in [
            "https://git.example.com/Octo/Alpha.git",
            "https://git.example.com/Octo/Alpha",
            "https://git.example.com/Octo/Alpha/",
            "https://git.example.com/Octo/Alpha.git/",
        ] {
            assert_eq!(
                fill_compare(T, remote, "main", "agent/mercury-1a2b3c4d").as_deref(),
                Some(want),
                "{remote}"
            );
        }
        let r = "https://git.example.com/octo/alpha.git";
        assert_eq!(
            fill_compare(T, r, "main", "agent/a b#c").as_deref(),
            Some("https://git.example.com/octo/alpha/compare/main...agent/a%20b%23c?expand=1")
        );
        assert_eq!(
            fill_compare(T, r, "release/1.x", "agent/é").as_deref(),
            Some("https://git.example.com/octo/alpha/compare/release/1.x...agent/%C3%A9?expand=1")
        );
        assert_eq!(
            fill_compare(
                "https://git.example.com/compare/{base}...{head}",
                r,
                "main",
                "x"
            )
            .as_deref(),
            Some("https://git.example.com/compare/main...x")
        );
    }

    #[test]
    fn a_part_that_climbs_fills_nothing() {
        let r = "https://git.example.com/octo/alpha.git";
        for branch in [
            "../../user",
            "agent/../x",
            "agent//x",
            "agent/./x",
            "/agent",
            "agent/",
            ".",
            "",
        ] {
            assert_eq!(fill_compare(T, r, "main", branch), None, "head {branch}");
            assert_eq!(fill_compare(T, r, branch, "agent/x"), None, "base {branch}");
        }
        for remote in [
            "https://git.example.com/octo",
            "https://git.example.com//alpha",
            "https://git.example.com/octo/../alpha",
            "https://git.example.com/octo/alpha?x=1",
            "https://git.example.com/octo/alpha#top",
            "http://git.example.com/octo/alpha",
            "git@git.example.com:octo/alpha.git",
            "",
        ] {
            assert_eq!(fill_compare(T, remote, "main", "agent/x"), None, "{remote}");
        }
    }
}
