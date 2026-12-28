//! Installs Facade Framework's programs, starts the keeper and the daemon, and connects to other
//! machines over SSH.

pub(crate) mod install;
pub(crate) mod installer;
pub(crate) mod service;
pub mod ssh;
pub(crate) mod start;
