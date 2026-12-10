//! Helpers for the integration tests: the daemon binary, a temporary home
//! that stops its daemon on drop, and a git fixture (the link tests), plus
//! [`ui`] for the headless shell tests, [`root`] for those of the window's
//! root view, [`intents`] for the intent tests, [`remote`] for the link to
//! a runtime on another machine and [`tools`] for those of the plugins'
//! tools.
//! [`secrets`] has the daemon's secrets overviews, for the Secrets section's tests.
//! [`page`] works the start page, for the tests of its operations on another machine.
#![allow(dead_code)]

pub mod action_runs;
pub mod chat;
pub mod feedback;
pub mod feedback_submit;
pub mod hosts;
pub mod intents;
pub mod monitors;
pub mod page;
pub mod programs;
pub mod remote;
pub mod root;
pub mod secrets;
pub mod sign_ins;
pub mod steps;
pub mod tools;
pub mod ui;
pub mod vocabulary;

// The daemon binary, a temporary home that stops its daemon on drop, and a
// git fixture are `smithagents_test_support`'s, shared with the client's
// tests. Each test binary uses some of these.
#[allow(unused_imports)]
pub use smithagents_test_support::{
    daemon_bin, fake_claude, git, init_repo, no_agy_or_codex, runs_the_daemon_of, stop_daemon,
    TestHome,
};
