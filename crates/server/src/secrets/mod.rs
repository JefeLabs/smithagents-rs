//! The secrets service: the one reader and writer of `<home>/secrets.toml`
//! and the one place a pointer is followed.
//!
//! The file holds pointers, never values: a variable's name, a command, or a
//! reference a provider plugin resolves. A value exists only as a
//! [`Secret`](smithagents_plugin_host::Secret), and nothing here logs, prints
//! or quotes the file's text, a command's arguments or a value.

// Task 5's service is the first caller of the pointer, the file and the
// resolution.
#[allow(dead_code)]
mod file;
#[allow(dead_code)]
mod pointer;
#[allow(dead_code)]
mod resolve;
