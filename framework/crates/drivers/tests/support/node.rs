//! Runs the plugin and extension code of the CLIs that take some.

/// Runs `script`, an ES module, with Node, and returns whether it ran: false where this machine
/// has no Node.
pub(crate) fn run_with_node(script: &str) -> bool {
    let Ok(output) = std::process::Command::new("node")
        .args(["--input-type=module", "-e", script])
        .output()
    else {
        eprintln!("node is not installed: the plugin and extension code is not run");
        return false;
    };
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    true
}
