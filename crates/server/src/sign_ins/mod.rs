//! The sign-in service: what this daemon knows of each sign-in it holds or
//! uses, one row each, and how often it looks again.
//!
//! A sign-in is a pointer, never a credential: the daemon persists none.
//! What the service keeps in the database is its own record of settings
//! ([`record`]), under one key of the `settings` table.

pub mod record;
