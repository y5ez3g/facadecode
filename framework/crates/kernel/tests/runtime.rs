//! Tests of what runs a CLI, with the real drivers. The drivers build on this crate, so its own unit
//! tests cannot use them: this target builds the same source files against the library.
//!
//! The library exposes these names only for this test target. They include
//! `entry_changes` and `take_back_entry` from `environment`, `CardRead`, `Content`,
//! `Hint` and `emptied` from `input_box`, and `redacted` and `shown_command` from `launch`.

// Only the daemon calls some of what these files offer it.
#![allow(dead_code, unused_imports)]

#[path = "../src/runtime/mod.rs"]
mod runtime;
#[path = "../src/test_support.rs"]
mod test_support;
