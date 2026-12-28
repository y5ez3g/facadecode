//! Defines the interface that CLI drivers implement and the format of CLI rule files. Maintains the
//! CLI catalog and provides algorithms shared across CLIs.

// The driver interface, the rule file format and the CLI catalog.
pub mod catalog;

// Program: which program to run, based on the `clis` table in `facade.json`.
pub mod entries;

// Launch: the command line and the environment of a start.
pub mod arguments;
pub mod environment;
pub mod launch;

// Tools: the MCP server, hooks and shared project entries for each run.
pub mod hooks;
pub mod mcp;
pub mod project;

// Session: history, saved sessions and the run's session file.
pub mod history;
pub mod session;

// Typing: what is typed into the terminal.
pub mod typing;

// Reading: what the screen and the reports say.
pub mod input_box;
pub mod reading;

// What these share.
pub mod config;

mod rule_text;
