//! Helpers for checking terminal titles, detach receipts and the return to the host shell.

use crate::*;

pub fn assert_detach_receipt(term: &TestTerminal, name: &str, address: &str) {
    let shown = format!("Detached from {name}");
    let detached = format!("{shown} ({address}). The agent is still running.");
    // The narrow test terminal can wrap the receipt. Check the emitted text and that the detach
    // notice is visible on the restored screen.
    assert!(
        term.wait_for_output(secs(2), &detached),
        "{}",
        term.text_with_scrollback()
    );
    assert!(
        term.wait_for(secs(2), |text| text.contains(&shown)),
        "{}",
        term.text()
    );
    assert_eq!(term.output_count(&detached), 1);
    assert_eq!(term.output_count("Tip: Run 'facade attach"), 0);
}

pub fn wait_for_title(term: &TestTerminal, from: usize, title: &str) {
    // ConPTY can serialize the title as OSC 0 with BEL. A Unix PTY preserves OSC 2 with ST.
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            let bytes = term.output_since(from);
            let output = String::from_utf8_lossy(&bytes);
            [0, 2].into_iter().any(|osc| {
                ["\x07", "\x1b\\"]
                    .into_iter()
                    .any(|end| output.contains(&format!("\x1b]{osc};{title}{end}")))
            })
        }),
        "missing title {title:?}: {:?}",
        String::from_utf8_lossy(&term.output_since(from))
    );
}

/// Runs a Shell command below a shell page with history above it.
pub fn run_below_a_shell_page(home: &TestHome, args: &[&str]) -> TestTerminal {
    TestTerminal::spawn(
        home.command(shell())
            .args([
                "-c",
                "printf 'HOST-HISTORY\\n'; \
                 i=0; while [ \"$i\" -lt 24 ]; do printf 'shell line %s\\n' \"$i\"; i=$((i + 1)); done; \
                 printf 'HOST-PAGE\\nHOST-PROMPT\\n'; \
                 facade \"$@\"; result=$?; \
                 printf 'HOST-RETURN\\n'; exit \"$result\"",
                "host",
            ])
            .args(args)
            // As in an SSH session, what a test selects stays off this computer's clipboard.
            .env("SSH_TTY", "test"),
        100,
        24,
    )
}

/// After the attachment ends, the host is on its main screen and the shell page is as before,
/// followed by the opening line, `receipt` and the shell's next line, with none of `agent_text`.
pub fn assert_shell_page_returned(
    term: &TestTerminal,
    opening: &str,
    receipt: &str,
    agent_text: &[&str],
) {
    assert!(
        term.wait_for(LOADED_TIMEOUT, |view| view.contains("HOST-RETURN")),
        "{}",
        term.text_with_scrollback()
    );
    assert!(!term.on_alternate_screen());
    let text = term.text_with_scrollback();
    assert_eq!(text.matches("HOST-HISTORY").count(), 1, "{text}");
    for shown in agent_text {
        assert!(!text.contains(shown), "{shown}: {text}");
    }
    let (_, after) = text
        .split_once("HOST-PAGE\nHOST-PROMPT\n")
        .unwrap_or_else(|| panic!("no shell page: {text}"));
    assert_eq!(
        after.trim_end(),
        format!("{opening}\n{receipt}\nHOST-RETURN"),
        "{text}"
    );
}

/// The title a terminal shows after `output`: the last one set with OSC 0 or 2, where a title
/// saved with `CSI 22 t` comes back with `CSI 23 t`.
pub fn shown_title(output: &[u8]) -> String {
    let text = String::from_utf8_lossy(output);
    let (mut title, mut saved) = (String::new(), Vec::new());
    let mut rest = &*text;
    while let Some(at) = rest.find('\x1b') {
        rest = &rest[at + 1..];
        if let Some(osc) = rest.strip_prefix(']') {
            let end = osc.find(['\x07', '\x1b']).unwrap_or(osc.len());
            if let Some(set) = osc[..end]
                .strip_prefix("0;")
                .or_else(|| osc[..end].strip_prefix("2;"))
            {
                title = set.to_string();
            }
            rest = &osc[end..];
        } else if let Some(csi) = rest.strip_prefix('[') {
            let end = csi
                .find(|ch: char| ('@'..='~').contains(&ch))
                .unwrap_or(csi.len());
            if csi[end..].starts_with('t') {
                let mut params = csi[..end].split(';');
                let (operation, which) = (params.next(), params.next().unwrap_or("0"));
                match (operation, which) {
                    (Some("22"), "0" | "2") => saved.push(title.clone()),
                    (Some("23"), "0" | "2") => title = saved.pop().unwrap_or(title),
                    _ => {}
                }
            }
            rest = &csi[end..];
        }
    }
    title
}

/// The title the host shows now.
pub fn shown(term: &TestTerminal) -> String {
    shown_title(&term.output_since(0))
}
