//! The clone of a hosted repository: the address it is made from, the credential of the
//! plugin holding its host, and what a person reads when it is refused. It names no provider.

use std::fmt;
use std::path::Path;

use axum::http::StatusCode;
use smithagents_core::agent::{Repo, MAX_CLONE_SOURCE_BYTES};
use smithagents_core::hosts::RepoHostState;
use smithagents_core::sign_ins::{SignIn, SignInKind};
use smithagents_core::text::hidden;
use smithagents_plugin_host::SecretSource;
use smithagents_plugin_protocol::{is_host_name, PluginId};

use super::{served, sign_in_words, Served};
use crate::git::{CloneError, GitError, CLONE_TIMEOUT};
use crate::plugins::PluginManager;
use crate::repo_coord::{CloneFailure, RepoCoordinator};
use crate::repo_identity::remote_identity;
use crate::secrets::GitCredential;
use crate::service::ServiceError;

/// `invalid_clone_source`'s sentence.
pub const INVALID_CLONE_SOURCE: &str = "Give the https address of the repository to clone, with no user name, password or port in it, such as https://git.example.com/team/alpha.git.";
/// `clone_not_https`'s sentence.
pub const CLONE_NOT_HTTPS: &str =
    "SmithAgents clones over HTTPS: give the repository's https address.";
/// `clone_in_progress`'s sentence.
pub const CLONE_IN_PROGRESS: &str =
    "A clone into this folder, or one inside or around it, is already running.";
/// `clone_hooks_would_run`'s sentence.
pub const CLONE_HOOKS_WOULD_RUN: &str = "This computer's git configuration defines hooks that would run during a clone and cannot be switched off. Clone the repository in a terminal, then add its folder as an existing git repository.";

/// Why a clone is refused: its code on the wire and its HTTP status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloneCode {
    /// The address is for a transport other than https.
    CloneNotHttps,
    /// The address is not one a clone is made from.
    InvalidCloneSource,
    /// A clone into this folder, or one inside or around it, is running.
    CloneInProgress,
    /// This computer's git configuration defines hooks that could run and cannot be
    /// switched off.
    CloneHooksWouldRun,
    /// The host refused the sign-in git had.
    CloneRefused,
    /// git failed in some other way.
    CloneFailed,
}

impl CloneCode {
    /// Every code, in the order of the address's checks, then the folder's, then the host's.
    pub const ALL: [CloneCode; 6] = [
        CloneCode::CloneNotHttps,
        CloneCode::InvalidCloneSource,
        CloneCode::CloneInProgress,
        CloneCode::CloneHooksWouldRun,
        CloneCode::CloneRefused,
        CloneCode::CloneFailed,
    ];

    /// The code on the wire.
    pub fn code(self) -> &'static str {
        match self {
            CloneCode::CloneNotHttps => "clone_not_https",
            CloneCode::InvalidCloneSource => "invalid_clone_source",
            CloneCode::CloneInProgress => "clone_in_progress",
            CloneCode::CloneHooksWouldRun => "clone_hooks_would_run",
            CloneCode::CloneRefused => "clone_refused",
            CloneCode::CloneFailed => "clone_failed",
        }
    }

    /// The answer's status: 400 for an address that is not taken, 409 for a folder or a
    /// computer that cannot take a clone now, 502 for a host that did not give one.
    pub fn status(self) -> StatusCode {
        match self {
            CloneCode::CloneNotHttps | CloneCode::InvalidCloneSource => StatusCode::BAD_REQUEST,
            CloneCode::CloneInProgress | CloneCode::CloneHooksWouldRun => StatusCode::CONFLICT,
            CloneCode::CloneRefused | CloneCode::CloneFailed => StatusCode::BAD_GATEWAY,
        }
    }
}

/// A refusal and its sentence. `Debug` prints the code only.
#[derive(Clone, PartialEq, Eq)]
pub struct CloneRefusal {
    /// The code on the wire.
    pub code: CloneCode,
    /// What a person reads: the answer's message.
    pub sentence: String,
}

impl CloneRefusal {
    pub fn new(code: CloneCode, sentence: impl Into<String>) -> CloneRefusal {
        CloneRefusal {
            code,
            sentence: sentence.into(),
        }
    }
}

impl fmt::Debug for CloneRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("CloneRefusal")
            .field(&self.code.code())
            .finish()
    }
}

/// An address a clone may be made from, checked. `Debug` prints its host only.
#[derive(Clone, PartialEq, Eq)]
pub struct CloneSource {
    address: String,
    host: String,
    identity: String,
}

impl CloneSource {
    /// The address as given: what `origin` is set to.
    pub fn address(&self) -> &str {
        &self.address
    }

    /// Its host, lower case.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Its identity, as `remote_identity` makes it.
    pub fn identity(&self) -> &str {
        &self.identity
    }
}

impl fmt::Debug for CloneSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CloneSource")
            .field("host", &self.host)
            .finish_non_exhaustive()
    }
}

fn not_https() -> CloneRefusal {
    CloneRefusal::new(CloneCode::CloneNotHttps, CLONE_NOT_HTTPS)
}

fn invalid() -> CloneRefusal {
    CloneRefusal::new(CloneCode::InvalidCloneSource, INVALID_CLONE_SOURCE)
}

/// What an address that does not start `https://` is: `clone_not_https` for the schemes git
/// speaks besides https, a `file:` path or a scp-like address; else invalid.
fn other_than_https(text: &str) -> CloneRefusal {
    const SCHEMES: [&str; 6] = ["http", "ssh", "git", "git+ssh", "ssh+git", "file"];
    match text.split_once("://") {
        Some((scheme, _)) => {
            if SCHEMES
                .iter()
                .any(|known| scheme.eq_ignore_ascii_case(known))
            {
                not_https()
            } else {
                invalid()
            }
        }
        None => {
            let file = text
                .get(..5)
                .is_some_and(|start| start.eq_ignore_ascii_case("file:"));
            let scp_like = text
                .split_once(':')
                .is_some_and(|(before, _)| !before.contains('/'));
            if file || scp_like {
                not_https()
            } else {
                invalid()
            }
        }
    }
}

/// `text` as an address to clone from: an `https://` address (the scheme in lower case),
/// at most `MAX_CLONE_SOURCE_BYTES`, with no control, white-space or hidden character, no
/// user, password, port, query or fragment, an ASCII host `is_host_name` takes once
/// lower-cased (`to_ascii_lowercase`), and a path `remote_identity` reads as an identity on
/// that host.
///
/// # Errors
///
/// `clone_not_https` for an `http`, `ssh`, `git`, `git+ssh`, `ssh+git` or `file` scheme
/// (compared without case), a `file:` path or a scp-like address; `invalid_clone_source`
/// for anything else that is not taken; each with its sentence.
pub fn clone_source(text: &str) -> Result<CloneSource, CloneRefusal> {
    if text.len() > MAX_CLONE_SOURCE_BYTES
        || text
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || hidden(c))
    {
        return Err(invalid());
    }
    let Some(rest) = text.strip_prefix("https://") else {
        return Err(other_than_https(text));
    };
    let Some(slash) = rest.find('/') else {
        return Err(invalid());
    };
    let (authority, path) = rest.split_at(slash);
    if authority.contains(['@', ':']) || !authority.is_ascii() || path.contains(['?', '#']) {
        return Err(invalid());
    }
    // Never `to_lowercase`: it turns U+212A KELVIN SIGN into `k`.
    let host = authority.to_ascii_lowercase();
    if !is_host_name(&host) {
        return Err(invalid());
    }
    let identity = remote_identity(text)
        .filter(|identity| identity.split('/').next() == Some(host.as_str()))
        .ok_or_else(invalid)?;
    Ok(CloneSource {
        address: text.to_owned(),
        host,
        identity,
    })
}

/// The sign-in a clone is given: the holding plugin and the credential. `Debug` prints the
/// plugin's id only.
pub struct HostSignIn {
    /// The holding plugin's id.
    pub plugin_id: String,
    /// The holding plugin's name, as a person reads it.
    pub plugin_name: String,
    /// What git is given for the host: its user, the host and the token.
    pub credential: GitCredential,
}

impl fmt::Debug for HostSignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostSignIn")
            .field("plugin_id", &self.plugin_id)
            .finish_non_exhaustive()
    }
}

/// The holder's `git` secret for `source`'s host, resolved now through `secrets` and never
/// kept, with its `git.user`: when a plugin holds exactly that host, is turned on and
/// `ready`, its role has `git`, and the secret resolves. `None` otherwise: git then uses
/// this machine's own setup.
pub async fn clone_credential(
    plugins: &PluginManager,
    secrets: &dyn SecretSource,
    source: &CloneSource,
) -> Option<HostSignIn> {
    let Served {
        holder,
        name,
        state,
        message: _,
    } = served(plugins, source.host()).await?;
    if state != RepoHostState::Ready {
        return None;
    }
    let (secret, user) = holder.git_secret.zip(holder.git_user)?;
    let id: PluginId = holder.plugin_id.parse().ok()?;
    match secrets.resolve(&id, &secret).await {
        Ok(token) => Some(HostSignIn {
            plugin_id: holder.plugin_id,
            plugin_name: name,
            credential: GitCredential {
                user,
                host: source.host().to_owned(),
                token,
            },
        }),
        Err(_) => {
            tracing::debug!(plugin = %id, "a host's git secret did not resolve, so the clone uses this machine's own setup");
            None
        }
    }
}

/// Clones `clone_from` into `path` and registers it, as `POST /v1/repos` with the choice
/// `clone` asks: the address checked; the holder's credential resolved (`sign_ins` give
/// its row's message to a refusal); the folder checked, made, cloned into and registered
/// by `coord`. Logs the holder's id and whether a sign-in was given, then the repository's
/// id or the code.
///
/// # Errors
///
/// `ServiceError::Clone`, each with its code and sentence; the folder's and the
/// store's (`repo_exists`, `repo_overlaps`, `folder_not_empty`); `no_default_branch`;
/// `git_not_installed`; git's.
pub async fn clone_repo(
    coord: &RepoCoordinator,
    plugins: &PluginManager,
    secrets: &dyn SecretSource,
    sign_ins: &[SignIn],
    path: &Path,
    clone_from: Option<&str>,
) -> Result<Repo, ServiceError> {
    let result = attempt(coord, plugins, secrets, sign_ins, path, clone_from).await;
    match &result {
        Ok(repo) => tracing::info!(repo = %repo.id, "a clone was registered"),
        Err(e) => tracing::info!(code = e.status_and_code().1, "a clone was refused"),
    }
    result
}

/// [`clone_repo`] without the log of its end.
async fn attempt(
    coord: &RepoCoordinator,
    plugins: &PluginManager,
    secrets: &dyn SecretSource,
    sign_ins: &[SignIn],
    path: &Path,
    clone_from: Option<&str>,
) -> Result<Repo, ServiceError> {
    let source = clone_source(clone_from.unwrap_or_default()).map_err(ServiceError::Clone)?;
    let holder = plugins.host_holder(source.host());
    let given = clone_credential(plugins, secrets, &source).await;
    tracing::info!(
        plugin = holder.as_ref().map_or("-", |h| h.plugin_id.as_str()),
        sign_in = given.is_some(),
        "a clone started"
    );
    let credential = given.as_ref().map(|given| &given.credential);
    coord
        .add_clone(path, source.address(), credential)
        .await
        .map_err(|failure| refusal(failure, &source, given.as_ref(), sign_ins))
}

/// What a clone's failure is as the service's error: the folder's and the store's as they
/// are, git's own errors as `ServiceError::Git`, and the host's and the clone's as a
/// `ServiceError::Clone` with its sentence.
fn refusal(
    failure: CloneFailure,
    source: &CloneSource,
    given: Option<&HostSignIn>,
    sign_ins: &[SignIn],
) -> ServiceError {
    let error = match failure {
        CloneFailure::Service(e) => return e,
        CloneFailure::Git(e) => e,
    };
    let identity = source.identity();
    let failed = |line: &str| {
        (
            CloneCode::CloneFailed,
            failed_sentence(identity, line, false),
        )
    };
    let (code, sentence) = match error {
        CloneError::NoDefaultBranch => return ServiceError::Git(GitError::NoDefaultBranch),
        CloneError::Git(e) => return ServiceError::Git(e),
        CloneError::HooksWouldRun => (
            CloneCode::CloneHooksWouldRun,
            CLONE_HOOKS_WOULD_RUN.to_owned(),
        ),
        CloneError::Refused => (
            CloneCode::CloneRefused,
            refused_sentence(source.host(), given, sign_ins),
        ),
        CloneError::TimedOut => failed(&format!(
            "it did not finish in {} minutes",
            CLONE_TIMEOUT.as_secs() / 60
        )),
        CloneError::Failed { line, .. } if given.is_some() && certificate_problem(&line) => {
            failed(CERTIFICATE_NOT_CHECKED)
        }
        CloneError::Failed { line, not_found } => (
            CloneCode::CloneFailed,
            failed_sentence(identity, &line, not_found),
        ),
        CloneError::AddressNotUsable if source.address().contains('=') => {
            failed(ADDRESS_HOLDS_EQUALS)
        }
        CloneError::AddressNotUsable => failed(ADDRESS_CHANGED),
        CloneError::AddressNotRead => failed(ADDRESS_NOT_READ),
    };
    ServiceError::Clone(CloneRefusal::new(code, sentence))
}

/// The line of a clone refused for the address git would use instead of it.
const ADDRESS_CHANGED: &str = "this computer's git configuration changes the address git would use (a url.\u{2026}insteadOf rule or another remote.origin.url), so the host's sign-in is not used for it; narrow that rule, then try again";
/// The line of a clone refused for a character its sign-in cannot go with.
const ADDRESS_HOLDS_EQUALS: &str =
    "the address holds an `=`, so the host's sign-in is not used for it";
/// The line of a clone refused because git's question about the address it would use failed.
const ADDRESS_NOT_READ: &str = "git could not say which address it would use for origin";
/// The line of a clone whose host's certificate git could not check, with a sign-in given:
/// the clone checks the certificate whatever git is set to.
const CERTIFICATE_NOT_CHECKED: &str = "the host's certificate could not be checked, and a git set to skip verification (a proxy that re-signs) is not honoured for a clone with a sign-in";

/// Whether git's `line` says the host's certificate could not be checked.
fn certificate_problem(line: &str) -> bool {
    let line = line.to_lowercase();
    [
        "ssl certificate problem",
        "certificate verify failed",
        "server verification failed",
    ]
    .iter()
    .any(|text| line.contains(text))
}

/// `<host> refused the clone: ...`: with a sign-in given, the holder's plugin and its row's
/// message (else its state's words, else `signed in` when no row is there); without,
/// that no plugin on this runtime gave one.
fn refused_sentence(host: &str, given: Option<&HostSignIn>, sign_ins: &[SignIn]) -> String {
    let needs =
        format!("{host} refused the clone: it needs a sign-in that can read the repository");
    let Some(given) = given else {
        return format!(
            "{needs}, and no plugin on this runtime gives one for {host}, so git used this machine's own setup."
        );
    };
    let row = sign_ins.iter().find(|row| {
        row.kind == SignInKind::Plugin && row.plugin_id.as_deref() == Some(given.plugin_id.as_str())
    });
    let said = match row {
        Some(row) => row
            .message
            .as_deref()
            .unwrap_or_else(|| sign_in_words(row.state)),
        None => "signed in",
    };
    let said = said.strip_suffix('.').unwrap_or(said);
    format!("{needs}. {} on this runtime: {said}.", given.plugin_name)
}

/// `The clone of <identity> failed: <line>.` with the line's own full stop left out, and,
/// for a "not found" line, that the repository may not exist or needs a sign-in.
fn failed_sentence(identity: &str, line: &str, not_found: bool) -> String {
    let line = line.strip_suffix('.').unwrap_or(line);
    let more = if not_found {
        " The repository may not exist, or it needs a sign-in that can read it."
    } else {
        ""
    };
    format!("The clone of {identity} failed: {line}.{more}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_code_is_spelled_and_answered_once() {
        let want = [
            ("clone_not_https", StatusCode::BAD_REQUEST),
            ("invalid_clone_source", StatusCode::BAD_REQUEST),
            ("clone_in_progress", StatusCode::CONFLICT),
            ("clone_hooks_would_run", StatusCode::CONFLICT),
            ("clone_refused", StatusCode::BAD_GATEWAY),
            ("clone_failed", StatusCode::BAD_GATEWAY),
        ];
        assert_eq!(CloneCode::ALL.map(|c| (c.code(), c.status())), want);
        let refusal = CloneRefusal::new(
            CloneCode::CloneFailed,
            "The clone of git.example.com/octo/alpha failed: x.",
        );
        let printed = format!("{refusal:?}");
        assert!(
            printed.contains("clone_failed") && !printed.contains("octo"),
            "{printed}"
        );
    }

    #[test]
    fn a_time_out_and_a_full_stop_read_as_one_sentence() {
        let source = clone_source("https://git.example.com/octo/alpha.git").unwrap();
        let ServiceError::Clone(r) =
            refusal(CloneFailure::Git(CloneError::TimedOut), &source, None, &[])
        else {
            panic!("not a clone's refusal");
        };
        assert_eq!(
            (r.code, r.sentence.as_str()),
            (
                CloneCode::CloneFailed,
                "The clone of git.example.com/octo/alpha failed: it did not finish in 10 minutes."
            )
        );
        assert_eq!(
            failed_sentence("git.example.com/octo/alpha", "fatal: it broke.", false),
            "The clone of git.example.com/octo/alpha failed: fatal: it broke."
        );
    }

    /// The sentence of `failure` for `address`, with a sign-in given or not.
    fn sentence_of(failure: CloneError, address: &str, signed_in: bool) -> (CloneCode, String) {
        let source = match clone_source(address) {
            Ok(source) => source,
            Err(refused) => panic!("{address} was refused: {refused:?}"),
        };
        let given = HostSignIn {
            plugin_id: "hostplug".to_owned(),
            plugin_name: "Host Plug".to_owned(),
            credential: GitCredential {
                user: "x-access-token".to_owned(),
                host: source.host().to_owned(),
                token: smithagents_plugin_host::Secret::new("made-up-clone-token-0123"),
            },
        };
        let given = signed_in.then_some(&given);
        let ServiceError::Clone(r) = refusal(CloneFailure::Git(failure), &source, given, &[])
        else {
            panic!("not a clone's refusal");
        };
        (r.code, r.sentence)
    }

    #[test]
    fn a_certificate_that_could_not_be_checked_is_told_so_only_for_a_clone_that_verified() {
        let line = "fatal: unable to access 'https://git.example.com/octo/alpha.git/': SSL certificate problem: self-signed certificate";
        let failed = || CloneError::Failed {
            line: line.to_owned(),
            not_found: false,
        };
        assert_eq!(
            sentence_of(failed(), "https://git.example.com/octo/alpha.git", true),
            (
                CloneCode::CloneFailed,
                "The clone of git.example.com/octo/alpha failed: the host's certificate could not be checked, and a git set to skip verification (a proxy that re-signs) is not honoured for a clone with a sign-in.".to_owned()
            )
        );
        // With no sign-in given, git's own settings decide the verification: its line stands.
        let (code, sentence) =
            sentence_of(failed(), "https://git.example.com/octo/alpha.git", false);
        assert_eq!(code, CloneCode::CloneFailed);
        assert!(sentence.ends_with("self-signed certificate."), "{sentence}");
    }

    #[test]
    fn an_address_git_would_change_and_one_holding_an_equals_sign_each_have_their_sentence() {
        assert_eq!(
            sentence_of(
                CloneError::AddressNotUsable,
                "https://git.example.com/octo/alpha.git",
                true
            ),
            (
                CloneCode::CloneFailed,
                "The clone of git.example.com/octo/alpha failed: this computer's git configuration changes the address git would use (a url.\u{2026}insteadOf rule or another remote.origin.url), so the host's sign-in is not used for it; narrow that rule, then try again.".to_owned()
            )
        );
        assert_eq!(
            sentence_of(
                CloneError::AddressNotUsable,
                "https://git.example.com/octo/alpha.v=2.git",
                true
            ),
            (
                CloneCode::CloneFailed,
                "The clone of git.example.com/octo/alpha.v=2 failed: the address holds an `=`, so the host's sign-in is not used for it.".to_owned()
            )
        );
        assert_eq!(
            sentence_of(
                CloneError::AddressNotRead,
                "https://git.example.com/octo/alpha.git",
                true
            ),
            (
                CloneCode::CloneFailed,
                "The clone of git.example.com/octo/alpha failed: git could not say which address it would use for origin.".to_owned()
            )
        );
    }
}
