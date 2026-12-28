//! Runs coding CLIs for Facade Framework. The `interface` module defines the rule file format, the
//! driver interface and the algorithms shared by all CLIs. The `runtime` module runs agents.

#![warn(missing_docs, unreachable_pub)]

// The parts that run a CLI also build as a test target of their own (`tests/runtime.rs`), which
// needs the drivers; there this crate goes by its outside name.
extern crate self as facade_kernel;

pub mod interface;
#[cfg(not(test))]
pub mod runtime;
#[cfg(test)]
mod test_support;
