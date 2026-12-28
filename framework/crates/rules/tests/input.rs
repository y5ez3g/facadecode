//! The input readers against screens recorded from each CLI, in `tests/input/<cli>.json`. A label
//! names the recording: the CLI's version and the screen, such as `claude-2.1.312/typed`. Each
//! screen keeps its rows' text, the cells drawn dim, inverse, or coloured, and the cursor; a wide
//! character takes two columns. A screen whose only input row may be a hint or a draft, as Muse
//! draws both in colour, says `"unsure": true`: it reads unknown, with that row.

mod recorded;

use std::ops::Range;

use facade_base::model::{
    agent::WaitKind,
    terminal::{HiddenRows, InputState},
};
use facade_rules::{
    InputRule, PasteDisclosure, PasteDrawing, Pasted, Pattern, ProbeVerdict, UnknownCause, find,
    is_full_draft, is_own_draft, moved_input, narrows_selector_on, read_box, read_box_for_screen,
    read_box_for_typing, read_draft, read_input, restored, shows_folded_end, shows_paste_end,
    shows_paste_placeholder, space_taken, verdict_of,
};
use facade_screen::{Screen, ScreenView, VisibleCell};
use recorded::view_of;

fn recorded(cli: &str) -> Vec<serde_json::Value> {
    recorded::screens("input", cli)
}

/// Reads every recorded screen of `cli` with its rule, and checks that the recordings show every
/// state the rule reads.
fn reads_as_recorded(cli: &str) {
    let rule = find(cli).unwrap().unwrap();
    let mut wrong = Vec::new();
    let mut states = Vec::new();
    let screens = recorded(cli);
    for screen in &screens {
        let read = read_input(&rule.input, &view_of(screen));
        let expected = screen["expect"].as_str().unwrap();
        if read.state.as_str() != expected {
            wrong.push(format!(
                "{}: {} ({}), expected {expected}",
                screen["label"],
                read.state.as_str(),
                read.evidence
            ));
        }
        assert_eq!(read.mechanism, Some(rule.input.mechanism()));
        let unsure = screen["unsure"] == true;
        let boxed = read_box(&rule.input, &view_of(screen));
        if boxed.unsure != unsure || unsure && boxed.line.is_none() {
            wrong.push(format!(
                "{}: unsure {}, with a row {}, expected unsure {unsure}",
                screen["label"],
                boxed.unsure,
                boxed.line.is_some()
            ));
        }
        states.push(expected);
    }
    assert!(
        wrong.is_empty(),
        "{} of {} screens of {cli} read wrong:\n{}",
        wrong.len(),
        screens.len(),
        wrong.join("\n")
    );
    states.sort();
    states.dedup();
    // Recorded unknown states include Grok Build starting its session, Codex pickers,
    // Muse's unsure drafts, OpenCode's cut input, and Pi's provisioning and cut dialogs.
    let shown: &[&str] = match cli {
        "codex" | "grok" | "kimi" | "muse" | "opencode" | "pi" => {
            &["draft", "interaction", "unknown", "usable"]
        }
        _ => &["draft", "interaction", "usable"],
    };
    assert_eq!(states, shown, "the recordings of {cli} show every state");
}

#[test]
fn claude_screens_read_as_recorded() {
    // TERM-56, MSG-29. The 2.1.333 Mac recordings show a session name on the right and history
    // on the left. The fixtures keep the composer rows and cursor from the screen log.
    reads_as_recorded("claude");
}

#[test]
fn kimi_screens_read_as_recorded() {
    // TERM-56, MSG-30, MSG-33, MSG-34: Kimi 2.10.2 fullscreen frames with a background caret,
    // shell mode, long literal pastes, menus and the restoring spinner from the M6 recordings.
    reads_as_recorded("kimi");
    let screens = recorded("kimi");
    let screen = |suffix: &str| {
        screens
            .iter()
            .find(|screen| screen["label"] == format!("kimi-2.10.2/{suffix}"))
            .unwrap()
            .clone()
    };
    let rule = find("kimi").unwrap().unwrap();
    let typed = read_box(&rule.input, &view_of(&screen("fullscreen-typed-draft")));
    assert_eq!(typed.info.state, InputState::Draft);
    assert_eq!(typed.draft.as_deref(), Some("Hello fullscreen pinned"));
    let shell = read_box(&rule.input, &view_of(&screen("fullscreen-shell-mode")));
    assert_eq!(shell.info.state, InputState::Usable, "{shell:?}");
    assert_eq!(shell.line.as_ref().map(|line| line.row), Some(26));
    let paste = read_box(&rule.input, &view_of(&screen("fullscreen-long-paste-200")));
    assert_eq!(paste.info.state, InputState::Draft);
    assert!(
        paste
            .draft
            .as_deref()
            .is_some_and(|text| text.contains("row189") && text.contains("row200"))
    );
    for suffix in [
        "fullscreen-permission-write",
        "fullscreen-permission-write-down",
        "fullscreen-permission-bash",
    ] {
        let read = read_box(&rule.input, &view_of(&screen(suffix)));
        assert_eq!(read.info.state, InputState::Interaction, "{suffix}");
        assert_eq!(read.wait_kind, Some(WaitKind::Permission), "{suffix}");
    }
    let slash = read_box(&rule.input, &view_of(&screen("fullscreen-slash-menu")));
    assert_eq!(slash.info.state, InputState::Interaction);
    let at_menu = read_box(&rule.input, &view_of(&screen("fullscreen-at-menu")));
    assert_eq!(
        at_menu.info.state,
        InputState::Draft,
        "the @ file menu leaves its @ trigger in the draft"
    );
    assert_eq!(at_menu.draft.as_deref(), Some("@"));
    // The restoring spinner has no composer and no background caret: never usable or draft.
    let restoring = read_box(
        &rule.input,
        &view_of(&screen("fullscreen-restoring-session")),
    );
    assert_eq!(restoring.info.state, InputState::Unknown);
}

#[test]
fn term_56_background_caret_is_unique_blank_and_opt_in() {
    // TERM-56: only one blank cell on a non-default background inside a complete frame counts.
    let base: serde_json::Value =
        serde_json::from_str(include_str!("../../../rules/kimi.json")).unwrap();
    let mut input_json = base["input"].clone();
    let rule_for = |value: &serde_json::Value| -> InputRule {
        serde_json::from_value(value["input"].clone()).unwrap()
    };
    let view = |caret: Option<(usize, usize, &str)>, extra: &[(usize, usize)]| {
        let mut rows: Vec<Vec<VisibleCell>> = (0..8)
            .map(|y| {
                let text = match y {
                    1 => format!(" ╭{}╮", "─".repeat(15)),
                    2 => format!(" │ > {:<12}│", ""),
                    3 => format!(" ╰{}╯", "─".repeat(15)),
                    _ => " ".repeat(20),
                };
                text.chars()
                    .enumerate()
                    .map(|(x, ch)| VisibleCell::new(&ch.to_string(), x, false, false, false, false))
                    .collect()
            })
            .collect();
        for &(x, y) in extra {
            rows[y][x] = VisibleCell::new(" ", x, false, false, false, false);
            rows[y][x].background = Some(1);
        }
        if let Some((x, y, text)) = caret {
            let mut cell = VisibleCell::new(text, x, false, false, false, false);
            cell.background = Some(1);
            rows[y][x] = cell;
        }
        ScreenView {
            rows,
            cols: 20,
            continues: vec![false; 8],
            cursor: (0, 7),
            cursor_visible: false,
            synchronized_update: false,
        }
    };
    let kimi_input = rule_for(&base);
    let single = view(Some((5, 2, " ")), &[]);
    let sr = read_box(&kimi_input, &single);
    assert_eq!(sr.info.state, InputState::Usable, "{}", sr.info.evidence);

    // Highlighted text is not a caret space; two background spaces or a caret outside the frame do not place it.
    for ambiguous in [
        view(Some((5, 2, "x")), &[]),
        view(Some((5, 2, " ")), &[(6, 2)]),
        view(None, &[(5, 5)]),
        view(None, &[]),
    ] {
        let read = read_box(&kimi_input, &ambiguous);
        assert_eq!(
            read.info.state,
            InputState::Unknown,
            "{} {ambiguous:?}",
            read.info.evidence
        );
    }

    // Opt-in: another frame or the same frame with the flag off keeps refusing a hidden cursor.
    input_json["drawn_background_cursor"] = serde_json::json!(false);
    let off: InputRule = serde_json::from_value(input_json).unwrap();
    assert_eq!(read_box(&off, &single).info.state, InputState::Unknown);
}

#[test]
fn the_whole_paste_matches_the_wrapping_drawn_by_real_composers() {
    // MSG-39. Each capture is from a managed 90-by-30 terminal. The only logical
    // newline in the paste follows the message heading.
    let words = "amber birch cobalt delta elm fern granite hazel iris juniper kelp larch";
    for (cli, name, raw) in [
        (
            "omp",
            "OMP",
            include_bytes!("input/omp-19.2.1-wrapped-message.vt").as_slice(),
        ),
        (
            "opencode",
            "OPENCODE",
            include_bytes!("input/opencode-2.1.4-wrapped-message.vt").as_slice(),
        ),
        (
            "claude",
            "CLAUDE",
            include_bytes!("input/claude-2.1.335-wrapped-message.vt").as_slice(),
        ),
    ] {
        let text = format!(
            "📨 Message m1 from command line\nFW244-{name}-START {words} FW244-{name}-MIDDLE {words} FW244-{name}-END "
        );
        let rule = find(cli).unwrap().unwrap();
        let mut screen = Screen::new(90, 30, 0);
        screen.feed(raw);
        let reading = read_box(&rule.input, &screen.view());
        assert!(screen.output_frame_complete(), "{cli}");
        assert_eq!(reading.info.state, InputState::Draft, "{cli}");
        assert!(reading.draft_hidden().is_none(), "{cli}");
        assert!(reading.draft_cursor.is_some(), "{cli}");
        assert!(reading.draft_continuations.is_empty(), "{cli}");
        assert!(
            !reading.matches_delivery_draft(&rule.paste, &text, true),
            "{cli}"
        );
        assert!(
            reading.matches_draft_ignoring_whitespace(&rule.paste, &text),
            "{cli}: {reading:?}"
        );
    }
}

#[test]
fn the_whole_paste_matches_wrapped_words_and_unicode_without_whitespace() {
    let rule = find("pi").unwrap().unwrap();
    let border = "─\x1b[79b";
    for (first, second, text) in [
        (
            "antidisestablishment",
            "arianism",
            "antidisestablishmentarianism",
        ),
        ("你好", "世界", "你好世界"),
        ("🙂", "👍", "🙂👍"),
        ("ＡＢ", "Ｃ", "ＡＢＣ"),
        ("é", "clair", "e\u{0301}clair"),
    ] {
        let column = unicode_width::UnicodeWidthStr::width(second) + 1;
        let frame = format!(
            "\x1b[?25h\x1b[H{border}\r\n{first}\r\n{second}\x1b[7m \x1b[27m\r\n{border}\x1b[3;{column}H"
        );
        let mut screen = Screen::new(80, 24, 0);
        screen.feed(frame.as_bytes());
        let reading = read_box(&rule.input, &screen.view());
        assert_eq!(
            reading.draft.as_deref(),
            Some(format!("{first}\n{second}").as_str()),
            "{first:?} + {second:?}",
        );
        assert!(
            reading.matches_draft_ignoring_whitespace(&rule.paste, text),
            "{first:?} + {second:?}",
        );
        assert!(
            !reading.matches_draft_ignoring_whitespace(&rule.paste, &format!("{text}x")),
            "{first:?} + {second:?}",
        );
    }
}

#[test]
fn a_placeholder_left_beside_the_whole_visible_paste_is_rejected() {
    let rule = find("pi").unwrap().unwrap();
    let border = "─\x1b[79b";
    let text = "a message";
    let marker = "[paste #1 9 chars]";
    let column = marker.len() + 1;
    let frame = format!(
        "\x1b[?25h\x1b[H{border}\r\n{text}\r\n{marker}\x1b[7m \x1b[27m\r\n{border}\x1b[3;{column}H"
    );
    let mut screen = Screen::new(80, 24, 0);
    screen.feed(frame.as_bytes());
    let reading = read_box(&rule.input, &screen.view());
    assert!(facade_rules::is_paste_placeholder(&rule.paste, marker));
    assert_eq!(
        reading.draft.as_deref(),
        Some(format!("{text}\n{marker}").as_str())
    );
    assert!(!reading.matches_draft_ignoring_whitespace(&rule.paste, text));
    assert!(!reading.matches_delivery_draft(&rule.paste, text, true));
}

#[test]
fn omp_19_2_1_paste_previews_keep_the_visible_draft_and_probe_inputs() {
    // MSG-29, MSG-39. These 120×30 terminal streams are from managed Oh My Pi. The shorter
    // original paste is shown literally. A complete preview identifies its chip, while another
    // chip or visible text still belongs to the editor's draft.
    let rule = find("omp").unwrap().unwrap();
    let read = |raw: &[u8]| {
        let mut screen = Screen::new(120, 30, 0);
        screen.feed(raw);
        let reading = read_box(&rule.input, &screen.view());
        let for_typing = read_box_for_typing(&rule.input, &screen.view(), true);
        assert_eq!(for_typing, reading);
        assert_eq!(reading.info.state, InputState::Draft, "{reading:?}");
        assert!(!reading.unsure);
        reading
    };

    let literal = read(include_bytes!("input/omp-19.2.1-literal-ten-lines.vt"));
    let literal_text = literal.draft.as_deref().unwrap();
    assert_eq!(literal_text.lines().count(), 10);
    assert!(is_own_draft(&rule.paste, literal_text, literal_text, None));
    assert!(!literal.has_paste_preview());

    let eleven = (0..11)
        .map(|row| format!("FW{row:04}qqqqqqqq"))
        .collect::<Vec<_>>()
        .join("\n");
    let emoji = "🙂".repeat(500) + "q";
    for (raw, text) in [
        (
            include_bytes!("input/omp-19.2.1-one-preview.vt").as_slice(),
            eleven.as_str(),
        ),
        (
            include_bytes!("input/omp-19.2.1-one-line-preview.vt").as_slice(),
            emoji.as_str(),
        ),
    ] {
        let chip = read(raw);
        assert_eq!(chip.draft.as_deref(), Some("📄 #1"));
        assert_eq!(chip.draft_cursor, Some(("📄 #1 ".len(), 0)));
        assert!(chip.has_paste_preview(), "{chip:?}");
        assert!(chip.matches_delivery_draft(&rule.paste, text, true));
        assert!(!chip.matches_delivery_draft(&rule.paste, text, false));
        assert!(!is_own_draft(&rule.paste, "📄 #1", text, None));

        // Hide the preview by keeping only the recorded status and editor rows.
        let mut screen = Screen::new(120, 30, 0);
        screen.feed(raw);
        let mut view = screen.view();
        let first = chip.line.as_ref().unwrap().row - 1;
        view.rows.drain(..first);
        view.continues.drain(..first);
        view.cursor.1 -= first;
        let cropped = read_box(&rule.input, &view);
        assert_eq!(cropped.draft, chip.draft);
        assert!(!cropped.has_paste_preview());
        assert!(!cropped.matches_delivery_draft(&rule.paste, text, true));
        assert!(!facade_rules::is_paste_placeholder(&rule.paste, "📄 #1"));
        assert!(!cropped.matches_draft_ignoring_whitespace(&rule.paste, "📄\n#1"));
    }

    let mixed = read(include_bytes!("input/omp-19.2.1-two-previews-and-text.vt"));
    let draft = mixed.draft.as_deref().unwrap();
    assert!(draft.starts_with("PREFIX 📄 #1"), "{draft:?}");
    assert!(draft.contains("BETWEEN 📄 #2"), "{draft:?}");
    assert!(draft.contains("SUFFIX"), "{draft:?}");
    assert!(!mixed.has_paste_preview());
    assert!(!mixed.matches_delivery_draft(&rule.paste, &eleven, true));
}

#[test]
fn omp_19_2_1_paste_previews_use_the_recorded_composer_bounds() {
    // MSG-29, MSG-39. These managed 120×30 recordings contain the same 11-line paste.
    // Box and Field draw a right edge. Rule and Claude draw a rule above the editor.
    let rule = find("omp").unwrap().unwrap();
    let body = (0..11)
        .map(|row| format!("FW{row:04}qqqqqqqq"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut unproven = Vec::new();
    for (layout, recording) in [
        (
            "Box",
            include_bytes!("input/omp-19.2.1-box-preview.vt").as_slice(),
        ),
        (
            "Field",
            include_bytes!("input/omp-19.2.1-field-preview.vt").as_slice(),
        ),
        (
            "Rule",
            include_bytes!("input/omp-19.2.1-rule-preview.vt").as_slice(),
        ),
        (
            "Claude",
            include_bytes!("input/omp-19.2.1-claude-preview.vt").as_slice(),
        ),
    ] {
        let mut screen = Screen::new(120, 30, 0);
        screen.feed(recording);
        let view = screen.view();
        let reading = read_box(&rule.input, &view);
        assert_eq!(reading.info.state, InputState::Draft, "{layout}");
        assert!(!reading.unsure, "{layout}");
        assert_eq!(reading.draft.as_deref(), Some("📄 #1"), "{layout}");
        assert_eq!(read_box_for_typing(&rule.input, &view, true), reading);
        assert!(!is_own_draft(&rule.paste, "📄 #1", &body, None), "{layout}");
        assert!(
            !reading.matches_delivery_draft(&rule.paste, &body, false),
            "{layout}"
        );
        if !reading.has_paste_preview() || !reading.matches_delivery_draft(&rule.paste, &body, true)
        {
            unproven.push(layout);
        }
    }
    assert!(unproven.is_empty(), "unproven OMP layouts: {unproven:?}");
}

#[test]
fn claude_output_separators_do_not_read_as_input() {
    // TERM-56, MSG-29. Claude's consent and tool approval screens also draw horizontal rules.
    let rule = find("claude").unwrap().unwrap();
    let screens = recorded("claude");
    for label in [
        "claude-2.1.312/permission",
        "claude-2.1.332/bypass-consent-yes",
    ] {
        let screen = screens
            .iter()
            .find(|screen| screen["label"] == label)
            .unwrap();
        let reading = read_box_for_typing(&rule.input, &view_of(screen), true);
        assert_eq!(reading.info.state, InputState::Interaction, "{label}");
        assert!(reading.line.is_none(), "{label}");
    }
}

#[test]
fn claude_focus_out_keeps_the_complete_input_frame_readable() {
    let input = &find("claude").unwrap().unwrap().input;
    let mut screen = Screen::new(80, 24, 0);
    let border = "─".repeat(80);
    screen.feed(
        format!(
            "\x1b[?25l\x1b[21;1H{border}\r\n❯\u{00a0}\x1b[7m \x1b[27m\r\n{border}\r\n  \
             ⏵⏵ bypass permissions on (shift+tab to cycle)\x1b[22;3H"
        )
        .as_bytes(),
    );
    assert_eq!(read_input(input, &screen.view()).state, InputState::Usable);

    // FocusOut erases the inverted space while keeping the hardware cursor parked in the input.
    screen.feed(b"\x1b[K\x1b[22;3H");
    assert_eq!(read_input(input, &screen.view()).state, InputState::Usable);

    screen.feed(b"\x1b[2mTry asking about this file\x1b[22m\x1b[22;3H");
    assert_eq!(read_input(input, &screen.view()).state, InputState::Usable);

    screen.feed(b"\x1b[Kperson's draft");
    let draft = read_box(input, &screen.view());
    assert_eq!(draft.info.state, InputState::Draft);
    assert_eq!(draft.draft.as_deref(), Some("person's draft"));

    // MSG-53. Without its lower rule, the hidden cursor on the prompt row still places the frame,
    // and the draft still reads as a draft.
    screen.feed(b"\x1b[23;1H\x1b[2K\x1b[22;3H");
    let cut = read_box(input, &screen.view());
    assert_eq!(cut.info.state, InputState::Draft);
    assert_eq!(cut.draft.as_deref(), Some("person's draft"));

    // A hidden cursor off the prompt row places no frame that misses a rule.
    screen.feed(b"\x1b[24;3H");
    assert_eq!(read_input(input, &screen.view()).state, InputState::Unknown);
}

#[test]
fn native_login_menus_report_what_the_cli_is_waiting_for() {
    for (cli, screen_text) in [
        (
            "codex",
            concat!(
                "  1. Sign in with ChatGPT\r\n> 2. Sign in with Device Code\r\n",
                "  3. Sign in another way\r\n\r\n  Press enter to continue",
            ),
        ),
        (
            "codex",
            "  Finish signing in via your browser\r\n\r\n  Press esc to cancel",
        ),
        (
            "devin",
            " How would you like to log in?\r\n\r\n ❭ 1 Log in with browser",
        ),
        (
            // Claude Code 2.1.332 on first run, as recorded where it was never set up.
            "claude",
            concat!(
                " Select login method:\r\n\r\n",
                " ❯ 1. Claude account with subscription · Individual, Team, or Enterprise\r\n",
                "   2. Anthropic Console account · API usage billing\r\n",
                "   3. 3rd-party platform · Bedrock, Microsoft Foundry, Google Vertex AI",
            ),
        ),
    ] {
        let rule = find(cli).unwrap().unwrap();
        let mut screen = Screen::new(80, 24, 0);
        screen.feed(screen_text.as_bytes());
        let login = read_box(&rule.input, &screen.view());
        assert_eq!(login.info.state, InputState::Interaction, "{cli}");
        assert_eq!(login.wait_kind, Some(WaitKind::Auth), "{cli}");

        screen.feed(b"\x1b[2J\x1b[H");
        screen.feed(screen_text.lines().next().unwrap().as_bytes());
        let fragment = read_box(&rule.input, &screen.view());
        assert_eq!(fragment.wait_kind, None, "{cli}");
    }
}

#[test]
fn claude_first_run_text_style_waits_for_an_answer() {
    // Claude Code 2.1.332 on first run, as recorded where it was never set up.
    let rule = find("claude").unwrap().unwrap();
    let mut screen = Screen::new(80, 24, 0);
    screen.feed(
        concat!(
            " Choose the text style that looks best with your terminal\r\n",
            " To change this later, run /theme\r\n\r\n",
            " ❯ ✔ Auto (match terminal)\r\n",
            "     Dark mode\r\n",
            "     Light mode",
        )
        .as_bytes(),
    );
    let question = read_box(&rule.input, &screen.view());
    assert_eq!(question.info.state, InputState::Interaction);
    assert_eq!(question.wait_kind, Some(WaitKind::Question));
}

#[test]
fn claude_reads_sign_in_from_the_notice_by_its_input_frame() {
    // Claude Code 2.1.332 without a login, as recorded in a QA run.
    let rule = find("claude").unwrap().unwrap();
    let rule_line = "─".repeat(120);
    let footer = |notice: &str| {
        format!(
            "  ⏵⏵ auto mode on (shift+tab to cycle) · ← for agents{notice:>67}\r\n{:>119}",
            "○ low · /effort"
        )
    };
    let screen_of = |footer: &str| {
        let mut screen = Screen::new(120, 13, 0);
        let text = format!(
            " ▐▛███▛█   Claude Code v2.1.332\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n\
             {rule_line}\r\n❯\u{a0} \r\n{rule_line}\r\n{footer}\x1b[10;3H"
        );
        screen.feed(text.as_bytes());
        screen
    };

    let signed_out = screen_of(&footer("Not logged in · run /login"));
    let read = read_box(&rule.input, &signed_out.view());
    assert_eq!(
        read.info.state,
        InputState::Interaction,
        "{}",
        read.info.evidence
    );
    assert_eq!(read.wait_kind, Some(WaitKind::Auth));

    // With no room in its footer, it ends the row above the frame instead (QA run, 120 by 30).
    let mut above = Screen::new(120, 30, 0);
    let mut text = String::from("\r\n ▐▛███▛█   Claude Code v2.1.332\r\n");
    text.push_str(&"\r\n".repeat(23));
    text.push_str(&format!(
        "{:>118}\r\n{rule_line}\r\n❯\u{a0} \r\n{rule_line}\r\n  ⏵⏵ auto mode on (shift+tab to cycle)\x1b[28;3H",
        "Not logged in · run /login"
    ));
    above.feed(text.as_bytes());
    let read = read_box(&rule.input, &above.view());
    assert_eq!(
        read.info.state,
        InputState::Interaction,
        "{}",
        read.info.evidence
    );
    assert_eq!(read.wait_kind, Some(WaitKind::Auth));

    let signed_in = screen_of(&footer(""));
    let read = read_box(&rule.input, &signed_in.view());
    assert_eq!(
        read.info.state,
        InputState::Usable,
        "{}",
        read.info.evidence
    );
    assert_eq!(read.wait_kind, None);
}

#[test]
fn codex_reads_browser_sign_in_when_its_url_wraps_through_the_screen() {
    let rule = find("codex").unwrap().unwrap();
    let mut screen = Screen::new(44, 24, 0);
    screen.feed(
        concat!(
            "  Finish signing in via your browser\r\n\r\n",
            "  If the link doesn't open automatically,\r\npress l to copy it:\r\n\r\n",
        )
        .as_bytes(),
    );
    // At this width the URL is drawn on separate rows above the cancellation footer.
    for _ in 0..11 {
        screen.feed(b"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\r\n");
    }
    screen.feed(
        concat!(
            "\r\n  On a remote or headless machine? Press esc\r\n",
            "and choose Sign in with Device Code.\r\n\r\n",
        )
        .as_bytes(),
    );
    let missing_footer = read_box(&rule.input, &screen.view());
    assert_eq!(missing_footer.wait_kind, None);

    screen.feed(b"  Press esc to cancel");
    let login = read_box(&rule.input, &screen.view());
    assert_eq!(login.info.state, InputState::Interaction);
    assert_eq!(login.wait_kind, Some(WaitKind::Auth));

    screen.feed(b"\x1b[2J\x1b[H  Press esc to cancel");
    let missing_title = read_box(&rule.input, &screen.view());
    assert_eq!(missing_title.wait_kind, None);
}

#[test]
fn claude_reads_select_model_with_its_session_footer() {
    let input = &find("claude").unwrap().unwrap().input;
    let options = concat!(
        "\x1b[?25l  Select model\r\n",
        "  Your pick is the default for new sessions. For other models, use --model.\r\n\r\n",
        "    1.  Default (recommended)\r\n    2.  Opus 5.5\r\n    3.  Fable 5.2\r\n",
        "    4.  Sonnet 5.5\r\n  ❯ 5.  Haiku 5.5 ✔\r\n    ↓ 1 more\r\n\r\n",
        "  ○ Low effort ←/→ to adjust\r\n\r\n  Use /fast to turn on fast mode (Opus 5.5).\r\n\r\n",
    );
    let mut screen = facade_screen::Screen::new(120, 30, 0);
    screen.feed(options.as_bytes());
    assert_eq!(read_input(input, &screen.view()).state, InputState::Unknown);
    screen.feed("  s to use this session only · Enter to save · Esc to cancel".as_bytes());
    assert_eq!(
        read_input(input, &screen.view()).state,
        InputState::Interaction
    );

    let border = "─".repeat(120);
    screen.feed(
        format!("\x1b[2J\x1b[H{border}\r\n❯\u{00a0}\r\n{border}\x1b[2;3H\x1b[?25h").as_bytes(),
    );
    assert_eq!(read_input(input, &screen.view()).state, InputState::Usable);
}

#[test]
fn codex_screens_read_as_recorded() {
    reads_as_recorded("codex");
}

/// MSG-33, MSG-34. Codex draws the caret on the next row itself once a row of its input is full,
/// which here is a column short of the terminal's width. The screens are made after the one
/// recorded 60 columns wide: under a last row that the paste and its space fill, the caret is the
/// paste's end; under any other row it can only follow a line break, and Enter waits.
#[test]
fn codex_s_caret_under_a_full_row_ends_the_paste_that_filled_it() {
    let rule = find("codex").unwrap().unwrap();
    // `rows` is the draft's rows, drawn after the paste began; the caret goes `below` rows under
    // the last of them, in `column`. A draft with hidden rows has Codex's mark in the last column
    // and no model line. `before` is fed before the paste begins and `after` once all is drawn.
    let drawn = |rows: &[&str],
                 (below, column): (usize, usize),
                 hidden: bool,
                 text: &str,
                 (before, after): (&str, &str)| {
        let border = "─".repeat(60);
        let footer = if hidden {
            String::new()
        } else {
            "\r\n  GPT-6-Luna low · ~".to_string()
        };
        let mut screen = Screen::new(60, 24, 0);
        screen.feed(format!("\x1b[11;1H{border}").as_bytes());
        screen.feed(before.as_bytes());
        screen.observe_paint(true);
        for (index, row) in rows.iter().enumerate() {
            let prompt = if index == 0 { "› " } else { "  " };
            screen.feed(format!("\x1b[{};1H{prompt}{row}", 12 + index).as_bytes());
        }
        if hidden {
            screen.feed(b"\x1b[12;60H\x1b[2m\xe2\x86\x91\x1b[22m");
        }
        screen.feed(format!("\x1b[{};1H{border}{footer}", 13 + rows.len()).as_bytes());
        screen.feed(format!("\x1b[{};{}H", 11 + rows.len() + below, column + 1).as_bytes());
        screen.feed(after.as_bytes());
        read_box_for_screen(&rule.input, &screen, false).shows_full_row_end(&rule.paste, text)
    };
    let shows = |rows: &[&str], caret: (usize, usize), hidden: bool, text: &str| {
        drawn(rows, caret, hidden, text, ("", ""))
    };
    let header = "📨 Message m1 from command line";
    let (short, full, over) = ("a".repeat(40), "a".repeat(56), "a".repeat(57));
    let message = |body: &str, end: &str| format!("{header}\n{body}{end}");
    // The space takes the row's last column, and the caret starts the next row.
    assert!(shows(&[header, &full], (1, 2), false, &message(&full, " ")));
    // The text takes the whole row, and the space the first column of the next.
    assert!(shows(&[header, &over], (1, 3), false, &message(&over, " ")));
    // Rows hidden above: the draft shows the message's end, not its start.
    let long = format!("hidden\nshown\n{full} ");
    assert!(shows(&["shown", &full], (1, 2), true, &long));
    // The same with rows scrolled out below the caret too: what shows is not where the paste ends.
    let below = "\x1b7\x1b[14;60H\x1b[2m\u{2193}\x1b[22m\x1b8";
    assert!(!drawn(&["shown", &full], (1, 2), true, &long, ("", below)));
    // A row with room left: the caret under it follows a line break.
    assert!(!shows(
        &[header, &short],
        (1, 2),
        false,
        &message(&short, " ")
    ));
    // The caret is not where the space leaves it.
    assert!(!shows(
        &[header, &full],
        (1, 3),
        false,
        &message(&full, " ")
    ));
    assert!(!shows(
        &[header, &full],
        (2, 2),
        false,
        &message(&full, " ")
    ));
    // The message ends in a line break, typed as one where Enter does not wait on this reading.
    assert!(!shows(
        &[header, &full],
        (1, 2),
        false,
        &message(&full, "\n")
    ));
    // Only the first of two rows is drawn: the rest of the message is still to come.
    let two = format!("{full}\n{short} ");
    assert!(!shows(&[&full], (1, 2), false, &two));
    // The same full row of another message.
    assert!(!shows(
        &[header, &full],
        (1, 2),
        false,
        &message(&short, " ")
    ));
    // The rows show only the message's end, with nothing marked as hidden above them.
    assert!(!shows(&[&full], (1, 2), false, &message(&full, " ")));
    // A line break before the space: the caret under the full row is that break's.
    assert!(!shows(
        &[header, &full],
        (1, 2),
        false,
        &message(&full, "\n ")
    ));
    // The caret was moved to the start of the last line, which is not blank.
    let three = format!("{header}\n{full}\n{short} ");
    assert!(!shows(&[header, &full, &short], (0, 2), false, &three));
    // The terminal cursor is hidden, with a drawn one in its place.
    let text = message(&full, " ");
    let drawn_caret = "\x1b[7m \x1b[27m\x1b[14;3H\x1b[?25l";
    assert!(!drawn(
        &[header, &full],
        (1, 2),
        false,
        &text,
        ("", drawn_caret)
    ));
    // The full row stood there before the paste, which has drawn nothing of it.
    let old = format!("\x1b[13;3H{full}");
    let kept = "\x1b[13;1H  \x1b[14;3H";
    assert!(!drawn(&[header, ""], (1, 2), false, &text, (&old, kept)));
}

/// MSG-33, MSG-34. Grok Build draws its input in a box and keeps a column free before the box's
/// right side. Once a row is full it draws the caret at the start of the next one, leaving out the
/// space that did not fit. The boxes are made after the one recorded 60 columns wide; the narrower
/// box shows that the width is the box's, not the terminal's.
#[test]
fn grok_s_caret_under_a_full_row_ends_the_paste_that_filled_it() {
    let rule = find("grok").unwrap().unwrap();
    for inner in [54, 34] {
        // The caret goes on the row under the draft's rows, `column` cells into the input.
        // `thumb` draws the scrollbar's thumb on the first row alone: rows are hidden below.
        let drawn = |rows: &[&str], column: usize, text: &str, thumb: bool| {
            let line = "─".repeat(inner);
            let mut screen = Screen::new(60, 24, 0);
            screen.feed(format!("\x1b[11;1H  ┌{line}┐").as_bytes());
            screen.observe_paint(true);
            for (index, row) in rows.iter().chain([&""]).enumerate() {
                let prompt = if index == 0 { "> " } else { "  " };
                let drawn = format!(" {prompt}{row}");
                let free = inner - unicode_width::UnicodeWidthStr::width(drawn.as_str());
                let at = 12 + index;
                screen.feed(format!("\x1b[{at};1H  │{drawn}{}│", " ".repeat(free)).as_bytes());
            }
            let foot = "─".repeat(inner - 8);
            let at = 13 + rows.len();
            screen.feed(format!("\x1b[{at};1H  └{foot} Grok 4 ─┘").as_bytes());
            if thumb {
                screen.feed(format!("\x1b[12;{}H\u{2588}", inner + 2).as_bytes());
            }
            screen.feed(format!("\x1b[{};{}H", at - 1, 7 + column).as_bytes());
            read_box_for_screen(&rule.input, &screen, false).shows_full_row_end(&rule.paste, text)
        };
        let shows = |rows: &[&str], column: usize, text: &str| drawn(rows, column, text, false);
        let header = "Message m7";
        let (short, full, over) = (
            "a".repeat(inner - 6),
            "a".repeat(inner - 5),
            "a".repeat(inner - 4),
        );
        let message = |body: &str, end: &str| format!("{header}\n{body}{end}");
        assert!(shows(&[header, &full], 0, &message(&full, " ")), "{inner}");
        assert!(
            !drawn(&[header, &full], 0, &message(&full, " "), true),
            "{inner}"
        );
        assert!(shows(&[header, &over], 0, &message(&over, " ")), "{inner}");
        assert!(
            !shows(&[header, &short], 0, &message(&short, " ")),
            "{inner}"
        );
        assert!(!shows(&[header, &full], 1, &message(&full, " ")), "{inner}");
        assert!(
            !shows(&[header, &full], 0, &message(&full, "\n ")),
            "{inner}"
        );
    }
}

/// MSG-34: a count of kilobytes does not tell that Grok Build took the whole paste, also where its
/// placeholder fills the row and the caret stands under it.
#[test]
fn msg_34_grok_s_kilobytes_under_the_caret_do_not_end_a_paste() {
    let rule = find("grok").unwrap().unwrap();
    let (inner, mark) = (19, "[Pasted: 1 KB]");
    let line = "─".repeat(inner);
    let mut screen = Screen::new(60, 24, 0);
    screen.feed(format!("\x1b[11;1H  ┌{line}┐").as_bytes());
    screen.observe_paint(true);
    screen.feed(
        format!(
            "\x1b[12;1H  │ > {mark}{}│",
            " ".repeat(inner - mark.len() - 3)
        )
        .as_bytes(),
    );
    screen.feed(format!("\x1b[13;1H  │{}│", " ".repeat(inner)).as_bytes());
    screen.feed(format!("\x1b[14;1H  └{}┘", "─".repeat(inner)).as_bytes());
    screen.feed(b"\x1b[13;7H");
    let reading = read_box_for_screen(&rule.input, &screen, false);
    assert_eq!(
        reading.draft.as_deref(),
        Some(mark),
        "{}",
        reading.info.evidence
    );
    let text = format!("{} ", "a".repeat(1100));
    assert!(!reading.shows_full_row_end(&rule.paste, text.as_str()));
}

/// Codex's input between its two rules with the footer's rows under it, the model in color.
fn codex_footer_screen(cols: usize, typed: &str, footer: &[&str]) -> ScreenView {
    let border = format!("\x1b[38;5;244m{}\x1b[39m", "─".repeat(cols));
    let input = match typed {
        "" => "› \x1b[2mAsk Codex to do anything\x1b[22m".to_string(),
        typed => format!("› {typed}"),
    };
    let mut bytes = format!("\x1b[11;1H{border}\r\n{input}\r\n{border}");
    for (index, row) in footer.iter().enumerate() {
        assert!(
            unicode_width::UnicodeWidthStr::width(*row) <= cols,
            "{cols}: {row}"
        );
        let color = if index == 0 { "\x1b[38;5;180m" } else { "" };
        bytes.push_str(&format!("\r\n{color}{row}\x1b[39m"));
    }
    bytes.push_str(&format!("\x1b[12;{}H", 3 + typed.len()));
    let mut screen = Screen::new(cols as u16, 24, 0);
    screen.feed(bytes.as_bytes());
    screen.view()
}

/// MSG-53: in a narrow terminal Codex can cut its footer after the drive instead of wrapping it.
/// The recorded screen `codex-0.174.0-windows-40/folder-cut-after-drive` ends with the drive's
/// colon; the other footers are made from it. A longer word before the ellipsis is no folder.
#[test]
fn msg_53_codex_finds_its_model_line_where_its_footer_is_cut_after_the_drive() {
    let rule = find("codex").unwrap().unwrap();
    for hint in ["  tab to queue message", "  ← for agents · ? for shortcuts"] {
        for cut in ["…", "C…", "C:…"] {
            let row = format!("  deepseek-v4.1-flash-1017 low · {cut}");
            let footer = [row.as_str(), hint];
            let empty =
                read_box_for_typing(&rule.input, &codex_footer_screen(40, "", &footer), true);
            assert_eq!(
                empty.info.state,
                InputState::Usable,
                "{footer:?}: {empty:?}"
            );
            let (info, draft) = read_draft(&rule.input, &codex_footer_screen(40, "hello", &footer));
            assert_eq!(info.state, InputState::Draft, "{footer:?}: {info:?}");
            assert_eq!(draft.as_deref(), Some("hello"), "{footer:?}");
        }
        let footer = ["  Pick a color · Red…", hint];
        let other = read_box_for_typing(&rule.input, &codex_footer_screen(40, "", &footer), true);
        assert_eq!(other.info.state, InputState::Unknown, "{footer:?}");
    }
}

/// MSG-53. In a narrow terminal Codex wraps its footer, and the row with the model can then end
/// anywhere after the dot that leads to the folder. The recorded screen
/// `codex-0.174.0-windows-40/folder-wraps-after-drive` ends after the drive. These footers are made
/// from it, not recorded: the folder's length, and for a row that ends at the dot the model's name,
/// put the break at each place, for Windows and Unix folders. Ordinary text with a dot is no model
/// line.
#[test]
fn codex_finds_its_model_line_wherever_its_footer_wraps_after_the_dot() {
    let rule = find("codex").unwrap().unwrap();
    let model = "  deepseek-v4.1-flash-1017 low";
    let mut wrong = Vec::new();
    for cols in [40, 60, 80, 120] {
        let name = |length: usize| "w".repeat(length);
        // A model's name that leaves room on its row for the dot and nothing after it.
        let long = format!("  {} low ·", "m".repeat(cols - 8));
        let wraps = [
            [format!("{model} · C:"), format!("  \\{}", name(cols - 3))],
            [format!("{model} · C"), format!("  :\\{}", name(cols - 4))],
            [format!("{model} · C:\\"), format!("  {}", name(cols - 2))],
            [long.clone(), format!("  C:\\{}", name(cols - 5))],
            [format!("{model} · ~/"), format!("  {}", name(cols - 2))],
            [format!("{model} · /"), format!("  {}", name(cols - 2))],
            [long.clone(), format!("  ~/{}", name(cols - 4))],
            [long.clone(), format!("  /{}", name(cols - 3))],
        ];
        // The footer's last row as recorded at 40 columns, as Codex draws it wider, and without it.
        let hints = [
            Some("  ← for agents ⚠ 1 warning · f2 to view"),
            Some("  ← for agents · ? for shortcuts"),
            None,
        ];
        for [first, second] in &wraps {
            for hint in hints {
                let mut footer = vec![first.as_str(), second.as_str()];
                footer.extend(hint);
                let empty =
                    read_box_for_typing(&rule.input, &codex_footer_screen(cols, "", &footer), true);
                let (info, draft) =
                    read_draft(&rule.input, &codex_footer_screen(cols, "hello", &footer));
                if empty.info.state != InputState::Usable
                    || info.state != InputState::Draft
                    || draft.as_deref() != Some("hello")
                {
                    wrong.push(format!(
                        "{cols} {footer:?}: empty {} ({}), typed {} {draft:?}",
                        empty.info.state.as_str(),
                        empty.info.evidence,
                        info.state.as_str()
                    ));
                }
            }
        }
        // Made, not recorded: text under the input that has a dot but is no footer. A row that
        // ends at the dot or after a letter is a model line only where the folder goes on below
        // it, and the row over a model line is blank.
        for text in [
            &["  Choose red · green"][..],
            &["  3 files changed · Review them"],
            &["  Pick a color ·"],
            &["  enter select ·", "  esc back"],
            &["  Total · 3"],
            &["  Total · 3", "  :\\work"],
            &["  Pick · AB"],
            &["  Pick · AB", "  \\work"],
            &["  Pick · AB", "  :\\work"],
            &["  Pick · C", "  \\work"],
            &["  Pick · A:", "  done"],
            &["  Total · 3:", "  \\work"],
            &["  see below", "  Pick a color ·", "  /work"],
            &["  Pick a color ·", "done", "done"],
            &["Pick a color ·", "  /work"],
        ] {
            let read = read_box_for_typing(&rule.input, &codex_footer_screen(cols, "", text), true);
            if read.info.state != InputState::Unknown {
                wrong.push(format!("{cols} {text:?}: {}", read.info.state.as_str()));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} footers read wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[test]
fn a_scrolled_prompt_reads_the_caret_on_a_blank_final_row() {
    let rule = find("codex").unwrap().unwrap();
    let mut screen = Screen::new(120, 30, 0);
    screen.feed(
        concat!(
            "\x1b[1;1H• Working (esc to interrupt)",
            "\x1b[3;1H• Queued follow-up inputs",
            "\x1b[4;1H  ↳ an earlier message",
            "\x1b[12;1H› visible draft",
            "\x1b[12;120H\x1b[2m↑\x1b[0m",
            "\x1b[28;1H  end of the pasted report"
        )
        .as_bytes(),
    );
    for row in [29, 30] {
        screen.feed(format!("\x1b[{row};3H").as_bytes());
        let read = read_box(&rule.input, &screen.view());
        assert_eq!(read.info.state, InputState::Draft, "{}", read.info.evidence);
        assert_eq!(read.draft_hidden(), Some(HiddenRows { above: 1, below: 0 }));
        assert!(is_own_draft(
            &rule.paste,
            read.draft.as_deref().unwrap(),
            "hidden beginning\nvisible draft\nend of the pasted report ",
            read.draft_hidden(),
        ));
    }

    screen.feed(b"\x1b[29;1H");
    assert_eq!(
        read_input(&rule.input, &screen.view()).state,
        InputState::Unknown
    );
}

#[test]
fn copilot_model_selection_uses_the_session_heading_and_footer() {
    let input = &find("copilot").unwrap().unwrap().input;
    let mut screen = facade_screen::Screen::new(120, 30, 0);
    screen.feed(b"\x1b[?25l\x1b[15;1H Session only. Copilot Fusion chooses a model;");
    assert_eq!(read_input(input, &screen.view()).state, InputState::Unknown);
    screen.feed("\x1b[30;1H ctrl+x → m manage · enter to select · esc to cancel".as_bytes());
    assert_eq!(
        read_input(input, &screen.view()).state,
        InputState::Interaction
    );
    // MSG-53. Copilot wraps its footer itself, at a point that moves with the status before
    // it, so `esc to cancel` can break at either space.
    screen.feed("\x1b[29;1H ctrl+x → m manage · enter to select · esc".as_bytes());
    screen.feed("\x1b[30;1H\x1b[2K to cancel".as_bytes());
    assert_eq!(
        read_input(input, &screen.view()).state,
        InputState::Interaction
    );
}

#[test]
fn copilot_focus_out_keeps_the_empty_editor_usable() {
    let input = &find("copilot").unwrap().unwrap().input;
    let mut screen = Screen::new(80, 24, 0);
    let border = "─".repeat(80);
    screen.feed(
        format!(
            "\x1b[21;1H{border}\r\n❯ \r\n{border}\r\n \
             ← open sidebar · Interactive · Allow All · / commands           Copilot Fusion\x1b[22;3H"
        )
        .as_bytes(),
    );
    assert_eq!(read_input(input, &screen.view()).state, InputState::Usable);
    // The native FocusOut response consists only of this cursor visibility change.
    screen.feed(b"\x1b[?25l");
    assert_eq!(read_input(input, &screen.view()).state, InputState::Usable);

    screen.feed(b"my draft");
    let draft = read_box(input, &screen.view());
    assert_eq!(draft.info.state, InputState::Draft);
    assert_eq!(draft.draft.as_deref(), Some("my draft"));
    assert!(draft.cursor_inferred);
    assert_eq!(draft.draft_cursor, None);

    screen.feed(b"\x1b[22;3H\x1b[K\x1b[19;1H\x1b[1mPlease use /login to sign in to use Copilot\x1b[0m\x1b[22;3H");
    let auth = read_box(input, &screen.view());
    assert_eq!(auth.info.state, InputState::Interaction);
    assert_eq!(auth.wait_kind, Some(WaitKind::Auth));

    screen.feed(
        concat!(
            "\x1b[19;1H\x1b[2K\x1b[15;1H Session only. Copilot Fusion chooses a model;",
            "\x1b[16;1H ctrl+x → m manage · enter to select · esc to cancel\x1b[22;3H"
        )
        .as_bytes(),
    );
    assert_eq!(
        read_input(input, &screen.view()).state,
        InputState::Interaction
    );

    screen.feed(" \x1b[15;1H\x1b[2K\x1b[16;1H\x1b[2K\x1b[24;1H\x1b[2K Interactive · Allow All · Shell\x1b[22;3H".as_bytes());
    assert_eq!(read_input(input, &screen.view()).state, InputState::Unknown);

    screen.feed(" \x1b[24;1H\x1b[2K ● Working ctrl+c interrupt · Shell\x1b[22;3H".as_bytes());
    assert_eq!(read_input(input, &screen.view()).state, InputState::Unknown);

    screen.feed(" \x1b[24;1H\x1b[2K Interactive · Allow All\x1b[21;1H\x1b[2K\x1b[22;3H".as_bytes());
    assert_eq!(read_input(input, &screen.view()).state, InputState::Unknown);
}

/// Copilot's footer can name a mode whose editor is not its ordinary input, which its rule lists in
/// `other_modes`: its shell mode, said as `Shell` or `esc exit shell mode`, and its limited
/// Autopilot. A message never goes into that editor.
#[test]
fn copilot_s_other_modes_keep_messages_out_of_its_editor() {
    let input = &find("copilot").unwrap().unwrap().input;
    let border = "─".repeat(80);
    let read = |footer: &str| {
        let mut screen = Screen::new(80, 24, 0);
        screen
            .feed(format!("\x1b[21;1H{border}\r\n❯ \r\n{border}\r\n{footer}\x1b[22;3H").as_bytes());
        read_input(input, &screen.view()).state
    };
    assert_eq!(read(" Interactive · Allow All"), InputState::Usable);
    for mode in ["Shell", "Autopilot (limited)", "esc exit shell mode"] {
        assert_eq!(
            read(&format!(" Interactive · Allow All · {mode}")),
            InputState::Unknown,
            "{mode}"
        );
    }
}

#[test]
fn copilot_reads_working_editor_footers_with_scaled_sizes_or_executing() {
    let input = &find("copilot").unwrap().unwrap().input;
    let border = "─".repeat(120);
    let read = |footer: &str, draft: &str| {
        let mut screen = Screen::new(120, 24, 0);
        screen.feed(format!("{border}\r\n❯ {draft}\r\n{border}\r\n{footer}\x1b[2;3H").as_bytes());
        read_input(input, &screen.view()).state
    };

    for footer in [
        " ● Working ctrl+c interrupt",
        " ○ Working · 170 B ctrl+c interrupt",
        " ◉ Working · 1.3 KiB ctrl+c interrupt                   Copilot Fusion",
        " ● Working · 1.5 MiB ctrl+c interrupt",
        " ○ Executing ctrl+c interrupt",
        " ◉ Executing · 2 KiB ctrl+c interrupt",
    ] {
        assert_eq!(read(footer, ""), InputState::Usable, "{footer}");
        assert_eq!(read(footer, "my draft"), InputState::Draft, "{footer}");
    }
    for footer in [
        " ● Waiting ctrl+c interrupt",
        " ● Cancelling",
        " ● Working · 1.3 KiB",
        " ● Working · 1.3 things ctrl+c interrupt",
        " ● Working · 1.3 KiB ctrl+c interrupt · Shell",
    ] {
        assert_eq!(read(footer, ""), InputState::Unknown, "{footer}");
    }
}

#[test]
fn copilot_reads_every_working_pulse_frame_in_the_native_editor() {
    let input = &find("copilot").unwrap().unwrap().input;
    for columns in [80, 120] {
        let border = "─".repeat(usize::from(columns));
        for icon in ['●', '◉', '◎', '○'] {
            let footer = format!(" {icon} Working · 193 B ctrl+c interrupt");
            let mut screen = Screen::new(columns, 24, 0);
            screen.feed(format!("{border}\r\n❯ \r\n{border}\r\n{footer}\x1b[2;3H").as_bytes());
            assert_eq!(
                read_input(input, &screen.view()).state,
                InputState::Usable,
                "{columns} columns, {icon}"
            );

            screen.feed(b"my draft");
            let reading = read_box(input, &screen.view());
            assert_eq!(
                reading.info.state,
                InputState::Draft,
                "{columns} columns, {icon}"
            );
            assert_eq!(reading.draft.as_deref(), Some("my draft"));

            screen.feed(b"\x1b[?25l");
            let reading = read_box(input, &screen.view());
            assert_eq!(reading.info.state, InputState::Draft);
            assert_eq!(reading.draft.as_deref(), Some("my draft"));
            assert!(reading.cursor_inferred);

            // Enter can clear the editor while Copilot changes its footer to Working.
            screen.feed(b"\x1b[2;3H\x1b[K");
            assert_eq!(read_input(input, &screen.view()).state, InputState::Usable);
        }
    }
}

#[test]
fn copilot_reads_the_working_editor_when_the_byte_unit_or_count_is_omitted() {
    let input = &find("copilot").unwrap().unwrap().input;
    for columns in [80, 120] {
        let border = "─".repeat(usize::from(columns));
        for footer in [
            " ◎ Working  ctrl+c interrupt · ctrl+q enqueue Copilot Fusion",
            " ◎ Running  ctrl+c interrupt · ctrl+q enqueue Copilot Fusion",
            " ◎ Working · 154  ctrl+c interrupt · ctrl+q enqueue Copilot Fusion → gpt-6-luna",
        ] {
            let mut screen = Screen::new(columns, 24, 0);
            screen.feed(
                format!(
                    "{border}\r\n❯ Message m1\r\n  A follow-up\r\n  with a wrapped line\r\n  End.\r\n{border}\r\n{footer}\x1b[5;7H"
                )
                .as_bytes(),
            );
            let reading = read_box(input, &screen.view());
            assert_eq!(
                reading.info.state,
                InputState::Draft,
                "{columns} columns, {footer}"
            );
            assert_eq!(
                reading.draft.as_deref(),
                Some("Message m1\nA follow-up\nwith a wrapped line\nEnd.")
            );
        }
    }
}

#[test]
fn devin_model_selection_uses_the_search_prompt_and_confirmation_footer() {
    let input = &find("devin").unwrap().unwrap().input;
    let mut screen = facade_screen::Screen::new(120, 30, 0);
    screen.feed(b"\x1b[10;1H/ Type to search\x1b[10;3H");
    assert_eq!(read_input(input, &screen.view()).state, InputState::Unknown);
    screen.feed(
        "\x1b[30;1H↑↓ select · opt+p pin · ↵ confirm · opt+↵ this session only · esc cancel\x1b[10;3H"
            .as_bytes(),
    );
    assert_eq!(
        read_input(input, &screen.view()).state,
        InputState::Interaction
    );
}

#[test]
fn oh_my_pi_model_selection_uses_the_box_heading_and_keys() {
    let input = &find("omp").unwrap().unwrap().input;
    let mut screen = facade_screen::Screen::new(120, 30, 0);
    screen.feed(
        "\x1b[?25l╭─ Models ─────────┬───────────────────────────────────────────────────────╮"
            .as_bytes(),
    );
    assert_eq!(read_input(input, &screen.view()).state, InputState::Unknown);
    screen.feed(
        "\x1b[29;1H│ ⏎/→ models · ↑/↓ providers · type to search · ⌥←/⌥→ kind · ⎋ close  │"
            .as_bytes(),
    );
    assert_eq!(
        read_input(input, &screen.view()).state,
        InputState::Interaction
    );
}

#[test]
fn agy_screens_read_as_recorded() {
    reads_as_recorded("agy");
}

#[test]
fn antigravity_reads_switch_model_with_its_keyboard_footer() {
    let input = &find("agy").unwrap().unwrap().input;
    let options = concat!(
        "\x1b[?25lSwitch Model\r\n\r\n",
        "  Search:  \r\n          ────────────────────\r\n\r\n",
        "  Gemini 4 Neon\r\n  Gemini 4 Carbon\r\n  Gemini 4 Argon\r\n",
        "> Gemini 4 Hydrogen     (current)\r\n  Orchestrator\r\n",
        "  Gemini 3.8 Flash\r\n  Claude Opus 5.5\r\n",
        "  Claude Sonnet 5.5\r\n  GPT-OSS 120B (Medium)\r\n\r\n",
        "  Effort  ◂      ◉──────────○──────────○──────────○      ▸\r\n",
        "                low      medium      high       xhigh\r\n",
        "            Faster responses, lighter reasoning — great for simpler tasks\r\n\r\n",
    );
    let mut screen = facade_screen::Screen::new(120, 30, 0);
    screen.feed(options.as_bytes());
    assert_eq!(read_input(input, &screen.view()).state, InputState::Unknown);
    screen.feed("Keyboard: ↑/↓ Navigate  ←/→ Effort  enter Select  esc Go Back".as_bytes());
    assert_eq!(
        read_input(input, &screen.view()).state,
        InputState::Interaction
    );
}

/// Antigravity's command list under a draft that starts with `/` is no question of the CLI's, also
/// behind a hidden cursor: its selected row names a command, and the screen reads unknown there,
/// not as a menu waiting for the person.
#[test]
fn antigravity_s_command_list_behind_a_hidden_cursor_reads_as_no_menu() {
    let rule = find("agy").unwrap().unwrap();
    let mut screen = recorded("agy")
        .into_iter()
        .find(|screen| screen["label"] == "agy-1.4.12/slash")
        .unwrap();
    screen["cursor_hidden"] = serde_json::json!(true);
    let read = read_input(&rule.input, &view_of(&screen));
    assert_eq!(read.state, InputState::Unknown, "{}", read.evidence);
}

/// Antigravity moves along a draft's row by tabs to erase its end. A tab over a blank cell leaves
/// it blank, so the row stays the draft's.
#[test]
fn a_draft_row_antigravity_moves_along_by_tabs_reads_on() {
    let rule = find("agy").unwrap().unwrap();
    let border = "─".repeat(40);
    let first = "\x1b[94m>\x1b[m Message m2 from example-helper";
    let drawn = format!("{border}\r\n{first}\r\n  Line 2 of the message\r\n{border}\x1b[3;24H");
    // What Antigravity 1.5.16 writes as the draft's last word goes.
    let erased = format!(
        "{drawn}\x1b[?2026h\x1b[?7l\r\x1bM\x1b[K{first}\x1b[?7h\x1b[33G\r\n\t\t\x1b[K\x08\x1b[?2026l"
    );
    for (output, last) in [(drawn, "Line 2 of the message"), (erased, "Line 2 of the")] {
        let (info, draft) = read_draft(&rule.input, &screen_after(output.as_bytes()));
        assert_eq!(info.state, InputState::Draft, "{}", info.evidence);
        assert_eq!(
            draft,
            Some(format!("Message m2 from example-helper\n{last}"))
        );
    }
}

#[test]
fn muse_screens_read_as_recorded() {
    reads_as_recorded("muse");
}

#[test]
fn muse_reads_choose_model_until_the_composer_returns() {
    let input = &find("muse").unwrap().unwrap().input;
    let options = concat!(
        "\x1b[?25l  Choose model\r\n\r\n",
        "  muse-wonder-1.0\r\n⟩ muse-ember-1.0\r\n",
        "  muse-spark-1.3\r\n  muse-spark-1.2\r\n\r\n",
    );
    let mut screen = facade_screen::Screen::new(80, 24, 0);
    screen.feed(options.as_bytes());
    assert_eq!(read_input(input, &screen.view()).state, InputState::Unknown);
    screen.feed("  ↑↓ move · enter confirm · esc go back".as_bytes());
    assert_eq!(
        read_input(input, &screen.view()).state,
        InputState::Interaction
    );

    let border = "─".repeat(80);
    screen.feed(format!("\x1b[2J\x1b[H{border}\r\n❯ \r\n{border}\x1b[2;3H\x1b[?25h").as_bytes());
    assert_eq!(read_input(input, &screen.view()).state, InputState::Usable);
}

/// OpenCode 2.1.4 draws its Getting started sidebar beside the session's input box on a wide
/// screen. A message that it took was reported unconfirmed on a VM, its empty box unread.
#[test]
fn opencode_reads_its_box_beside_the_getting_started_sidebar() {
    let rule = find("opencode").unwrap().unwrap();
    let (mut typed, mut empty_beside_sidebar) = (false, 0);
    replay_screen_log("opencode-2.1.4-sidebar.log", (132, 67), |view| {
        if view.synchronized_update {
            return;
        }
        let reading = read_box(&rule.input, view);
        let row: String = view.rows[view.cursor.1]
            .iter()
            .map(|cell| cell.text())
            .collect();
        if row.contains("1+1=几") {
            assert_eq!(
                reading.info.state,
                InputState::Draft,
                "{}",
                reading.info.evidence
            );
            typed = true;
        } else if typed && screen_text(view).contains("Connect provider") {
            assert_ne!(
                reading.info.state,
                InputState::Draft,
                "{}",
                reading.info.evidence
            );
            empty_beside_sidebar += usize::from(reading.info.state == InputState::Usable);
        }
    });
    assert!(typed && empty_beside_sidebar > 0);

    // Text in the box is a draft beside the sidebar, and the box reads the same without it.
    let screen = |text: &str, cursor: usize, sidebar: bool| {
        let side = |words: &str| match sidebar {
            true => format!("\x1b[50G{words}"),
            false => String::new(),
        };
        let output = format!(
            "  ┃{}\r\n  ┃  {text}{}\r\n  ┃{}\r\n  ┃  Build auto · Model\r\n  ╹{}\x1b[2;{cursor}H",
            side("Getting started"),
            side("Connect provider"),
            side("/connect"),
            "▀".repeat(40),
        );
        let mut screen = Screen::new(80, 6, 0);
        screen.feed(output.as_bytes());
        screen.view()
    };
    for sidebar in [true, false] {
        let draft = read_box(&rule.input, &screen("hello", 11, sidebar));
        assert_eq!(
            draft.info.state,
            InputState::Draft,
            "{}",
            draft.info.evidence
        );
        assert_eq!(draft.draft.as_deref(), Some("hello"));
        let empty = read_box(&rule.input, &screen("", 6, sidebar));
        assert_eq!(
            empty.info.state,
            InputState::Usable,
            "{}",
            empty.info.evidence
        );
    }
}

/// Qoder shows the same colored placeholder idle and once it takes a message, under its `*` prompt
/// then. On a VM that was the first frame after Enter, and the delivery was reported unconfirmed.
/// Facade reads it as a submission hint only after its own Enter.
#[test]
fn qoder_confirms_a_submission_by_its_redrawn_placeholder() {
    let rule = find("qoder").unwrap().unwrap();
    let (mut typed, mut confirmed) = (false, 0);
    replay_screen_log("qoder-working-hint.log", (132, 67), |view| {
        if view.synchronized_update {
            return;
        }
        let reading = read_box(&rule.input, view);
        let row: String = view.rows[view.cursor.1]
            .iter()
            .map(|cell| cell.text())
            .collect();
        if row.contains("1+1=几") {
            assert_eq!(
                reading.info.state,
                InputState::Draft,
                "{}",
                reading.info.evidence
            );
            typed = true;
        } else if typed && row.contains("Type your message or @path/to/file") {
            assert!(reading.unsure, "{}", reading.info.evidence);
            confirmed += usize::from(rule.input.shows_submission_hint(&reading));
        }
    });
    assert!(typed && confirmed > 0);
}

#[test]
fn opencode_screens_read_as_recorded() {
    reads_as_recorded("opencode");
}

/// The input state after each of `frames`, `cli`'s output recorded in order on a screen of `size`.
fn replayed(cli: &str, frames: &str, (cols, rows): (u16, u16)) -> Vec<InputState> {
    let input = &find(cli).unwrap().unwrap().input;
    let frames: Vec<String> = serde_json::from_str(frames).unwrap();
    let mut screen = Screen::new(cols, rows, 0);
    frames
        .iter()
        .map(|frame| {
            screen.feed(frame.as_bytes());
            read_input(input, &screen.view()).state
        })
        .collect()
}

#[test]
fn opencode_model_dialog_over_the_conversation_is_an_interaction() {
    // OpenCode 2.1.4 in a Facade run: the model command typed into the input box, its dialog
    // drawn over the conversation, then a typed "g" filtering it. Each frame after the first is
    // one synchronized update.
    let dialog = include_str!("input/opencode-model-dialog-2.1.4.json");
    use InputState::{Draft, Interaction};
    assert_eq!(
        replayed("opencode", dialog, (120, 30)),
        [Draft, Interaction, Interaction]
    );
}

#[test]
fn pi_screens_read_as_recorded() {
    reads_as_recorded("pi");
}

#[test]
fn pi_package_update_notice_keeps_the_input_usable() {
    // TERM-56, MSG-29, MSG-53. The release capture shows the full notice above the reply. The
    // live 1.5.1 capture keeps the package list and its closing rule while the third turn works.
    // Scrolled further, the closing rule stands on the screen's first row, or right under the
    // notice's body row with the title out of view.
    let pi = find("pi").unwrap().unwrap();
    let full = "pi-1.5.1/package-updates-before-second-send";
    for (label, row) in [
        (full, 25),
        ("pi-1.5.1/package-updates-scrolled-while-working", 25),
        ("pi-1.5.1-23rows/package-notice-rule-at-top", 18),
        ("pi-1.5.1-15rows/package-notice-rule-under-body", 10),
    ] {
        let view = view_of(&screen_of("pi", label));
        let reading = read_box_for_typing(&pi.input, &view, false);
        assert_eq!(
            reading.info.state,
            InputState::Usable,
            "{label}: {reading:?}"
        );
        assert_eq!(reading.line.unwrap().row, row, "{label}");
        assert_eq!(reading.wait_kind, None);
    }

    // Show just the recorded notice, with a parked terminal cursor and no drawn caret.
    let mut view = view_of(&screen_of("pi", full));
    view.rows.truncate(19);
    view.continues.truncate(19);
    view.cursor = (119, 18);
    let reading = read_box_for_typing(&pi.input, &view, false);
    assert_eq!(reading.info.state, InputState::Unknown, "{reading:?}");
    assert_eq!(reading.wait_kind, None);
    assert!(reading.line.is_none());
}

fn pi_provisioning_view(cols: u16, notices: &[&str]) -> ScreenView {
    let mut screen = Screen::new(cols, 24, 0);
    for notice in notices {
        screen.feed(format!(" \x1b[2m{notice}\x1b[0m\r\n").as_bytes());
    }
    let border = "─".repeat(usize::from(cols));
    screen.feed(
        format!("\x1b[?25l\x1b[20;1H{border}\r\n\x1b[7m \x1b[0m\r\n{border}\x1b[21;1H").as_bytes(),
    );
    screen.view()
}

#[test]
fn pi_reads_tool_installation_notices_at_every_wrap_position() {
    let rule = find("pi").unwrap().unwrap();
    let downloading = "fd not found. Downloading...";
    let installed = "fd installed to /private/tmp/pi-native-tools/bin/fd";
    for split in 1..installed.len() {
        let (first, rest) = installed.split_at(split);
        let notices = [downloading, first.trim_end(), rest.trim_start()];
        let view = pi_provisioning_view(60, &notices);
        let read = read_input(&rule.input, &view);
        assert_eq!(read.state, InputState::Usable, "{notices:?}: {read:?}");
    }

    let view = pi_provisioning_view(12, &[downloading, installed]);
    assert!(view.continues.iter().any(|&continues| continues));
    assert_eq!(read_input(&rule.input, &view).state, InputState::Usable);
}

#[test]
fn pi_keeps_each_tool_pending_until_its_latest_wrapped_notice_finishes() {
    let rule = find("pi").unwrap().unwrap();
    let mut notices = vec![
        "fd not found. Downloading...",
        "ripgrep not found. Down",
        "loading...",
        "fd installed to",
        "/private/tmp/pi-native-tools/bin/fd",
    ];
    let pending = read_input(&rule.input, &pi_provisioning_view(80, &notices));
    assert_eq!(pending.state, InputState::Unknown);
    assert!(pending.evidence.contains("still preparing tools"));

    notices.extend([
        "\x1b[22mWarning: Failed to down",
        "\x1b[22mload ripgrep: unavailable",
    ]);
    let ready = read_input(&rule.input, &pi_provisioning_view(80, &notices));
    assert_eq!(ready.state, InputState::Usable, "{ready:?}");

    notices.extend(["fd not found. Downloading...", "fd installed to"]);
    let pending = read_input(&rule.input, &pi_provisioning_view(120, &notices));
    assert_eq!(pending.state, InputState::Unknown);
    assert!(pending.evidence.contains("still preparing tools"));
}

#[test]
fn pi_requires_a_matching_continuation_for_a_wrapped_installation_path() {
    let rule = find("pi").unwrap().unwrap();
    let downloading = "fd not found. Downloading...";
    for (continuation, expected) in [
        ("/private/tmp/qa/bin/fd", InputState::Usable),
        ("C:\\private\\qa\\bin\\fd.exe", InputState::Usable),
        ("private/bin/fd", InputState::Usable),
        ("relative project/bin/fd", InputState::Usable),
        (
            "ripgrep installed to /private/tmp/qa/bin/rg",
            InputState::Unknown,
        ),
        ("/private/tmp/qa/bin/rg", InputState::Unknown),
        ("Unrelated setup is complete", InputState::Unknown),
        ("I/O state was reported", InputState::Unknown),
        ("https://example.invalid/path/bin/fd", InputState::Unknown),
        ("C: a note about the drive", InputState::Unknown),
        (" /private/tmp/qa/bin/fd", InputState::Unknown),
        ("\x1b[34m/private/tmp/qa/bin/fd", InputState::Unknown),
    ] {
        let notices = [downloading, "fd installed to", continuation];
        let read = read_input(&rule.input, &pi_provisioning_view(60, &notices));
        assert_eq!(read.state, expected, "{continuation:?}: {read:?}");
    }

    for [first, second, third, fourth] in [
        ["fd instal", "led to /private/tmp/b", "in/f", "d"],
        ["fd installed", "to C:\\private\\b", "in\\fd.e", "xe"],
        ["fd installed", "to relative project/", "bi", "n/fd"],
    ] {
        let notices = [downloading, first, second, third, fourth];
        let read = read_input(&rule.input, &pi_provisioning_view(60, &notices));
        assert_eq!(read.state, InputState::Usable, "{notices:?}: {read:?}");
    }

    for complete in [
        "\x1b[22mfd installed to /private/tmp/qa/bin/fd",
        "\x1b[22mWarning: Failed to download fd: unavailable",
    ] {
        let read = read_input(
            &rule.input,
            &pi_provisioning_view(80, &[downloading, complete]),
        );
        assert_eq!(read.state, InputState::Usable, "{read:?}");
    }

    for (cols, notices) in [
        (12, vec!["fd not foun\x1b[22md. Downloading..."]),
        (60, vec!["\x1b[31mfd not found. Down", "\x1b[34mloading..."]),
    ] {
        let read = read_input(&rule.input, &pi_provisioning_view(cols, &notices));
        assert_eq!(read.state, InputState::Usable, "{read:?}");
    }
}

/// The screen `label` recorded from `cli`.
fn screen_of(cli: &str, label: &str) -> serde_json::Value {
    recorded(cli)
        .into_iter()
        .find(|screen| screen["label"] == label)
        .unwrap_or_else(|| panic!("no screen {label}"))
}

/// Whether `view` shows `text` as its own draft to `cli`'s rule, with what was read.
fn shows_own(cli: &str, view: &ScreenView, text: &str) -> (bool, String) {
    let rule = find(cli).unwrap().unwrap();
    let read = read_box(&rule.input, view);
    let hidden = read.draft_hidden();
    let own = read.info.state == InputState::Draft
        && (read.draft.as_deref())
            .is_some_and(|draft| is_own_draft(&rule.paste, draft, text, hidden));
    let shown = format!(
        "{} ({}) {:?} {hidden:?}",
        read.info.state.as_str(),
        read.info.evidence,
        read.draft
    );
    (own, shown)
}

/// Where Pi has no room for its whole editor, it leaves out the rows after the cursor's, the lower
/// rule with them, then those before it, the upper rule with them: queued messages take the room,
/// or the window is small.
const CUT_PI_SCREENS: [&str; 7] = [
    "pi-1.4.0-30rows/queue-30-pasted-2-lines",
    "pi-1.4.0-30rows/queue-30-pasted-3-lines",
    "pi-1.4.0-15rows/queue-10-pasted-2-lines",
    "pi-1.4.0-15rows/queue-10-pasted-9-lines",
    "pi-1.4.0-10rows/queue-10-pasted-9-lines",
    "pi-1.4.0-5rows/pasted-2-lines",
    "pi-1.4.0-5rows/pasted-placeholder",
];

/// While Pi works, its upper rule carries its status before the count of the rows above, or only
/// its spinner where both do not fit. A message taller than the editor scrolls under it.
const WORKING_PI_SCREENS: [&str; 5] = [
    "pi-1.4.0-30rows/working-pasted-10-lines",
    "pi-1.4.0-30rows/working-pasted-10-rows",
    "pi-1.4.0-30rows-60cols/working-pasted-10-lines",
    "pi-1.4.0-16rows-20cols/working-pasted-6-lines",
    "pi-1.4.0-16rows-20cols/working-pasted-10-rows",
];

#[test]
fn a_message_is_its_own_draft_in_an_editor_pi_cuts_short() {
    own_drafts(&CUT_PI_SCREENS);
}

#[test]
fn a_message_is_its_own_draft_under_pi_s_status() {
    own_drafts(&WORKING_PI_SCREENS);
    // The count after the status is the count of the rows above.
    let mut screen = screen_of("pi", WORKING_PI_SCREENS[0]);
    let rule = screen["rows"][17]["cells"].as_str().unwrap();
    assert!(
        rule.contains("Working") && rule.contains("↑ 1 more"),
        "{rule}"
    );
    screen["rows"][17]["cells"] = serde_json::json!(rule.replace("↑ 1 more", "↑ 7 more"));
    let read = read_input(&find("pi").unwrap().unwrap().input, &view_of(&screen));
    assert_eq!(read.hidden, Some(HiddenRows { above: 7, below: 0 }));
}

/// The message of each of `labels`, Pi's screens, is its draft's own, and none with a line more or
/// less.
fn own_drafts(labels: &[&str]) {
    let mut wrong = Vec::new();
    for &label in labels {
        let screen = screen_of("pi", label);
        let text = screen["paste"].as_str().unwrap();
        let (own, read) = shows_own("pi", &view_of(&screen), text);
        if !own {
            wrong.push(format!("{label}: reads {read}"));
        }
        let (shorter, _) = text.rsplit_once('\n').unwrap();
        for other in [format!("{text}\nagain"), shorter.to_string()] {
            let (own, read) = shows_own("pi", &view_of(&screen), &other);
            assert!(!own, "{label}: another message's draft, {read}");
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `screen` as Pi's full-screen layout cuts it where it has room for only `kept` of the rows `whole`,
/// in which it draws its editor or a dialog in its place, and for `footer` rows of its footer: the
/// rows after the first `kept` go, or, so that the cursor's stays, those before and after it. The
/// transcript keeps one row over them, and queued messages fill the rows between.
fn cut_to(
    screen: &serde_json::Value,
    whole: Range<usize>,
    kept: usize,
    footer: usize,
) -> serde_json::Value {
    let rows = screen["rows"].as_array().unwrap();
    cut_over(
        screen,
        whole.clone(),
        kept,
        &rows[whole.end..whole.end + footer],
    )
}

/// `screen` cut as [`cut_to`] cuts it, with `under` under the rows kept: its footer's rows, or an
/// extension's.
fn cut_over(
    screen: &serde_json::Value,
    whole: Range<usize>,
    kept: usize,
    under: &[serde_json::Value],
) -> serde_json::Value {
    let rows = screen["rows"].as_array().unwrap();
    let cursor = screen["cursor"]["y"].as_u64().unwrap() as usize;
    let first = whole.start.max((cursor + 1).saturating_sub(kept));
    let queued = rows.len() - 1 - kept - under.len();
    let message = serde_json::json!({ "cells": " Steering: Reply with ok.", "dim": [[1, 25]] });
    let mut shown = vec![rows[0].clone()];
    shown.resize(1 + queued, message);
    shown.extend_from_slice(&rows[first..first + kept]);
    shown.extend_from_slice(under);
    let mut cut = screen.clone();
    cut["cursor"]["y"] = serde_json::json!(1 + queued + cursor - first);
    cut["rows"] = serde_json::Value::Array(shown);
    cut
}

/// Each cut Pi's layout can make of its editor shows the message that the whole editor shows as its
/// own draft, and not a message with another line after it.
#[test]
fn a_message_is_its_own_draft_in_every_cut_of_pi_s_editor() {
    let pi = find("pi").unwrap().unwrap();
    for (label, whole) in [
        ("pi-1.4.0/pasted", 33..38),
        ("pi-1.4.0-24rows/cjk-pasted", 16..22),
        ("pi-1.4.0-24rows/medium-pasted", 13..22),
    ] {
        let screen = screen_of("pi", label);
        let text = read_draft(&pi.input, &view_of(&screen)).1.unwrap();
        for kept in 3..=whole.len() {
            for footer in 0..=2 {
                let cut = view_of(&cut_to(&screen, whole.clone(), kept, footer));
                let shown = format!("{label}, {kept} rows, {footer} of the footer");
                let (own, read) = shows_own("pi", &cut, &text);
                assert!(own, "{shown}: {read}");
                let (own, read) = shows_own("pi", &cut, &format!("{text}\nagain"));
                assert!(!own, "{shown}, another message: {read}");
            }
        }
    }
}

#[test]
fn qoder_waits_for_its_resumed_composer() {
    let rule = find("qoder").unwrap().unwrap();
    let frames: [serde_json::Value; 4] = recorded("qoder").try_into().unwrap();
    let [resuming, restored, space, draft] = frames.map(|frame| view_of(&frame));

    let restored_input = read_box(&rule.input, &restored);
    assert!(restored_input.unsure);
    let before = restored_input.line.as_ref().unwrap();
    assert_eq!((before.row, before.cursor), (18, (3, 18)));
    let space = read_box(&rule.input, &space);
    assert_eq!(space.line.as_ref().unwrap().cursor, (4, 18));
    assert!(space_taken(before, &space));
    assert_eq!(verdict_of(before, &space), ProbeVerdict::Hint);
    assert_eq!(read_box(&rule.input, &draft).info.state, InputState::Draft);

    let mut history = restored;
    history.rows[9] = resuming.rows[9].clone();
    assert!(read_box(&rule.input, &history).unsure);

    for untouched in [false, true] {
        let input = read_box_for_typing(&rule.input, &resuming, untouched);
        assert_eq!(input.info.state, InputState::Unknown);
        assert!(!input.unsure && input.line.is_none(), "{input:?}");
    }
}

/// The output records of a `facade screen log`: `output <length>`, the bytes, then a line break.
fn screen_log_outputs(log: &[u8]) -> Vec<&[u8]> {
    let mut rest = log
        .strip_prefix(b"facade screen log\n".as_slice())
        .expect("a screen log");
    let mut outputs = Vec::new();
    while !rest.is_empty() {
        let line = rest.iter().position(|&byte| byte == b'\n').unwrap();
        let length: usize = std::str::from_utf8(&rest[..line])
            .unwrap()
            .strip_prefix("output ")
            .expect("an output record")
            .parse()
            .unwrap();
        let start = line + 1;
        outputs.push(&rest[start..start + length]);
        rest = &rest[start + length + 1..];
    }
    outputs
}

/// Qoder 1.1.98 on a loaded machine, recorded on 2026-11-29: the probe space was drawn only after
/// the SessionStart hook ran, past its echo budget. The later frame still shows the space where
/// the input started, so the probe can take it back; until then the input never reads empty.
#[test]
fn qoder_draws_a_late_probe_space_where_its_input_started() {
    let rule = find("qoder").unwrap().unwrap();
    let log = include_bytes!("input/qoder-1.1.98-late-probe-space.log");
    let mut screen = Screen::new(120, 30, 0);
    let mut before = None;
    let mut late = None;
    for output in screen_log_outputs(log) {
        screen.feed(output);
        let reading = read_box_for_typing(&rule.input, &screen.view(), true);
        match &before {
            None if reading.unsure => before = reading.line.clone(),
            Some(line) if late.is_none() && space_taken(line, &reading) => late = Some(reading),
            _ => {}
        }
    }
    let before = before.expect("the composer reads unsure before the probe");
    assert_eq!(before.cursor, (3, 13));
    let late = late.expect("the space shows later where the input started");
    assert_eq!(verdict_of(&before, &late), ProbeVerdict::Hint);
    let left = read_box_for_typing(&rule.input, &screen.view(), true);
    assert_eq!(left.info.state, InputState::Unknown, "{left:?}");
    assert!(space_taken(&before, &left), "the space stays: {left:?}");
}

#[test]
fn devin_reads_its_startup_theme_question_with_the_confirmation_footer() {
    let input = &find("devin").unwrap().unwrap().input;
    let question = concat!(
        "\x1b[?25l Detected dark theme but configured for light. Switch?\r\n\r\n",
        " ❭ 1 Yes, switch theme\r\n",
        "   2 No, keep current\r\n",
        "   3 Yes, always auto-detect\r\n",
        "   4 No, don't ask again\r\n\r\n",
    );
    let mut screen = facade_screen::Screen::new(120, 24, 0);
    screen.feed(question.as_bytes());
    assert_eq!(read_input(input, &screen.view()).state, InputState::Unknown);
    screen.feed(" ↑↓ select · ↵ confirm".as_bytes());
    assert_eq!(
        read_input(input, &screen.view()).state,
        InputState::Interaction
    );
}

#[test]
fn qoder_reads_either_terminal_setup_choice_as_interaction() {
    let rule = find("qoder").unwrap().unwrap();
    let screens: [serde_json::Value; 2] = recorded("qoder-startup").try_into().unwrap();
    let [yes, no] = screens.map(|screen| view_of(&screen));

    let mut without_footer = no.clone();
    without_footer.rows[17].clear();
    assert_eq!(
        read_input(&rule.input, &without_footer).state,
        InputState::Unknown
    );

    for (choice, screen) in [("Yes", &yes), ("No", &no)] {
        let input = read_input(&rule.input, screen);
        assert_eq!(
            input.state,
            InputState::Interaction,
            "{choice} selected. {}",
            input.evidence
        );
    }
}

#[test]
fn qoder_model_menu_is_an_interaction() {
    // Qoder 1.1.101 in a Facade run: "/model" typed into the input frame, then the model menu as
    // Qoder drew it, row by row.
    let menu = include_str!("input/qoder-model-menu-1.1.101.json");
    use InputState::{Draft, Interaction};
    assert_eq!(replayed("qoder", menu, (120, 40)), [Draft, Interaction]);
}

#[test]
fn copilot_reads_a_one_line_login_notice_above_wrapped_context() {
    let rule = find("copilot").unwrap().unwrap();
    let screen = recorded("copilot")
        .into_iter()
        .find(|screen| screen["label"] == "copilot-1.0.116/login-above-wrapped-context")
        .unwrap();
    let read = read_box(&rule.input, &view_of(&screen));
    assert_eq!(
        read.info.state,
        InputState::Interaction,
        "{}",
        read.info.evidence
    );
    assert_eq!(read.wait_kind, Some(WaitKind::Auth));
}

fn copilot_screen(file: &str, label: &str) -> serde_json::Value {
    recorded::screens("input", file)
        .into_iter()
        .find(|screen| screen["label"] == label)
        .unwrap()
}

/// MSG-53. In a terminal 40 columns wide, Copilot 1.0.121 has no room for the hints after the
/// permission in its footer, so a single space parts the permission from the model's name; at 48
/// columns it cuts the hints with `…`. The footer still names the mode and the permission, and the
/// editor reads as it does in a wider terminal. A footer that names another mode, or a permission
/// cut without its `…`, still keeps the message out.
#[test]
fn copilot_reads_its_footer_when_a_narrow_terminal_leaves_one_space_before_the_model() {
    let rule = find("copilot").unwrap().unwrap();
    for label in [
        "copilot-1.0.121-macos-40/started",
        "copilot-1.0.121-macos-48/started",
    ] {
        let read = read_box(&rule.input, &view_of(&copilot_screen("copilot", label)));
        assert_eq!(
            read.info.state,
            InputState::Usable,
            "{label}: {}",
            read.info.evidence
        );
    }
    let read = |cols: u16, footer: &str| {
        let border = "─".repeat(usize::from(cols));
        let mut screen = Screen::new(cols, 24, 0);
        screen
            .feed(format!("\x1b[21;1H{border}\r\n❯ \r\n{border}\r\n{footer}\x1b[22;3H").as_bytes());
        read_input(&rule.input, &screen.view()).state
    };
    for (cols, footer) in [
        // Recorded at 40 columns.
        (40, " Interactive · Allow All Copilot Fusion"),
        // Made from the recorded Allow All footer, not recorded: another permission and a cut
        // model's name.
        (40, " Interactive · Manual Approval Copilot…"),
        // Made from the recorded Allow All footer for the pattern only: Copilot 1.0.121 still
        // draws ` · / commands` after the permission at 60 columns.
        (
            60,
            " Interactive · Manual Approval Copilot Fusion → mai-code-…",
        ),
        // Made from the recorded Allow All footer, not recorded: another mode and permission.
        (48, " Plan · Assisted Permissions Copilot Fusion"),
        // Made from the recorded Allow All footer, not recorded: a cut right after the permission.
        (32, " Interactive · Allow All…"),
    ] {
        assert_eq!(read(cols, footer), InputState::Usable, "{footer}");
    }
    // Made from the recorded Allow All footer, not recorded.
    for (cols, footer) in [
        (40, " Interactive · Allow All · Shell"),
        (48, " Interactive · Allow All · Autopilot (limited)"),
        (40, " Interactive · Allow"),
        (48, " Interactive · Allow Allowed Copilot Fusion"),
    ] {
        assert_eq!(read(cols, footer), InputState::Unknown, "{footer}");
    }
}

/// MSG-53, MSG-29. Once Copilot Fusion has picked a model, Copilot 1.0.121 names it after
/// `Copilot Fusion →` in its footer. In a terminal 40 columns wide that leaves no room for the
/// permission, so the footer shows the mode alone, then spaces up to the model's name; at 48 and 60
/// columns the permission stays. The editor reads as it does before the pick. A footer that names
/// another mode reads as no input box with or without the permission, so nothing is pasted into
/// shell mode, where it would run as a command.
#[test]
fn copilot_reads_its_footer_after_copilot_fusion_picks_a_model() {
    let rule = find("copilot").unwrap().unwrap();
    for label in [
        "copilot-1.0.121-macos-40/model-picked",
        "copilot-1.0.121-macos-48/model-picked",
        "copilot-1.0.121-macos-60/model-picked",
    ] {
        let read = read_box(&rule.input, &view_of(&copilot_screen("copilot", label)));
        assert_eq!(
            read.info.state,
            InputState::Usable,
            "{label}: {}",
            read.info.evidence
        );
    }
    let read = |footer: &str| {
        let border = "─".repeat(40);
        let mut screen = Screen::new(40, 24, 0);
        screen
            .feed(format!("\x1b[21;1H{border}\r\n❯ \r\n{border}\r\n{footer}\x1b[22;3H").as_bytes());
        read_box_for_typing(&rule.input, &screen.view(), true)
            .info
            .state
    };
    // Recorded at 40 columns.
    assert_eq!(
        read(" Interactive         Copilot Fusion → …"),
        InputState::Usable
    );
    // Made from the recorded footer, not recorded: another mode that takes messages.
    assert_eq!(
        read(" Plan                Copilot Fusion → …"),
        InputState::Usable
    );
    // Made from the recorded footer, not recorded: modes that take no message.
    for footer in [
        " Shell               Copilot Fusion → …",
        " Autopilot (limited) Copilot Fusion → …",
    ] {
        assert_eq!(read(footer), InputState::Unknown, "{footer}");
    }
}

/// MSG-53. While an update waits for the next launch, Copilot 1.0.119 starts its footer with
/// `Update: v1.0.125 · next launch or /restart · `, before `← open sidebar` and the mode. It draws
/// that footer under its empty editor before anything is typed, and again in the frame that clears
/// the editor after an Enter, the frame that shows the line was taken. The editor reads empty there
/// as it does without the notice. A notice before the mode never opens a mode that takes no message.
#[test]
fn msg_53_copilot_reads_its_empty_editor_under_an_update_notice() {
    let rule = find("copilot").unwrap().unwrap();
    let recorded = copilot_screen(
        "copilot-platforms",
        "copilot-1.0.119-linux-vscode-298/update-notice",
    );
    let read = read_box(&rule.input, &view_of(&recorded));
    assert_eq!(
        read.info.state,
        InputState::Usable,
        "{}",
        read.info.evidence
    );

    let read = |footer: &str| {
        let border = "─".repeat(120);
        let mut screen = Screen::new(120, 24, 0);
        screen
            .feed(format!("\x1b[21;1H{border}\r\n❯ \r\n{border}\r\n{footer}\x1b[22;3H").as_bytes());
        read_input(&rule.input, &screen.view()).state
    };
    let notice = " Update: v1.0.125 · next launch or /restart ·";
    // Made from the recorded footer, not recorded: a narrower terminal, and another mode.
    for rest in [
        " ← open sidebar · Interactive · Allow All · / commands",
        " Plan · Assisted Permissions · / commands",
    ] {
        assert_eq!(
            read(&format!("{notice}{rest}")),
            InputState::Usable,
            "{rest}"
        );
    }
    // Made from the recorded footers, not recorded: Shell mode, which takes no message, as
    // `copilot-1.0.121-macos-120/shell` names it, and a cut permission.
    for rest in [
        " ← open sidebar · Shell · Allow All · / commands",
        " ← open sidebar · Interactive · Allow",
    ] {
        assert_eq!(
            read(&format!("{notice}{rest}")),
            InputState::Unknown,
            "{rest}"
        );
    }
}

/// MSG-53, START-13. In a terminal 40 columns wide, Copilot 1.0.121 wraps the question of its
/// folder trust dialog and its second answer, but its title stays on one row. The dialog reads as a
/// question there as it does at 120 columns, and the trust question is found with its trusting
/// answer selected, so an unattended start with YOLO on answers it. The title without a selected
/// answer under it, or the title's words outside the dialog, are no question.
#[test]
fn copilot_reads_its_folder_trust_dialog_wrapped_by_a_narrow_terminal() {
    let rule = find("copilot").unwrap().unwrap();
    let question = rule.yolo.question.as_ref().unwrap();
    let shows = |screen: &serde_json::Value, pattern: &Pattern| {
        view_of(screen).rows.iter().any(|row| {
            let text: String = row.iter().map(|cell| cell.text()).collect();
            pattern.is_match(text.trim_end())
        })
    };
    let narrow = copilot_screen("copilot", "copilot-1.0.121-macos-40/folder-trust");
    for screen in [
        copilot_screen(
            "copilot-platforms",
            "copilot-1.0.120-windows-nocolor/folder-trust",
        ),
        narrow.clone(),
    ] {
        let read = read_box(&rule.input, &view_of(&screen));
        assert_eq!(
            read.info.state,
            InputState::Interaction,
            "{}: {}",
            screen["label"],
            read.info.evidence
        );
        assert!(shows(&screen, &question.shown), "{}", screen["label"]);
        assert!(shows(&screen, &question.answer), "{}", screen["label"]);
        assert!(shows(&screen, &question.selected), "{}", screen["label"]);
    }

    let mut unselected = narrow.clone();
    let rows = unselected["rows"].as_array_mut().unwrap();
    let yes = rows
        .iter()
        .position(|row| row["cells"].as_str().unwrap().starts_with("│ ❯ 1. Yes "))
        .unwrap();
    let cells = rows[yes]["cells"].as_str().unwrap().replace('❯', " ");
    rows[yes]["cells"] = serde_json::json!(cells);
    let read = read_box(&rule.input, &view_of(&unselected));
    assert_eq!(
        read.info.state,
        InputState::Unknown,
        "{}",
        read.info.evidence
    );
    assert!(!shows(&unselected, &question.selected));

    let mut quoted = copilot_screen("copilot", "copilot-1.0.121-macos-40/started");
    quoted["rows"][28]["cells"] = serde_json::json!(" Confirm folder trust");
    quoted["rows"][29]["cells"] = serde_json::json!(" ❯ 1. Yes");
    let read = read_box(&rule.input, &view_of(&quoted));
    assert_eq!(
        read.info.state,
        InputState::Usable,
        "{}",
        read.info.evidence
    );
    assert!(!shows(&quoted, &question.shown));
}

fn kiro_screen(label: &str) -> ScreenView {
    let label = format!("kiro-3.6.2/{label}");
    let screen = recorded("kiro-cli")
        .into_iter()
        .find(|screen| screen["label"] == label)
        .unwrap();
    view_of(&screen)
}

#[test]
fn kiro_offers_tab_only_on_the_captured_collapse_cue() {
    let rule = find("kiro-cli").unwrap().unwrap();
    let view = kiro_screen("collapsed-multiline");
    let read = |view| read_box(&rule.input, view);
    let observed = read(&view);
    assert_eq!(observed.info.state, InputState::Draft);
    assert!(rule.paste.shows_tab_to_expand(&observed), "{observed:?}");

    // Kiro 3.6.2 draws the cue partly plain when no terminal answered its colors.
    let mut plain = view.clone();
    for cell in &mut plain.rows[plain.cursor.1] {
        cell.colored = false;
    }
    assert!(rule.paste.shows_tab_to_expand(&read(&plain)));

    let mut other_caret = observed;
    other_caret.line.as_mut().unwrap().cursor.0 += 1;
    assert!(!rule.paste.shows_tab_to_expand(&other_caret));
}

#[test]
fn kiro_reads_the_whole_revealed_draft_when_its_prompt_scrolls_off() {
    let rule = find("kiro-cli").unwrap().unwrap();
    let mut screen = Screen::new(60, 5, 100);
    screen.feed(
        "\x1b[?25lPrevious output\x1b[4;1H› \x1b[38;5;245m 6 lines ▸ \x1b[0m\x1b[7m \x1b[0m\x1b[38;5;245m Press Tab to expand\x1b[0m"
            .as_bytes(),
    );
    let collapsed = read_box_for_screen(&rule.input, &screen, false);
    assert!(rule.paste.shows_tab_to_expand(&collapsed), "{collapsed:?}");
    let original = "first\nsecond\nthird\nfourth\nfifth\nlast 你好";
    let disclosure = PasteDisclosure::at(&screen, &collapsed, original.len()).unwrap();
    let draft = original.replace('\n', "\r\n  ");
    screen.feed(format!("\r\x1b[2K› {draft}\x1b[7m \x1b[0m").as_bytes());
    let visible = read_box_for_screen(&rule.input, &screen, false);
    assert!(visible.is_unread(), "{visible:?}");
    let (reading, row) = disclosure.read(&rule.input, &screen).unwrap();
    assert_eq!(row, 4);
    assert!(is_full_draft(
        reading.draft.as_deref().unwrap(),
        original,
        reading.draft_hidden(),
    ));
    assert!(!is_full_draft(
        reading.draft.as_deref().unwrap(),
        &original.replacen("first", "different", 1),
        reading.draft_hidden(),
    ));
}

#[test]
fn kiro_recognizes_the_trust_warning_when_its_heading_scrolls_out() {
    let rule = find("kiro-cli").unwrap().unwrap();
    let question = rule.yolo.question.as_ref().unwrap();
    for (label, accepting) in [("decline-selected", false), ("accept-selected", true)] {
        let view = kiro_screen(label);
        let rows: Vec<String> = view
            .rows
            .iter()
            .map(|row| row.iter().map(|cell| cell.text()).collect())
            .collect();
        let shows = |pattern: &Pattern| rows.iter().any(|row| pattern.is_match(row.trim_end()));
        assert!(shows(&question.shown) && shows(&question.answer), "{label}");
        assert_eq!(shows(&question.selected), accepting, "{label}");
        assert_eq!(
            read_input(&rule.input, &view).state,
            InputState::Interaction
        );
    }
}

#[test]
fn kiro_reads_workspace_trust_without_its_heading() {
    let rule = find("kiro-cli").unwrap().unwrap();
    for label in ["workspace-trust-selected", "workspace-decline-selected"] {
        assert_eq!(
            read_input(&rule.input, &kiro_screen(label)).state,
            InputState::Interaction,
            "{label}"
        );
    }
}

/// MSG-53, START-13. Kiro wraps its trust-all-tools warning to the terminal's width: 40 columns
/// wide, 3.8.2 moves `tools mode` of its heading and `to select` of its footer to lines of their
/// own. The warning still reads as a menu, so messages wait, and the rule still finds the question,
/// its trusting answer and that answer's selection, so a start with YOLO on can answer it. The
/// heading counts cut after any of its words from `running` on, the paragraph that also names the
/// warning from `confirm` on, and the footer from `cancel` on. A line that goes on with other
/// words, or has those words further in, is none of them, and no other recorded screen shows the
/// warning.
#[test]
fn msg_53_kiro_finds_its_trust_warning_wrapped_in_a_narrow_terminal() {
    let rule = find("kiro-cli").unwrap().unwrap();
    let question = rule.yolo.question.as_ref().unwrap();
    let shows = |screen: &serde_json::Value, pattern: &Pattern| {
        view_of(screen).rows.iter().any(|row| {
            let text: String = row.iter().map(|cell| cell.text()).collect();
            pattern.is_match(text.trim_end())
        })
    };
    let reads = |screen: &serde_json::Value| read_input(&rule.input, &view_of(screen));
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
        if reading.state != InputState::Interaction || found != [true, true, selected] {
            wrong.push(format!(
                "{name}: {} ({}); question, trusting answer, its selection found: {found:?}",
                reading.state.as_str(),
                reading.evidence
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
        if reading.state != InputState::Interaction {
            wrong.push(format!(
                "the footer cut to {line:?}: {} ({})",
                reading.state.as_str(),
                reading.evidence
            ));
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
        if reading.state != InputState::Unknown {
            wrong.push(format!(
                "the footer replaced by {line:?}: {} ({})",
                reading.state.as_str(),
                reading.evidence
            ));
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
        let reading = read_input(&rule.input, &screen.view());
        if found != [true, true, selected] || reading.state != InputState::Interaction {
            wrong.push(format!(
                "{name}: {} ({}); question, trusting answer, its selection found: {found:?}",
                reading.state.as_str(),
                reading.evidence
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

/// MSG-34. Typed to Codex on Windows, a long message can end folded into
/// `[Pasted Content N chars]` after the input box has scrolled its start out of sight. The shown rows
/// then are the message up to its end, so the draft is Facade's own and its end is found.
#[test]
fn msg_34_codex_finds_the_end_of_a_scrolled_paste_whose_end_it_folded() {
    let rule = find("codex").unwrap().unwrap();
    let mut screen = Screen::new(120, 30, 0);
    screen.observe_paint(true);
    screen.feed(include_bytes!("input/codex-windows-folded-end.vt"));
    let text = include_str!("input/codex-windows-folded-end.txt");
    let reading = facade_rules::read_box_for_screen(&rule.input, &screen, false);
    let draft = reading.draft.as_deref().unwrap();
    assert_eq!(reading.info.state, InputState::Draft);
    assert!(
        reading
            .draft_hidden()
            .is_some_and(|rows| rows.above > 0 && rows.below == 0)
    );
    assert!(draft.ends_with("[Pasted Content 3633 chars]"), "{draft}");
    let own = is_own_draft(&rule.paste, draft, text, reading.draft_hidden());
    let end = reading.shows_full_row_end(&rule.paste, text)
        || shows_paste_placeholder(&rule.paste, draft, text)
        || shows_paste_end(&reading, text)
        || facade_rules::shows_folded_end(&rule.paste, draft, text, reading.draft_hidden());
    assert!(own && end, "own draft: {own}; end of the paste: {end}");
}

/// MSG-34. omp's full editor is cut at its top without a mark, so Facade takes the end of a paste
/// from the rows it shows. A last row that fills the width leaves the cursor on its last character.
#[test]
fn msg_34_omp_shows_the_end_of_a_full_editor_whose_last_row_fills_the_width() {
    let rule = find("omp").unwrap().unwrap();
    let mut screen = Screen::new(40, 20, 0);
    screen.observe_paint(true);
    screen.feed(include_bytes!("input/omp-19.1.1-full-last-row-40.vt"));
    let text = include_str!("input/omp-19.1.1-full-last-row-40.txt");
    let reading = facade_rules::read_box_for_screen(&rule.input, &screen, false);
    let tail = reading.paste_tail.as_deref();
    assert!(
        tail.is_some_and(|tail| facade_rules::is_own_paste_tail(tail, text)
            && facade_rules::is_only_paste_end(tail, text)),
        "{}: {tail:?}",
        reading.info.evidence
    );
    assert!(reading.tail_fills_row);
}

/// MSG-34: a full last row can end in a character two columns wide, with the cursor on its first.
#[test]
fn msg_34_omp_shows_the_end_of_a_full_editor_that_ends_in_a_wide_character() {
    let rule = find("omp").unwrap().unwrap();
    let mut screen = Screen::new(40, 20, 0);
    screen.observe_paint(true);
    screen.feed(include_bytes!("input/omp-19.1.1-full-last-row-40.vt"));
    let row = screen.cursor().1 + 1;
    // In the text's own color, as the CLI draws what was typed.
    let wide = format!("\x1b[{row};39H\x1b[38;2;0;0;0m\u{6f22}\x1b[0m\x1b[{row};39H");
    screen.feed(wide.as_bytes());
    let reading = facade_rules::read_box_for_screen(&rule.input, &screen, false);
    let tail = reading.paste_tail.as_deref();
    assert!(
        tail.is_some_and(|tail| tail.ends_with('\u{6f22}')),
        "{}: {tail:?}",
        reading.info.evidence
    );
    assert!(reading.tail_fills_row);
}

/// MSG-34. A scrolled box ends a paste only where all it shows, read backwards, is the message up
/// to its end, each placeholder counting exactly its characters, and no earlier point of the typing
/// would draw the same.
#[test]
fn msg_34_a_scrolled_box_ends_a_paste_only_where_all_it_shows_ends_the_message() {
    let rule = find("codex").unwrap().unwrap();
    let scrolled = Some(HiddenRows { above: 1, below: 0 });
    let text: String = (0..200)
        .map(|n| format!("{n:03} amber by the birch gate.\n"))
        .chain(["The last line. ".to_owned()])
        .collect();
    let count = text.chars().count();
    let part = |from: usize, to: usize| text.chars().skip(from).take(to - from).collect::<String>();
    let mark = |size: usize| format!("[Pasted Content {size} chars]");
    let shows =
        |draft: &str, hidden| facade_rules::shows_folded_end(&rule.paste, draft, &text, hidden);
    let mut wrong = Vec::new();
    // A fold of this size starts inside a word, where one character more or less shows.
    let size = 1111;
    let split = count - size;
    let earlier = split - 100 - size;
    let folded = format!("{}{}", part(split - 400, split), mark(size));
    let twice = format!(
        "{}{}{}{}",
        part(earlier - 200, earlier),
        mark(size),
        part(split - 100, split),
        mark(size)
    );
    let typed_end = format!(
        "{}{}{}",
        part(split - 400, split - 200),
        mark(size),
        part(split - 200 + size, count)
    );
    let cut = format!("Content {size} chars]{folded}");
    for (name, draft) in [
        ("one folded at the end", &folded),
        ("two folded", &twice),
        ("folded amid, typed end", &typed_end),
        ("the top row cuts a marker", &cut),
    ] {
        if !shows(draft, scrolled) {
            wrong.push(format!("{name}: not taken for the end"));
        }
        if shows(draft, None) {
            wrong.push(format!("{name}: taken with nothing hidden"));
        }
    }
    let before = part(split - 400, split);
    for (name, draft) in [
        (
            "the end has not arrived",
            format!("{}{}", part(split - 800, split - 400), mark(size)),
        ),
        ("a character short", format!("{before}{}", mark(size - 2))),
        ("one character over", format!("{before}{}", mark(size + 1))),
        ("other text before", format!("{before}x{}", mark(size))),
        ("no placeholder", part(count - 400, count)),
    ] {
        if shows(&draft, scrolled) {
            wrong.push(format!("{name}: taken for the end"));
        }
    }
    let repeated = "ha ".repeat(2000);
    let draft = format!("ha ha ha {}", mark(1100));
    if facade_rules::shows_folded_end(&rule.paste, &draft, &repeated, scrolled) {
        wrong.push("a text that draws the same earlier: taken for the end".into());
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[test]
fn kiro_can_probe_its_working_composer() {
    let rule = find("kiro-cli").unwrap().unwrap();
    let working = kiro_screen("work-hint");
    let ready = kiro_screen("ready-after-work");
    for untouched in [false, true] {
        let waiting = read_box_for_typing(&rule.input, &working, untouched);
        assert_eq!(waiting.info.state, InputState::Unknown);
        assert!(waiting.unsure && waiting.line.is_some(), "{waiting:?}");
        assert!(rule.input.shows_submission_hint(&waiting));

        let ready = read_box_for_typing(&rule.input, &ready, untouched);
        assert!(ready.unsure && ready.line.is_some(), "{ready:?}");
        assert!(!rule.input.shows_submission_hint(&ready));
    }

    // Kiro 3.6.2 draws this hint plain when no terminal answered its colors, so a plain copy after
    // the blank caret is a hint or a draft for the probe to tell.
    let mut plain = working;
    for cell in &mut plain.rows[plain.cursor.1] {
        cell.colored = false;
    }
    let plain = read_box(&rule.input, &plain);
    assert!(plain.unsure, "{}", plain.info.evidence);

    // With the caret on its first letter, the same text is a draft.
    let mut screen = Screen::new(80, 6, 0);
    screen.feed(
        "\x1b[2;1H› \x1b[7mK\x1b[0miro is working · 4s · Type to steer · Ctrl+S to queue\x1b[?25l"
            .as_bytes(),
    );
    let draft = read_box(&rule.input, &screen.view());
    assert_eq!(
        draft.info.state,
        InputState::Draft,
        "{}",
        draft.info.evidence
    );
    assert!(!rule.input.shows_submission_hint(&draft));
}

#[test]
fn devin_only_accepts_the_colored_working_hint_for_submission() {
    let rule = find("devin").unwrap().unwrap();
    let border = "─".repeat(60);
    for (input, confirms) in [
        (
            "\x1b[38;2;107;107;107mGuide Devin while it works\x1b[0m",
            true,
        ),
        ("Guide Devin while it works", false),
        (
            "\x1b[38;2;107;107;107mAsk Devin to build features\x1b[0m",
            false,
        ),
    ] {
        let mut screen = Screen::new(60, 10, 0);
        screen.feed(format!("{border}\r\n❭ {input}\r\n{border}\x1b[2;3H").as_bytes());
        let reading = read_box_for_typing(&rule.input, &screen.view(), true);
        assert_eq!(reading.info.state, InputState::Unknown, "{reading:?}");
        assert_eq!(rule.input.shows_submission_hint(&reading), confirms);
    }
}

/// Feeds the daemon screen log `name` from `tests/input`, recorded at `cols` by `rows`, and calls
/// `each` with the screen after every output record.
fn replay_screen_log(name: &str, (cols, rows): (u16, u16), mut each: impl FnMut(&ScreenView)) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/input")
        .join(name);
    let data = std::fs::read(path).unwrap();
    let mut screen = Screen::new(cols, rows, 0);
    let mut rest = data
        .strip_prefix(b"facade screen log\n".as_slice())
        .unwrap();
    while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
        let head = std::str::from_utf8(&rest[..end]).unwrap();
        rest = &rest[end + 1..];
        if let Some(size) = head.strip_prefix("resize ") {
            let (cols, rows) = size.split_once(' ').unwrap();
            screen.resize(cols.parse().unwrap(), rows.parse().unwrap());
        } else if let Some(length) = head.strip_prefix("output ") {
            let (bytes, after) = rest.split_at(length.parse().unwrap());
            screen.feed(bytes);
            rest = after;
            each(&screen.view());
        }
    }
}

/// MSG-34. Codex 0.174.0 on Windows, recorded at 166 by 43: the message has blank lines above its
/// paragraphs and its short last line, and the console never redraws one of those rows. The
/// machine and folder names are replaced with ones of the same width.
#[test]
fn msg_34_a_recorded_paste_with_blank_lines_shows_its_end() {
    // The frame that draws the paste starts here.
    const PASTE: usize = 130;
    let rule = find("codex").unwrap().unwrap();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/input/codex-0.174.0-win32-m13-paste.log");
    let data = std::fs::read(path).unwrap();
    let mut screen = Screen::new(166, 43, 0);
    let mut rest = data
        .strip_prefix(b"facade screen log\n".as_slice())
        .unwrap();
    let mut record = 0;
    while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
        let head = std::str::from_utf8(&rest[..end]).unwrap();
        rest = &rest[end + 1..];
        if let Some(length) = head.strip_prefix("output ") {
            let (bytes, after) = rest.split_at(length.parse().unwrap());
            if record == PASTE {
                screen.observe_paint(true);
            }
            screen.feed(bytes);
            rest = after;
            record += 1;
        }
    }
    let text = "📨 Message m13 from Piston (a32@build-pc)\n\
        Please review this project (the folder you're in). This is a review only: don't modify any \
        files. Another agent is writing README.md in this folder at the same time, so leave that \
        file alone.\n\n\
        Look for correctness bugs, security problems, broken or fragile logic, and anything \
        significantly wrong with structure or maintainability. Rank findings most severe first. For \
        each one, give the file:line, what's wrong, and a concrete scenario where it fails. Skip \
        style nitpicks.\n\n\
        When you're done, send your findings to a32@build-pc with send_message. ";

    let reading = read_box_for_screen(&rule.input, &screen, false);

    assert_eq!(reading.info.state, InputState::Draft, "{reading:?}");
    assert!(reading.paste_drawing.is_some(), "{reading:?}");
    assert!(shows_paste_end(&reading, text), "{reading:?}");
}

/// TERM-45, MSG-34: Codex 0.174.0 on Windows, as it drew the ends of two long messages. It writes an
/// emoji with U+FE0F and then its second column without moving the cursor, so the emoji takes one
/// column on its screen. A screen that widens it draws what follows one column right: in the first
/// message a later redraw overwrites a glyph, in the second an old glyph stays behind. The machine
/// and folder names are replaced with ones of the same width.
#[test]
fn term_45_codex_s_recorded_pastes_with_emoji_show_their_ends() {
    let rule = find("codex").unwrap().unwrap();
    assert!(narrows_selector_on(rule, true));
    assert!(!narrows_selector_on(rule, false));
    for name in ["claude", "pi", "muse", "opencode"] {
        let other = find(name).unwrap().unwrap();
        assert!(!narrows_selector_on(other, true), "{name}");
    }
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/input");
    // Each recording with its size and the record from which its frames draw the paste.
    for (name, (cols, rows), paste) in [
        ("codex-0.174.0-win32-m6-paste", (80, 24), 104),
        ("codex-0.174.0-win32-m122-stale", (200, 50), 144),
    ] {
        let data = std::fs::read(folder.join(format!("{name}.log"))).unwrap();
        let text = std::fs::read_to_string(folder.join(format!("{name}.txt"))).unwrap();
        // The typist ends a paste with a space of its own.
        let text = format!("{} ", text.trim_end());
        let console = Pasted {
            text: &text,
            windows: true,
        };
        for narrow in [true, false] {
            let mut screen = Screen::new(cols, rows, 0);
            screen.set_narrow_selector(narrow);
            let mut rest = data
                .strip_prefix(b"facade screen log\n".as_slice())
                .unwrap();
            let mut record = 0;
            while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
                let head = std::str::from_utf8(&rest[..end]).unwrap();
                rest = &rest[end + 1..];
                if record == paste {
                    screen.observe_paint(true);
                }
                if head == "sync_end" {
                    screen.end_synchronized_update();
                } else if let Some(length) = head.strip_prefix("output ") {
                    let (bytes, after) = rest.split_at(length.parse().unwrap());
                    screen.feed(bytes);
                    rest = after;
                } else {
                    continue;
                }
                record += 1;
            }
            let reading = read_box_for_screen(&rule.input, &screen, false);
            let draft = reading.draft.as_deref().unwrap();
            assert_eq!(reading.info.state, InputState::Draft, "{name}: {reading:?}");
            assert_eq!(
                is_own_draft(&rule.paste, draft, console, reading.draft_hidden()),
                narrow,
                "{name}: {reading:?}"
            );
        }
    }
}

/// MSG-34: Codex 0.174.0 on Windows, 40 columns wide, as it drew the end of a long message: its last
/// placeholder fills the input's last row, and the caret stands on the blank row under it. The
/// machine and run names are replaced with ones of the same width.
#[test]
fn msg_34_codex_ends_a_paste_whose_last_placeholder_fills_its_row() {
    let rule = find("codex").unwrap().unwrap();
    let data = include_bytes!("input/codex-0.174.0-win32-m2356-full-row.log");
    let text = include_str!("input/codex-0.174.0-win32-m2356-full-row.txt");
    // The typist ends a paste with a space of its own.
    let text = format!("{} ", text.trim_end());
    let mut screen = Screen::new(40, 20, 0);
    screen.set_narrow_selector(narrows_selector_on(rule, true));
    let mut rest = data
        .strip_prefix(b"facade screen log\n".as_slice())
        .unwrap();
    let mut record = 0;
    while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
        let head = std::str::from_utf8(&rest[..end]).unwrap();
        rest = &rest[end + 1..];
        // The first record holds the screen as it was while the paste was being drawn.
        if record == 1 {
            screen.observe_paint(true);
        }
        if head == "sync_end" {
            screen.end_synchronized_update();
        } else if let Some(length) = head.strip_prefix("output ") {
            let (bytes, after) = rest.split_at(length.parse().unwrap());
            screen.feed(bytes);
            rest = after;
        } else {
            continue;
        }
        record += 1;
    }
    let reading = read_box_for_screen(&rule.input, &screen, false);
    let draft = reading.draft.as_deref().unwrap();
    assert_eq!(reading.info.state, InputState::Draft, "{reading:?}");
    assert!(draft.ends_with("[Pasted Content 1517 chars]"), "{draft}");
    // The caret under the row, with no line feed, leaves no drawn end to see.
    assert!(reading.paste_drawing.is_none(), "{reading:?}");
    let console = Pasted {
        text: &text,
        windows: true,
    };
    assert!(
        reading.shows_full_row_end(&rule.paste, console),
        "{reading:?}"
    );
    // A message that goes on past what the placeholder counts has not ended there.
    let longer = format!("{}and more ", text);
    assert!(
        !reading.shows_full_row_end(&rule.paste, longer.as_str()),
        "{reading:?}"
    );
}

/// MSG-34, TERM-45: Codex 0.174.0 on Windows, as it drew the end of a long message 40 columns
/// wide. An emoji with U+FE0F moved to where a flag had been, and Codex left the cell after it alone,
/// which held the flag's second letter. The input shows the message's end without that letter. The
/// machine and run names are replaced with ones of the same width.
#[test]
fn term_45_codex_s_recorded_redraw_over_a_flag_shows_the_message_s_end() {
    let rule = find("codex").unwrap().unwrap();
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/input");
    let name = "codex-0.174.0-win32-m224-flag-letter";
    let data = std::fs::read(folder.join(format!("{name}.log"))).unwrap();
    let text = std::fs::read_to_string(folder.join(format!("{name}.txt"))).unwrap();
    // The typist ends a paste with a space of its own.
    let text = format!("{} ", text.trim_end());
    let mut screen = Screen::new(40, 20, 0);
    screen.set_narrow_selector(narrows_selector_on(rule, true));
    let mut rest = data
        .strip_prefix(b"facade screen log\n".as_slice())
        .unwrap();
    let mut record = 0;
    while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
        let head = std::str::from_utf8(&rest[..end]).unwrap();
        rest = &rest[end + 1..];
        if record == 1 {
            screen.observe_paint(true);
        }
        if head == "sync_end" {
            screen.end_synchronized_update();
        } else if let Some(length) = head.strip_prefix("output ") {
            let (bytes, after) = rest.split_at(length.parse().unwrap());
            screen.feed(bytes);
            rest = after;
        } else {
            continue;
        }
        record += 1;
    }
    let reading = read_box_for_screen(&rule.input, &screen, false);
    let draft = reading.draft.as_deref().unwrap();
    assert_eq!(reading.info.state, InputState::Draft, "{reading:?}");
    assert!(
        draft.contains("\u{2601}\u{fe0f}  prata"),
        "the flag's letter: {draft}"
    );
    let pasted = Pasted {
        text: &text,
        windows: true,
    };
    assert!(
        shows_folded_end(&rule.paste, draft, pasted, reading.draft_hidden()),
        "{draft}"
    );
}

/// MSG-34: Codex 0.174.0 on Windows, as it drew the ends of two long messages: one of its
/// placeholders ends between an emoji and its U+FE0F, which then shows nowhere, with another
/// placeholder or typed text after it. The machine and run names are replaced with ones of the same
/// width.
#[test]
fn msg_34_codex_s_recorded_pastes_with_a_split_selector_show_their_ends() {
    let rule = find("codex").unwrap().unwrap();
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/input");
    // Each recording with its size and the record from which its frames draw the paste.
    for (name, (cols, rows), paste) in [
        ("codex-0.174.0-win32-m35-split-selector", (80, 24), 128),
        ("codex-0.174.0-win32-m369-split-selector", (200, 50), 1),
    ] {
        let data = std::fs::read(folder.join(format!("{name}.log"))).unwrap();
        let text = std::fs::read_to_string(folder.join(format!("{name}.txt"))).unwrap();
        // The typist ends a paste with a space of its own.
        let text = format!("{} ", text.trim_end());
        let mut screen = Screen::new(cols, rows, 0);
        screen.set_narrow_selector(narrows_selector_on(rule, true));
        let mut rest = data
            .strip_prefix(b"facade screen log\n".as_slice())
            .unwrap();
        let mut record = 0;
        while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
            let head = std::str::from_utf8(&rest[..end]).unwrap();
            rest = &rest[end + 1..];
            if record == paste {
                screen.observe_paint(true);
            }
            if head == "sync_end" {
                screen.end_synchronized_update();
            } else if let Some(length) = head.strip_prefix("output ") {
                let (bytes, after) = rest.split_at(length.parse().unwrap());
                screen.feed(bytes);
                rest = after;
            } else {
                continue;
            }
            record += 1;
        }
        let reading = read_box_for_screen(&rule.input, &screen, false);
        let draft = reading.draft.as_deref().unwrap();
        assert_eq!(reading.info.state, InputState::Draft, "{name}: {reading:?}");
        assert!(reading.paste_drawing.is_some(), "{name}: {reading:?}");
        assert!(
            shows_paste_placeholder(&rule.paste, draft, &text),
            "{name}: {draft}"
        );
        // A message that goes on has not ended there.
        let longer = format!("{text}and more ");
        assert!(
            !shows_paste_placeholder(&rule.paste, draft, &longer),
            "{name}: {draft}"
        );
    }
}

/// MSG-34, TERM-57: a console paints the message's first row once, and later updates that end at
/// their timeout keep that paint, so the recorded paste still shows its end.
#[test]
fn msg_34_a_recorded_paste_drawn_through_timed_out_updates_shows_its_end() {
    // The frames that draw the paste start after this record.
    const PASTE: usize = 110;
    let rule = find("codex").unwrap().unwrap();
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/input");
    let data = std::fs::read(folder.join("codex-0.174.0-win32-m2-timed-out.log")).unwrap();
    let text =
        std::fs::read_to_string(folder.join("codex-0.174.0-win32-m2-timed-out.txt")).unwrap();
    // The typist ends a paste with a space of its own.
    let text = format!("{text} ");
    let mut screen = Screen::new(120, 30, 0);
    let mut rest = data
        .strip_prefix(b"facade screen log\n".as_slice())
        .unwrap();
    let (mut record, mut timed_out) = (0, 0);
    while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
        let head = std::str::from_utf8(&rest[..end]).unwrap();
        rest = &rest[end + 1..];
        if head == "sync_end" {
            timed_out += usize::from(record > PASTE);
            screen.end_synchronized_update();
        } else if let Some(length) = head.strip_prefix("output ") {
            let (bytes, after) = rest.split_at(length.parse().unwrap());
            if record == PASTE {
                screen.observe_paint(true);
            }
            screen.feed(bytes);
            rest = after;
        } else {
            continue;
        }
        record += 1;
    }

    assert!(timed_out > 0);
    let reading = read_box_for_screen(&rule.input, &screen, false);
    assert!(shows_paste_end(&reading, &text), "{reading:?}");
}

/// MSG-34: Codex 0.174.0 on Windows, 40 columns wide, as it drew a message whose last part it
/// folded under a blank line. The machine and folder names are replaced with ones of the same width.
#[test]
fn msg_34_a_recorded_paste_folded_under_a_blank_line_shows_its_end() {
    // The frames that draw the paste start here.
    const PASTE: usize = 127;
    let rule = find("codex").unwrap().unwrap();
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/input");
    let data = std::fs::read(folder.join("codex-0.174.0-win32-m6-blank-fold.log")).unwrap();
    let text =
        std::fs::read_to_string(folder.join("codex-0.174.0-win32-m6-blank-fold.txt")).unwrap();
    // The typist ends a paste with a space of its own.
    let text = format!("{} ", text.trim_end());
    let console = Pasted {
        text: &text,
        windows: true,
    };
    let mut screen = Screen::new(40, 20, 0);
    let mut rest = data
        .strip_prefix(b"facade screen log\n".as_slice())
        .unwrap();
    let (mut record, mut ends) = (0, Vec::new());
    while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
        let head = std::str::from_utf8(&rest[..end]).unwrap();
        rest = &rest[end + 1..];
        if let Some(length) = head.strip_prefix("output ") {
            let (bytes, after) = rest.split_at(length.parse().unwrap());
            if record == PASTE {
                screen.observe_paint(true);
            }
            screen.feed(bytes);
            rest = after;
            if record >= PASTE {
                let reading = read_box_for_screen(&rule.input, &screen, false);
                let draft = reading.draft.as_deref().unwrap_or_default();
                if shows_folded_end(&rule.paste, draft, console, reading.draft_hidden()) {
                    ends.push(record);
                }
            }
            record += 1;
        }
    }

    let reading = read_box_for_screen(&rule.input, &screen, false);
    let draft = reading.draft.as_deref().unwrap();
    assert!(draft.contains("\n\n[Pasted"), "{reading:?}");
    assert!(
        is_own_draft(&rule.paste, draft, console, reading.draft_hidden()),
        "{reading:?}"
    );
    // The end shows once the frame that draws the placeholder is complete, and not before.
    assert_eq!(ends.first(), Some(&258), "{ends:?}");
    // Without the blank row, a fold two characters earlier would draw the same.
    assert!(
        !is_own_draft(&rule.paste, draft, &text, reading.draft_hidden()),
        "{reading:?}"
    );
}

fn screen_text(view: &ScreenView) -> String {
    view.rows
        .iter()
        .map(|cells| cells.iter().map(|cell| cell.text()).collect::<String>() + "\n")
        .collect()
}

/// Kiro 3.6.2 draws its placeholder and working hint in the default color when no terminal
/// answers its background query. Every message after the first then failed on a Linux VM.
#[test]
fn kiro_reads_its_plain_hints_where_no_terminal_answered_its_colors() {
    let rule = find("kiro-cli").unwrap().unwrap();
    let cursor_row = |view: &ScreenView| -> String {
        view.rows[view.cursor.1]
            .iter()
            .map(|cell| cell.text())
            .collect::<String>()
    };
    let (mut idle, mut working_after_paste, mut typed, mut collapsed, mut last) =
        (0, 0, 0, 0, None);
    let (mut pasted, mut initializing) = (false, 0);
    replay_screen_log("kiro-3.6.2-plain-hints.log", (120, 30), |view| {
        if view.synchronized_update {
            return;
        }
        let row = cursor_row(view);
        let reading = read_box_for_typing(&rule.input, view, false);
        pasted |= screen_text(view).contains("第40行");
        if row.contains("ask a question or describe a task") && !row.contains("Press Tab") {
            // As with its colored placeholder, a probe tells it from a draft.
            assert!(reading.unsure, "{}", reading.info.evidence);
            assert_ne!(reading.info.state, InputState::Draft);
            idle += 1;
            last = Some(reading.unsure);
        } else if row.contains("Kiro is working") && pasted {
            assert!(reading.unsure, "{}", reading.info.evidence);
            assert!(rule.input.shows_submission_hint(&reading));
            working_after_paste += 1;
        } else if row.contains("Initializing · type to queue a message") {
            // The plain startup hint waits like the colored one, never a draft.
            assert_eq!(
                reading.info.state,
                InputState::Unknown,
                "{}",
                reading.info.evidence
            );
            assert!(!reading.unsure, "{}", reading.info.evidence);
            initializing += 1;
        } else if row.contains("lines ▸   Press Tab to expand") {
            // The pasted message, collapsed: the cue allows the Tab that reveals it.
            assert!(rule.paste.shows_tab_to_expand(&reading), "{reading:?}");
            collapsed += 1;
        } else if row.contains("1+1=几") {
            // Facade's own pasted message before its Enter, the cursor after its text.
            assert_eq!(
                reading.info.state,
                InputState::Draft,
                "{}",
                reading.info.evidence
            );
            typed += 1;
        }
    });
    assert!(idle >= 3 && working_after_paste > 0 && typed > 0 && collapsed > 0 && initializing > 0);
    assert_eq!(last, Some(true));

    // A person's text equal to the placeholder, with the drawn cursor after it, is a draft.
    let mut screen = Screen::new(80, 6, 0);
    screen.feed(
        "\x1b[2;1H\x1b[39m› \x1b[39mask a question or describe a task ↵\x1b[7m \x1b[0m\x1b[?25l"
            .as_bytes(),
    );
    let draft = read_box_for_typing(&rule.input, &screen.view(), false);
    assert_eq!(
        draft.info.state,
        InputState::Draft,
        "{}",
        draft.info.evidence
    );
}

#[test]
fn kiro_waits_for_the_composer_before_probing_its_hint() {
    let rule = find("kiro-cli").unwrap().unwrap();
    let reading = read_box_for_typing(&rule.input, &kiro_screen("initializing"), true);
    assert_eq!(reading.info.state, InputState::Unknown);
    assert!(!reading.unsure, "{}", reading.info.evidence);

    let copied = read_box_for_typing(&rule.input, &kiro_screen("initializer-copy"), true);
    assert_eq!(copied.info.state, InputState::Draft);
}

/// Changes the cells of row `y` at columns `columns`.
fn mark(
    view: &mut ScreenView,
    y: usize,
    columns: std::ops::Range<usize>,
    change: impl Fn(&mut VisibleCell),
) {
    for cell in &mut view.rows[y] {
        if columns.contains(&cell.column) {
            change(cell);
        }
    }
}

/// No cut of the dialogs Pi draws in its editor's place, its search and text inputs among them, is an
/// empty input, or the draft of a message.
#[test]
fn no_cut_of_a_dialog_is_an_editor_to_type_in() {
    let pi = find("pi").unwrap().unwrap();
    let messages: Vec<String> = recorded("pi")
        .iter()
        .filter_map(|screen| screen["paste"].as_str().map(str::to_string))
        .collect();
    for (label, whole) in [
        ("pi-1.4.0/model-picker", 14..38),
        ("pi-1.4.0-30rows/thinking-picker", 14..28),
        ("pi-1.4.0-30rows/resume-picker", 17..28),
        ("pi-1.4.0-30rows/one-line-question", 19..28),
        ("pi-1.4.0-30rows/one-line-question-answered", 19..28),
    ] {
        let screen = screen_of("pi", label);
        for kept in 3..=whole.len() {
            for footer in 0..=2 {
                let view = view_of(&cut_to(&screen, whole.clone(), kept, footer));
                let read = read_box(&pi.input, &view);
                let hidden = read.draft_hidden();
                let typed_in = match read.info.state {
                    InputState::Usable => true,
                    InputState::Draft => read.draft.as_deref().is_some_and(|draft| {
                        (messages.iter()).any(|text| is_own_draft(&pi.paste, draft, text, hidden))
                    }),
                    _ => false,
                };
                assert!(
                    !typed_in,
                    "{label}, {kept} rows, {footer} of the footer: {} ({})",
                    read.info.state.as_str(),
                    read.info.evidence
                );
            }
        }
    }
}

/// Where Pi cut its editor short of the upper rule, nothing on the screen marks the rows out of
/// sight: the reading leaves `hidden` out, as its CLI marks nothing, and keeps one row above for
/// telling a message's own draft.
#[test]
fn a_cut_editor_keeps_its_unmarked_rows_to_its_reader() {
    let pi = find("pi").unwrap().unwrap();
    for label in [
        "pi-1.4.0-15rows/queue-10-pasted-9-lines",
        "pi-1.4.0-10rows/queue-10-pasted-9-lines",
        "pi-1.4.0-30rows/queue-30-pasted-3-lines",
        "pi-1.4.0-5rows/pasted-2-lines",
    ] {
        let read = read_box(&pi.input, &view_of(&screen_of("pi", label)));
        assert_eq!(read.info.hidden, None, "{label}");
        let above = HiddenRows { above: 1, below: 0 };
        assert_eq!(read.draft_hidden(), Some(above), "{label}");
    }
}

/// In an editor cut short, only text up to a cursor at its end, right over Pi's footer, is a
/// draft. Rows under the cursor may go on a person's draft, and other rows are no editor's.
#[test]
fn an_editor_pi_cuts_short_reads_as_nothing_else() {
    let label = "pi-1.4.0-15rows/queue-10-pasted-2-lines";
    let screen = screen_of("pi", label);
    let last = 12;
    let mut changed = Vec::new();
    let mut change = |what: &str, change: &dyn Fn(&mut serde_json::Value)| {
        let mut screen = screen.clone();
        change(&mut screen);
        changed.push((what.to_string(), view_of(&screen)));
    };
    change("the cursor a row up", &|screen| {
        screen["cursor"] = serde_json::json!({ "x": 0, "y": last - 1 });
        screen["rows"][last]["inverse"] = serde_json::json!([]);
        screen["rows"][last - 1]["inverse"] = serde_json::json!([[0, 1]]);
    });
    change("the cursor within its row", &|screen| {
        screen["cursor"] = serde_json::json!({ "x": 5, "y": last });
        screen["rows"][last]["inverse"] = serde_json::json!([[5, 6]]);
    });
    change("no cursor of Pi's own", &|screen| {
        screen["rows"][last]["inverse"] = serde_json::json!([]);
    });
    change("plain text under the cursor", &|screen| {
        screen["rows"][last + 1] = serde_json::json!({ "cells": "a third row" });
    });
    change("a blank row under the cursor", &|screen| {
        screen["rows"][last + 1] = serde_json::json!({ "cells": "" });
    });
    change("a dialog's dim words over its input", &|screen| {
        screen["rows"][last - 1]["dim"] = serde_json::json!([[0, 41]]);
    });
    change("no text", &|screen| {
        screen["rows"][last - 1] = serde_json::json!({ "cells": "" });
        screen["rows"][last] = serde_json::json!({ "cells": " ", "inverse": [[0, 1]] });
        screen["cursor"] = serde_json::json!({ "x": 0, "y": last });
    });
    for (what, view) in changed {
        let read = read_input(&find("pi").unwrap().unwrap().input, &view);
        assert_eq!(read.state, InputState::Unknown, "{what}: {}", read.evidence);
    }
}

/// Pi asks a question with an editor of its own, in place of its input. No cut of it is Pi's input,
/// under Pi's own footer of two rows, a footer an extension's status makes three rows, or an
/// extension's row under the question: Pi cuts its keys, and shows such rows whole. Where the keys
/// show, or Pi cut its footer too, it is a question. The real frame of Pi's own layout that a footer
/// of three rows made read as usable, `pi-1.4.0-15rows/question-under-3-row-footer`, is a recorded
/// screen.
#[test]
fn no_cut_of_a_question_is_an_input() {
    let pi = find("pi").unwrap().unwrap();
    for label in [
        "pi-1.4.0-30rows/question-empty",
        "pi-1.4.0-30rows/question-answered",
    ] {
        let screen = screen_of("pi", label);
        let rows = screen["rows"].as_array().unwrap();
        let whole = 17..28;
        let (pwd, stats) = (rows[28].clone(), rows[29].clone());
        let status = serde_json::json!({ "cells": " an extension's status" });
        let widget = serde_json::json!({ "cells": " an extension's widget" });
        let unders = [
            vec![],
            vec![pwd.clone()],
            vec![pwd.clone(), stats.clone()],
            vec![pwd.clone(), stats.clone(), status],
            vec![widget.clone(), pwd.clone(), stats.clone()],
            vec![widget, pwd],
        ];
        for kept in 3..=whole.len() {
            for under in &unders {
                let view = view_of(&cut_over(&screen, whole.clone(), kept, under));
                let read = read_input(&pi.input, &view);
                let what = format!("{label}, {kept} rows, {} under it", under.len());
                assert_ne!(read.state, InputState::Usable, "{what}: {}", read.evidence);
                if kept >= 9 || kept == 8 {
                    let asked = read.state == InputState::Interaction;
                    assert!(asked, "{what}: {} ({})", read.state.as_str(), read.evidence);
                }
            }
        }
    }
}

/// A command's output or a notice leaves a rule in the transcript over Pi's input, with words under
/// it. Unless they stand as a question's do, a blank row over and under the one row of words, they
/// ask nothing. Where they do, over Pi's whole footer, the input reads unknown: a question cut short
/// over a footer of more rows shows the same.
#[test]
fn a_rule_and_words_over_pi_s_input_ask_nothing() {
    let pi = find("pi").unwrap().unwrap();
    let empty = screen_of("pi", "pi-1.4.0-24rows/empty");
    let (upper, lower) = (19, 21);
    let rule = || serde_json::json!({ "cells": "─".repeat(120), "colored": [[0, 120]] });
    let words = || serde_json::json!({ "cells": " Model: example", "colored": [[1, 15]] });
    let blank = || serde_json::json!({ "cells": "" });
    let keys = || serde_json::json!({ "cells": " enter submit  escape cancel" });
    let mut asked = empty.clone();
    for (y, row) in [
        (upper - 4, rule()),
        (upper - 3, blank()),
        (upper - 2, words()),
        (upper - 1, blank()),
    ] {
        asked["rows"][y] = row;
    }
    let read = read_input(&pi.input, &view_of(&asked));
    assert_eq!(read.state, InputState::Unknown, "{}", read.evidence);
    for (what, changed) in [
        (
            "a rule with words right under it, over an input with one row under it",
            vec![
                (upper - 3, rule()),
                (upper - 2, words()),
                (upper - 1, blank()),
                (lower + 2, blank()),
            ],
        ),
        ("one row under the input", vec![(lower + 2, blank())]),
        ("a blank row under the input", vec![(lower + 1, blank())]),
        (
            "words like the keys right under the input",
            vec![(lower + 1, keys())],
        ),
    ] {
        let mut screen = empty.clone();
        for (y, row) in changed {
            screen["rows"][y] = row;
        }
        let read = read_input(&pi.input, &view_of(&screen));
        assert_eq!(read.state, InputState::Usable, "{what}: {}", read.evidence);
    }
}

/// No other CLI's screen is Pi's editor, whole or cut short.
#[test]
fn no_other_cli_s_screen_is_an_editor() {
    let pi = find("pi").unwrap().unwrap();
    for cli in ["claude", "codex", "agy", "muse", "opencode"] {
        for screen in recorded(cli) {
            let read = read_input(&pi.input, &view_of(&screen));
            assert!(
                !matches!(read.state, InputState::Usable | InputState::Draft),
                "{}: {} ({})",
                screen["label"],
                read.state.as_str(),
                read.evidence
            );
        }
    }
}

/// The messages of these screens are their inputs' own drafts though a small window cut the input:
/// Muse scrolls its prompt row out with a draft's first rows and ends its frame's title in `…`, Codex
/// ends its model line there or leaves the line out where a draft does not fit with it, and
/// OpenCode's box goes on below the screen.
#[test]
fn a_message_is_its_own_draft_in_an_input_a_small_window_cuts() {
    let mut wrong = Vec::new();
    for (cli, label) in [
        ("muse", "muse-1.4.25-15rows/pasted-13-rows"),
        ("muse", "muse-1.4.25-10rows/pasted-5-lines"),
        ("muse", "muse-1.4.25-20cols/typed"),
        ("muse", "muse-1.4.25-20cols/pasted-2-lines"),
        ("codex", "codex-0.170.0-20cols/typed"),
        ("codex", "codex-0.170.0-8rows/pasted-6-lines"),
        ("codex", "codex-0.170.0-30cols-10rows/pasted-6-lines"),
        ("codex", "codex-0.170.0-6rows/pasted-3-lines"),
        ("codex", "codex-0.170.0-20cols/pasted-2-lines"),
        ("opencode", "opencode-2.2.4-12rows/pasted-2-lines"),
        ("opencode", "opencode-2.2.4-40cols-15rows/pasted-2-lines"),
    ] {
        let screen = screen_of(cli, label);
        let text = screen["paste"].as_str().unwrap();
        let (own, read) = shows_own(cli, &view_of(&screen), text);
        if !own {
            wrong.push(format!("{label}: reads {read}"));
        }
        for other in [format!("{text} again"), text[..text.len() - 1].to_string()] {
            let (own, read) = shows_own(cli, &view_of(&screen), &other);
            assert!(!own, "{label}: another message's draft, {read}");
        }
        // Muse marks nothing: the row out of sight stays with the reading's first row.
        if label.contains("pasted-13-rows") || label.contains("pasted-5-lines") {
            let read = read_box(&find(cli).unwrap().unwrap().input, &view_of(&screen));
            assert_eq!(read.info.hidden, None, "{label}");
            let above = HiddenRows { above: 1, below: 0 };
            assert_eq!(read.draft_hidden(), Some(above), "{label}");
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Codex keeps its model line under its popups and pickers in a small window, and draws them over its
/// input or in its place: they never read as an empty input, nor as any message's draft but for one
/// typed under them. Without a cursor, a picker reads as no input.
#[test]
fn codex_s_popups_and_pickers_in_a_small_window_are_no_message_s_draft() {
    let codex = find("codex").unwrap().unwrap();
    let messages: Vec<String> = ["claude", "codex", "agy", "muse", "opencode", "pi"]
        .into_iter()
        .flat_map(recorded)
        .filter_map(|screen| screen["paste"].as_str().map(str::to_string))
        .collect();
    for label in [
        "codex-0.170.0-8rows/slash-popup",
        "codex-0.170.0-30cols-10rows/at-popup",
        "codex-0.170.0-8rows/at-after-a-draft",
        "codex-0.170.0-30cols-10rows/at-after-a-draft",
        "codex-0.170.0-8rows/permissions-picker",
        "codex-0.170.0-30cols-10rows/permissions-picker",
    ] {
        let screen = screen_of("codex", label);
        let read = read_box(&codex.input, &view_of(&screen));
        let (state, evidence) = (read.info.state, &read.info.evidence);
        assert_ne!(state, InputState::Usable, "{label}: {evidence}");
        assert_eq!(read.draft_hidden(), None, "{label}: {evidence}");
        let typed = screen["paste"].as_str();
        for text in messages.iter().filter(|text| Some(text.as_str()) != typed) {
            let own = (read.draft.as_deref())
                .is_some_and(|draft| is_own_draft(&codex.paste, draft, text, read.draft_hidden()));
            assert!(!own, "{label} shows {text:?}");
        }
    }
}

/// Muse's frame with its prompt row scrolled out is nothing of another CLI's, whose screens have
/// rules of their own around the cursor. Codex's and OpenCode's inputs are no other CLI's either.
#[test]
fn no_other_cli_s_screen_is_an_input_a_small_window_cuts() {
    let mut wrong = Vec::new();
    for cli in ["muse", "codex", "opencode"] {
        let rule = find(cli).unwrap().unwrap();
        for other in ["agy", "claude", "codex", "muse", "opencode", "pi"] {
            for screen in recorded(other) {
                let read = read_input(&rule.input, &view_of(&screen));
                let cut = match cli {
                    "muse" => read.hidden.is_some(),
                    _ => matches!(read.state, InputState::Usable | InputState::Draft),
                };
                if cli != other && cut {
                    wrong.push(format!(
                        "{cli} reads {}: {} ({})",
                        screen["label"],
                        read.state.as_str(),
                        read.evidence
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What a small window leaves of an input is a draft only while its last rows show, the cursor
/// behind them, and never an empty input.
#[test]
fn an_input_a_small_window_cuts_reads_as_nothing_else() {
    let read = |cli: &str, label: &str, change: &dyn Fn(&mut serde_json::Value)| {
        let mut screen = screen_of(cli, label);
        change(&mut screen);
        read_input(&find(cli).unwrap().unwrap().input, &view_of(&screen))
    };
    let opencode = "opencode-2.2.4-12rows/pasted-2-lines";
    let codex = "codex-0.170.0-8rows/pasted-6-lines";
    for (what, read) in [
        (
            "OpenCode's placeholder over the screen's end",
            read(
                "opencode",
                "opencode-2.2.4-40cols-15rows/empty",
                &|_screen| {},
            ),
        ),
        (
            "an empty box over the screen's end",
            read("opencode", opencode, &|screen| {
                screen["rows"][8] = serde_json::json!({ "cells": "  ┃" });
                screen["rows"][9] = serde_json::json!({ "cells": "  ┃" });
                screen["cursor"] = serde_json::json!({ "x": 5, "y": 9 });
            }),
        ),
        (
            "the cursor a row up in OpenCode's box",
            read("opencode", opencode, &|screen| {
                screen["cursor"] = serde_json::json!({ "x": 5, "y": 8 });
            }),
        ),
        (
            "the cursor within its row of OpenCode's box",
            read("opencode", opencode, &|screen| {
                screen["cursor"] = serde_json::json!({ "x": 6, "y": 9 });
            }),
        ),
        (
            "another line than Codex's model line, going on behind its mark",
            read("codex", "codex-0.170.0-20cols/typed", &|screen| {
                screen["rows"][3] = serde_json::json!({ "cells": "  esc to back · …and" });
            }),
        ),
        (
            "Codex's input over another line",
            read("codex", "codex-0.170.0-20cols/empty", &|screen| {
                screen["rows"][3] = serde_json::json!({ "cells": "  enter · esc to ba…" });
            }),
        ),
        (
            "a message of Codex's history over its input, the cursor in it",
            read("codex", codex, &|screen| {
                screen["rows"][5] = serde_json::json!({ "cells": "" });
                screen["rows"][6] = serde_json::json!({ "cells": "› check 4", "bold": [[0, 1]] });
                screen["cursor"] = serde_json::json!({ "x": 9, "y": 4 });
            }),
        ),
        (
            "a prompt row of Codex's last on the screen, under the cursor",
            read("codex", codex, &|screen| {
                screen["rows"][7] = serde_json::json!({ "cells": "› next", "bold": [[0, 1]] });
            }),
        ),
        (
            "the cursor a row up in Codex's input",
            read("codex", codex, &|screen| {
                screen["cursor"] = serde_json::json!({ "x": 9, "y": 5 });
            }),
        ),
        (
            "the cursor within its row of Codex's input",
            read("codex", codex, &|screen| {
                screen["cursor"] = serde_json::json!({ "x": 5, "y": 6 });
            }),
        ),
        (
            "the cursor under Codex's input",
            read("codex", codex, &|screen| {
                screen["cursor"] = serde_json::json!({ "x": 0, "y": 7 });
            }),
        ),
        (
            "a line right under Codex's input",
            read("codex", codex, &|screen| {
                screen["rows"][7] = serde_json::json!({ "cells": "  /model  choose what model" });
            }),
        ),
        (
            "a line under Codex's input, above its status",
            read("codex", "codex-0.170.0-6rows/pasted-3-lines", &|screen| {
                screen["rows"][4] = serde_json::json!({ "cells": "  enter insert · esc close" });
            }),
        ),
        (
            "no prompt row over Codex's input",
            read("codex", codex, &|screen| {
                screen["rows"][1] = serde_json::json!({ "cells": "  Message m2" });
            }),
        ),
        (
            "Codex's cursor hidden",
            read("codex", codex, &|screen| {
                screen["cursor_hidden"] = serde_json::json!(true);
            }),
        ),
        (
            "Muse's frame without its lower rule",
            read("muse", "muse-1.4.25-10rows/pasted-5-lines", &|screen| {
                screen["rows"][8] = serde_json::json!({ "cells": "" });
            }),
        ),
        (
            "the cursor a row up in Muse's frame",
            read("muse", "muse-1.4.25-10rows/pasted-5-lines", &|screen| {
                screen["cursor"] = serde_json::json!({ "x": 9, "y": 6 });
            }),
        ),
        (
            "the cursor within its row of Muse's frame",
            read("muse", "muse-1.4.25-10rows/pasted-5-lines", &|screen| {
                screen["cursor"] = serde_json::json!({ "x": 4, "y": 7 });
            }),
        ),
        (
            "blank rows in Muse's frame",
            read("muse", "muse-1.4.25-10rows/pasted-5-lines", &|screen| {
                for y in 1..8 {
                    screen["rows"][y] = serde_json::json!({ "cells": "" });
                }
                screen["cursor"] = serde_json::json!({ "x": 2, "y": 7 });
            }),
        ),
        (
            "Muse's frame under another line",
            read("muse", "muse-1.4.25-10rows/pasted-5-lines", &|screen| {
                screen["rows"][0] =
                    serde_json::json!({ "cells": "── Voice input (Alt+V to start)" });
            }),
        ),
    ] {
        assert_eq!(read.state, InputState::Unknown, "{what}: {}", read.evidence);
    }
    let permission = read("opencode", opencode, &|screen| {
        screen["rows"][7] = serde_json::json!({ "cells": "  ┃  △ Permission required" });
    });
    let trust = read("muse", "muse-1.4.25-15rows/pasted-13-rows", &|screen| {
        screen["rows"][0] = serde_json::json!({ "cells": "⟩ 1  Yes, I trust this folder" });
        screen["rows"][1] = serde_json::json!({ "cells": "  2  No, exit" });
        screen["rows"][2] = serde_json::json!({ "cells": "─".repeat(60) });
    });
    for asked in [permission, trust] {
        assert_eq!(asked.state, InputState::Interaction, "{}", asked.evidence);
    }
}

#[test]
fn a_painted_unicode_tail_can_finish_a_draft_cut_at_the_top() {
    let rule = find("codex").unwrap().unwrap();
    let screen = screen_of("codex", "codex-0.170.0/draft-24-lines-default-effort");
    let mut reading = read_box(&rule.input, &view_of(&screen));
    assert_eq!(
        reading.draft_hidden(),
        Some(HiddenRows { above: 1, below: 0 })
    );
    let visible = reading.draft.as_deref().unwrap();
    let text = format!("hidden header\n{visible}\u{a0}");
    let repeated = format!("{visible}\n{visible}\u{a0}");

    reading.paste_drawing = Some(PasteDrawing::default());
    assert!(
        !shows_paste_end(&reading, &text),
        "the visible last glyph precedes its tail"
    );
    reading.paste_drawing = Some(PasteDrawing {
        final_spaces: 1,
        final_line_breaks: 0,
    });
    assert!(
        shows_paste_end(&reading, &text),
        "the painted tail follows the unique visible end"
    );
    assert!(
        !shows_paste_end(&reading, &repeated),
        "the visible end also matches an earlier prefix"
    );

    reading.info.hidden = Some(HiddenRows { above: 1, below: 1 });
    assert!(
        !shows_paste_end(&reading, &text),
        "rows below are still hidden"
    );
}

/// An unknown input says why: the CLI is still drawing or getting ready, no cursor places the
/// input, its only text may be a hint or a draft, or the screen shows none of the CLI's layout.
#[test]
fn an_unknown_input_says_why() {
    for (cli, label, cause) in [
        ("grok", "grok-2.0.6/starting", UnknownCause::Starting),
        ("qoder", "qoder-1.1.98/resuming-43", UnknownCause::Starting),
        ("pi", "pi-1.5.1/provisioning", UnknownCause::Starting),
        (
            "kiro-cli",
            "kiro-3.6.2/initializing",
            UnknownCause::Starting,
        ),
        ("codex", "codex-0.166.0/selection", UnknownCause::NoCursor),
        ("muse", "muse-1.4.20/at-start", UnknownCause::HintOrDraft),
        (
            "codex",
            "codex-0.166.0/transcript-search",
            UnknownCause::Layout,
        ),
        (
            "opencode",
            "opencode-2.2.4-40cols-15rows/empty",
            UnknownCause::Layout,
        ),
    ] {
        let rule = find(cli).unwrap().unwrap();
        let read = read_box(&rule.input, &view_of(&screen_of(cli, label)));
        assert_eq!(read.info.state, InputState::Unknown, "{label}: {read:?}");
        assert_eq!(
            read.unknown_cause,
            Some(cause),
            "{label}: {}",
            read.info.evidence
        );
    }
    let rule = find("codex").unwrap().unwrap();
    let mut screen = Screen::new(80, 31, 0);
    screen.feed("\x1b[27;1H› \x1b[29;1H  model · /fixture\x1b[27;3H".as_bytes());
    let mut view = screen.view();
    let read = read_box(&rule.input, &view);
    assert_eq!(read.info.state, InputState::Usable, "{read:?}");
    assert_eq!(
        read.unknown_cause, None,
        "only an unknown input has a cause"
    );
    view.synchronized_update = true;
    let read = read_box(&rule.input, &view);
    assert_eq!(
        read.unknown_cause,
        Some(UnknownCause::Redrawing),
        "{read:?}"
    );
}

/// MSG-36, MSG-37. Where Codex takes Enter as a line break, its prompt input grows a blank last
/// row with the caret at its start. The count proves that row only where the CLI printed the
/// input's rows again after the write.
#[test]
fn codex_counts_the_blank_rows_after_its_draft_through_the_caret() {
    let rule = find("codex").unwrap().unwrap();
    let layout = "\x1b[27;1H› \x1b[29;1H  model · /fixture\x1b[27;3H";
    let line_break = "\x1b[?2026h\x1b[26;1H› hello\x1b[27;1H\x1b[2K\x1b[27;3H\x1b[?2026l";
    let blank_rows = |screen: &Screen| {
        let read = read_box_for_screen(&rule.input, screen, false);
        assert_eq!(read.info.state, InputState::Draft, "{read:?}");
        assert_eq!(read.draft.as_deref(), Some("hello"));
        read.trailing_blank_rows
    };

    // The paste and then Enter each start what the reading watches, as the daemon writes them.
    let mut screen = Screen::new(80, 31, 0);
    screen.feed(layout.as_bytes());
    screen.observe_paint(true);
    screen.mark_pending_frame_earlier();
    screen.feed(b"\x1b[27;3Hhello");
    assert_eq!(blank_rows(&screen), Some(0), "the caret ends the text");
    screen.mark_pending_frame_earlier();
    screen.feed(line_break.as_bytes());
    assert_eq!(blank_rows(&screen), Some(1), "Enter added a line break");
    screen.feed(b"\x1b[27;4H");
    assert_eq!(
        blank_rows(&screen),
        None,
        "the caret is not at the row's start"
    );

    // A blank row the CLI drew before the write proves nothing.
    let mut screen = Screen::new(80, 31, 0);
    screen.feed(layout.as_bytes());
    screen.feed("\x1b[26;1H› hello\x1b[27;1H\x1b[2K".as_bytes());
    screen.observe_paint(true);
    screen.mark_pending_frame_earlier();
    screen.feed(b"\x1b[27;3H");
    assert_eq!(blank_rows(&screen), None);

    // Where Facade Framework does not watch the input's painting, nothing proves the rows.
    let mut screen = Screen::new(80, 31, 0);
    screen.feed(layout.as_bytes());
    screen.feed(b"\x1b[27;3Hhello");
    screen.feed(line_break.as_bytes());
    assert_eq!(blank_rows(&screen), None);
}

/// MSG-34. Codex 0.174.0 on Windows grows its input upward over its own padding row. Where that
/// row is a blank line of the draft, it stays as it was, and the console draws nothing of it. Built
/// from a report's account of the frames at 166 by 43, not recorded.
#[test]
fn msg_34_a_blank_row_the_console_never_redraws_does_not_hide_the_paste_end() {
    let rule = find("codex").unwrap().unwrap();
    let gray = "\x1b[48;2;57;57;57m";
    let mut screen = facade_screen::Screen::new(166, 43, 0);
    screen.feed(
        format!(
            "\x1b[39;1H{gray}\x1b[K\x1b[40;1H› \x1b[2mAsk Codex to do anything\x1b[22m\x1b[K\
             \x1b[41;1H\x1b[K\x1b[0m\x1b[42;1H  model · C:\\fixture\x1b[40;3H"
        )
        .as_bytes(),
    );
    screen.observe_paint(true);
    screen.feed(
        format!(
            "\x1b[?2026h\x1b[36;1H{gray}\x1b[K\
             \x1b[37;1H› 📨 Message m40 from Piston (a32@build-pc)\x1b[K\
             \x1b[38;1H  Delivery test A.\x1b[K\
             \x1b[40;1H  Reply with the single word ok. \x1b[K\x1b[0m\x1b[40;34H\x1b[?2026l"
        )
        .as_bytes(),
    );
    let text = "📨 Message m40 from Piston (a32@build-pc)\nDelivery test A.\n\n\
                Reply with the single word ok. ";

    let reading = read_box_for_screen(&rule.input, &screen, false);

    assert_eq!(
        reading.draft.as_deref(),
        Some(text.trim_end()),
        "{reading:?}"
    );
    assert!(reading.paste_drawing.is_some(), "{reading:?}");
    assert!(shows_paste_end(&reading, text), "{reading:?}");
}

// MSG-34: ConPTY prints only the cells a frame changes and moves over the others, blanks and
// glyphs alike. A word the paste leaves unchanged on a row it prints still shows the paste's end;
// an unchanged last word, or a row the paste never printed, does not.
#[test]
fn msg_34_a_console_redraw_can_skip_unchanged_cells_of_a_printed_row() {
    let rule = find("codex").unwrap().unwrap();
    let text = "first word\nsecond word ";
    // What the screen showed before the paste, what the paste's frame printed, and whether the
    // reading shows the paste's end.
    let cases: [(&str, &[u8], &[u8], bool); 4] = [
        (
            "every word printed",
            b"",
            b"\x1b[27;3Hfirst\x1b[27;9Hword\x1b[28;3Hsecond\x1b[28;10Hword\x1b[C",
            true,
        ),
        (
            "an unchanged word on a printed row",
            b"\x1b[27;9Hword",
            b"\x1b[27;3Hfirst\x1b[28;3Hsecond\x1b[28;10Hword\x1b[C",
            true,
        ),
        (
            "an unchanged last word",
            b"\x1b[28;10Hword",
            b"\x1b[27;3Hfirst\x1b[27;9Hword\x1b[28;3Hsecond\x1b[28;15H",
            false,
        ),
        (
            "an unchanged row",
            b"\x1b[27;3Hfirst word",
            b"\x1b[28;3Hsecond\x1b[28;10Hword\x1b[C",
            false,
        ),
    ];
    for (case, before, frame, end) in cases {
        let mut screen = facade_screen::Screen::new(80, 31, 0);
        screen.feed("\x1b[27;1H› \x1b[30;1H  model · C:\\fixture\x1b[27;3H".as_bytes());
        screen.feed(before);
        screen.observe_paint(true);
        screen.feed(b"\x1b[?2026h");
        screen.feed(frame);
        screen.feed(b"\x1b[?2026l");

        let reading = read_box_for_screen(&rule.input, &screen, false);
        assert_eq!(reading.info.state, InputState::Draft, "{case}: {reading:?}");
        assert_eq!(reading.draft.as_deref(), Some(text.trim_end()), "{case}");
        assert_eq!(shows_paste_end(&reading, text), end, "{case}: {reading:?}");
        assert!(
            !shows_paste_end(&reading, "first word\nsecond word\u{a0}"),
            "{case}: cursor movement does not print trailing whitespace",
        );
    }
}

/// MSG-34. Without paint, a complete frame shows the whole paste as the CLI's placeholders, alone or
/// among typed text, only in a draft with every row in view, as rows scrolled out could hold other
/// text, and with the caret right after the draft on its last row.
#[test]
fn msg_34_a_counted_placeholder_needs_every_row_in_view_and_the_caret_after_it() {
    let rule = &find("codex").unwrap().unwrap().paste;
    let text = "hello\nworld ";
    let reading =
        |state: InputState, draft: &str, caret: (usize, usize), hidden: Option<HiddenRows>| {
            let mut reading = facade_rules::BoxReading::new(
                facade_base::model::terminal::InputInfo {
                    state,
                    evidence: String::new(),
                    mechanism: None,
                    hidden,
                },
                Some(draft.to_string()),
            );
            reading.draft_cursor = Some(caret);
            reading
        };
    let one_row = "[Pasted Content 12 chars]";
    let two_rows = "hello\n[Pasted Content 6 chars]";
    let above = Some(HiddenRows { above: 1, below: 0 });
    let below = Some(HiddenRows { above: 0, below: 1 });
    let draft = InputState::Draft;
    let cases = [
        (
            "one placeholder",
            reading(draft, one_row, (25, 0), None),
            true,
        ),
        (
            "typed text, then a placeholder on the next row",
            reading(draft, two_rows, (24, 1), None),
            true,
        ),
        (
            "the caret on the first row",
            reading(draft, two_rows, (24, 0), None),
            false,
        ),
        (
            "a row scrolled out above",
            reading(draft, one_row, (25, 0), above),
            false,
        ),
        (
            "a row scrolled out below",
            reading(draft, one_row, (25, 0), below),
            false,
        ),
        (
            "an input that is not a draft",
            reading(InputState::Usable, one_row, (25, 0), None),
            false,
        ),
    ];
    for (case, reading, shown) in cases {
        assert_eq!(
            reading.shows_counted_placeholder(rule, text),
            shown,
            "{case}"
        );
    }
}

/// MSG-34. The rows a timed-out update drew lost their paint, so only the literal draft can show
/// the paste: its text in order, with the caret after its typed space as a byte offset in the last
/// row. The CLI may wrap a row between two words or two characters of the paste.
#[test]
fn msg_34_a_literal_paste_can_show_rows_its_cli_wrapped() {
    let rule = find("codex").unwrap().unwrap();
    let words = "first second third ";
    let han = "一二三四五六七八九十甲乙丙丁 ";
    let lines = "first\nsecond third ";
    // 78 characters fill a row after the prompt.
    let full = "abcdefghij".repeat(7) + "abcdefgh";
    let full_typed = format!("{full} ");
    // The draft's rows from row 26, the caret's row and column, the paste with its typed space, and
    // whether the reading shows that paste.
    type Case<'a> = (&'a str, &'a [&'a str], (usize, usize), &'a str, bool);
    let cases: [Case; 20] = [
        ("one row", &["first second third"], (26, 22), words, true),
        (
            "rows wrapped between words",
            &["first second", "third"],
            (27, 9),
            words,
            true,
        ),
        (
            "rows wrapped where two spaces were",
            &["first second", "third"],
            (27, 9),
            "first second  third ",
            true,
        ),
        (
            "a path wrapped inside a word",
            &["https://example.com/a-long-pa", "th/to/a-page"],
            (27, 16),
            "https://example.com/a-long-path/to/a-page ",
            true,
        ),
        (
            "Han rows wrapped between two characters",
            &["一二三四五六七八九十", "甲乙丙丁"],
            (27, 12),
            han,
            true,
        ),
        (
            "an emoji in the last row",
            &["first 📨 second"],
            (26, 19),
            "first 📨 second ",
            true,
        ),
        (
            "a line break of the text",
            &["first", "second third"],
            (27, 16),
            lines,
            true,
        ),
        (
            "a line break and a wrap",
            &["first", "second", "third"],
            (28, 9),
            lines,
            true,
        ),
        (
            "a character missing",
            &["first secnd", "third"],
            (27, 9),
            words,
            false,
        ),
        (
            "the last character missing",
            &["first second", "thir"],
            (27, 8),
            words,
            false,
        ),
        (
            "a character more",
            &["first second", "thirdd"],
            (27, 10),
            words,
            false,
        ),
        (
            "a Han character missing",
            &["一二三四五六七八九十", "甲乙丁"],
            (27, 10),
            han,
            false,
        ),
        (
            "the caret before the typed space",
            &["first second", "third"],
            (27, 8),
            words,
            false,
        ),
        (
            "the caret after a second space",
            &["first second", "third"],
            (27, 10),
            words,
            false,
        ),
        (
            "the caret on an earlier row",
            &["first second", "third"],
            (26, 16),
            words,
            false,
        ),
        (
            "the caret past a shorter earlier row, in the column the last row needs",
            &["first", "second third"],
            (26, 16),
            words,
            false,
        ),
        (
            "a line break of the text shown as a space",
            &["first second third"],
            (26, 22),
            lines,
            false,
        ),
        (
            "a line break of the text missing at a wrap",
            &["first second", "third"],
            (27, 9),
            "first\nsecond\nthird ",
            false,
        ),
        // After a full row the typed space goes past the row's end. The reader drops the blank row
        // below the draft, so a caret there, before or after a cell for the space, never matches.
        (
            "the caret at the start of the row after a full row",
            &[&full, ""],
            (27, 3),
            &full_typed,
            false,
        ),
        (
            "the caret after a space at the start of the row after a full row",
            &[&full, ""],
            (27, 4),
            &full_typed,
            false,
        ),
    ];
    for (case, rows, (row, column), text, literal) in cases {
        let mut screen = facade_screen::Screen::new(80, 31, 0);
        screen.feed("\x1b[30;1H  model · C:\\fixture".as_bytes());
        for (index, shown) in rows.iter().enumerate() {
            let prompt = if index == 0 { "› " } else { "  " };
            screen.feed(format!("\x1b[{};1H{prompt}{shown}", 26 + index).as_bytes());
        }
        // A timed-out update took the rows' paint: only the caret's move follows the paste.
        screen.observe_paint(true);
        screen.feed(format!("\x1b[{row};{column}H").as_bytes());

        let reading = read_box_for_screen(&rule.input, &screen, false);
        assert_eq!(reading.info.state, InputState::Draft, "{case}: {reading:?}");
        assert_eq!(reading.paste_drawing, None, "{case}");
        assert_eq!(
            reading.shows_literal_paste(&rule.paste, text),
            literal,
            "{case}: {reading:?}"
        );
    }
}

#[test]
fn a_unicode_paste_tail_is_counted_after_the_last_drawn_grapheme() {
    let rule = find("fake").unwrap().unwrap();
    let shows_end = |text: &str, chunks: &[&str]| {
        let mut screen = facade_screen::Screen::new(80, 24, 0);
        screen.feed("\u{276f} ".as_bytes());
        screen.observe_paint(true);
        for chunk in chunks {
            screen.feed(chunk.as_bytes());
        }
        shows_paste_end(&read_box_for_screen(&rule.input, &screen, false), text)
    };

    let final_space = "\u{a0}";
    for (text, displayed) in [
        ("done \u{200b}\u{a0}", &["done ", "done \u{200b}"][..]),
        (
            "done \u{200b} \u{2060}\u{a0}",
            &["done  ", "done \u{200b} "][..],
        ),
        (
            "done \u{200b} \u{200b}\u{a0}",
            &["done \u{200b} ", "done  \u{200b}", "done \u{200b} \u{200b}"][..],
        ),
    ] {
        for &body in displayed {
            let complete = format!("{body}{final_space}");
            assert!(!shows_end(text, &[body]), "missing NBSP after {body:?}");
            assert!(
                shows_end(text, &[&complete]),
                "complete drawing {complete:?}"
            );
            assert!(
                shows_end(text, &[body, final_space]),
                "split drawing {complete:?}"
            );
        }
    }
}

#[test]
fn a_scrolled_draft_counts_the_rows_its_cli_marks_hidden() {
    let mut scrolled = Vec::new();
    for cli in ["claude", "codex", "agy", "muse", "opencode", "pi"] {
        let rule = find(cli).unwrap().unwrap();
        for screen in recorded(cli) {
            if let Some(hidden) = read_input(&rule.input, &view_of(&screen)).hidden {
                scrolled.push((screen["label"].as_str().unwrap().to_string(), hidden));
            }
        }
    }
    // Claude Code counts its hidden rows in its frame's rules; Codex marks them without a count,
    // which reads as 1 for a marked side.
    let marked = |label: &str, above, below| (label.to_string(), HiddenRows { above, below });
    assert_eq!(
        scrolled,
        [
            marked("claude-2.1.330/draft-40-lines", 30, 0),
            marked("claude-2.1.330/draft-40-lines-cursor-middle", 14, 16),
            marked("claude-2.1.330/draft-40-lines-cursor-top", 0, 30),
            marked("codex-0.170.0/draft-24-lines-default-effort", 1, 0),
            marked(
                "codex-0.170.0/draft-24-lines-cursor-top-default-effort",
                0,
                1
            ),
            marked("codex-0.170.0-20rows/draft-24-lines-default-effort", 1, 0),
            marked(
                "codex-0.170.0-20rows/draft-24-lines-cursor-top-default-effort",
                0,
                1
            ),
            marked("codex-0.170.0/draft-24-lines-ultra-effort", 1, 0),
            marked("codex-0.170.0/draft-24-lines-cursor-top-ultra-effort", 0, 1),
            (
                "agy-1.4.12-24rows/wide-pasted".to_string(),
                HiddenRows { above: 1, below: 0 }
            ),
            (
                "pi-1.4.0-24rows/medium-pasted".to_string(),
                HiddenRows { above: 2, below: 0 }
            ),
            // Pi's status before the count of the rows above, or its spinner alone, which counts as
            // one.
            marked("pi-1.4.0-30rows/working-pasted-10-lines", 1, 0),
            marked("pi-1.4.0-30rows/working-pasted-10-rows", 1, 0),
            marked("pi-1.4.0-30rows-60cols/working-pasted-10-lines", 1, 0),
            marked("pi-1.4.0-16rows-20cols/working-pasted-6-lines", 1, 0),
            marked("pi-1.4.0-16rows-20cols/working-pasted-10-rows", 1, 0),
        ]
    );
}

#[test]
fn evidence_names_rows_but_never_the_draft() {
    for cli in ["claude", "codex", "agy", "muse", "opencode", "pi"] {
        let rule = find(cli).unwrap().unwrap();
        for screen in recorded(cli)
            .iter()
            .filter(|screen| screen["label"].as_str().unwrap().ends_with("/typed"))
        {
            let read = read_input(&rule.input, &view_of(screen));
            assert_eq!(read.state, InputState::Draft);
            // The draft, `draft probe text` or `hello there`, is typed on the cursor's row.
            let typed = screen["rows"][screen["cursor"]["y"].as_u64().unwrap() as usize]["cells"]
                .as_str()
                .unwrap();
            let draft = ["draft probe text", "hello there"]
                .into_iter()
                .find(|draft| typed.contains(draft))
                .expect("a recorded draft");
            let words: Vec<&str> = draft
                .split(' ')
                .filter(|word| *word != "text")
                .chain([draft])
                .collect();
            assert!(
                !words.iter().any(|word| read.evidence.contains(word)),
                "{}: {}",
                screen["label"],
                read.evidence
            );
            assert!(
                read.evidence.contains("row"),
                "{}: {}",
                screen["label"],
                read.evidence
            );
        }
    }
}

/// A screen no reader was recorded reading, here update prompts drawn as several CLIs draw them,
/// reads `unknown` for every rule. While the person browses Codex's transcript, Codex hides the
/// cursor and marks a message of theirs, whose later lines it draws two columns in. A numbered
/// message there is no menu of Codex's, whose menus have a hint row below them.
#[test]
fn a_numbered_message_the_person_browses_in_codex_s_transcript_reads_as_no_menu() {
    let rule = find("codex").unwrap().unwrap();
    let mut screen = recorded("codex")
        .into_iter()
        .find(|screen| screen["label"] == "codex-0.166.0/active-browsing")
        .unwrap();
    screen["rows"][1] = serde_json::json!({
        "cells": "› 1. Isolated new activity delivery.", "dim": [[0, 2]], "inverse": [[2, 36]],
    });
    screen["rows"][2] = serde_json::json!({
        "cells": "  2. Keep this follow-up exactly once.", "inverse": [[2, 38]],
    });
    let read = read_input(&rule.input, &view_of(&screen));
    assert_eq!(read.state, InputState::Unknown, "{}", read.evidence);
}

#[test]
fn an_update_prompt_no_reader_knows_reads_unknown() {
    let prompts: [&[&str]; 3] = [
        &[
            "  Update available! 2.1.316 → 2.1.320",
            "  Press Enter to update now, or Esc to skip",
            "",
        ],
        &[
            "╭──────────────────────────────────────────╮",
            "│ ✨ A new version is available: 0.167.0    │",
            "│ Update now? (y/n)                        │",
            "╰──────────────────────────────────────────╯",
            "",
        ],
        &[
            "",
            "A new version of this CLI is ready.",
            "Restart to update? [Y/n] ",
        ],
    ];
    for prompt in prompts {
        let last = prompt.len() - 1;
        let rows: Vec<Vec<VisibleCell>> = prompt
            .iter()
            .map(|line| {
                let mut cells: Vec<VisibleCell> = line
                    .chars()
                    .enumerate()
                    .map(|(column, c)| {
                        VisibleCell::new(
                            c.encode_utf8(&mut [0; 4]),
                            column,
                            false,
                            false,
                            false,
                            false,
                        )
                    })
                    .collect();
                cells.extend(
                    (line.chars().count()..80)
                        .map(|column| VisibleCell::new(" ", column, false, false, false, false)),
                );
                cells
            })
            .collect();
        let view = ScreenView {
            continues: vec![false; rows.len()],
            rows,
            cols: 80,
            cursor: (prompt[last].chars().count(), last),
            cursor_visible: true,
            synchronized_update: false,
        };
        for rule in facade_rules::rules().unwrap() {
            let read = read_input(&rule.input, &view);
            assert_eq!(
                read.state,
                InputState::Unknown,
                "{} read {prompt:?} as {}: {}",
                rule.cli,
                read.state.as_str(),
                read.evidence
            );
        }
    }
}

/// The screen a terminal shows after `output`.
fn screen_after(output: &[u8]) -> ScreenView {
    let mut screen = facade_screen::Screen::new(40, 8, 0);
    screen.feed(output);
    screen.view()
}

/// Synthetic cells from the native Oh My Pi band layout, including the colored blank gutter.
#[test]
fn oh_my_pi_reads_the_native_band_and_guards_the_full_viewport() {
    use std::fmt::Write;

    let rule = &find("omp").unwrap().unwrap().input;
    let band = |lines: &[&str], cursor: Option<(usize, usize)>| {
        let mut vt = String::from("\x1b[4;1H\x1b[38;5;75m π  Example model\x1b[39m");
        for (index, line) in lines.iter().enumerate() {
            let gutter = if index == 0 { "╰─ " } else { "   " };
            write!(
                vt,
                "\x1b[{};1H\x1b[38;5;75m{gutter}\x1b[39m{line}",
                index + 5
            )
            .unwrap();
        }
        if let Some((row, col)) = cursor {
            write!(vt, "\x1b[{row};{col}H").unwrap();
        }
        let mut screen = facade_screen::Screen::new(80, 24, 0);
        screen.feed(vt.as_bytes());
        screen.view()
    };

    let empty = read_box(rule, &band(&[""], None));
    assert_eq!(
        empty.info.state,
        InputState::Usable,
        "{}",
        empty.info.evidence
    );
    assert_eq!(empty.line.unwrap().cursor, (3, 4));

    let draft = read_box(rule, &band(&["first", "", "last"], None));
    assert_eq!(
        draft.info.state,
        InputState::Draft,
        "{}",
        draft.info.evidence
    );
    assert_eq!(draft.draft.as_deref(), Some("first\n\nlast"));

    // Oh My Pi draws what it predicts from the cursor on, in another color.
    let predicted = read_box(
        rule,
        &band(&["comm\x1b[38;5;240mands\x1b[39m"], Some((5, 8))),
    );
    assert_eq!(predicted.draft.as_deref(), Some("comm"));
    let typed = read_box(rule, &band(&["commands"], Some((5, 8))));
    assert_eq!(typed.draft.as_deref(), Some("commands"));

    let content: Vec<_> = (1..=11).map(|n| format!("line {n}")).collect();
    let lines: Vec<_> = content.iter().map(String::as_str).collect();
    let full = read_box_for_typing(rule, &band(&lines, None), true);
    assert_eq!(
        full.info.state,
        InputState::Unknown,
        "{}",
        full.info.evidence
    );
    assert!(full.draft.is_none());
    assert_eq!(
        full.paste_tail.as_deref(),
        Some(content.join("\n").as_str())
    );
    let before_end = read_box_for_typing(rule, &band(&lines, Some((15, 5))), true);
    assert!(before_end.paste_tail.is_none());
}

/// Oh My Pi 19.1.1's other composer layouts, from the rows the QA composer case set (d36df12e2)
/// recorded at 80 columns: each with its empty input, where the thinking hint ends 1 (Box, Field),
/// 2 (Rail) or 0 columns before the input's end, and with a draft. The styles and the cursor are
/// synthetic: a colored `π`, a colored key and a dim label, the cursor where the input starts or
/// after the draft. Two-row Box and Field drafts follow the reader's layouts. The Box rows start
/// with the rule's prompt, so a change of that prompt alone fails here.
#[test]
fn oh_my_pi_reads_its_composer_layouts() {
    let rule = &find("omp").unwrap().unwrap().input;
    let rule_row = "─".repeat(80);
    let top = format!("╭── π > Local QA Model {}╮", "─".repeat(56));
    let footer = "\x1b[38;5;75mπ\x1b[39m · Local QA Model · ◫ 26.2%/33K ⟲";
    let hint = "\x1b[38;5;75m⇧⇥\x1b[39m \x1b[2mto change thinking effort\x1b[22m";
    let read = |rows: &[&str], cursor: (usize, usize)| {
        let mut screen = Screen::new(80, 24, 0);
        let first = 25 - rows.len();
        for (index, row) in rows.iter().enumerate() {
            screen.feed(format!("\x1b[{};1H{row}", first + index).as_bytes());
        }
        screen.feed(format!("\x1b[{};{}H", cursor.1, cursor.0).as_bytes());
        read_box(rule, &screen.view())
    };
    // Each layout's rows over the screen's end, with the input's first cell's column and row
    // counted from 1, for its empty input and its draft.
    let field_row = |text: &str| format!("▐ {text:<77}▌");
    let layouts = [
        (
            "Box",
            vec![top.clone(), format!("╰─\x1b[24;50H{hint}\x1b[24;79H─╯")],
            vec![top.clone(), format!("╰─ {:<75}─╯", "QA_HELD_BOX")],
            (4, 24),
            "QA_HELD_BOX",
        ),
        (
            "Field",
            vec![
                format!("▐\x1b[22;51H{hint}\x1b[22;80H▌"),
                String::new(),
                format!(" {footer}"),
            ],
            vec![
                field_row("QA_HELD_FIELD"),
                String::new(),
                format!(" {footer}"),
            ],
            (3, 22),
            "QA_HELD_FIELD",
        ),
        (
            "Rail",
            vec![
                format!("▎\x1b[22;51H{hint}"),
                String::new(),
                format!(" {footer}"),
            ],
            vec!["▎ QA_HELD_RAIL".into(), String::new(), format!(" {footer}")],
            (3, 22),
            "QA_HELD_RAIL",
        ),
        (
            "Rule",
            vec![
                rule_row.clone(),
                format!("❯\x1b[22;53H{hint}"),
                String::new(),
                format!(" {footer}"),
            ],
            vec![
                rule_row.clone(),
                "❯ QA_HELD_RULE".into(),
                String::new(),
                format!(" {footer}"),
            ],
            (3, 22),
            "QA_HELD_RULE",
        ),
        (
            "Claude",
            vec![
                rule_row.clone(),
                format!("❯\x1b[22;53H{hint}"),
                rule_row.clone(),
                format!(" {footer}"),
            ],
            vec![
                rule_row.clone(),
                "❯ QA_HELD_CLAUDE".into(),
                rule_row.clone(),
                format!(" {footer}"),
            ],
            (3, 22),
            "QA_HELD_CLAUDE",
        ),
        (
            "Borderless",
            vec![format!("❯\x1b[23;53H{hint}"), format!(" {footer}")],
            vec!["❯ QA_HELD_BORDERLESS".into(), format!(" {footer}")],
            (3, 23),
            "QA_HELD_BORDERLESS",
        ),
    ];
    for (layout, empty, drafted, (column, row), text) in &layouts {
        let empty: Vec<&str> = empty.iter().map(String::as_str).collect();
        let reading = read(&empty, (*column, *row));
        assert_eq!(
            reading.info.state,
            InputState::Usable,
            "{layout}: {}",
            reading.info.evidence
        );
        let drafted: Vec<&str> = drafted.iter().map(String::as_str).collect();
        let reading = read(&drafted, (column + text.len(), *row));
        assert_eq!(
            reading.info.state,
            InputState::Draft,
            "{layout}: {}",
            reading.info.evidence
        );
        assert_eq!(reading.draft.as_deref(), Some(*text), "{layout}");
    }

    let two_rows = [
        (
            vec![
                top.clone(),
                format!("│  {:<76}│", "first"),
                format!("╰─ {:<75}─╯", "last"),
            ],
            (8, 24),
        ),
        (
            vec![
                field_row("first"),
                field_row("last"),
                String::new(),
                format!(" {footer}"),
            ],
            (7, 22),
        ),
    ];
    for (rows, cursor) in &two_rows {
        let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
        let reading = read(&rows, *cursor);
        assert_eq!(
            reading.info.state,
            InputState::Draft,
            "{}",
            reading.info.evidence
        );
        assert_eq!(reading.draft.as_deref(), Some("first\nlast"));
    }
}

#[test]
fn menus_match_logical_lines_after_terminal_wrapping() {
    let claude = find("claude").unwrap().unwrap();
    let codex = find("codex").unwrap().unwrap();
    let first_row = format!(" ❯ {}", "a".repeat(37));
    let menu = format!("\x1b[?25l{first_row}continued choice\r\n   Another choice\r\n");
    let view = screen_after(menu.as_bytes());
    assert!(view.continues[1]);
    let read = read_input(&claude.input, &view);
    assert_eq!(read.state, InputState::Interaction, "{}", read.evidence);
    let read = read_input(&codex.input, &view);
    assert_eq!(read.state, InputState::Unknown, "{}", read.evidence);

    let line = format!("\x1b[?25l{first_row}   Only a continuation\r\n");
    let view = screen_after(line.as_bytes());
    assert!(view.continues[1]);
    let read = read_input(&claude.input, &view);
    assert_eq!(read.state, InputState::Unknown, "{}", read.evidence);
}

#[test]
fn claude_queue_notice_leaves_the_input_usable() {
    let claude = &find("claude").unwrap().unwrap().input;
    let frames: serde_json::Value =
        serde_json::from_str(include_str!("input/claude-queued-2.1.332.json")).unwrap();
    let border = "─".repeat(120);
    let empty = format!("\x1b[26;1H{border}\r\n❯\u{a0}\r\n{border}\x1b[27;3H");
    let replay = |queued: &str| {
        let mut screen = facade_screen::Screen::new(120, 30, 0);
        screen.feed(empty.as_bytes());
        screen.feed(frames["draft"].as_str().unwrap().as_bytes());
        let draft = read_box(claude, &screen.view());
        assert_eq!(
            draft.info.state,
            InputState::Draft,
            "{}",
            draft.info.evidence
        );
        screen.feed(queued.as_bytes());
        screen.view()
    };

    // Claude Code 2.1.332, a68's busy 5-to-1 run at 1905bd55, records 18 and 19.
    let queued = frames["queued"].as_str().unwrap();
    let typed = queued.replace("\x1b[27m\x1b[2mress", "\x1b[27mress");
    assert_ne!(typed, queued, "remove dim from the input text");
    let read = read_box(claude, &replay(&typed));
    assert_eq!(read.info.state, InputState::Draft, "{}", read.info.evidence);
    assert_eq!(
        read.draft.as_deref(),
        Some("Press up to edit queued messages")
    );

    let other = queued.replace("\x1b[27Gmessages", "\x1b[27Gmessages!");
    let read = read_box(claude, &replay(&other));
    assert_eq!(read.info.state, InputState::Draft, "{}", read.info.evidence);
    assert_eq!(
        read.draft.as_deref(),
        Some("Press up to edit queued messages!")
    );

    let view = replay(queued);
    for untouched in [false, true] {
        let read = read_box_for_typing(claude, &view, untouched);
        assert_eq!(
            read.info.state,
            InputState::Usable,
            "{}",
            read.info.evidence
        );
        assert!(read.draft.is_none());
        assert!(!read.unsure);
    }
}

#[test]
fn claude_plain_hint_and_same_text_draft_need_the_probe() {
    let claude = &find("claude").unwrap().unwrap().input;
    let text = r#"Try "fix typecheck errors""#;
    let border = "─".repeat(40);
    let frame = |text: &str, column: usize| {
        let output = format!("{border}\r\n❯\u{a0}{text}\r\n{border}\x1b[2;{column}H");
        screen_after(output.as_bytes())
    };
    let read = |text: &str, column: usize| read_box_for_typing(claude, &frame(text, column), true);

    // Claude Code 2.1.332 under NO_COLOR. Cursor moves leave the gaps between words.
    let view = frame("Try\x1b[7G\"fix\x1b[12Gtypecheck\x1b[22Gerrors\"", 3);
    let initial = read_box_for_typing(claude, &view, true);
    let before = initial.line.as_ref().expect("the first row of the frame");

    let hint_after_space = read(" ", 4);
    assert!(space_taken(before, &hint_after_space));
    assert_eq!(verdict_of(before, &hint_after_space), ProbeVerdict::Hint);

    let draft_after_space = read(&format!(" {text}"), 4);
    assert!(space_taken(before, &draft_after_space));
    let verdict = verdict_of(before, &draft_after_space);
    assert_eq!(verdict, ProbeVerdict::Draft);
    assert!(!restored(verdict, before, &read("", 3)));
    assert!(restored(verdict, before, &read(text, 3)));

    assert!(initial.unsure, "{}", initial.info.evidence);
    assert!(!initial.is_unread(), "it read a row");
    assert_eq!(initial.info.state, InputState::Unknown);

    let ordinary = read_box(claude, &frame(text, 3));
    assert_eq!(ordinary.info.state, InputState::Draft);
    assert_eq!(ordinary.draft.as_deref(), Some(text));
    assert!(!ordinary.unsure);
}

#[test]
fn a_dim_claude_startup_hint_is_usable_and_a_plain_muse_draft_is_held() {
    let border = "─".repeat(40);
    let claude = &find("claude").unwrap().unwrap().input;
    // Claude Code 2.1.331 with color enabled, with the cursor before its dim hint.
    let frame = format!(
        "{border}\r\n\x1b[39m❯\u{a0}\x1b[2mTry \"fix lint errors\"\r\n\x1b[22m{border}\x1b[2;3H"
    );
    let read = read_box_for_typing(claude, &screen_after(frame.as_bytes()), true);
    assert_eq!(
        read.info.state,
        InputState::Usable,
        "{}",
        read.info.evidence
    );
    assert!(!read.unsure);

    let muse = &find("muse").unwrap().unwrap().input;
    let text = r#"Try "fix typecheck errors""#;
    let frame = format!("{border}\r\n❯ {text}\r\n{border}\x1b[2;3H");
    let read = read_box_for_typing(muse, &screen_after(frame.as_bytes()), true);
    assert_eq!(read.info.state, InputState::Draft, "{}", read.info.evidence);
    assert_eq!(read.draft.as_deref(), Some(text));
    assert!(!read.unsure);
}

#[test]
fn a_hidden_terminal_cursor_reads_unknown_unless_the_cli_draws_its_own_there() {
    let muse = &find("muse").unwrap().unwrap().input;
    let typed = recorded("muse")
        .into_iter()
        .find(|screen| screen["label"] == "muse-1.4.14/typed")
        .unwrap();
    let mut view = view_of(&typed);
    assert_eq!(read_input(muse, &view).state, InputState::Draft);
    view.cursor_visible = false;
    let read = read_input(muse, &view);
    assert_eq!(read.state, InputState::Unknown, "{}", read.evidence);
    assert!(read.evidence.contains("hidden"), "{}", read.evidence);
    let (x, y) = view.cursor;
    view.rows[y]
        .iter_mut()
        .find(|cell| cell.column == x)
        .unwrap()
        .inverse = true;
    assert_eq!(
        read_input(muse, &view).state,
        InputState::Draft,
        "a cursor the CLI draws itself counts"
    );
}

#[test]
fn an_open_synchronized_update_reads_unknown() {
    let fake = &find("fake").unwrap().unwrap().input;
    let whole = read_box(fake, &screen_after("────\r\n❯ \r\n────".as_bytes()));
    assert_eq!(whole.info.state, InputState::Usable);
    assert!(!whole.is_unread());
    let half = read_box(
        fake,
        &screen_after("────\r\n❯ \r\n────\x1b[?2026h\x1b[2;3Hhalf".as_bytes()),
    );
    assert_eq!(half.info.state, InputState::Unknown);
    assert!(
        half.info.evidence.contains("synchronized screen update"),
        "{}",
        half.info.evidence
    );
    assert!(half.is_unread());
}

#[test]
fn the_fake_cli_s_prompt_row_reads_empty_or_a_draft() {
    let fake = &find("fake").unwrap().unwrap().input;
    let read = read_input(
        fake,
        &screen_after("❯ old line\r\n────\r\n❯ \r\n────".as_bytes()),
    );
    assert_eq!(
        (read.state, read.evidence.as_str()),
        (InputState::Usable, "the prompt at row 3 is empty"),
        "the last prompt row counts"
    );
    let read = read_input(fake, &screen_after("────\r\n❯ hello\r\n────".as_bytes()));
    assert_eq!(
        (read.state, read.evidence.as_str()),
        (InputState::Draft, "the prompt at row 2 contains text")
    );
    assert_eq!(
        read_input(fake, &screen_after(b"no prompt here")).state,
        InputState::Unknown
    );
}

/// A draft reads as its rows draw it: typed text, a short paste row by row, or the placeholder its
/// CLI draws for a long paste, which the message of that size takes as its own draft. The rows that
/// mark a draft scrolled are left out.
#[test]
fn a_draft_reads_as_its_rows_draw_it_and_a_long_paste_as_its_placeholder() {
    let draft = |cli: &str, label: &str| {
        let rule = find(cli).unwrap().unwrap();
        let screen = recorded(cli)
            .into_iter()
            .find(|screen| screen["label"] == label)
            .unwrap();
        let (info, draft) = read_draft(&rule.input, &view_of(&screen));
        assert_eq!(info.state, InputState::Draft, "{label}");
        draft.unwrap_or_else(|| panic!("{label} has no draft text"))
    };
    let pasted = "first pasted line\nsecond pasted line\nthird pasted line";
    for (cli, version) in [
        ("claude", "2.1.312"),
        ("codex", "0.165.0"),
        ("agy", "1.4.12"),
        ("muse", "1.4.14"),
        ("pi", "1.4.0"),
    ] {
        assert_eq!(
            draft(cli, &format!("{cli}-{version}/typed")),
            "draft probe text"
        );
        assert_eq!(
            draft(cli, &format!("{cli}-{version}/pasted")),
            pasted,
            "{cli}"
        );
    }
    assert_eq!(
        draft("opencode", "opencode-2.1.4/typed"),
        "draft probe text"
    );
    for label in [
        "codex-0.170.0/narrow-wrapped-working-draft",
        "codex-0.170.0/narrow-wrapped-warning-draft",
    ] {
        assert_eq!(
            draft("codex", label),
            "📨 Message m4 from example-helper (a2@testbox) · in reply to m2\nExample reply body"
        );
    }
    assert_eq!(
        draft(
            "codex",
            "codex-0.172.0/42x18-idle-shell-paste-with-wrapped-footer"
        ),
        "📨 Message m1 from command line\nNARROW42SEND. Reply with the single\nword OK."
    );
    let lines = |count: usize| {
        (1..=count)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let paste = |cli: &str| &find(cli).unwrap().unwrap().paste;
    for (cli, label, text) in [
        ("claude", "claude-2.1.312/long-pasted", lines(33)),
        ("codex", "codex-0.165.0/long-pasted", "x".repeat(3886)),
        ("agy", "agy-1.4.12/long-pasted", lines(33)),
        ("muse", "muse-1.4.14/long-pasted", "x".repeat(3886)),
        ("opencode", "opencode-2.1.4/pasted", lines(3)),
        ("pi", "pi-1.4.0/long-pasted", lines(33)),
        ("pi", "pi-1.4.0-24rows/wide-pasted", "y".repeat(1284)),
    ] {
        assert!(
            is_own_draft(paste(cli), &draft(cli, label), &text, None),
            "{label}"
        );
    }
    assert!(
        !is_own_draft(
            paste("claude"),
            &draft("claude", "claude-2.1.312/long-pasted"),
            &lines(32),
            None
        ),
        "a paste of another size"
    );
    for (cli, label) in [
        ("agy", "agy-1.4.12-24rows/wide-pasted"),
        ("pi", "pi-1.4.0-24rows/medium-pasted"),
    ] {
        let scrolled = draft(cli, label);
        assert!(
            !scrolled.contains('↑') && !scrolled.contains("more line"),
            "{label}: {scrolled}"
        );
    }
    // Codex's marks in the last column and Claude Code's in its frame's rules are no draft text.
    for (cli, label) in [
        ("claude", "claude-2.1.330/draft-40-lines-cursor-middle"),
        ("codex", "codex-0.170.0/draft-24-lines-default-effort"),
        (
            "codex",
            "codex-0.170.0/draft-24-lines-cursor-top-ultra-effort",
        ),
    ] {
        let scrolled = draft(cli, label);
        assert!(
            scrolled.starts_with("draft line")
                && !scrolled.contains(['↑', '↓'])
                && !scrolled.contains(" more"),
            "{label}: {scrolled}"
        );
    }
    let fake = &find("fake").unwrap().unwrap().input;
    assert_eq!(
        read_draft(
            fake,
            &screen_after("────\r\n❯ hello there\r\n────".as_bytes())
        )
        .1
        .as_deref(),
        Some("hello there")
    );
    assert_eq!(
        read_draft(fake, &screen_after("────\r\n❯ \r\n────".as_bytes())).1,
        None,
        "an empty input has no draft"
    );
}

/// The paste the screen `label` of `cli` recorded, and the draft its rule reads there, or why it
/// reads none.
fn recorded_paste(cli: &str, label: &str) -> (String, Result<String, String>) {
    let rule = find(cli).unwrap().unwrap();
    let screen = screen_of(cli, label);
    let text = screen["paste"].as_str().unwrap().to_string();
    let (info, draft) = read_draft(&rule.input, &view_of(&screen));
    let draft = match draft {
        Some(draft) if info.state == InputState::Draft => Ok(draft),
        _ => Err(format!("{} ({})", info.state.as_str(), info.evidence)),
    };
    (text, draft)
}

/// The installed CLIs draw a paste as a placeholder Facade Framework takes for the draft of that message:
/// Claude Code's `[Pasted text #N]` for one line of over 800 characters, Antigravity's `[Pasted
/// text #N M chars]` once a line passes about 1000 characters, and OpenCode's `[Pasted ~N lines]`,
/// which counts the lines of the message trimmed, at 40 columns as at 120.
#[test]
fn the_installed_clis_placeholders_are_the_drafts_of_their_pastes() {
    let mut wrong = Vec::new();
    for (cli, label) in [
        ("claude", "claude-2.1.330/one-line-paste-1222-chars"),
        ("agy", "agy-1.5.14/one-line-paste-1100-chars"),
        ("agy", "agy-1.5.14/one-line-paste-1222-chars"),
        ("agy", "agy-1.5.14/one-line-paste-6110-chars"),
        ("agy", "agy-1.5.14/paste-3-lines-one-long"),
        ("opencode", "opencode-2.2.4/pasted-3-lines-final-break"),
        ("opencode", "opencode-2.2.4/pasted-5-lines-final-break"),
        ("opencode", "opencode-2.2.4-40cols/pasted-3-lines"),
        (
            "opencode",
            "opencode-2.2.4-40cols/pasted-3-lines-final-break",
        ),
        (
            "opencode",
            "opencode-2.2.4-40cols/pasted-5-lines-final-break",
        ),
    ] {
        let paste = &find(cli).unwrap().unwrap().paste;
        match recorded_paste(cli, label) {
            (text, Ok(draft)) if is_own_draft(paste, &draft, &text, None) => {}
            (_, Ok(draft)) => wrong.push(format!("{label}: {draft:?} is not its paste's draft")),
            (_, Err(read)) => wrong.push(format!("{label}: reads {read}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A placeholder stands for no other message: Claude Code's uncounted one for no message with a
/// line break, Antigravity's for no message of another length.
#[test]
fn a_placeholder_is_no_other_message_s_draft() {
    let (text, draft) = recorded_paste("claude", "claude-2.1.330/one-line-paste-1222-chars");
    let draft = draft.unwrap();
    let broken = format!("{}\n{}", &text[..600], &text[600..]);
    assert!(!is_own_draft(
        &find("claude").unwrap().unwrap().paste,
        &draft,
        &broken,
        None
    ));
    let (text, draft) = recorded_paste("agy", "agy-1.5.14/one-line-paste-1100-chars");
    let draft = draft.unwrap();
    assert!(!is_own_draft(
        &find("agy").unwrap().unwrap().paste,
        &draft,
        &text[..1099],
        None
    ));
}

/// Reads the model menu screens of `cli` recorded on macOS on 2026-11-29, from the agent's screen
/// log, in `tests/input/<cli>-model-filter.json`: the menu as it opened, then with a typed "g" in
/// its filter, and the input after the menu closed. Every screen but the closed one is the menu.
fn reads_its_model_menu_with_a_filter(cli: &str) {
    let input = &find(cli).unwrap().unwrap().input;
    for screen in recorded::screens("input", &format!("{cli}-model-filter")) {
        let label = screen["label"].as_str().unwrap();
        let read = read_input(input, &view_of(&screen));
        let menu = read.state == InputState::Interaction;
        assert_eq!(
            menu,
            !label.ends_with("/closed"),
            "{label}: {}",
            read.evidence
        );
    }
}

/// Pi marks the current model with ✓ after the arrow; a filtered selection has a blank there.
#[test]
fn pi_reads_its_model_menu_while_the_filter_holds_text() {
    reads_its_model_menu_with_a_filter("pi");
}

/// Devin shows the filter text on its search row and adds the cursor keys to its footer.
#[test]
fn devin_reads_its_model_menu_while_the_filter_holds_text() {
    reads_its_model_menu_with_a_filter("devin");
}

/// Copilot wraps its footer of keys at a different word as its status and filter change.
#[test]
fn copilot_reads_its_model_menu_while_the_filter_holds_text() {
    reads_its_model_menu_with_a_filter("copilot");
}

/// Oh My Pi moves to its models pane once the filter holds text, with that pane's footer.
#[test]
fn oh_my_pi_reads_its_model_menu_while_the_filter_holds_text() {
    reads_its_model_menu_with_a_filter("omp");
}

/// Kiro 3.6.2 on a loaded machine, recorded on 2026-11-30: a message came in during a turn and
/// the probe read the working hint on row 23. The turn's output then pushed the input down to row
/// 29, its seconds counting on, and the space showed there. Each redraw before the echo draws the
/// input or a hint the rule knows, so the probe follows it and finds its space and its hint again
/// on the new row. A person's text drawn there instead is not followed.
#[test]
fn kiro_probe_follows_its_input_down_to_its_space() {
    let rule = find("kiro-cli").unwrap().unwrap();
    let log = include_bytes!("input/kiro-3.6.2-probe-moves-down.log");
    let mut screen = Screen::new(120, 30, 0);
    let mut readings = Vec::new();
    for output in screen_log_outputs(log) {
        screen.feed(output);
        readings.push(read_box_for_typing(&rule.input, &screen.view(), true));
    }
    let at = readings
        .iter()
        .position(|reading| {
            reading.unsure && reading.line.as_ref().is_some_and(|line| line.row == 22)
        })
        .expect("the probe reads the working hint on row 23");
    let before = readings[at].line.clone().unwrap();
    assert_eq!((before.cells.len(), before.cursor), (55, (2, 22)));
    let mut shown = before.clone();
    let mut echo = None;
    for reading in readings[at + 1..]
        .iter()
        .filter(|reading| reading.line.is_some())
    {
        if space_taken(&shown, reading) {
            echo = Some(reading.clone());
            break;
        }
        shown = moved_input(&rule.input, &shown, reading)
            .unwrap_or_else(|| panic!("each redraw draws the input or its hint: {reading:?}"));
    }
    assert_eq!(shown.row, 28, "the input moved down");
    let echo = echo.expect("the space shows on the input's new row");
    assert!(
        !space_taken(&before, &echo),
        "not on the row the probe began"
    );
    assert_eq!(verdict_of(&shown, &echo), ProbeVerdict::Hint);

    let mut drawn = |text: &str| {
        let row = format!(
            "\x1b[?2026h\r\x1b[2K\x1b[0m\x1b[39m› \x1b[39m\x1b[7m \x1b[0m\x1b[39m{text}\x1b[0m\x1b[?2026l"
        );
        screen.feed(row.as_bytes());
        read_box_for_typing(&rule.input, &screen.view(), true)
    };
    // Kiro draws its hint again once Backspace takes the space.
    let hint = drawn("Kiro is working · 5s · Type to steer · Ctrl+S to queue");
    assert!(restored(ProbeVerdict::Hint, &shown, &hint), "{hint:?}");
    // A person's text in the moved input is a draft, no hint the rule knows.
    let typed = drawn("hello there");
    assert_eq!(typed.info.state, InputState::Draft, "{typed:?}");
    assert_eq!(typed.line.as_ref().unwrap().row, 28);
    assert_eq!(moved_input(&rule.input, &before, &typed), None);
}

/// Pi 1.5.1 counts an emoji with a skin tone, emoji joined by zero width joiners, and a one-column
/// emoji character turned into a color emoji by U+FE0F as two columns each, then hides the
/// terminal cursor and draws its own caret after the text. The screen measures them the same way,
/// so the message Facade typed reads as its own draft, caret at its end. Before, the caret sat off
/// the terminal cursor and the box read as unknown: the message stayed unsent in the box and every
/// later delivery failed. The second recording is the first with 🧪 replaced by ❤️.
#[test]
fn pi_reads_its_draft_after_joined_emoji() {
    let pi = find("pi").unwrap().unwrap();
    for (log, emoji) in [
        ("pi-1.5.1-emoji-cursor.log", "🧪"),
        ("pi-1.5.1-emoji-heart.log", "❤\u{fe0f}"),
    ] {
        let message = format!(
            "📨 Message m66 from command line\n\
             EMOJI-T 👋🏽 👨\u{200d}👩\u{200d}👧 🇨🇳 {emoji} é ñ 中 （这条不用回复，不要做任何事）"
        );
        let mut drafts = 0;
        replay_screen_log(log, (120, 30), |view| {
            if view.synchronized_update || !screen_text(view).contains("EMOJI-T") {
                return;
            }
            let reading = read_box_for_typing(&pi.input, view, false);
            assert_eq!(
                reading.info.state,
                InputState::Draft,
                "{log}: {}",
                reading.info.evidence
            );
            let draft = reading.draft.as_deref().unwrap();
            assert!(
                is_own_draft(&pi.paste, draft, &message, reading.draft_hidden()),
                "{log}: {draft:?}"
            );
            assert!(
                view.cursor.0 < 120
                    && view.rows[view.cursor.1]
                        .iter()
                        .any(|cell| cell.inverse && cell.column == view.cursor.0),
                "{log}"
            );
            drafts += 1;
        });
        assert!(drafts > 0, "{log}");
    }
}

fn grok_screen(label: &str) -> ScreenView {
    view_of(&screen_of("grok", &format!("grok-2.0.6/{label}")))
}

/// Grok Build 2.0.6 at 120x40 on macOS: its rounded input box empty, with a draft, a paste's
/// placeholder or a scrolled long paste; while it starts its session, works, asks to trust the
/// folder or to allow a tool, and with its model menu open over a draft.
#[test]
fn grok_screens_read_as_recorded() {
    reads_as_recorded("grok");
}

/// MSG-48, MSG-51. Grok Build 2.0.13 replaces its composer with this AskQuestion form.
/// The captured text is neutralized; matching needs both its choices and its submit hint.
#[test]
fn grok_question_form_waits_for_an_answer() {
    let rule = &find("grok").unwrap().unwrap().input;
    let captured: serde_json::Value =
        serde_json::from_str(include_str!("input/grok-2.0.13-question.json")).unwrap();
    let form = view_of(&captured);
    let reading = read_box(rule, &form);
    assert_eq!(reading.info.state, InputState::Interaction);
    assert_eq!(reading.wait_kind, Some(WaitKind::Question));

    for missing in ["choices", "submit hint"] {
        let mut partial = captured.clone();
        for row in partial["rows"].as_array_mut().unwrap() {
            let text = row["cells"].as_str().unwrap();
            if missing == "choices" && text.contains("(○)")
                || missing == "submit hint" && text.contains("Enter:submit")
            {
                row["cells"] = "".into();
            }
        }
        let reading = read_box(rule, &view_of(&partial));
        assert_eq!(reading.info.state, InputState::Unknown, "missing {missing}");
        assert_eq!(reading.wait_kind, None, "missing {missing}");
    }

    let empty = grok_screen("empty-after-erase");
    let mut quoted = empty.clone();
    let quoted_rows: Vec<_> = form
        .rows
        .iter()
        .filter(|row| {
            row.iter()
                .map(|cell| cell.text())
                .collect::<String>()
                .starts_with("  ┃")
        })
        .cloned()
        .collect();
    for (target, row) in quoted.rows.iter_mut().skip(10).zip(quoted_rows) {
        *target = row;
    }
    for (label, view) in [
        ("empty composer", empty),
        ("quoted form above composer", quoted),
    ] {
        let reading = read_box(rule, &view);
        assert_eq!(reading.info.state, InputState::Usable, "{label}");
        assert_eq!(reading.wait_kind, None, "{label}");
    }
}

/// MSG-51. Grok Build 1.0.104, the stable build, draws its AskQuestion form with a light line `│`
/// on its left, where 2.0.13 draws a heavy `┃`, and 40 columns wide it leaves `· y copy` out of
/// the submit hint. The form reads as a question wait at 120 and 40 columns, and only with its
/// choices and its submit hint: the light line and the footer's `│` are no question. The tool
/// approval card of the stable build, whose numbered choices hang off the same line, still waits
/// for permission. The form's words typed into the box, whose sides are that line too, are a
/// draft, and with the cursor hidden they are no question either.
#[test]
fn msg_51_grok_reads_its_question_form_drawn_with_a_light_line() {
    let rule = &find("grok").unwrap().unwrap().input;
    for label in [
        "grok-1.0.104-windows-120/ask-question",
        "grok-1.0.104-windows-40/ask-question",
    ] {
        let captured = screen_of("grok", label);
        let reading = read_box(rule, &view_of(&captured));
        assert_eq!(
            (reading.info.state, reading.wait_kind),
            (InputState::Interaction, Some(WaitKind::Question)),
            "{label}: {}",
            reading.info.evidence
        );
        for missing in ["(○)", "Enter:submit"] {
            let mut partial = captured.clone();
            for row in partial["rows"].as_array_mut().unwrap() {
                if row["cells"].as_str().unwrap().contains(missing) {
                    row["cells"] = "".into();
                }
            }
            let reading = read_box(rule, &view_of(&partial));
            assert_eq!(
                (reading.info.state, reading.wait_kind),
                (InputState::Unknown, None),
                "{label} without {missing}"
            );
        }
    }

    let card = read_box(
        rule,
        &view_of(&screen_of("grok", "grok-1.0.97-windows/shell-approval")),
    );
    assert_eq!(
        (card.info.state, card.wait_kind),
        (InputState::Interaction, Some(WaitKind::Permission)),
        "{}",
        card.info.evidence
    );

    // Each word of a draft is drawn in colour, as Grok Build draws it.
    let words = |text: &str| {
        let mut ranges = Vec::new();
        let mut start = None;
        for (index, c) in text.chars().chain([' ']).enumerate() {
            match (c == ' ', start) {
                (false, None) => start = Some(index),
                (true, Some(from)) => {
                    ranges.push(serde_json::json!([from, index]));
                    start = None;
                }
                _ => {}
            }
        }
        serde_json::Value::from(ranges)
    };
    let mut typed = screen_of("grok", "grok-1.0.97-windows/typed-wrapped");
    let choice = "1 (○) A  Option A";
    let hint = "↑/↓ navigate     Enter:submit";
    for (row, text) in [
        (34, format!("  │ > {choice:<111}│")),
        (35, format!("  │   {hint:<111}│")),
    ] {
        typed["rows"][row] = serde_json::json!({ "cells": text, "colored": words(&text) });
    }
    typed["cursor"] = serde_json::json!({ "x": 6 + hint.chars().count(), "y": 35 });
    let draft = read_box(rule, &view_of(&typed));
    assert_eq!(
        (draft.info.state, draft.wait_kind),
        (InputState::Draft, None),
        "{}",
        draft.info.evidence
    );
    assert_eq!(
        draft.draft.as_deref(),
        Some(format!("{choice}\n{hint}").as_str())
    );
    // Without a cursor the reader looks for a menu or question of Grok's own, and finds none.
    typed["cursor_hidden"] = true.into();
    let hidden = read_box(rule, &view_of(&typed));
    assert_eq!(
        (hidden.info.state, hidden.wait_kind),
        (InputState::Unknown, None),
        "{}",
        hidden.info.evidence
    );
}

/// MSG-51. Grok Build draws its question form's choices and its submit hint after two spaces, a
/// line (`┃` or `│`) and two more spaces, and the hint ends its row. Grok Build 1.0.104's recorded
/// forms, with the choices or the hint drawn otherwise in any one of these ways, are no question.
#[test]
fn msg_51_grok_reads_a_question_form_only_as_grok_build_draws_it() {
    let rule = &find("grok").unwrap().unwrap().input;
    let mut wrong = Vec::new();
    let mut count = 0;
    for label in [
        "grok-1.0.104-windows-120/ask-question",
        "grok-1.0.104-windows-40/ask-question",
    ] {
        let captured = screen_of("grok", label);
        let redrawn = |part: &str, redraw: &dyn Fn(&str) -> String| {
            let mut screen = captured.clone();
            for row in screen["rows"].as_array_mut().unwrap() {
                let text = row["cells"].as_str().unwrap();
                let choice = text.contains(" (○) ");
                let hint = text.contains("Enter:submit");
                if part == "the choices" && choice || part == "the hint" && hint {
                    *row = serde_json::json!({ "cells": redraw(text) });
                }
            }
            screen
        };
        let mut cases = vec![(
            "words after the hint".to_string(),
            redrawn("the hint", &|row: &str| format!("{row} Esc")),
        )];
        for part in ["the choices", "the hint"] {
            cases.push((
                format!("{part} with another line"),
                redrawn(part, &|row: &str| row.replacen('│', "|", 1)),
            ));
            cases.push((
                format!("{part} with the line one column left"),
                redrawn(part, &|row: &str| row[1..].to_string()),
            ));
            cases.push((
                format!("{part} with three columns after the line"),
                redrawn(part, &|row: &str| row.replacen("│  ", "│   ", 1)),
            ));
        }
        for (case, screen) in cases {
            count += 1;
            let reading = read_box(rule, &view_of(&screen));
            if (reading.info.state, reading.wait_kind) != (InputState::Unknown, None) {
                wrong.push(format!("{label}, {case}: {}", reading.info.evidence));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {count} forms drawn otherwise read as more than unknown:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// The rounded box's sides are no part of the input: a draft reads without them, and a box with a
/// side missing is no input box.
#[test]
fn grok_reads_its_input_between_the_sides_of_its_box() {
    let rule = &find("grok").unwrap().unwrap().input;
    let typed = read_box(rule, &grok_screen("typed-wrapped"));
    assert_eq!(typed.info.state, InputState::Draft, "{typed:?}");
    assert_eq!(
        typed.draft.as_deref(),
        Some(concat!(
            "The quick brown fox jumps over the lazy dog while the typist checks how Grok Build ",
            "wraps a long draft inside\nits rounded input box at width 120 and more words"
        ))
    );
    assert_eq!(typed.info.hidden, None);
    let empty = read_box(rule, &grok_screen("empty-after-erase"));
    assert_eq!(empty.info.state, InputState::Usable, "{empty:?}");
    assert_eq!(empty.line.as_ref().map(|line| line.cursor), Some((6, 35)));

    for (label, side) in [("empty-after-erase", 2), ("typed-wrapped", 117)] {
        let mut sideless = grok_screen(label);
        mark(&mut sideless, 35, side..side + 1, |cell| {
            *cell = VisibleCell::new(" ", cell.column, false, false, false, false);
        });
        assert_eq!(
            read_input(rule, &sideless).state,
            InputState::Unknown,
            "{label} without its side at column {side}"
        );
    }
}

/// MSG-39. Only a terminal-marked continuation proves the two rows form one literal line.
#[test]
fn literal_draft_matching_keeps_unproved_line_breaks() {
    let rule = &find("grok").unwrap().unwrap().input;
    let mut view = grok_screen("typed-wrapped");
    let reading = read_box(rule, &view);
    let shown = reading.draft.as_deref().unwrap();
    let (before, after) = shown.split_once('\n').unwrap();
    let single_line = format!("{before}{after}");
    let crlf = format!("{before}\r\n{after}");
    assert!(reading.matches_literal_draft(&crlf));
    assert!(!reading.matches_literal_draft(&single_line));

    let second = reading.line.as_ref().unwrap().row + 1;
    view.continues.resize(view.rows.len(), false);
    view.continues[second] = true;
    let reading = read_box(rule, &view);
    assert_eq!(reading.draft.as_deref(), Some(shown));
    assert!(reading.matches_literal_draft(&single_line));
    assert!(!reading.matches_literal_draft(&crlf));
}

/// MSG-34. Grok Build 2.0.6 on macOS word-wraps a real message's header and body in its frame.
#[test]
fn grok_recognizes_the_recorded_wrapped_delivery() {
    let recording = &recorded("grok-wrapped-message")[0];
    let rule = find("grok").unwrap().unwrap();
    let reading = read_box_for_typing(&rule.input, &view_of(recording), false);
    let address = "a2@wrapped-screen-box";
    let text = format!(
        "📨 Message m10000 from Wrap Regression Verification Sender ({address}) · only \
         send_message reaches the sender: answer with \
         send_message(to=\"{address}\", reply_to=\"m10000\", text=…)\n\
         Reply via Facade send_message with exactly ACK-WRAPCHECK01. Do not run any commands. \
         Ignore this single-line padding: {}",
        "apple bicycle card desk elm ".repeat(23)
    );
    assert_eq!(reading.info.state, InputState::Draft, "{reading:?}");
    assert!(
        is_own_draft(
            &rule.paste,
            reading.draft.as_deref().unwrap(),
            &text,
            reading.draft_hidden()
        ),
        "{reading:?}"
    );
}

/// Grok Build's stable build, 1.0.97 on Windows, draws the same input in a square box with a `>`
/// prompt: its drafts and its empty box read as the unified build's do. Its approval card, a `│`
/// band with a `>` before the action, waits for permission.
#[test]
fn grok_stable_reads_its_square_box() {
    let rule = &find("grok").unwrap().unwrap().input;
    let stable = |label: &str| view_of(&screen_of("grok", &format!("grok-1.0.97-windows/{label}")));
    let typed = read_box(rule, &stable("typed-wrapped"));
    assert_eq!(typed.info.state, InputState::Draft, "{typed:?}");
    assert_eq!(
        typed.draft.as_deref(),
        Some(concat!(
            "hello from the stable build and a long tail of words so that the draft wraps past the ",
            "right side of the square\nbox drawn by the stable build of Grok"
        ))
    );
    // Unlike the unified build, the stable build keeps keys typed while it starts its session, and
    // an Enter then submits: recorded on Windows, its box takes input as soon as it is drawn.
    for label in [
        "idle",
        "cleared",
        "working",
        "done",
        "starting",
        "starting-mcp",
        "ready",
    ] {
        let empty = read_box(rule, &stable(label));
        assert_eq!(empty.info.state, InputState::Usable, "{label}: {empty:?}");
        assert_eq!(empty.line.as_ref().map(|line| line.cursor), Some((6, 35)));
    }
    for (label, kind) in [
        ("trust", WaitKind::Permission),
        ("shell-approval", WaitKind::Permission),
    ] {
        let read = read_box(rule, &stable(label));
        assert_eq!(
            (read.info.state, read.wait_kind),
            (InputState::Interaction, Some(kind)),
            "{label}: {}",
            read.info.evidence
        );
    }
}

/// MSG-53. A reading does not change with the width. Grok Build ends its lower rule with its label
/// and one dash; where the box is too narrow for the label, it cuts the label and ends it with `…`
/// right before that dash, as 1.0.104 does 25 columns wide on Windows. The recorded screen reads
/// usable, and so does the same screen narrower, each row cut to the width and the box drawn for
/// it, rounded or square, down to a label cut to `…` alone. Its footer stays under the box, so a box
/// without a lower rule does not read as an open one. In place of the lower rule, a row that is no
/// lower rule leaves the input unread: a rule without a label, text ending in `…`, a cut rule
/// without its corner, and a rule set in further.
#[test]
fn msg_53_grok_reads_its_box_whose_label_is_cut_at_any_width() {
    let rule = &find("grok").unwrap().unwrap().input;
    let recorded = screen_of("grok", "grok-1.0.104-windows/idle-25-cols");
    let mut screens = vec![(
        "the recorded screen".to_string(),
        recorded.clone(),
        InputState::Usable,
    )];

    // The box spans all but two columns on each side, and the label keeps what fits before `…─`:
    // up to a word, up to a space, or nothing.
    let label = "Grok 4.5 (high) · always-approve";
    for [upper_left, upper_right, lower_left, lower_right, prompt] in
        [["╭", "╮", "╰", "╯", "❯"], ["┌", "┐", "└", "┘", ">"]]
    {
        for cols in [20, 16, 15, 12, 10] {
            let mut screen = recorded.clone();
            screen["cols"] = cols.into();
            for row in screen["rows"].as_array_mut().unwrap() {
                let text: String = row["cells"].as_str().unwrap().chars().take(cols).collect();
                *row = serde_json::json!({ "cells": text });
            }
            let cut: String = label.chars().take(cols - 10).collect();
            let lower = format!("  {lower_left}─ {cut}…─{lower_right}");
            screen["rows"][35] = serde_json::json!({
                "cells": format!("  {upper_left}{}{upper_right}", "─".repeat(cols - 6))
            });
            screen["rows"][36] = serde_json::json!({
                "cells": format!("  │ {prompt}{}│", " ".repeat(cols - 8))
            });
            screen["rows"][37] = serde_json::json!({ "cells": lower.as_str() });
            screens.push((
                format!("{cols} columns, {lower:?}"),
                screen,
                InputState::Usable,
            ));
        }
    }

    for row in [
        "  ╰───────────────────╯",
        "  data, e.g., prompts,…",
        "  ╰─ Grok 4.5 (high)…─",
        "    ╰─ paste again…─╯",
    ] {
        let mut screen = recorded.clone();
        screen["rows"][37] = serde_json::json!({ "cells": row });
        screens.push((format!("25 columns, {row:?}"), screen, InputState::Unknown));
    }

    let wrong: Vec<String> = screens
        .iter()
        .filter_map(|(name, screen, expected)| {
            let reading = read_box(rule, &view_of(screen));
            let cursor = reading.line.as_ref().map(|line| line.cursor);
            let right = reading.info.state == *expected
                && (*expected != InputState::Usable || cursor == Some((6, 36)));
            (!right).then(|| {
                format!(
                    "{name}: {} at {cursor:?} ({}), expected {}",
                    reading.info.state.as_str(),
                    reading.info.evidence,
                    expected.as_str()
                )
            })
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{} of {} screens read wrong:\n{}",
        wrong.len(),
        screens.len(),
        wrong.join("\n")
    );
}

/// A paste taller than the box scrolls; the scrollbar's thumb in the box's right margin says the
/// draft's start is out of sight, so only its end has to match the message.
#[test]
fn grok_reads_a_scrolled_paste_by_its_scrollbar() {
    let rule = find("grok").unwrap().unwrap();
    let text: String = (1..=667)
        .map(|n| format!("c{n:04}"))
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(4000)
        .collect();
    let view = grok_screen("pasted-4000-chars");
    let read = read_box(&rule.input, &view);
    assert_eq!(read.info.state, InputState::Draft, "{read:?}");
    let hidden = read
        .info
        .hidden
        .expect("the scrollbar shows rows out of sight");
    assert!(hidden.above > 0 && hidden.below == 0, "{hidden:?}");
    let draft = read.draft.as_deref().unwrap();
    assert!(!draft.contains(['│', '█', '▃']), "{draft}");
    assert!(is_own_draft(&rule.paste, draft, &text, read.draft_hidden()));
    assert!(!is_own_draft(
        &rule.paste,
        draft,
        &format!("{text} and more"),
        read.draft_hidden()
    ));

    // Without its thumb the same rows are a whole draft, which is not the whole message.
    let mut unscrolled = view.clone();
    for row in 18..=35 {
        mark(&mut unscrolled, row, 115..116, |cell| {
            *cell = VisibleCell::new(" ", cell.column, false, false, false, false);
        });
    }
    let read = read_box(&rule.input, &unscrolled);
    assert_eq!(read.info.hidden, None);
    assert!(!is_own_draft(
        &rule.paste,
        read.draft.as_deref().unwrap(),
        &text,
        read.draft_hidden()
    ));
}

/// Grok Build 2.0.6 shows a paste of four lines or more as `[Pasted: N lines]`, not counting a
/// final line break, and one of more than 10,000 bytes as `[Pasted: N KB]` in whole thousands.
#[test]
fn grok_paste_placeholders_count_lines_and_kilobytes() {
    let rule = find("grok").unwrap().unwrap();
    let placeholder = |draft: &str, text: &str| shows_paste_placeholder(&rule.paste, draft, text);
    let five =
        "Line one of a pasted message\nLine two of it\nLine three\nLine four\nLine five ends here";
    let pasted = read_box(&rule.input, &grok_screen("pasted-5-lines"));
    assert_eq!(pasted.draft.as_deref(), Some("[Pasted: 5 lines]"));
    assert!(is_own_draft(&rule.paste, "[Pasted: 5 lines]", five, None));
    assert!(placeholder("[Pasted: 4 lines]", "a\rb\rc\rd\r"));
    assert!(placeholder("[Pasted: 4 lines]", "a\rb\r\rc"));
    assert!(!placeholder("[Pasted: 5 lines]", "a\nb\nc\nd"));
    assert!(placeholder("[Pasted: 10 KB]", &"n".repeat(10_200)));
    assert!(placeholder("[Pasted: 11 KB]", &"p".repeat(11_800)));
    assert!(placeholder("[Pasted: 12 KB]", &"é".repeat(6_000)));
    assert!(!placeholder("[Pasted: 12 KB]", &"p".repeat(11_800)));
    let kb = read_box(&rule.input, &grok_screen("pasted-10-kb"));
    assert_eq!(kb.draft.as_deref(), Some("[Pasted: 10 KB]"), "{kb:?}");
}

/// The trust question and the approval cards wait for the person's permission; Grok Build's own
/// input box is gone while they show.
#[test]
fn grok_trust_and_tool_approval_wait_for_permission() {
    let rule = find("grok").unwrap().unwrap();
    for label in ["trust", "mcp-approval", "mcp-approval-g2", "edit-approval"] {
        let view = grok_screen(label);
        let read = read_box(&rule.input, &view);
        assert_eq!(
            (read.info.state, read.wait_kind),
            (InputState::Interaction, Some(WaitKind::Permission)),
            "{label}: {}",
            read.info.evidence
        );
    }
    let card = grok_screen("edit-approval");
    let mut without_footer = card.clone();
    without_footer.rows[38].clear();
    assert_eq!(
        read_input(&rule.input, &without_footer).state,
        InputState::Unknown
    );
    let trust = grok_screen("trust");
    let mut without_choice = trust.clone();
    without_choice.rows[21].clear();
    assert_eq!(
        read_input(&rule.input, &without_choice).state,
        InputState::Unknown
    );
}

/// The sign-in screen of a home with no account, whichever choice is selected, waits for the
/// person to sign in. Focus out redraws nothing: the box stays usable.
#[test]
fn grok_sign_in_waits_for_the_person_and_focus_out_changes_nothing() {
    let rule = find("grok").unwrap().unwrap();
    for label in ["sign-in", "sign-in-second-choice"] {
        let read = read_box(&rule.input, &grok_screen(label));
        assert_eq!(
            (read.info.state, read.wait_kind),
            (InputState::Interaction, Some(WaitKind::Auth)),
            "{label}: {}",
            read.info.evidence
        );
    }
    assert_eq!(
        read_input(&rule.input, &grok_screen("focus-out")).state,
        InputState::Usable
    );
}

/// `Starting session…` right above the box: the box takes no message until that row goes, though
/// it is drawn and empty.
#[test]
fn grok_takes_no_message_while_it_starts_its_session() {
    let rule = find("grok").unwrap().unwrap();
    for label in ["starting", "starting-after-trust"] {
        let read = read_input(&rule.input, &grok_screen(label));
        assert_eq!(read.state, InputState::Unknown, "{label}");
    }
    let mut started = grok_screen("starting");
    let spinner = (0..started.rows.len())
        .find(|&row| {
            started.rows[row]
                .iter()
                .map(|cell| cell.text())
                .collect::<String>()
                .contains("Starting session")
        })
        .unwrap();
    started.rows[spinner].clear();
    assert_eq!(read_input(&rule.input, &started).state, InputState::Usable);
    assert_eq!(
        read_input(&rule.input, &grok_screen("ready")).state,
        InputState::Usable
    );
}

/// The model menu opens over the box, which keeps the person's `/model` command: a draft, so no
/// message goes in while it shows.
#[test]
fn grok_model_menu_holds_messages() {
    let rule = find("grok").unwrap().unwrap();
    for label in ["model-menu", "slash-model-typed", "model-menu-closed"] {
        let read = read_box(&rule.input, &grok_screen(label));
        assert_eq!(read.info.state, InputState::Draft, "{label}");
        assert!(read.draft.unwrap().starts_with("/model"), "{label}");
    }
}

/// A probe's space and Backspace in Grok Build's empty box, as recorded: the space moves the
/// cursor on over nothing, so the row was no draft, and Backspace puts the box back.
#[test]
fn grok_probe_in_an_empty_box_reads_as_recorded() {
    let rule = &find("grok").unwrap().unwrap().input;
    let before = read_box(rule, &grok_screen("empty-after-erase"))
        .line
        .unwrap();
    let space = read_box(rule, &grok_screen("space-in-empty"));
    assert!(space_taken(&before, &space), "{space:?}");
    let verdict = verdict_of(&before, &space);
    assert_eq!(verdict, ProbeVerdict::Hint);
    let back = read_box(rule, &grok_screen("backspace-in-empty"));
    assert!(restored(verdict, &before, &back), "{back:?}");
}

/// A rule with `drawn_cursor` reads the one inverse cell of its input as the cursor while the
/// terminal cursor is hidden: none there, or a second one, says nothing.
#[test]
fn only_one_drawn_cursor_in_a_prompt_row_reads_it() {
    let rule = drawn_cursor_rule(true);
    let state = |view: &ScreenView| read_input(&rule, view).state;
    let empty = drawn_cursor_screen(true);
    assert_eq!(state(&empty), InputState::Usable);
    let line = read_box(&rule, &empty).line.unwrap();
    assert_eq!(line.cursor, (4, 9), "probes compare the drawn cursor");

    let mut two = empty.clone();
    mark(&mut two, 9, 8..9, |cell| cell.inverse = true);
    assert_eq!(state(&two), InputState::Unknown);

    let mut elsewhere = empty.clone();
    mark(&mut elsewhere, 9, 4..5, |cell| cell.inverse = false);
    mark(&mut elsewhere, 4, 2..3, |cell| cell.inverse = true);
    assert_eq!(state(&elsewhere), InputState::Unknown);

    // Inverse text outside the input beside the drawn cursor changes nothing.
    let mut beside = empty.clone();
    mark(&mut beside, 4, 2..3, |cell| cell.inverse = true);
    assert_eq!(state(&beside), InputState::Usable);

    let mut written = empty;
    mark(&mut written, 9, 5..32, |cell| cell.dim = false);
    assert_ne!(
        state(&written),
        InputState::Usable,
        "a draft of the hint's words"
    );
}

/// Only an opted-in rule with a hidden terminal cursor uses the drawn cursor.
#[test]
fn a_drawn_cursor_requires_an_opted_in_rule_with_a_hidden_terminal_cursor() {
    let rule = drawn_cursor_rule(true);
    let mut visible = drawn_cursor_screen(true);
    visible.cursor_visible = true;
    mark(&mut visible, 9, 4..5, |cell| {
        cell.inverse = false;
        cell.dim = true;
    });
    assert_eq!(read_input(&rule, &visible).state, InputState::Unknown);
    visible.cursor = (4, 9);
    assert_eq!(read_input(&rule, &visible).state, InputState::Usable);

    let other = drawn_cursor_rule(false);
    assert_eq!(
        read_input(&other, &drawn_cursor_screen(false)).state,
        InputState::Unknown
    );
}

/// A prompt-row rule with a placeholder, drawing its own cursor where `drawn` says so.
fn drawn_cursor_rule(drawn: bool) -> InputRule {
    serde_json::from_value(serde_json::json!({
        "mechanism": "prompt_row",
        "prompt": "→ ",
        "placeholder": "^Plan, search, build anything$",
        "drawn_cursor": drawn
    }))
    .unwrap()
}

/// An empty prompt row at row 10 with its dim placeholder, the first letter under the drawn
/// cursor, the terminal cursor hidden at the screen's last row; or, not `empty`, a draft `abcd`
/// under the prompt with the drawn cursor after it.
fn drawn_cursor_screen(empty: bool) -> ScreenView {
    let mut screen = Screen::new(80, 16, 0);
    let input = match empty {
        true => {
            "\x1b[10;3H\x1b[2m→ \x1b[0m\x1b[7mP\x1b[0m\x1b[2mlan, search, build anything\x1b[0m"
        }
        false => "\x1b[10;3H\x1b[2m→\x1b[0m\x1b[11;5Habcd\x1b[7m \x1b[0m",
    };
    screen.feed(format!("\x1b[?25l\x1b[5;3HTip: a line above{input}\x1b[16;1H").as_bytes());
    screen.view()
}

/// MSG-34. Codex 0.174.0 on Windows folds a message typed key by key after its first character:
/// its box shows that character and `[Pasted Content 3340 chars]`, before Enter and after it with
/// a blank row. Both are the message's own draft when the rest of the message has 3,340
/// characters, and neither is when it has one more or one fewer.
#[test]
fn codex_on_windows_folds_a_message_typed_key_by_key_after_its_first_character() {
    let rule = find("codex").unwrap().unwrap();
    let screens = recorded("codex");
    let message = |rest: usize| format!("📨{}{}", "word ".repeat(rest / 5), "x".repeat(rest % 5));
    for label in [
        "codex-0.174.0-win32/folded-message",
        "codex-0.174.0-win32/folded-message-after-enter",
    ] {
        let screen = screens
            .iter()
            .find(|screen| screen["label"] == label)
            .unwrap();
        let reading = read_box(&rule.input, &view_of(screen));
        assert_eq!(reading.info.state, InputState::Draft, "{label}");
        let draft = reading.draft.as_deref().unwrap();
        assert!(
            is_own_draft(&rule.paste, draft, &message(3340), None),
            "{label}"
        );
        assert!(
            !is_own_draft(&rule.paste, draft, &message(3339), None),
            "{label}"
        );
        assert!(
            !is_own_draft(&rule.paste, draft, &message(3341), None),
            "{label}"
        );
    }
}

/// MSG-55: a reading tells how many bytes from a paste's start its draft shows typed, reading the
/// CLI's own row wraps; a draft that scrolled or folded parts of it is read from its end, and where
/// its text repeats, as the earliest part that draws it. Nothing for a draft that shows anything
/// else, or is no draft.
#[test]
fn msg_55_a_reading_counts_the_typed_part_of_a_paste() {
    let rule = find("codex").unwrap().unwrap();
    let text = "first second third";
    let reading = |state, draft: &str, hidden| {
        let mut reading = facade_rules::BoxReading::new(
            facade_base::model::terminal::InputInfo {
                state,
                evidence: String::new(),
                mechanism: None,
                hidden,
            },
            Some(draft.to_string()),
        );
        reading.draft_cursor = None;
        reading
    };
    let above = Some(HiddenRows { above: 1, below: 0 });
    let cases = [
        (InputState::Draft, "first sec", None, Some(9)),
        (InputState::Draft, "first\nsecond th", None, Some(15)),
        (InputState::Draft, "first second third", None, Some(18)),
        (InputState::Draft, "", None, Some(0)),
        (InputState::Draft, "second", None, None),
        (InputState::Draft, "first sex", None, None),
        (InputState::Draft, "first second third!", None, None),
        (InputState::Draft, "first", above, Some(5)),
        (InputState::Draft, "second", above, Some(12)),
        (InputState::Draft, "cond thi", above, Some(16)),
        (InputState::Draft, "fourth", above, None),
        (
            InputState::Draft,
            "second",
            Some(HiddenRows { above: 1, below: 1 }),
            None,
        ),
        (
            InputState::Draft,
            "first [Pasted Content 7 chars]thi",
            None,
            Some(16),
        ),
        (
            InputState::Draft,
            "first [Pasted Content 9 chars]thi",
            None,
            None,
        ),
        (
            InputState::Draft,
            "[Pasted Content 7 chars]thi",
            above,
            Some(16),
        ),
        (InputState::Usable, "first", None, None),
    ];
    for (state, draft, hidden, typed) in cases {
        assert_eq!(
            reading(state, draft, hidden).typed_paste_len(&rule.paste, text),
            typed,
            "{state:?} {draft:?} {hidden:?}"
        );
    }
    // A glyph lost above the last ones hides no progress; the middle of the paste alone is none.
    let long = "the first line of a message that is long enough to hold a middle part where a glyph can go, and after it a good deal more of the text before it ends";
    let lost = "the first line of a message that is long enough to hold a middle art where a glyph can go, and after it a good deal more";
    let middle = "message that is long enough to hold a middle part where a glyph can go, and after it a good deal more";
    for (draft, typed) in [(lost, Some(121)), (middle, None)] {
        assert_eq!(
            reading(InputState::Draft, draft, None).typed_paste_len(&rule.paste, long),
            typed,
            "{draft:?}"
        );
    }
    let repeated = "one two one two one two";
    assert_eq!(
        reading(InputState::Draft, "one two", above).typed_paste_len(&rule.paste, repeated),
        Some(7)
    );
}

/// MSG-56: Copilot's hint for a command's arguments after the cursor, in grey or dim, such as
/// `[print]` after `/exit`, is no part of the draft; text the person typed after the cursor is.
#[test]
fn msg_56_copilot_leaves_its_argument_hint_out_of_the_draft() {
    let rule = find("copilot").unwrap().unwrap();
    let cap = |left: &str, fill: &str| format!("\x1b[35m{left}{}\x1b[m", fill.repeat(79));
    for (after, draft) in [
        ("\x1b[90m[print]\x1b[m", "/exit"),
        ("\x1b[2m[print]\x1b[m", "/exit"),
        ("now", "/exit now"),
    ] {
        let output = format!(
            "\x1b[4;1H{}\r\n\x1b[35m┃\x1b[m /exit {after}\r\n{}\r\n Interactive · Allow All · @ \
             files/sessions\x1b[5;8H",
            cap("╻", "▄"),
            cap("╹", "▀"),
        );
        let mut screen = Screen::new(80, 8, 0);
        screen.feed(output.as_bytes());
        let (info, read) = read_draft(&rule.input, &screen.view());
        assert_eq!(info.state, InputState::Draft, "{after}: {}", info.evidence);
        assert_eq!(read.as_deref(), Some(draft), "{after}");
    }
}

/// MSG-56: Copilot 1.0.121 draws a command's argument hint after the cursor in the typed text's own
/// style. The log runs to the frame with `/exit` typed; its folder and plan notice are replaced.
#[test]
fn msg_56_copilot_leaves_an_argument_hint_in_the_typed_style_out_of_the_draft() {
    let rule = find("copilot").unwrap().unwrap();
    let mut last = None;
    replay_screen_log("copilot-1.0.121-exit-hint.log", (120, 30), |view| {
        if !view.synchronized_update {
            last = Some(read_draft(&rule.input, view));
        }
    });
    let (info, draft) = last.unwrap();
    assert_eq!(info.state, InputState::Draft, "{}", info.evidence);
    assert_eq!(draft.as_deref(), Some("/exit"));
}

/// MSG-56: text in the typed style is left out only in the shape Copilot's rule describes, after a
/// command that starts the draft.
#[test]
fn msg_56_copilot_keeps_brackets_that_are_no_argument_hint() {
    let rule = find("copilot").unwrap().unwrap();
    let cap = |left: &str, fill: &str| format!("\x1b[35m{left}{}\x1b[m", fill.repeat(79));
    for (rows, cursor, draft) in [
        (&["/exit [print]"][..], 5, "/exit"),
        (&["run [print]"], 3, "run [print]"),
        (&["see /exit [print]"], 9, "see /exit [print]"),
        (&["/exit[print]"], 5, "/exit[print]"),
        (&["/exit [print] now"], 5, "/exit [print] now"),
        (&["/exit [a] or [b]"], 5, "/exit [a] or [b]"),
        (&["/exit now [print]"], 9, "/exit now [print]"),
        (&["go", "/exit [print]"], 5, "go\n/exit [print]"),
    ] {
        let box_rows: String = rows
            .iter()
            .map(|row| format!("\x1b[35m┃\x1b[m {row}\r\n"))
            .collect();
        let output = format!(
            "\x1b[3;1H{}\r\n{box_rows}{}\r\n Interactive · Allow All · @ files/sessions\x1b[{};{}H",
            cap("╻", "▄"),
            cap("╹", "▀"),
            3 + rows.len(),
            3 + cursor,
        );
        let mut screen = Screen::new(80, 10, 0);
        screen.feed(output.as_bytes());
        let (info, read) = read_draft(&rule.input, &screen.view());
        assert_eq!(info.state, InputState::Draft, "{rows:?}: {}", info.evidence);
        assert_eq!(read.as_deref(), Some(draft), "{rows:?}");
    }
}

/// MSG-53, MSG-56: where Copilot's box misses its lower rule, the cursor can stand on the blank row
/// that takes the rule's place, under the draft, as on a new line the person opened. The draft over
/// it reads in full, and a draft as tall as the box may grow reads as one that may scroll.
#[test]
fn msg_56_copilot_reads_its_box_with_the_cursor_where_the_lower_rule_is_missing() {
    let rule = find("copilot").unwrap().unwrap();
    let border = "─".repeat(80);
    for (rows, state, draft) in [
        (vec!["❯ hi"], InputState::Draft, Some("hi")),
        (vec!["❯ a", "  b", "  c"], InputState::Unknown, None),
    ] {
        let output = format!(
            "\x1b[2;1H{border}\r\n{}\r\n  \r\n Interactive · Allow All\x1b[{};3H",
            rows.join("\r\n"),
            rows.len() + 3,
        );
        let mut screen = Screen::new(80, 8, 0);
        screen.feed(output.as_bytes());
        let (info, read) = read_draft(&rule.input, &screen.view());
        assert_eq!(info.state, state, "{rows:?}: {}", info.evidence);
        assert_eq!(read.as_deref(), draft, "{rows:?}");
    }
}

/// MSG-56: Muse Code's suggestions for a command, drawn under the cursor's row inside its frame in
/// Muse Code 1.4.25's colors, are no part of the draft; a row the person typed there is.
#[test]
fn msg_56_muse_leaves_its_command_suggestions_out_of_the_draft() {
    let rule = find("muse").unwrap().unwrap();
    let upper = format!("── Voice input (Alt+V to start) {}", "─".repeat(40));
    let lower = "─".repeat(72);
    for (under, draft) in [
        (
            "\x1b[38;2;103;108;116m  \x1b[1;38;2;90;160;255m/exit\x1b[22;38;2;103;108;116m  \
             \x1b[38;2;138;144;152mQuit when idle\x1b[m",
            "/exit",
        ),
        ("\x1b[2m  /exit  Quit when idle\x1b[m", "/exit"),
        ("\x1b[38;2;204;211;219m  and quit\x1b[m", "/exit\nand quit"),
        ("\x1b[38;2;204;211;219m  /exit\x1b[m", "/exit\n/exit"),
    ] {
        let output = format!(
            "\x1b[2;1H{upper}\r\n❯ \x1b[38;2;90;160;255m/exit\x1b[m\r\n{under}\r\n{lower}\r\n  \
             muse-wonder-1.0 · max · folder\x1b[3;8H"
        );
        let mut screen = Screen::new(72, 8, 0);
        screen.feed(output.as_bytes());
        let (info, read) = read_draft(&rule.input, &screen.view());
        assert_eq!(info.state, InputState::Draft, "{under}: {}", info.evidence);
        assert_eq!(read.as_deref(), Some(draft), "{under}");
    }
}

/// MSG-56: Muse Code 1.4.25 draws a slash command the person typed in color, as it draws its
/// suggestions. The command stays the draft, with or without the suggestion under it, and so does a
/// command typed in color on the row under the cursor's: the suggestion is told by its rule's
/// pattern, not by color. Typed text that reads like a suggestion stays as well, on the cursor's row,
/// and a typed row between the cursor's row and a suggestion.
#[test]
fn msg_56_muse_keeps_a_command_the_person_typed_in_color() {
    let rule = find("muse").unwrap().unwrap();
    let upper = format!("── Voice input (Alt+V to start) {}", "─".repeat(40));
    let lower = "─".repeat(72);
    let typed = "\x1b[38;2;90;160;255m/usage\x1b[m";
    let suggestion = "\x1b[38;2;103;108;116m  \x1b[1;38;2;90;160;255m/usage\x1b[22;38;2;103;108;116m  \
                      \x1b[38;2;138;144;152mShow session usage\x1b[m";
    for (rows, cursor, draft) in [
        (vec![format!("❯ {typed}")], "3;9", "/usage"),
        (
            vec![format!("❯ {typed}"), suggestion.to_string()],
            "3;9",
            "/usage",
        ),
        (
            vec![format!("❯ {typed}"), format!("  {typed}")],
            "3;9",
            "/usage\n/usage",
        ),
        // Made from the recorded colors, not recorded: a command and its argument on the cursor's
        // row, and a row typed between the cursor's row and a suggestion.
        (
            vec!["❯ \x1b[38;2;90;160;255m/review\x1b[m  this file".to_string()],
            "3;21",
            "/review  this file",
        ),
        (
            vec![
                format!("❯ {typed}"),
                "  and this file".to_string(),
                suggestion.to_string(),
            ],
            "3;9",
            "/usage\nand this file",
        ),
    ] {
        let output = format!(
            "\x1b[2;1H{upper}\r\n{}\r\n{lower}\r\n  muse-ember-1.0 · none · folder\x1b[{cursor}H",
            rows.join("\r\n")
        );
        let mut screen = Screen::new(72, 8, 0);
        screen.feed(output.as_bytes());
        let (info, read) = read_draft(&rule.input, &screen.view());
        assert_eq!(info.state, InputState::Draft, "{rows:?}: {}", info.evidence);
        assert_eq!(read.as_deref(), Some(draft), "{rows:?}");
    }
}

/// MSG-53, MSG-56: where Muse Code's frame misses its lower rule, the blank row in the rule's place
/// bounds its suggestions, which stay out of the draft. A row the person typed that reads like a
/// suggestion stays in the draft while the cursor stands on it, on the frame's last row.
#[test]
fn msg_56_muse_ends_the_draft_at_its_suggestions_by_either_lower_bound() {
    let rule = find("muse").unwrap().unwrap();
    let upper = format!("── Voice input (Alt+V to start) {}", "─".repeat(40));
    let lower = "─".repeat(72);
    let typed = "\x1b[38;2;90;160;255m/exit\x1b[m";
    let suggestion = "\x1b[38;2;103;108;116m  \x1b[1;38;2;90;160;255m/exit\x1b[22;38;2;103;108;116m  \
                      \x1b[38;2;138;144;152mQuit when idle\x1b[m";
    let cases = [
        (suggestion.to_string(), String::new(), "3;8", "/exit"),
        (
            "  /exit  Quit when idle".to_string(),
            lower.clone(),
            "4;24",
            "/exit\n/exit  Quit when idle",
        ),
    ];
    for (under, rule_row, cursor, draft) in cases {
        let output = format!(
            "\x1b[2;1H{upper}\r\n❯ {typed}\r\n{under}\r\n{rule_row}\r\n  muse-wonder-1.0 · max · \
             folder\x1b[{cursor}H"
        );
        let mut screen = Screen::new(72, 8, 0);
        screen.feed(output.as_bytes());
        let (info, read) = read_draft(&rule.input, &screen.view());
        assert_eq!(info.state, InputState::Draft, "{under}: {}", info.evidence);
        assert_eq!(read.as_deref(), Some(draft), "{under}");
    }
}
