//! The agent's environment: the variables of `[agent_env]` every agent's
//! process is given, each resolved to its value, and the one sentence that
//! says why they could not be.
//!
//! The sentence names each variable that did not resolve, by the name the
//! owner gave it (a key of `secrets.toml`), with that variable's own
//! sentence; or the file's sentence while it cannot be used. It is for the
//! holder of the daemon's token only, as every sentence that names what the
//! file holds: the daemon's log never holds it.

use std::fmt;

use async_trait::async_trait;
use smithagents_core::agent::AgentProgram;
use smithagents_core::secrets::SecretOrigin;
use smithagents_plugin_host::Secret;

use crate::sign_ins::turn::TurnSignal;

/// The route's sentence for a variable's name that is one of the daemon's
/// ([`CommandDecl::is_reserved_env_name`](smithagents_plugin_protocol::CommandDecl::is_reserved_env_name)).
pub(crate) const RESERVED_VARIABLE: &str = "The names SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME \
                                            are the daemon's: an agent's variable cannot have one.";
/// The route's sentence for a new variable beyond the 64 `[agent_env]` holds.
pub(crate) const TOO_MANY_VARIABLES: &str = "This daemon's agents are given at most 64 variables.";

/// The warning of a variable whose `env` pointer reads a variable every
/// agent inherits ([`pointer_warning`]): fixed, and naming nothing. It is
/// for the overview and the `PUT`'s answer; nothing logs it.
pub(crate) const INHERITED_POINTER: &str = "Agents of every daemon started from the same \
                                            environment can read the variable this points at. \
                                            Point at a variable named SMITHAGENTS_SECRET_…, a \
                                            command or a provider.";
/// How the variables begin that no agent inherits (`child_env` removes
/// them from every process the daemon starts).
const NOT_INHERITED: &str = "SMITHAGENTS_SECRET_";

/// The warning for the variable `name` of `[agent_env]` whose entry points
/// at `origin`: [`INHERITED_POINTER`] for an `env` pointer that reads a
/// variable agents inherit, one not named `SMITHAGENTS_SECRET_…`, unless it
/// is `name` itself (`ANTHROPIC_BASE_URL = { env = "ANTHROPIC_BASE_URL" }`
/// sets again what agents inherit anyway); else none.
pub(crate) fn pointer_warning(name: &str, origin: &SecretOrigin) -> Option<String> {
    match origin {
        SecretOrigin::Env { name: read } if !read.starts_with(NOT_INHERITED) && read != name => {
            Some(INHERITED_POINTER.to_owned())
        }
        SecretOrigin::Env { .. }
        | SecretOrigin::None
        | SecretOrigin::Command { .. }
        | SecretOrigin::Provider { .. }
        | SecretOrigin::DaemonVariable { .. }
        | SecretOrigin::PluginCommand { .. } => None,
    }
}

/// How every sentence of the agent's environment begins, and the line the
/// daemon's log gives while the file cannot be used; alone, what the agent
/// service's log gives for a message refused for it.
pub(crate) const COULD_NOT: &str = "the agent's environment could not be put together";
/// Where the owner sees what to fix.
const SEE: &str = "See Settings, Secrets.";

/// The variables an agent's process is given, each with its value, sorted by
/// name. `Debug` prints the names only: `AgentEnv(["GH_TOKEN", "NPM_TOKEN"])`.
#[derive(Clone, Default)]
pub struct AgentEnv {
    /// Sorted by name, each name once.
    vars: Vec<(String, Secret)>,
}

impl AgentEnv {
    /// The variables, sorted by name; of a name given twice, the later value.
    pub fn new(vars: Vec<(String, Secret)>) -> AgentEnv {
        vars.into_iter()
            .fold(AgentEnv::default(), |env, (name, value)| {
                env.with(name, value)
            })
    }

    /// The same variables with `name` set to `value`: added in its place by
    /// name, or its value replaced.
    pub fn with(mut self, name: impl Into<String>, value: Secret) -> AgentEnv {
        let name = name.into();
        match self.find(&name) {
            Ok(at) => self.vars[at].1 = value,
            Err(at) => self.vars.insert(at, (name, value)),
        }
        self
    }

    /// The names, sorted.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.iter().map(|(name, _)| name)
    }

    pub fn get(&self, name: &str) -> Option<&Secret> {
        self.find(name).ok().map(|at| &self.vars[at].1)
    }

    pub fn is_empty(&self) -> bool {
        self.vars.is_empty()
    }

    /// Each name and its value, sorted by name: for the builder of an
    /// agent's process, which alone takes a value's text.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &Secret)> {
        self.vars.iter().map(|(name, value)| (name.as_str(), value))
    }

    /// Where `name` is, or where it would go.
    fn find(&self, name: &str) -> Result<usize, usize> {
        self.vars
            .binary_search_by(|(have, _)| have.as_str().cmp(name))
    }
}

impl fmt::Debug for AgentEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("AgentEnv")
            .field(&self.names().collect::<Vec<_>>())
            .finish()
    }
}

/// The test a source is given for the variables an agent's program is not
/// given (another program's sign-in or folder variables): yes for a name to
/// leave out. The lifetime is the borrow's, so a closure that borrows is
/// passed as it is.
pub type SkipFn<'a> = dyn for<'n> Fn(&'n str) -> bool + Send + Sync + 'a;

/// Why a start, a message or a polish pass has no environment to run in.
/// Each carries one sentence, for the holder of the daemon's token only: the
/// daemon's log never holds it.
//
// `Debug` is written by hand: a sentence may name a variable, so only the
// kind prints.
#[derive(Clone, PartialEq, Eq)]
pub enum EnvRefusal {
    /// The environment could not be put together:
    /// [`AgentEnvSource::agent_env`]'s sentence.
    Unresolved(String),
    /// The program is held for what its agents' sign-in is, so what asked
    /// waits as it does for any hold: the hold's sentence.
    Held(String),
}

impl fmt::Debug for EnvRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            EnvRefusal::Unresolved(_) => "Unresolved",
            EnvRefusal::Held(_) => "Held",
        })
    }
}

impl EnvRefusal {
    /// The sentence, whichever the kind.
    pub fn sentence(&self) -> &str {
        match self {
            EnvRefusal::Unresolved(sentence) | EnvRefusal::Held(sentence) => sentence,
        }
    }

    /// The sentence, whichever the kind, as the one an environment that was
    /// asked for by [`AgentEnvSource::agent_env_for`] answers with.
    pub fn into_sentence(self) -> String {
        match self {
            EnvRefusal::Unresolved(sentence) | EnvRefusal::Held(sentence) => sentence,
        }
    }
}

/// Where the agent's environment comes from: the daemon's secrets service
/// ([`SecretsService`](super::SecretsService)), the sign-in service over it,
/// or a test's own.
///
/// What a source answers is everything an agent's process is given beyond
/// what it inherits from the daemon. A source may add variables of its own
/// to what it answers ([`AgentEnv::with`]: the sign-in service adds a
/// program's own sign-in folder); nothing else adds any: the daemon sets no
/// variable of its own in an agent's process.
///
/// A source answers within a bounded time, and keeps to a bound of its own:
/// nothing around the call stops it, and what asked waits meanwhile. A
/// message holds its agent, and a plain folder's agent its folder, while it
/// asks (another message to that agent, or to an agent of that folder, is
/// refused); an intent's start holds the intent service's start lock, which
/// Send and every pass of the queue take, so every other start waits; a
/// polish pass's intent stays polishing.
///
/// The secrets service's bound, as its code has it: at most 64 variables,
/// four at a time, so at most 16 times what the slowest variable can take.
/// An `env` pointer is read at once; a command runs for at most 10
/// seconds; a provider's reference for at most its `timeout_secs` (1 to 60),
/// after the provider's version check and its own secrets (at most 16, each
/// a command of at most 10 seconds) and, before the service is connected, a
/// wait of at most 10 seconds. So about 16 minutes when every variable is a
/// reference of a provider that allows 60 seconds, and 64 minutes at the
/// very most.
#[async_trait]
pub trait AgentEnvSource: Send + Sync {
    /// Every variable of `[agent_env]`, resolved now (four at a time), or the
    /// sentence that says why not:
    /// `the agent's environment could not be put together: NAME (SENTENCE); NAME (SENTENCE). See Settings, Secrets.`
    /// for each variable that did not resolve, by name, or
    /// `the agent's environment could not be put together: secrets.toml cannot be used: REASON. See Settings, Secrets.`
    /// No file, or no table: an empty `AgentEnv`.
    async fn agent_env(&self) -> Result<AgentEnv, String>;

    /// [`agent_env`](Self::agent_env) for an agent whose program is not given
    /// the variables `skip` says yes to (another program's sign-in or folder
    /// variables): such a variable is not resolved at all, so its command or
    /// reference never runs and its failure refuses nothing. The default
    /// resolves every variable and then drops the skipped ones; the secrets
    /// service overrides it to skip before resolving.
    async fn agent_env_except(
        &self,
        skip: &(dyn for<'a> Fn(&'a str) -> bool + Send + Sync),
    ) -> Result<AgentEnv, String> {
        let env = self.agent_env().await?;
        Ok(AgentEnv::new(
            env.iter()
                .filter(|(name, _)| !skip(name))
                .map(|(name, value)| (name.to_owned(), value.clone()))
                .collect(),
        ))
    }

    /// [`agent_env_except`](Self::agent_env_except) for an agent of
    /// `program`. A source that keeps something per program (a sign-in
    /// folder) overrides it; the default ignores `program`.
    ///
    /// # Errors
    ///
    /// The sentence that says why the environment could not be put together,
    /// as [`agent_env`](Self::agent_env) gives it.
    async fn agent_env_for(
        &self,
        program: AgentProgram,
        skip: &(dyn for<'a> Fn(&'a str) -> bool + Send + Sync),
    ) -> Result<AgentEnv, String> {
        let _ = program;
        self.agent_env_except(skip).await
    }

    /// What a start, a message or a polish pass asks for an agent of
    /// `program`: [`agent_env_for`](Self::agent_env_for)'s environment, or
    /// why there is none, told apart: the environment could not be put
    /// together ([`EnvRefusal::Unresolved`]), or the program is held for
    /// what its sign-in is ([`EnvRefusal::Held`]: what asked waits). The
    /// default wraps `agent_env_for`'s sentence as `Unresolved`, so a source
    /// that holds nothing overrides nothing.
    ///
    /// # Errors
    ///
    /// The refusal that says why the environment could not be had.
    async fn agent_env_checked(
        &self,
        program: AgentProgram,
        skip: &SkipFn<'_>,
    ) -> Result<AgentEnv, EnvRefusal> {
        self.agent_env_for(program, skip)
            .await
            .map_err(EnvRefusal::Unresolved)
    }

    /// How a turn or a polish pass of `program` went, for a source that
    /// wants to know. The default ignores it.
    ///
    /// Never fails a turn: it stores, sets holds and returns, and never
    /// publishes (the sign-in service's loop does, after the agent is
    /// released). It is called once per turn that ran, before the agent's
    /// reservation is released and after the program's own hold has read the
    /// turn's end, so the more specific reason is the last word. A container
    /// agent's turn is never told: its readings are another Claude Code's. Nor
    /// is a sandboxed agent's: its readings are the sandbox's own sign-in's.
    async fn note_turn(&self, program: AgentProgram, signal: TurnSignal) {
        let _ = (program, signal);
    }

    /// `[container_git]`'s token resolved now, with its user
    /// (`DEFAULT_GIT_USER` when the file has none): `None` when the file has
    /// no `[container_git].token`. Every source answers it: a source with
    /// no push credential says `Ok(None)` itself, so a silent default never
    /// takes the token from a container.
    ///
    /// # Errors
    ///
    /// The sentence that says why the token does not resolve, as
    /// [`push_credential_unresolved`] makes it; for the holder of the
    /// daemon's token only, never logged.
    async fn container_git(&self) -> Result<Option<GitCredential>, String>;

    /// The host `[container_git]`'s token is for, in lower case, read from
    /// the file with no resolution (no provider command runs): `None` when
    /// the file has no `[container_git].token` or cannot be read. Every
    /// source answers it.
    async fn container_git_host(&self) -> Option<String>;

    /// What the plugin holding `host` (a host name, lower case) gives a container's git for
    /// it. Nothing by default.
    async fn held_git(&self, host: &str) -> HeldGit {
        let _ = host;
        HeldGit::default()
    }

    /// The `compare` template of the plugin holding `host`, whatever its state. None by
    /// default.
    async fn held_compare(&self, host: &str) -> Option<String> {
        let _ = host;
        None
    }
}

/// The push credential: a user (no secret) and the token. `Debug` prints
/// neither.
#[derive(Clone)]
pub struct GitCredential {
    pub user: String,
    /// The one host the token is given to, in lower case (no secret).
    pub host: String,
    pub token: Secret,
}

impl fmt::Debug for GitCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitCredential").finish_non_exhaustive()
    }
}

/// What the plugin holding a git host gives a container's clone and push for it, read now.
/// `Debug` prints whether each member is there, never a name, a token or a sentence.
#[derive(Clone, Default)]
pub struct HeldGit {
    /// The name of the plugin that holds the host, is turned on and whose role has `git`.
    pub signs_in: Option<String>,
    /// Its `git` secret for the host, resolved now, with its user and that host: `Some`
    /// only while it is ready and the secret resolves.
    pub credential: Option<GitCredential>,
    /// Why there is none while `signs_in` is `Some`, with no full stop at its end: not ready,
    /// its state's sentence (`<plugin> cannot run now: <its status's sentence>`); ready, its
    /// secret not resolved, `<plugin>'s sign-in on this runtime: <its row's message, else its
    /// state's words>`, `None` with no row.
    pub why: Option<String>,
}

impl fmt::Debug for HeldGit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HeldGit")
            .field("signs_in", &self.signs_in.is_some())
            .field("credential", &self.credential.is_some())
            .field("why", &self.why.is_some())
            .finish()
    }
}

/// How the push credential's sentence begins, and alone what the log says of
/// a refusal for it (never [`COULD_NOT`]'s words: they send the owner to
/// `[agent_env]`).
pub(crate) const PUSH_CREDENTIAL_COULD_NOT: &str = "the push credential could not be put together";

/// `the push credential could not be put together: container_git.token
/// (SENTENCE). See Settings, Secrets.`
pub(crate) fn push_credential_unresolved(sentence: &str) -> String {
    format!("{PUSH_CREDENTIAL_COULD_NOT}: container_git.token ({sentence}). {SEE}")
}

/// The sentence for the variables of `failed` that did not resolve, each
/// with its own sentence: one `NAME (SENTENCE)` each, sorted by name.
pub(crate) fn unresolved(mut failed: Vec<(String, String)>) -> String {
    failed.sort();
    let each: Vec<String> = failed
        .iter()
        .map(|(name, sentence)| format!("{name} ({sentence})"))
        .collect();
    format!("{COULD_NOT}: {}. {SEE}", each.join("; "))
}

/// The sentence while the file cannot be used, from the file's own
/// (`secrets.toml cannot be used: REASON`).
pub(crate) fn file_unusable(sentence: &str) -> String {
    format!("{COULD_NOT}: {sentence}. {SEE}")
}

/// Why the agents' environment could not be put together, in parts: the
/// sign-in service tells a sign-in variable that does not resolve from any
/// other failure. Like the sentence, it is for the holder of the daemon's
/// token only: the log never holds it.
#[derive(Debug, Clone, PartialEq)]
pub enum EnvFailure {
    /// `secrets.toml` cannot be used: the file's own sentence.
    File(String),
    /// Each variable that did not resolve, with its sentence, sorted by name.
    Variables(Vec<(String, String)>),
}

impl EnvFailure {
    /// The one sentence the agent service and the routes have always said.
    pub fn sentence(&self) -> String {
        match self {
            EnvFailure::File(sentence) => file_unusable(sentence),
            EnvFailure::Variables(failed) => unresolved(failed.clone()),
        }
    }
}

/// What the daemon's log says while the file cannot be used, from what it
/// says of the file (`secrets.toml cannot be used: CLASS`).
pub(crate) fn file_unusable_logged(logged: &str) -> String {
    format!("{COULD_NOT}: {logged}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret(value: &str) -> Secret {
        Secret::new(value)
    }

    fn values(env: &AgentEnv) -> Vec<(&str, &str)> {
        env.iter()
            .map(|(name, value)| (name, value.expose()))
            .collect()
    }

    #[test]
    fn a_refusal_prints_its_kind_and_never_its_sentence() {
        let sentence = "the agent's environment could not be put together: LEAK_5ECRET_NAME (x)";
        for refusal in [
            EnvRefusal::Unresolved(sentence.to_owned()),
            EnvRefusal::Held(sentence.to_owned()),
        ] {
            let printed = format!("{refusal:?}");
            assert!(!printed.contains("LEAK_5ECRET_NAME"), "{printed}");
            assert!(!printed.contains("environment"), "{printed}");
            let printed = format!("{refusal:#?}");
            assert!(!printed.contains("LEAK_5ECRET_NAME"), "{printed}");
        }
        assert_eq!(
            format!("{:?}", EnvRefusal::Held(sentence.to_owned())),
            "Held"
        );
        assert_eq!(
            format!("{:?}", EnvRefusal::Unresolved(sentence.to_owned())),
            "Unresolved"
        );
    }

    #[test]
    fn a_variable_is_added_or_replaced_and_the_names_stay_sorted() {
        let env = AgentEnv::default();
        assert!(env.is_empty());
        let env = env
            .with("NPM_TOKEN", secret("npm-5ecret"))
            .with("GH_TOKEN", secret("gh-5ecret"))
            .with(String::from("Z_LAST"), secret("z-5ecret"));
        assert!(!env.is_empty());
        assert_eq!(
            values(&env),
            [
                ("GH_TOKEN", "gh-5ecret"),
                ("NPM_TOKEN", "npm-5ecret"),
                ("Z_LAST", "z-5ecret")
            ]
        );
        // Replaced in its place.
        let env = env.with("NPM_TOKEN", secret("other-5ecret"));
        assert_eq!(
            values(&env),
            [
                ("GH_TOKEN", "gh-5ecret"),
                ("NPM_TOKEN", "other-5ecret"),
                ("Z_LAST", "z-5ecret")
            ]
        );
        assert_eq!(
            env.get("NPM_TOKEN").map(Secret::expose),
            Some("other-5ecret")
        );
        assert!(
            env.get("npm_token").is_none(),
            "names are compared byte for byte"
        );
        assert_eq!(
            env.names().collect::<Vec<_>>(),
            ["GH_TOKEN", "NPM_TOKEN", "Z_LAST"]
        );
        // Byte order: upper case before `_`, before lower case.
        let env = env.with("_U", secret("u")).with("a", secret("a"));
        assert_eq!(
            env.names().collect::<Vec<_>>(),
            ["GH_TOKEN", "NPM_TOKEN", "Z_LAST", "_U", "a"]
        );
    }

    #[test]
    fn made_from_a_list_the_names_are_sorted_and_the_later_of_two_wins() {
        let env = AgentEnv::new(vec![
            ("B_TWO".into(), secret("b-5ecret")),
            ("A_ONE".into(), secret("first-5ecret")),
            ("A_ONE".into(), secret("later-5ecret")),
        ]);
        assert_eq!(
            values(&env),
            [("A_ONE", "later-5ecret"), ("B_TWO", "b-5ecret")]
        );
        assert!(AgentEnv::new(Vec::new()).is_empty());
    }

    #[test]
    fn an_agent_env_prints_its_names_and_never_a_value() {
        let env = AgentEnv::new(vec![
            ("NPM_TOKEN".into(), secret("npm-5ecret")),
            ("GH_TOKEN".into(), secret("gh-5ecret")),
        ]);
        assert_eq!(format!("{env:?}"), r#"AgentEnv(["GH_TOKEN", "NPM_TOKEN"])"#);
        assert!(!format!("{env:#?}").contains("5ecret"));
        assert_eq!(format!("{:?}", AgentEnv::default()), "AgentEnv([])");
        // A clone is the same variables.
        assert_eq!(values(&env.clone()), values(&env));
    }

    #[test]
    fn the_sentence_names_each_variable_that_did_not_resolve_by_name() {
        assert_eq!(
            unresolved(vec![
                ("B_TWO".into(), "its command failed (exit status 3)".into()),
                ("A_ONE".into(), "the variable X is not set".into()),
            ]),
            "the agent's environment could not be put together: A_ONE (the variable X is not \
             set); B_TWO (its command failed (exit status 3)). See Settings, Secrets."
        );
        assert_eq!(
            unresolved(vec![("A_ONE".into(), "Fake Vault is turned off".into())]),
            "the agent's environment could not be put together: A_ONE (Fake Vault is turned \
             off). See Settings, Secrets."
        );
        assert_eq!(
            file_unusable("secrets.toml cannot be used: it is writable by group or others"),
            "the agent's environment could not be put together: secrets.toml cannot be used: \
             it is writable by group or others. See Settings, Secrets."
        );
        assert_eq!(
            file_unusable_logged("secrets.toml cannot be used: a table is not a plugin id"),
            "the agent's environment could not be put together: secrets.toml cannot be used: \
             a table is not a plugin id"
        );
    }
}
