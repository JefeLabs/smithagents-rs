//! The sign-in service: what this daemon knows of each sign-in it holds or
//! uses, one row each, and how often it looks again.
//!
//! A sign-in is a pointer, never a credential: the daemon persists none.
//! What the service keeps in the database is its own record of settings
//! ([`record`]), under one key of the `settings` table. The rows themselves
//! are derived from what the daemon already reads ([`rows`]).

pub mod record;
pub mod rows;

use smithagents_core::sign_ins::SignIn;

/// One row of the overview, and what a check of it runs. A plan holds no
/// manifest and nothing that could put one on the wire: only the row and the
/// words of a check.
#[derive(Debug, Clone, PartialEq)]
pub struct RowPlan {
    pub row: SignIn,
    pub check: RowCheck,
}

/// What a check of one row runs.
#[derive(Debug, Clone, PartialEq)]
pub enum RowCheck {
    /// Nothing runs: the agents row of a program this daemon cannot run
    /// (agy and Codex).
    None,
    /// `claude auth status --json`.
    ClaudeCode,
    /// A1's check of these plugins' secrets, then the declared check, if
    /// any.
    Plugin {
        /// The ids of the plugins whose secrets are checked.
        secrets_of: Vec<String>,
        declared: Option<DeclaredCheck>,
    },
}

/// The check a built-in plugin declares in `[sign_in.command]`: one of its
/// commands, run with `args`, whose exit status alone is read.
#[derive(Debug, Clone, PartialEq)]
pub struct DeclaredCheck {
    pub plugin_id: String,
    /// What the sign-in is called (the row's name).
    pub name: String,
    /// The plugin command's name.
    pub command: String,
    /// The plugin command's label.
    pub label: String,
    pub args: Vec<String>,
    /// The exit codes that mean signed out.
    pub signed_out_exit: Vec<i32>,
}
