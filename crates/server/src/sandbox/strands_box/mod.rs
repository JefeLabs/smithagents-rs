//! The daemon's code for Strands Box (`box`): the environment every call of
//! it is given, the runner that bounds a call and ends its process group,
//! the check of its version, an agent's profile, the narrow git grant of a
//! worktree agent and the profile's parts made again before each turn.
//!
//! A value never reaches `box`'s arguments or its log: a call is given its
//! environment by [`crate::child_env::set_sandbox_env`] and nothing of the
//! daemon's own beyond a short allowlist.

pub mod check;
pub mod env;
pub mod grant;
pub mod history;
pub mod profile;
pub mod rewrite;
pub mod runner;
pub mod sweep;
pub mod turn;
