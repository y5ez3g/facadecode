//! Facade Framework's eight MCP tools, as `tools/list` lists them.

/// MCP-3, MCP-11, MCP-12, MCP-17: The tool names, descriptions and input schemas served by the daemon.
pub const DEFINITIONS: &str = include_str!("tools.json");
