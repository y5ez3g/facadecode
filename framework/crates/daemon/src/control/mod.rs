//! Starts, resumes, stops, renames and removes agents. Tracks each run.

// Starting and resuming agents.
pub(crate) mod launch;
pub(crate) mod locations;
pub(crate) mod resume;
pub(crate) mod start;
pub(crate) mod startup_slots;

// Tracking, recovering and stopping runs.
pub(crate) mod runs;
pub(crate) mod stop;

// Guests, the agents that Facade Framework did not start.
pub(crate) mod guests;
