//! What git is given to sign in over HTTPS, and the time a clone has: a helper that holds
//! no secret and reads two variables, set for one https host alone after git's own list is
//! emptied. The daemon's clone and a container's clone and push use them.

use std::time::Duration;

/// The variable that carries a git token to git, by name: into a one-shot container, or to
/// the daemon's own clone.
pub const TOKEN_VAR: &str = "SMITHAGENTS_GIT_TOKEN";
/// The variable that carries the user name given with it.
pub const USER_VAR: &str = "SMITHAGENTS_GIT_USER";
/// A git credential helper, given as an argument. It holds no secret: it reads
/// [`USER_VAR`] and [`TOKEN_VAR`] from git's environment, and answers only `get`, so it
/// stores nothing git tells it.
pub const CREDENTIAL_HELPER: &str = r#"!f() { test "$1" = get || exit 0; echo "username=$SMITHAGENTS_GIT_USER"; echo "password=$SMITHAGENTS_GIT_TOKEN"; }; f"#;
/// The time a clone has.
pub const CLONE_TIMEOUT: Duration = Duration::from_secs(600);

/// The option every call of the daemon's clone carries: git uses no plain http, not even
/// after a redirect, so a credential given for an https origin never follows a redirect to
/// http. An https redirect (a renamed repository) is still followed.
pub const NO_PLAIN_HTTP: [&str; 2] = ["-c", "protocol.http.allow=never"];

/// The variable that tells git to skip checking a host's certificate: a call that carries
/// the credential has it removed.
pub const SSL_NO_VERIFY_VAR: &str = "GIT_SSL_NO_VERIFY";

/// The settings that make a call that carries the credential check the host's certificate
/// whatever the configuration says: `http.sslVerify=true`, and the same for `address`
/// itself, because a configuration file's setting for that address would win over the
/// generic one on the command line. A certificate authority the person names
/// (`http.sslCAInfo`) still works. With [`SSL_NO_VERIFY_VAR`] removed, the token goes only
/// to a host whose certificate was checked.
pub fn verify_host(address: &str) -> [String; 4] {
    [
        "-c".to_owned(),
        "http.sslVerify=true".to_owned(),
        "-c".to_owned(),
        format!("http.{address}.sslVerify=true"),
    ]
}

/// The one more setting a call needs when git uses another URL than the address (the person's
/// `url.<base>.insteadOf` rewrote it): `http.<url>.sslVerify=true` for that URL, which git
/// matches against, as a configuration file's setting for it would otherwise win.
pub fn verify_url(url: &str) -> [String; 2] {
    ["-c".to_owned(), format!("http.{url}.sslVerify=true")]
}

/// The two `-c` options of a git command that takes a credential, as git reads them for
/// `host` (lower case) and [`CREDENTIAL_HELPER`]: the reset of git's list, then the helper
/// under that https host's own key, so no helper of the owner's is asked or told to store,
/// and no other host or scheme is answered. The containers' scripts spell the same pair
/// with the host as a positional parameter.
pub fn helper_config(host: &str) -> [String; 4] {
    [
        "-c".to_owned(),
        "credential.helper=".to_owned(),
        "-c".to_owned(),
        format!("credential.https://{host}.helper={CREDENTIAL_HELPER}"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_helper_is_set_for_one_https_host_after_the_list_is_emptied() {
        let want = format!("credential.https://git.example.com.helper={CREDENTIAL_HELPER}");
        assert_eq!(
            helper_config("git.example.com"),
            ["-c", "credential.helper=", "-c", want.as_str()].map(String::from)
        );
        assert!(
            !CREDENTIAL_HELPER.contains("git.example.com"),
            "the helper holds no host"
        );
    }
}
