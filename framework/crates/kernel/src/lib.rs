//! How Facade Framework runs a coding CLI. This crate holds the driver interface that each CLI's
//! rule implements and the algorithms every CLI shares: finding the program, composing its
//! command and environment, wiring its tools, reading its sessions, encoding typed input and
//! reading its screen. It knows no CLI by name; the drivers crate supplies the drivers.
//!
//! Each module has its own source file. Its public items form its interface.

// The parts that run a CLI also build as a test target of their own (`tests/runtime.rs`), which
// needs the drivers; there this crate goes by its outside name.
extern crate self as facade_kernel;

pub mod interface;
#[cfg(not(test))]
pub mod runtime;
#[cfg(test)]
mod test_support;
