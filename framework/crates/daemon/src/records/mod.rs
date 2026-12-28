//! Manages the store and local agent list. Tracks work that keeps the daemon running.

pub(crate) mod agents;
pub(crate) mod api;
pub(crate) mod catalog;
pub(crate) mod lifecycle;
pub(crate) mod store;
pub(crate) mod time_limits;

pub(crate) use lifecycle::log;
