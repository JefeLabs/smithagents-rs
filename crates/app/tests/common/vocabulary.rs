//! The vocabulary commands for the tests: [`FakeVocabulary`] stands in for the
//! link's [`VocabularyCommands`]. It records each call and answers it when the
//! test says so, and [`host_vocabulary`] is the words a daemon of this build
//! serves in its catalog, written by hand. Every value is made up.

use std::cell::RefCell;
use std::collections::VecDeque;

use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use smithagents_app::link::{LinkError, VocabularyCommands, VocabularySaved};
use smithagents_core::overrides::{PluginVocabulary, VocabularyOverrides};
use smithagents_core::plugin::{RoleInfo, ShapeInfo, Vocabulary};

/// One call of the commands, with its arguments.
#[derive(Debug, Clone, PartialEq)]
pub enum VocabularyCall {
    Vocabulary {
        plugin: String,
    },
    Save {
        plugin: String,
        expected: VocabularyOverrides,
        overrides: VocabularyOverrides,
    },
    HostVocabulary,
}

type Waiting<T> = RefCell<VecDeque<oneshot::Sender<Result<T, LinkError>>>>;

/// Records each call in `sent` and answers it when the test says so: each
/// kind waits for its own answer, oldest first, or for ever (as `FakeTools`'
/// calls do).
#[derive(Default)]
pub struct FakeVocabulary {
    sent: RefCell<Vec<VocabularyCall>>,
    vocabularies: Waiting<PluginVocabulary>,
    saves: Waiting<VocabularySaved>,
    words: Waiting<Vocabulary>,
}

/// Answers the oldest call of one kind still waiting.
fn answer<T>(pending: &Waiting<T>, what: &str, result: Result<T, LinkError>) {
    let sender = pending
        .borrow_mut()
        .pop_front()
        .unwrap_or_else(|| panic!("a {what} call waits for an answer"));
    let _ = sender.send(result);
}

/// A call that waits on `pending` until the test answers it.
fn waiting<T: 'static>(pending: &Waiting<T>) -> LocalBoxFuture<'static, Result<T, LinkError>> {
    let (tx, rx) = oneshot::channel();
    pending.borrow_mut().push_back(tx);
    async move { rx.await.unwrap_or(Err(LinkError::Stopped)) }.boxed_local()
}

impl FakeVocabulary {
    /// Answers the oldest read of a plugin's overrides still waiting.
    pub fn answer_vocabulary(&self, result: Result<PluginVocabulary, LinkError>) {
        answer(&self.vocabularies, "plugin vocabulary", result);
    }

    /// Answers the oldest save still waiting.
    pub fn answer_save(&self, result: Result<VocabularySaved, LinkError>) {
        answer(&self.saves, "save", result);
    }

    /// Answers the oldest read of the host's words still waiting.
    pub fn answer_host_vocabulary(&self, result: Result<Vocabulary, LinkError>) {
        answer(&self.words, "host vocabulary", result);
    }

    /// Every call, in order.
    pub fn sent(&self) -> Vec<VocabularyCall> {
        self.sent.borrow().clone()
    }

    /// The (plugin, expected, overrides) of each save, in order.
    pub fn saves(&self) -> Vec<(String, VocabularyOverrides, VocabularyOverrides)> {
        self.sent
            .borrow()
            .iter()
            .filter_map(|call| match call {
                VocabularyCall::Save {
                    plugin,
                    expected,
                    overrides,
                } => Some((plugin.clone(), expected.clone(), overrides.clone())),
                _ => None,
            })
            .collect()
    }
}

impl VocabularyCommands for FakeVocabulary {
    fn plugin_vocabulary(
        &self,
        plugin: &str,
    ) -> LocalBoxFuture<'static, Result<PluginVocabulary, LinkError>> {
        self.sent.borrow_mut().push(VocabularyCall::Vocabulary {
            plugin: plugin.to_owned(),
        });
        waiting(&self.vocabularies)
    }

    fn save_plugin_vocabulary(
        &self,
        plugin: &str,
        expected: VocabularyOverrides,
        overrides: VocabularyOverrides,
    ) -> LocalBoxFuture<'static, Result<VocabularySaved, LinkError>> {
        self.sent.borrow_mut().push(VocabularyCall::Save {
            plugin: plugin.to_owned(),
            expected,
            overrides,
        });
        waiting(&self.saves)
    }

    fn host_vocabulary(&self) -> LocalBoxFuture<'static, Result<Vocabulary, LinkError>> {
        self.sent.borrow_mut().push(VocabularyCall::HostVocabulary);
        waiting(&self.words)
    }
}

fn role(name: &str, types: &[&str]) -> RoleInfo {
    RoleInfo {
        name: name.into(),
        types: types.iter().map(|&t| t.into()).collect(),
    }
}

fn shape(name: &str, needs: &[&str]) -> ShapeInfo {
    ShapeInfo {
        name: name.into(),
        needs: needs.iter().map(|&n| n.into()).collect(),
    }
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|&w| w.into()).collect()
}

/// The vocabulary a daemon of this build serves in its catalog, written by
/// hand in `Role::ALL`'s order: status (enum), health (enum), reference
/// (text), body (text), author (text, tags), assignee (text, tags), labels
/// (tags), repository (text, ref), branch (text), base_branch (text),
/// worktree (text), created_at (datetime), closed_at (datetime), clone_url
/// (text). The shapes
/// and their needs: ticket: status; change: status, repository, branch;
/// repository: repository; branch: repository, branch; monitor: health. The
/// categories: todo, doing, done, dropped. The tones: ok, warn, error, info,
/// neutral.
pub fn host_vocabulary() -> Vocabulary {
    Vocabulary {
        roles: vec![
            role("status", &["enum"]),
            role("health", &["enum"]),
            role("reference", &["text"]),
            role("body", &["text"]),
            role("author", &["text", "tags"]),
            role("assignee", &["text", "tags"]),
            role("labels", &["tags"]),
            role("repository", &["text", "ref"]),
            role("branch", &["text"]),
            role("base_branch", &["text"]),
            role("worktree", &["text"]),
            role("created_at", &["datetime"]),
            role("closed_at", &["datetime"]),
            role("clone_url", &["text"]),
        ],
        shapes: vec![
            shape("ticket", &["status"]),
            shape("change", &["status", "repository", "branch"]),
            shape("repository", &["repository"]),
            shape("branch", &["repository", "branch"]),
            shape("monitor", &["health"]),
        ],
        categories: words(&["todo", "doing", "done", "dropped"]),
        tones: words(&["ok", "warn", "error", "info", "neutral"]),
    }
}
