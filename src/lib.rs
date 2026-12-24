//! Commit message rules, configuration and Git message cleanup.
//!
//! Everything here works on strings. Reading files, standard input and Git
//! repositories is left to the `commit-check` binary.

pub mod cleanup;
pub mod config;
pub mod message;
pub mod rules;
