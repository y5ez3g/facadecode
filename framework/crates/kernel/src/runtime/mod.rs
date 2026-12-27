//! What runs the CLIs: `runs` prepares a run, has the keeper start it and follows it to its end, and
//! `agent` holds a running CLI's terminal and screen, types into it and reads its state.

pub mod agent;
pub mod runs;
