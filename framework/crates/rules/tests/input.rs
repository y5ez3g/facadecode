//! MSG-30, START-13. Interactions and answers to trust questions in recorded terminals.
mod recorded;
use facade_rules::{Pattern, find, read_wait};
use facade_screen::Screen;
use recorded::view_of;

fn recorded(cli: &str) -> Vec<serde_json::Value> {
    recorded::screens("input", cli)
}
fn screen_of(cli: &str, label: &str) -> serde_json::Value {
    recorded(cli)
        .into_iter()
        .find(|screen| screen["label"] == label)
        .unwrap_or_else(|| panic!("no screen {label}"))
}
#[test]
fn start_13_kiro_finds_its_trust_warning_wrapped_in_a_narrow_terminal() {
    let rule = find("kiro-cli").unwrap().unwrap();
    let question = rule.yolo.question.as_ref().unwrap();
    let shows = |screen: &serde_json::Value, pattern: &Pattern| {
        view_of(screen).rows.iter().any(|row| {
            let text: String = row.iter().map(|cell| cell.text()).collect();
            pattern.is_match(text.trim_end())
        })
    };
    let reads = |screen: &serde_json::Value| read_wait(Some(rule), &view_of(screen));
    let mut wrong = Vec::new();

    let recorded_screen = screen_of(
        "kiro-cli-platforms",
        "kiro-cli-3.8.2-macos-text-40/question",
    );
    let mut accepting = recorded_screen.clone();
    accepting["rows"][29] = serde_json::json!({ "cells": "   No, exit" });
    accepting["rows"][30] = serde_json::json!({ "cells": " ❯ Yes, I accept" });
    accepting["cursor"]["y"] = 30.into();
    for (name, screen, selected) in [
        ("the recorded screen", &recorded_screen, false),
        (
            "the recorded screen with the trusting answer selected",
            &accepting,
            true,
        ),
    ] {
        let reading = reads(screen);
        let found = [&question.shown, &question.answer, &question.selected]
            .map(|pattern| shows(screen, pattern));
        if reading.is_none() || found != [true, true, selected] {
            wrong.push(format!(
                "{name}: {reading:?}; question, trusting answer, its selection found: {found:?}",
            ));
        }
    }

    // `text` as its first line stands where the terminal wraps it after one of its words, from
    // `shortest` on, and whole.
    fn cuts<'a>(text: &'a str, shortest: &str) -> Vec<&'a str> {
        text.match_indices(' ')
            .map(|(at, _)| &text[..at])
            .chain([text])
            .filter(|cut| cut.len() >= shortest.len())
            .collect()
    }
    let heading = "Warning: Kiro is running in trust all tools mode";
    let paragraph = "By proceeding, you confirm that you understand the risks and accept \
                     responsibility for all actions taken during this session.";
    for line in cuts(heading, "Warning: Kiro is running")
        .into_iter()
        .chain(cuts(paragraph, "By proceeding, you confirm"))
    {
        if !question.shown.is_match(&format!(" {line}")) {
            wrong.push(format!("{line:?} is not taken for the question"));
        }
    }
    let footer = "esc to cancel · ↑↓ to navigate · ↵ to select";
    for line in cuts(footer, "esc to cancel") {
        if line.chars().count() + 2 > 40 {
            continue;
        }
        let mut screen = recorded_screen.clone();
        screen["rows"][33] = serde_json::json!({ "cells": format!("  {line}") });
        let rest = footer[line.len()..].trim_start();
        screen["rows"][34] = serde_json::json!({ "cells": format!("   {rest}") });
        let reading = reads(&screen);
        if reading.is_none() {
            wrong.push(format!("the footer cut to {line:?}: {reading:?}",));
        }
    }

    for line in [
        " Warning: Kiro is running in a sandbox",
        " Warning: Kiro is running in trust all tools mode for now",
        " Note: Warning: Kiro is running in trust all tools mode",
        " By proceeding, you confirm that you accept the terms",
    ] {
        if question.shown.is_match(line) {
            wrong.push(format!("{line:?} is taken for the question"));
        }
    }
    for line in [
        "  esc to cancel the request",
        "  press esc to cancel · ↑↓ to navigate",
    ] {
        let mut screen = recorded_screen.clone();
        screen["rows"][33] = serde_json::json!({ "cells": line });
        screen["rows"][34] = serde_json::json!({ "cells": "" });
        let reading = reads(&screen);
        if reading.is_some() {
            wrong.push(format!("the footer replaced by {line:?}: {reading:?}",));
        }
    }
    let screens: Vec<_> = recorded("kiro-cli")
        .into_iter()
        .chain(recorded("kiro-cli-platforms"))
        .collect();
    for screen in &screens {
        let found = [&question.shown, &question.answer].map(|pattern| shows(screen, pattern));
        if found[0] != found[1] {
            wrong.push(format!(
                "{}: question, trusting answer found: {found:?}",
                screen["label"]
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// START-13. Claude Code wraps its folder trust question to the terminal's width: 40 columns wide,
/// 2.1.339 breaks `Quick safety check: Is this a project you created` after `project`. The rule
/// still finds the question, its trusting answer and that answer's selection, so a start with YOLO
/// on can answer it. The sentence's first line counts cut after any of its words from `Is` on. A
/// line that goes on with other words, or has these words further in, is not the question, and no
/// recorded screen shows the question without its trusting answer.
#[test]
fn start_13_claude_finds_its_trust_question_wrapped_in_a_narrow_terminal() {
    let rule = find("claude").unwrap().unwrap();
    let question = rule.yolo.question.as_ref().unwrap();
    let patterns = [&question.shown, &question.answer, &question.selected];
    let mut wrong = Vec::new();

    let mut screen = Screen::new(40, 20, 0);
    screen.feed(include_bytes!("input/claude-2.1.339-trust-40.vt"));
    let rows = |screen: &Screen| -> Vec<String> {
        (screen.view().rows.iter())
            .map(|row| {
                let text: String = row.iter().map(|cell| cell.text()).collect();
                text.trim_end().to_owned()
            })
            .collect()
    };
    let at = (rows(&screen).iter())
        .position(|row| row.ends_with("No, exit"))
        .expect("the recorded screen shows both answers");
    for (name, redraw, selected) in [
        ("the recorded screen", String::new(), false),
        (
            "the recorded screen with the trusting answer selected",
            format!(
                "\x1b[{};1H\x1b[2K   No, exit\x1b[{};1H\x1b[2K \u{276f} Yes, I trust this folder",
                at + 1,
                at + 2
            ),
            true,
        ),
    ] {
        screen.feed(redraw.as_bytes());
        let found = patterns.map(|pattern| rows(&screen).iter().any(|row| pattern.is_match(row)));
        let reading = read_wait(Some(rule), &screen.view());
        if found != [true, true, selected] || reading.is_none() {
            wrong.push(format!(
                "{name}: {reading:?}; question, trusting answer, its selection found: {found:?}",
            ));
        }
    }

    let sentence = "Quick safety check: Is this a project you created or one you trust?";
    for (end, _) in sentence.match_indices(' ').chain([(sentence.len(), "")]) {
        let line = &sentence[..end];
        if line.len() >= "Quick safety check: Is".len()
            && !question.shown.is_match(&format!(" {line}"))
        {
            wrong.push(format!("{line:?} is not taken for the question"));
        }
    }
    for line in [
        " Quick safety check:",
        " Quick safety check: Is this a sandbox",
        " Quick safety check: Is this a project from last week",
        " Quick safety check: Is the build green?",
        " Note: Quick safety check: Is this a project you created",
        " Note: Quick safety check: Is this a project",
    ] {
        if question.shown.is_match(line) {
            wrong.push(format!("{line:?} is taken for the question"));
        }
    }
    for screen in recorded("claude")
        .into_iter()
        .chain(recorded("claude-platforms"))
    {
        let found = [&question.shown, &question.answer].map(|pattern| {
            view_of(&screen).rows.iter().any(|row| {
                let text: String = row.iter().map(|cell| cell.text()).collect();
                pattern.is_match(text.trim_end())
            })
        });
        if found[0] != found[1] {
            wrong.push(format!(
                "{}: question, trusting answer found: {found:?}",
                screen["label"]
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
