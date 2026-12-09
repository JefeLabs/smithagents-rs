//! Docker Sandboxes (`sbx`): one sandbox per agent, a clone of the repository
//! or the agent's folder, started for each turn and stopped after it. Every
//! call begins `--no-input` and is given only sbx's own environment; a value
//! reaches sbx on stdin only; nothing sbx prints is logged.

pub mod back;
pub mod check;
pub mod close;
pub mod create;
pub mod env;
pub mod name;
pub mod record;
pub mod runner;
pub mod state;
pub mod turn;
