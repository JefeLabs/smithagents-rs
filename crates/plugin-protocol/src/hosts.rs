//! `[provides.host]`: the git hosts a plugin serves, checked when its manifest is read.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use smithagents_plugin_sdk::text::hidden;

use crate::actions::{ActionDecl, Effect, InputDecl, Scope};
use crate::fields::FieldType;
use crate::manifest::{Manifest, ManifestError};
use crate::vocabulary::Shape;

/// The most host names in `[provides.host] hosts`.
pub const MAX_HOSTS: usize = 8;
/// The most characters in one host name.
pub const MAX_HOST_CHARS: usize = 253;
/// The most characters in `[provides.host] git`'s user name.
pub const MAX_GIT_USER_CHARS: usize = 128;
/// The most characters in `[provides.host] compare`.
pub const MAX_COMPARE_CHARS: usize = 512;

/// `[provides.host]`: the git hosts this plugin serves, and what the daemon may do for them
/// through the plugin. A declaration only: it runs nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct HostRole {
    /// The host names served: 1 to [`MAX_HOSTS`], each once, in lower case, with no port.
    #[serde(default)]
    pub hosts: Vec<String>,
    /// What git is given to talk to these hosts over HTTPS.
    #[serde(default)]
    pub git: Option<HostGit>,
    /// The id of the plugin's action that opens a pull request.
    #[serde(default)]
    pub pull_request: Option<String>,
    /// An address template for a page that compares two branches: `{path}`, `{base}` and
    /// `{head}` are filled in.
    #[serde(default)]
    pub compare: Option<String>,
}

/// `[provides.host] git`: the secret git is given as the password over HTTPS, and the user name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct HostGit {
    /// The key of one of the manifest's `[[secrets]]`.
    #[serde(default)]
    pub secret: String,
    /// The user name git is given with it.
    #[serde(default)]
    pub user: String,
}

/// The action `[provides.host] pull_request` binds, as the daemon calls it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PullRequestBinding {
    /// The action's id.
    pub action: String,
    /// The one resource the action applies to (of shape `repository`).
    pub resource: String,
    /// The action declares the input `draft`.
    pub draft: bool,
    /// The resource the input `closes` takes its options from, when the action declares it.
    pub closes: Option<String>,
}

/// 1 to 253 characters of `a-z`, `0-9`, `.` and `-`, holding a `.`, not starting or ending
/// with `.` or `-` (so no port, no upper case).
#[must_use]
pub fn is_host_name(host: &str) -> bool {
    let edge = |c: char| c == '.' || c == '-';
    (1..=MAX_HOST_CHARS).contains(&host.len())
        && host.contains('.')
        && host
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || edge(c))
        && !host.starts_with(edge)
        && !host.ends_with(edge)
}

/// In this order: `hosts`, `git`'s secret, `git`'s user, `pull_request`'s action, its shape,
/// `compare`. `Ok(())` for a manifest without the role.
pub(crate) fn check_host_role(m: &Manifest) -> Result<(), ManifestError> {
    let Some(role) = &m.provides().host else {
        return Ok(());
    };
    check_hosts(&role.hosts)?;
    if let Some(git) = &role.git {
        if !m.secrets().iter().any(|s| s.key == git.secret) {
            return Err(ManifestError::HostUnknownSecret);
        }
        check_git_user(&git.user)?;
    }
    if let Some(id) = &role.pull_request {
        let action = m
            .actions()
            .iter()
            .find(|a| a.id == *id)
            .ok_or(ManifestError::HostUnknownAction)?;
        if !is_pull_request_action(m, action) {
            return Err(ManifestError::HostBadPullRequestAction);
        }
    }
    if let Some(compare) = &role.compare {
        check_compare(compare, &role.hosts)?;
    }
    Ok(())
}

fn check_hosts(hosts: &[String]) -> Result<(), ManifestError> {
    let mut seen = HashSet::new();
    let fine = (1..=MAX_HOSTS).contains(&hosts.len())
        && hosts
            .iter()
            .all(|h| is_host_name(h) && seen.insert(h.as_str()));
    if fine {
        Ok(())
    } else {
        Err(ManifestError::HostBadHosts)
    }
}

fn check_git_user(user: &str) -> Result<(), ManifestError> {
    let fine = (1..=MAX_GIT_USER_CHARS).contains(&user.chars().count())
        && !user
            .chars()
            .any(|c| hidden(c) || c.is_whitespace() || c == ':');
    if fine {
        Ok(())
    } else {
        Err(ManifestError::HostBadGitUser)
    }
}

fn is_pull_request_action(m: &Manifest, action: &ActionDecl) -> bool {
    action.effect == Effect::Remote
        && action_resource(m, action).is_some()
        && action.inputs.iter().all(|i| input_fits(m, i))
        && ["head", "base", "title", "body"]
            .iter()
            .all(|key| action.inputs.iter().any(|i| i.key == *key))
}

/// The one resource a row action applies to, when it is of shape `repository`.
fn action_resource<'a>(m: &'a Manifest, action: &'a ActionDecl) -> Option<&'a str> {
    let applies = action.applies_to.as_ref()?;
    let [kind] = applies.resources.as_slice() else {
        return None;
    };
    let shape = m.resource(kind)?.shape.as_deref().and_then(Shape::parse);
    (applies.scope == Scope::Row && shape == Some(Shape::Repository)).then_some(kind.as_str())
}

/// Whether one input is what a pull request's action allows under its key.
fn input_fits(m: &Manifest, input: &InputDecl) -> bool {
    let text = input.ty == FieldType::Text;
    match input.key.as_str() {
        "head" | "base" | "title" => text && input.required,
        "body" => text && input.multiline && !input.required,
        "draft" => input.ty == FieldType::Bool && !input.required,
        "closes" => text && !input.required && closes_options(m, input).is_some(),
        _ => !input.required,
    }
}

/// The resource `closes` takes its options from, when it is of shape `ticket`.
fn closes_options<'a>(m: &'a Manifest, input: &'a InputDecl) -> Option<&'a str> {
    let from = &input.options_from.as_ref()?.resource;
    let shape = m.resource(from)?.shape.as_deref().and_then(Shape::parse);
    (shape == Some(Shape::Ticket)).then_some(from.as_str())
}

/// The placeholders a `compare` address may hold, each at most once.
const PLACEHOLDERS: [&str; 3] = ["{path}", "{base}", "{head}"];

/// Whether every brace of `compare` opens or closes one of the placeholders, none twice.
/// The address is scanned left to right, so a placeholder that only appears once another
/// is taken out of the text (`{ba{path}se}`) is a stray brace, as it reads.
fn placeholders_fine(compare: &str) -> bool {
    let mut seen = [false; PLACEHOLDERS.len()];
    let mut rest = compare;
    while let Some(at) = rest.find(['{', '}']) {
        let tail = &rest[at..];
        let Some(i) = PLACEHOLDERS.iter().position(|p| tail.starts_with(p)) else {
            return false;
        };
        if std::mem::replace(&mut seen[i], true) {
            return false;
        }
        rest = &tail[PLACEHOLDERS[i].len()..];
    }
    true
}

fn check_compare(compare: &str, hosts: &[String]) -> Result<(), ManifestError> {
    let fine = compare.chars().count() <= MAX_COMPARE_CHARS
        && !compare.chars().any(|c| hidden(c) || c.is_whitespace())
        && hosts
            .iter()
            .any(|h| compare.starts_with(&format!("https://{h}/")))
        && placeholders_fine(compare);
    if fine {
        Ok(())
    } else {
        Err(ManifestError::HostBadCompare)
    }
}

impl Manifest {
    /// The action `[provides.host] pull_request` binds; `None` without the role or the key.
    /// After `parse` the action exists and has the shape `check_host_role` asks for.
    #[must_use]
    pub fn pull_request_binding(&self) -> Option<PullRequestBinding> {
        let id = self.provides().host.as_ref()?.pull_request.as_ref()?;
        let action = self.actions().iter().find(|a| a.id == *id)?;
        let resource = action_resource(self, action)?.to_owned();
        let closes = action
            .inputs
            .iter()
            .find(|i| i.key == "closes")
            .and_then(|i| closes_options(self, i))
            .map(str::to_owned);
        Some(PullRequestBinding {
            action: action.id.clone(),
            resource,
            draft: action.inputs.iter().any(|i| i.key == "draft"),
            closes,
        })
    }
}
