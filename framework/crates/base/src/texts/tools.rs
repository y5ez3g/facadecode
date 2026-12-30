//! Facade Framework's eight MCP tools, as `tools/list` lists them.

/// The daemon's MCP tool names, descriptions and input schemas (MCP-3, MCP-11, MCP-12, MCP-17).
/// [`definitions`] replaces the placeholder in `start_agent` with the list of CLIs.
pub const DEFINITIONS: &str = include_str!("tools.json");

/// Returns [`DEFINITIONS`] with the names of the CLIs in this build filled in.
pub fn definitions(clis: &[&str]) -> String {
    DEFINITIONS.replace("${clis}", &clis.join(", "))
}
