//! What Facade Framework knows of a CLI: the list of CLIs, the rule file and the driver of each, and the
//! algorithms they share.

// Catalog and program: which CLIs there are, and which program each one is.
pub mod catalog;
pub mod entries;

// Launch: the command line and the environment of a start.
pub mod arguments;
pub mod environment;
pub mod launch;

// Project and MCP: the entries a run needs in its project, and the MCP server.
pub mod mcp;
pub mod project;

// Session: hooks, saved sessions and their files.
pub mod history;
pub mod hooks;
pub mod session;

// Typing: what is typed into the terminal.
pub mod typing;

// Reading: what the screen and the reports say.
pub mod input_box;
pub mod reading;

// What these share.
pub mod config;

mod rule_text;
