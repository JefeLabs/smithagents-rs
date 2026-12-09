//! Docker Sandboxes (`sbx`): one sandbox per agent, a clone of the repository
//! or the agent's folder, started for each turn and stopped after it. Every
//! call begins `--no-input` and is given only sbx's own environment; a value
//! reaches sbx on stdin only; nothing sbx prints is logged.

pub mod check;
pub mod env;
pub mod runner;
