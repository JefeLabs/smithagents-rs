//! The daemon's code for Strands Box (`box`): the environment every call of
//! it is given, the runner that bounds a call and ends its process group,
//! and the check of its version.
//!
//! A value never reaches `box`'s arguments or its log: a call is given its
//! environment by [`crate::child_env::set_sandbox_env`] and nothing of the
//! daemon's own beyond a short allowlist.

pub mod check;
pub mod env;
pub mod profile;
pub mod runner;
