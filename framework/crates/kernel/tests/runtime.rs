//! Tests of what runs a CLI, with the real drivers. The drivers build on this crate, so its own unit
//! tests cannot use them: this target builds the same source files against the library.
//!
//! Only for that, the library makes public what no other crate names: `WIRING_INPUT`,
//! `entry_changes` and `take_back_entry` of `environment`; `CardRead`, `Content` and `hint_rows` of
//! `input_box`; `redacted` and `shown_command` of `launch`; and `ToolsPanel` of `reading`.

// Only the daemon calls some of what these files offer it.
#![allow(dead_code, unused_imports)]

#[path = "../src/runtime/mod.rs"]
mod runtime;
#[path = "../src/test_support.rs"]
mod test_support;
