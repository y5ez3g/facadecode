//! Manages connections to other machines and looks up local and remote agents.

// Machines and their agents.
pub(crate) mod directory;
pub(crate) mod lookup;
pub(crate) mod machines;
pub(crate) mod remote_agents;

// Live connections and routes to other machines.
pub(crate) mod connections;

// Machine sessions and SSH connection setup.
pub(crate) mod activity;
pub(crate) mod session;
pub(crate) mod ssh;
pub(crate) mod wire;
