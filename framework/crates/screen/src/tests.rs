use super::*;

#[test]
fn reads_text_and_redraws_it_identically() {
    let mut screen = Screen::new(20, 5, 100);
    screen.feed(
        b"hello \x1b[1mworld\x1b[0m\r\n\x1b[31mred\x1b[0m line\r\nwide: \
          \xe4\xbd\xa0\xe5\xa5\xbd",
    );
    assert_eq!(
        screen.text(10),
        vec!["hello world", "red line", "wide: 你好"]
    );
    let mut copy = Screen::new(20, 5, 100);
    copy.feed(&screen.redraw(false, true));
    assert_eq!(copy.text(10), screen.text(10));
    assert_eq!(copy.cursor(), screen.cursor());
}

/// A read marks inverse cells `[[...]]` and dim cells `{{...}}`, escapes the screen's own
/// backslashes, brackets, and braces, and says whether output lies above the lines read and
/// whether the scrollback let go of rows.
#[test]
fn a_read_marks_styles_and_escapes_the_screen_s_own_marks() {
    let mut screen = Screen::new(30, 4, 3);
    screen.feed(
        b"plain \x1b[7mpicked\x1b[0m \x1b[2mhint\x1b[0m \x1b[7;2mboth\x1b[0m\r\n[a] {b} \\c\r\n\
          \x1b[7m \x1b[0m",
    );
    let read = screen.read(10);
    assert_eq!(
        read.text,
        "plain [[picked]] {{hint}} [[{{both}}]]\n\\[a\\] \\{b\\} \\\\c\n[[ ]]"
    );
    assert_eq!(
        (read.lines, read.alternate, read.older, read.trimmed),
        (3, false, false, false),
        "an inverse blank is content"
    );
    assert_eq!(
        screen.text(10),
        ["plain picked hint both", "[a] {b} \\c", " "]
    );
    assert!(screen.read(2).older, "a line above the two read");
    screen.feed(b"\r\n4\r\n5\r\n6\r\n7");
    let full = screen.read(100);
    assert_eq!(
        (full.lines, full.trimmed),
        (7, false),
        "three rows of scrollback are full, and none was let go"
    );
    screen.feed(b"\r\n8");
    let trimmed = screen.read(100);
    assert_eq!(
        (trimmed.lines, trimmed.trimmed),
        (7, true),
        "the oldest row was let go"
    );
    screen.feed(b"\x1b[?1049h\x1b[Hfull screen");
    let alternate = screen.read(10);
    assert_eq!(
        (
            alternate.text.as_str(),
            alternate.alternate,
            alternate.older,
            alternate.trimmed
        ),
        ("full screen", true, false, false)
    );
}

#[test]
fn soft_wraps_join_into_one_logical_line() {
    let mut screen = Screen::new(10, 4, 100);
    screen.feed(b"0123456789abcdef");
    assert_eq!(screen.text(10), vec!["0123456789abcdef"]);
}

#[test]
fn replies_to_device_queries_pass_none_on_and_guess_no_colour() {
    let mut screen = Screen::new(20, 5, 0);
    let fed = screen.feed(b"a\x1b[cb\x1b[6nc\x1b]11;?\x07d");
    let replies = String::from_utf8_lossy(&fed.query_replies);
    assert!(
        replies.contains("\x1b[?") && replies.contains("R"),
        "expected device-attribute and cursor-position replies: {replies:?}"
    );
    assert!(
        !replies.contains("]11;"),
        "colour queries must receive no reply without a viewer theme"
    );
    assert_eq!(
        fed.viewer_output, b"abcd",
        "queries must not reach viewers and cause duplicate replies"
    );
}

#[test]
fn indexed_color_replies_keep_the_query_order_and_terminator() {
    let mut screen = Screen::new(20, 5, 0);
    let mut colors = TerminalColors::default();
    colors.ansi[0] = Some([0x11, 0x22, 0x33]);
    colors.ansi[15] = Some([0xaa, 0xbb, 0xcc]);
    screen.set_colors(colors);
    let fed = screen.feed(b"a\x1b]4;15;?\x1b\\b\x1b]4;7;?\x07c\x1b]4;0;?\x07d\x1b[c");
    assert_eq!(
        fed.query_replies,
        b"\x1b]4;15;rgb:aaaa/bbbb/cccc\x1b\\\x1b]4;0;rgb:1111/2222/3333\x07\x1b[?6c",
    );
    assert_eq!(fed.viewer_output, b"abcd");
}

#[test]
fn a_status_query_is_answered_in_order_and_status_sequences_reach_only_the_daemon() {
    let mut screen = Screen::new(20, 5, 0);
    let fed =
        screen.feed(b"a\x1b]7501;?\x07b\x1b[6nc\x1b]7501;state=working\x1b\\d\x1b]7501;state=blo");
    let replies = String::from_utf8_lossy(&fed.query_replies).into_owned();
    let (status, position) = (
        replies
            .find("\x1b]7501;?:states=")
            .expect("the status query is answered"),
        replies.find('R').unwrap(),
    );
    assert!(
        status < position,
        "replies keep the order of the queries: {replies:?}"
    );
    assert_eq!(
        fed.viewer_output, b"abcd",
        "viewers see neither the query nor the report"
    );
    let working = StatusEvent::Report(StatusReport {
        state: Some(ReportedState::Working),
        kind: None,
        text: None,
    });
    assert_eq!(fed.status, [StatusEvent::Asked, working.clone()]);
    let fed = screen.feed(b"cked:kind=question\x07");
    let question = StatusEvent::Report(StatusReport {
        state: Some(ReportedState::Blocked),
        kind: Some(BlockKind::Question),
        text: None,
    });
    assert_eq!(fed.status, [question], "a report split across chunks");
    let fed = screen.feed(b"\x1b]7501;state=idle:id=tool\x07\x1b]7501;state=nap\x07e");
    assert!(
        fed.status.is_empty() && fed.viewer_output == b"e",
        "a part's report and an invalid one are dropped, and viewers see neither"
    );
}

#[test]
fn a_full_reset_and_a_shell_prompt_end_reports_in_the_order_they_come() {
    let mut screen = Screen::new(20, 5, 0);
    let fed =
        screen.feed(b"\x1b]7501;state=working\x07\x1bc\x1b]133;A\x07$ \x1b]7501;state=working\x07");
    let working = StatusEvent::Report(StatusReport {
        state: Some(ReportedState::Working),
        kind: None,
        text: None,
    });
    assert_eq!(
        fed.status,
        [
            working.clone(),
            StatusEvent::Reset,
            StatusEvent::ShellPrompt,
            working
        ]
    );
    assert!(
        fed.viewer_output.ends_with(b"\x1b]133;A\x07$ "),
        "viewers keep the prompt mark"
    );
    assert!(
        screen
            .feed(b"\x1b]133;B\x07\x1b]1337;A\x07")
            .status
            .is_empty(),
        "only a prompt's start marks a new prompt"
    );
}

#[test]
fn only_applied_cell_writes_count_on_the_cursor_row() {
    let mut screen = Screen::new(80, 24, 0);
    assert!(
        !screen
            .feed(b"\x1b]2;first title\x07")
            .cursor_row_cells_written
    );
    assert!(screen.feed(b"input").cursor_row_cells_written);
    assert!(!screen.feed(b"\x1b[1;6H").cursor_row_cells_written);
    assert!(
        !screen
            .feed(b"\x1b7\x1b[7;1Hprogress\x1b8")
            .cursor_row_cells_written
    );
    assert!(!screen.feed(b"\x1b]2;next").cursor_row_cells_written);
    assert!(!screen.feed(b" title\x07").cursor_row_cells_written);
    assert!(!screen.feed(b"\x1b[?2026h\x1b[2K").cursor_row_cells_written);
    assert!(screen.feed(b"\x1b[?2026l").cursor_row_cells_written);
    assert!(screen.feed(b"\x1b[2K").cursor_row_cells_written);
    assert!(!screen.feed(b"\x1b[?2026hframe").cursor_row_cells_written);
    assert!(screen.end_synchronized_update().cursor_row_cells_written);
}

#[test]
fn printed_glyphs_follow_frames_and_input_boundaries_across_reads() {
    let mut screen = Screen::new(16, 5, 0);
    screen.feed(b"ab");
    screen.feed(b"cd");
    assert!((0..4).all(|column| screen.frame_printed_cell(0, column)));

    screen.mark_pending_frame_earlier();
    screen.feed(b"ef");
    assert!((0..4).all(|column| !screen.frame_printed_cell(0, column)));
    let mut frames = Vec::new();
    screen.feed_observing(
        b"gh\x1b[?2026hij\x1b[?2026lkl",
        Some(&mut |event| {
            if let InputEvent::Frame(screen, _, _) = event {
                frames.push(
                    (0..12)
                        .filter(|&column| screen.frame_printed_cell(0, column))
                        .collect::<Vec<_>>(),
                );
            }
        }),
    );
    assert_eq!(frames, [vec![4, 5, 6, 7], vec![8, 9], vec![10, 11]]);
}

#[test]
fn input_frames_and_reports_keep_their_output_order() {
    let mut screen = Screen::new(40, 5, 0);
    let mut observed = Vec::new();
    let mut ends = Vec::new();
    let mut observe = |event: InputEvent<'_>| match event {
        InputEvent::Status { .. } => observed.push(String::from("status")),
        InputEvent::Frame(screen, CursorRowWrites::Current, end) => {
            observed.push(screen.text(1).join("\n"));
            ends.push(end);
        }
        InputEvent::Frame(_, _, _)
        | InputEvent::TimedOutUpdateClosed(_, _)
        | InputEvent::PositionedHiddenCursor(_, _) => {}
    };
    let parsed = screen.feed_observing(
        b"old\x1b]7501;state=idle\x07\x1b[?2026h\r\x1b[2Kdraft\x1b[?2026l\
          \x1b[?2026h\r\x1b[2Kempty\x1b[?2026l",
        Some(&mut observe),
    );
    assert!(parsed.cursor_row_cells_written);
    assert_eq!(observed, ["old", "status", "draft", "empty"]);
    assert_eq!(
        ends,
        [
            FrameEnd::OutputBoundary,
            FrameEnd::SynchronizedUpdate,
            FrameEnd::SynchronizedUpdate,
        ]
    );
}

#[test]
fn only_completed_frames_can_follow_a_report() {
    let mut screen = Screen::new(40, 5, 0);
    let mut observed = Vec::new();
    let mut observe = |event: InputEvent<'_>| match event {
        InputEvent::Status { .. } => observed.push(String::from("status")),
        InputEvent::Frame(screen, CursorRowWrites::Current, _) => {
            observed.push(screen.text(1).join("\n"))
        }
        InputEvent::Frame(_, _, _)
        | InputEvent::TimedOutUpdateClosed(_, _)
        | InputEvent::PositionedHiddenCursor(_, _) => {}
    };
    let parsed = screen.feed_observing(b"old\x1b]7501;state=idle\x07\x1b[1;2H", Some(&mut observe));
    assert!(
        parsed.cursor_row_cells_written,
        "the report does not erase write evidence"
    );
    screen.feed_observing(
        b"\x1b[?2026h\r\x1b[2Knew\x1b]7501;state=idle\x07",
        Some(&mut observe),
    );
    screen.feed_observing(b"\x1b[?2026l", Some(&mut observe));
    assert_eq!(observed, ["old", "status", "status", "new"]);
}

#[test]
fn a_cursor_restored_after_sync_retains_the_frames_writes_across_reads() {
    let output = b"\x1b[?2026h\x1b[?25l\x1b[2;1Heditor\x1b[4;1H\x1b[?2026l\x1b[2;7H\x1b[?25h";
    for split in 0..=output.len() {
        let mut screen = Screen::new(20, 5, 0);
        let mut restored = 0;
        let mut viewer_output = Vec::new();
        for chunk in [&output[..split], &output[split..]] {
            let parsed = screen.feed_observing(
                chunk,
                Some(&mut |event| {
                    if let InputEvent::Frame(screen, CursorRowWrites::Current, _) = event
                        && screen.view().cursor_visible
                    {
                        assert_eq!(screen.cursor(), (6, 1));
                        assert!(screen.frame_printed_cell(1, 0));
                        restored += 1;
                    }
                }),
            );
            viewer_output.extend(parsed.viewer_output);
        }
        assert_eq!(restored, 1, "output split at {split}");
        assert_eq!(viewer_output, output);
    }
}

#[test]
fn focus_out_keeps_frame_writes_when_the_cursor_is_positioned_after_sync() {
    // Unfocused Copilot closes the update and positions the caret without issuing DECTCEM.
    let output = b"\x1b[?2026h\x1b[2;1Heditor\x1b[4;1Hfooter\x1b[?2026l\x1b[2;7H";
    for split in 0..=output.len() {
        let mut screen = Screen::new(20, 5, 0);
        screen.feed(b"\x1b[?25l");
        let mut positioned = 0;
        for chunk in [&output[..split], &output[split..]] {
            screen.feed_observing(
                chunk,
                Some(&mut |event| {
                    if let InputEvent::PositionedHiddenCursor(screen, CursorRowWrites::Current) =
                        event
                    {
                        assert_eq!(screen.cursor(), (6, 1));
                        assert!(!screen.view().cursor_visible);
                        assert!(screen.frame_printed_cell(1, 0));
                        positioned += 1;
                    }
                }),
            );
        }
        assert_eq!(positioned, 1, "output split at {split}");
    }
}

#[test]
fn a_cursor_reveal_does_not_reuse_writes_across_output_or_input_boundaries() {
    let frame = b"\x1b[?2026h\x1b[?25l\x1b[2;1Heditor\x1b[4;1H\x1b[?2026l";
    let restore = b"\x1b[2;7H\x1b[?25h";
    for (between, input) in [
        (b"\x1b]7501;state=idle\x07".as_slice(), false),
        (b"\x1b[3;1Hnew".as_slice(), false),
        (b"".as_slice(), true),
    ] {
        let mut screen = Screen::new(20, 5, 0);
        let mut observe = |event: InputEvent<'_>| {
            if let InputEvent::Frame(screen, _, _) | InputEvent::PositionedHiddenCursor(screen, _) =
                event
                && screen.cursor() == (6, 1)
            {
                assert!(!screen.frame_printed_cell(1, 0));
            }
        };
        screen.feed_observing(frame, Some(&mut observe));
        if input {
            screen.mark_pending_frame_earlier();
        }
        screen.feed_observing(&[between, restore].concat(), Some(&mut observe));
        assert!(screen.view().cursor_visible);
    }
}

#[test]
fn timed_out_submission_rows_belong_only_to_the_same_native_close() {
    for boundary in ["none", "new frame", "input", "reset", "resize"] {
        let mut screen = Screen::new(20, 5, 0);
        let closed = std::cell::Cell::new(0);
        let mut observe = |event: InputEvent<'_>| match event {
            InputEvent::TimedOutUpdateClosed(screen, CursorRowWrites::Current) => {
                assert_eq!(screen.cursor(), (0, 1));
                closed.set(closed.get() + 1);
            }
            InputEvent::Frame(_, CursorRowWrites::Current, _) => {
                panic!("carried rows cannot count as a regular frame")
            }
            _ => {}
        };
        screen.feed_observing(
            b"\x1b[?2026h\x1b[?25l\x1b[2;1H\x1b[2K\x1b[4;1H",
            Some(&mut observe),
        );
        screen.end_synchronized_update_retaining_input();
        screen.feed_observing(b"\x1b[2;1H\x1b[?25h", Some(&mut observe));
        assert_eq!(closed.get(), 0, "the native update has not closed");
        match boundary {
            "new frame" => {
                screen.feed_observing(b"\x1b[?2026h", Some(&mut observe));
            }
            "input" => screen.mark_pending_frame_earlier(),
            "reset" => {
                screen.feed_observing(b"\x1bc", Some(&mut observe));
            }
            "resize" => screen.resize(21, 5),
            _ => {}
        }
        screen.feed_observing(b"\x1b[?2026l", Some(&mut observe));
        assert_eq!(closed.get(), usize::from(boundary == "none"), "{boundary}");
    }
}

#[test]
fn a_synchronized_update_is_one_frame() {
    let mut screen = Screen::new(20, 5, 0);
    screen.feed(b"\x1b[?2026hhalf");
    assert!(screen.synchronized_update_deadline().is_some());
    assert_eq!(
        screen.text(5),
        Vec::<String>::new(),
        "a synchronized update must not draw a partial frame"
    );
    screen.feed(b" frame\x1b[?2026l");
    assert!(screen.synchronized_update_deadline().is_none());
    assert_eq!(screen.text(5), vec!["half frame"]);
}

/// An update that begins across reads, behind the end of another, holds no frame back while
/// nothing is in it.
#[test]
fn an_empty_update_that_begins_across_reads_holds_no_frame_back() {
    let mut screen = Screen::new(20, 5, 0);
    screen.feed(b"one\x1b[?2026h\x1b[Htwo");
    screen.feed(b"\x1b[?2026l\x1b[?202");
    screen.feed(b"6h");
    assert_eq!(screen.text(5), vec!["two"]);
    assert!(screen.synchronized_update_deadline().is_some());
    assert!(!screen.is_drawing(), "the new update holds nothing yet");
}

#[test]
fn a_compound_start_holds_output_through_a_later_start() {
    let output = b"\x1b[?25;2026h\x1b[Htwo\x1b[?2026h";
    for cut in 0..=output.len() {
        let mut screen = Screen::new(20, 5, 0);
        screen.feed(b"one");
        screen.feed(&output[..cut]);
        screen.feed(&output[cut..]);
        assert_eq!(screen.text(5), vec!["one"], "cut at {cut}");
        assert!(screen.is_drawing(), "cut at {cut}");
    }
}

/// However a CLI's output comes in pieces, an update that holds nothing yet holds no frame back,
/// and one that holds output does.
#[test]
fn an_update_holds_a_frame_back_however_its_output_comes_in_pieces() {
    let empty = b"one\x1b[?2026h\x1b[Htwo\x1b[?2026l\x1b[?2026h".as_slice();
    let held = b"one\x1b[?2026h\x1b[Htwo\x1b[?2026l\x1b[?2026h\x1b[Hthree".as_slice();
    for (output, drawing) in [(empty, false), (held, true)] {
        for cut in 0..=output.len() {
            let mut screen = Screen::new(20, 5, 0);
            screen.feed(&output[..cut]);
            screen.feed(&output[cut..]);
            assert_eq!(screen.text(5), vec!["two"], "cut at {cut}");
            assert!(
                screen.synchronized_update_deadline().is_some(),
                "cut at {cut}"
            );
            assert_eq!(screen.is_drawing(), drawing, "cut at {cut}");
        }
    }
}

/// A CLI may open its next update as it ends one: the frame it drew shows until output comes.
#[test]
fn an_update_with_nothing_in_it_holds_no_frame_back() {
    let mut screen = Screen::new(20, 5, 0);
    screen.feed(b"one\x1b[?2026h");
    assert!(screen.synchronized_update_deadline().is_some());
    assert!(!screen.is_drawing() && !screen.view().synchronized_update);
    screen.feed(b"");
    assert!(!screen.is_drawing());
    screen.feed(b"\x1b[Htwo");
    assert!(screen.is_drawing() && screen.view().synchronized_update);
    assert_eq!(screen.text(5), vec!["one"]);
    screen.feed(b"!\x1b[?2026l\x1b[?2026h");
    assert!(screen.synchronized_update_deadline().is_some() && !screen.is_drawing());
    assert_eq!(screen.text(5), vec!["two!"]);
    // Another start behind output that is held back opens none anew.
    screen.feed(b"\x1b[Hthree\x1b[?2026h");
    assert!(screen.is_drawing());
    screen.feed(b"\x1b[?2026l");
    assert!(!screen.is_drawing());
    assert_eq!(screen.text(5), vec!["three"]);
    // A tab stop shows the frame up to it: the update opened again goes on with that frame.
    screen.feed(b"\x1b[?2026h\x1b[Hfour\x1bH");
    assert!(screen.synchronized_update_deadline().is_some() && screen.is_drawing());
}

#[test]
fn paint_observation_begins_after_any_open_frame() {
    let mut screen = Screen::new(20, 5, 0);
    screen.feed(b"\x1b[?2026hold");
    screen.observe_paint(true);
    screen.feed(b"\x1b[?2026l");
    assert!(!screen.has_painted(0, 0..3));

    screen.feed(b"\x1b[?2026h\rnew");
    assert!(!screen.has_painted(0, 0..3));
    screen.end_synchronized_update();
    assert!(!screen.has_painted(0, 0..3));

    screen.feed(b"\x1b[?2026h\rnew\x1b[?2026l");
    assert!(screen.has_painted(0, 0..3));
    assert!(!screen.has_painted(1, 0..1));
}

/// TERM-57: ending an update at its timeout takes no paint from earlier frames, and what it held
/// back counts once the CLI closes it, but not if the CLI begins another update first.
#[test]
fn term_57_a_timed_out_update_s_paint_counts_once_closed_and_takes_no_earlier_paint() {
    for closed in [true, false] {
        let mut screen = Screen::new(20, 5, 0);
        screen.observe_paint(true);
        screen.feed(b"\x1b[?2026hhead\x1b[?2026l");
        screen.feed(b"\x1b[?2026h\r\nheld");
        screen.end_synchronized_update();
        assert!(screen.has_painted(0, 0..4), "an earlier frame");
        assert!(!screen.has_painted(1, 0..4), "not closed yet");
        assert_eq!(screen.painted_at(1, 0), None, "not closed yet");
        screen.feed(b"\r\nlate");
        assert!(
            screen.has_painted(2, 0..4),
            "written after the update ended"
        );
        let next: &[u8] = match closed {
            true => b"\x1b[?2026l",
            false => b"\x1b[?2026h\x1b[?2026l\x1b[?2026l",
        };
        screen.feed(next);
        assert!(screen.has_painted(0, 0..4), "closed {closed}");
        assert_eq!(screen.has_painted(1, 0..4), closed);
        assert!(screen.has_painted(2, 0..4), "closed {closed}");
    }
}

#[test]
fn a_new_synchronized_frame_survives_the_old_frame_ending_in_the_same_read() {
    for split in [true, false] {
        let mut screen = Screen::new(20, 5, 0);
        screen.feed(b"> hello\x1b[?2026h\x1b7\x1b[3;1H*\x1b8");
        screen.observe_paint(true);
        let close = b"\x1b[?2026l";
        let frame = b"\x1b[?2026h\r\x1b[K> hel\x1b[?2026l";
        if split {
            screen.feed(close);
            screen.feed(frame);
        } else {
            screen.feed(&[close.as_slice(), frame].concat());
        }
        assert_eq!(screen.view().cursor, (5, 0));
        assert_eq!(screen.view().rows[2][0].text(), "*");
        assert!(
            screen.has_painted(0, 2..5),
            "split before the new frame: {split}"
        );
        assert!(!screen.has_painted(2, 0..1), "the old frame is excluded");
    }
}

#[test]
fn redraw_carries_the_modes_a_viewer_needs() {
    let mut screen = Screen::new(20, 5, 0);
    screen.feed(b"\x1b[?2004h\x1b[?1h\x1b[?25l\x1b[?1000h\x1b[?1006h");
    let redraw = String::from_utf8(screen.redraw(false, true)).unwrap();
    assert!(
        redraw.contains("\x1b[?2004h")
            && redraw.contains("\x1b[?1h")
            && redraw.contains("\x1b[?25l")
    );
    let mut viewer = Screen::new(20, 5, 0);
    viewer.feed(redraw.as_bytes());
    assert!(viewer.reports_mouse());
    assert_eq!(
        viewer.encode_wheel(20, 5, -240, 12).as_deref(),
        Some(&b"\x1b[<77;20;5M\x1b[<77;20;5M"[..])
    );
    assert_eq!(viewer.encode_wheel(21, 5, 120, 0), None);
    viewer.feed(b"\x1b[?1006l");
    assert_eq!(
        viewer.encode_wheel(20, 5, 120, 16).as_deref(),
        Some(&b"\x1b[Mp4%"[..])
    );
    viewer.resize(250, 5);
    assert_eq!(viewer.encode_wheel(250, 5, 120, 0), None);
    viewer.feed(b"\x1b[?1005h");
    assert_eq!(
        viewer.encode_wheel(250, 5, 120, 0).as_deref(),
        Some("\x1b[M`Ě%".as_bytes())
    );
}

#[test]
fn blank_grid_tails_do_not_scroll_old_content_when_the_viewer_is_shorter() {
    // TERM-22, TERM-33: the CLI starts at 80x24; the first Attach grows the canonical grid before its redraw.
    let mut source = Screen::new(80, 24, 1000);
    for n in 1..=40 {
        source.feed(format!("HIST-{n:04}\r\n").as_bytes());
    }
    source.feed(b"\x1b[H\x1b[0JFRAME-1\r\nINPUT-1");
    source.resize(104, 59);
    assert_eq!(source.scrollback_rows(), 0);

    let mut equal_size = Screen::new(104, 59, 1000);
    equal_size.feed(&source.redraw(true, true));
    assert_eq!(equal_size.view(), source.view());
    assert_eq!(equal_size.cursor(), source.cursor());

    // A public VS Code dimension override cannot enlarge a pane that is already 57 rows.
    let mut viewer = Screen::new(104, 57, 1000);
    viewer.feed(&source.redraw(true, true));
    let next = b"\x1b[H\x1b[0JFRAME-2\r\nINPUT-2";
    source.feed(next);
    viewer.feed(next);
    source.resize(108, 57);
    viewer.resize(108, 57);
    viewer.feed(&source.redraw(true, false));

    assert_eq!(
        viewer.scrollback_rows(),
        0,
        "cleared grid tails are not history"
    );
    assert_eq!(viewer.text(1000), source.text(1000));
    assert_eq!(viewer.cursor(), source.cursor());
}

#[test]
fn a_redraw_keeps_styled_or_wrapped_tail_rows() {
    // TERM-22: a space with a background, decoration, link, or wrap is not an omitted tail.
    for content in [
        &b"\x1b[5;1H\x1b[44m \x1b[0m"[..],
        &b"\x1b[5;1H\x1b[4m \x1b[0m"[..],
        &b"\x1b[5;1H\x1b]8;;https://example.test\x1b\\ \x1b]8;;\x1b\\"[..],
        &b"\x1b[4;1H           "[..],
    ] {
        let mut source = Screen::new(10, 5, 100);
        source.feed(content);
        let mut viewer = Screen::new(10, 5, 100);
        viewer.feed(b"old content");
        viewer.feed(&source.redraw(false, true));
        assert_eq!(viewer.view(), source.view());
        assert_eq!(viewer.cursor(), source.cursor());
    }
}

#[test]
fn a_redraw_replaying_history_keeps_its_blank_grid_tail() {
    // TERM-33: replay still needs the whole grid to push the selected history above it.
    let mut source = Screen::new(20, 4, 100);
    for n in 0..10 {
        source.feed(format!("row-{n}\r\n").as_bytes());
    }
    source.feed(b"\x1b[H\x1b[0Jcurrent");
    let history = source.scrollback_rows();
    assert!(history > 0);
    let redraw = source.redraw(false, true);
    assert_eq!(
        redraw.iter().filter(|&&byte| byte == b'\n').count(),
        history + 3
    );
    let mut viewer = Screen::new(20, 4, 100);
    viewer.feed(&redraw);
    assert_eq!(viewer.text(100), source.text(100));
    assert_eq!(viewer.view(), source.view());
    assert_eq!(viewer.cursor(), source.cursor());
}

#[test]
fn a_redraw_kept_over_the_viewer_s_scrollback_adds_no_rows_to_it() {
    let mut screen = Screen::new(20, 4, 100);
    assert!(screen.title_output().is_empty());
    for n in 0..10 {
        screen.feed(format!("line {n}\r\n").as_bytes());
    }
    let mut viewer = Screen::new(20, 4, 100);
    viewer.feed(&screen.redraw(false, true));
    let shown = viewer.text(100);
    // A reconnecting viewer that keeps its scrollback gets the visible rows only.
    viewer.feed(&screen.redraw(true, false));
    assert_eq!(
        viewer.text(100),
        shown,
        "redrawing the visible rows must not move them into the viewer's scrollback"
    );

    for (cols, rows) in [(20, 6), (24, 4)] {
        let mut viewer = Screen::new(cols, rows, 100);
        viewer.feed(&screen.redraw_in_viewport(true, true));
        let history = viewer.scrollback_rows();
        let main = viewer.text(100);
        screen.feed(b"\x1b[?1049h\x1b[H\x1b[44mold frame\x1b[0m\x1b]2;attach\x07");
        viewer.feed(b"\x1b[?1049h");
        let frame = screen.redraw_for_attach(true, false);
        assert!(frame.ends_with(&screen.title_output()));
        let attached = viewer.feed(&frame);
        assert_eq!(attached.title_change.as_deref(), Some("attach"));
        screen.feed(
            "\x1b[2;1H01234567890123456789\x1b[H\x1b[Ka\t界\x1b[?1h\x1b]2;updated\x07".as_bytes(),
        );
        let frame = screen.redraw_in_viewport_update();
        assert!(frame.ends_with(&screen.title_output()));
        let updated = viewer.feed(&frame);
        assert!(viewer.on_alternate_screen());
        assert!(viewer.application_cursor_keys());
        assert_eq!(viewer.cursor(), screen.cursor());
        assert_eq!(updated.title_change.as_deref(), Some("updated"));
        assert_eq!(viewer.text(10), vec!["a       界", "01234567890123456789"]);
        viewer.feed(b"\x1b[?1049l");
        assert_eq!(viewer.scrollback_rows(), history);
        assert_eq!(viewer.text(100), main);
        let return_to_main = b"\x1b]9;4;1;50\x07\x1b[?1049l\x1b]2;main\x07\x1b]9;4;0;0\x1b\\";
        let fed = screen.feed(return_to_main);
        assert!(fed.redraw_viewers);
        assert_eq!(fed.viewer_output, return_to_main);
        assert_eq!(fed.native_activity, b"\x1b]9;4;1;50\x07\x1b]9;4;0;0\x1b\\");
        assert_eq!(screen.title_output(), b"\x1b]2;main\x1b\\");
    }
}

#[test]
fn closing_a_synchronized_update_sends_the_glyph_with_the_applied_title() {
    let mut screen = Screen::new(20, 4, 100);
    screen.feed(b"\x1b]7501;?\x07\x1b]2;Old\x07");
    let opening = b"\x1b[?2026h\x1b]2;New\x07";
    let opened = screen.feed(opening);
    assert_eq!(opened.viewer_output, opening);
    assert!(opened.title_change.is_none());

    assert!(screen.set_status_glyph(Some("*".into())).is_empty());
    let closed = screen.feed(b"\x1b[?2026l");
    assert_eq!(closed.viewer_output, b"\x1b[?2026l\x1b]2;* New\x1b\\");
    assert_eq!(closed.title_change.as_deref(), Some("New"));
    assert!(screen.feed(b"").viewer_output.is_empty());
}

#[test]
fn ending_a_synchronized_update_at_its_deadline_sends_the_current_glyph_and_title() {
    let mut screen = Screen::new(20, 4, 100);
    screen.feed(b"\x1b]7501;?\x07\x1b]2;Old\x07");
    screen.feed(b"\x1b[?2026h");
    assert!(screen.set_status_glyph(Some("*".into())).is_empty());
    assert_eq!(screen.feed(b"\x1bH").viewer_output, b"\x1bH");
    assert!(screen.synchronized_update_deadline().is_some());
    let held = screen.feed(b"\x1b]2;New\x07");
    assert_eq!(held.viewer_output, b"\x1b]2;* New\x07");
    assert!(held.title_change.is_none());

    let ended = screen.end_synchronized_update();
    assert_eq!(ended.viewer_output, b"\x1b]2;* New\x1b\\");
    assert_eq!(ended.title_change.as_deref(), Some("New"));
    assert!(screen.synchronized_update_deadline().is_none());
    assert!(screen.end_synchronized_update().viewer_output.is_empty());
}

#[test]
fn viewer_output_decorates_each_title_with_the_current_status_glyph() {
    let mut screen = Screen::new(20, 4, 100);
    screen.feed(b"\x1b]7501;?\x07");
    let native = b"a\x1b]0;first\x07b\x1b]2;second;part\x1b\\c";
    let fed = screen.feed(native);
    assert_eq!(fed.viewer_output, native);
    assert_eq!(fed.title_change.as_deref(), Some("second;part"));

    assert_eq!(
        screen.set_status_glyph(Some("◐".into())),
        "\x1b]2;◐ second;part\x1b\\".as_bytes()
    );
    assert!(screen.set_status_glyph(Some("◐".into())).is_empty());
    let fed = screen.feed(native);
    assert_eq!(
        fed.viewer_output,
        "a\x1b]0;◐ first\x07b\x1b]2;◐ second;part\x1b\\c".as_bytes()
    );
    assert_eq!(fed.title_change.as_deref(), Some("second;part"));
    let fed = screen.feed(b"\x1b]2;split\x1b");
    assert!(fed.viewer_output.is_empty());
    assert_eq!(fed.title_change.as_deref(), Some("split"));
    let fed = screen.feed(b"\\");
    assert_eq!(fed.viewer_output, "\x1b]2;◐ split\x1b\\".as_bytes());
    assert!(fed.title_change.is_none());
    assert_eq!(screen.set_status_glyph(None), b"\x1b]2;split\x1b\\");
    assert!(screen.set_status_glyph(None).is_empty());
    assert_eq!(screen.feed(native).viewer_output, native);
}

#[test]
fn viewer_titles_use_one_status_glyph_when_the_cli_already_supplies_it() {
    let mut screen = Screen::new(20, 4, 100);
    screen.feed(b"\x1b]7501;?\x07");
    let native = "\x1b]2;✳ Claude Code\x1b\\".as_bytes();
    assert_eq!(screen.feed(native).viewer_output, native);
    assert_eq!(screen.set_status_glyph(Some("✳".into())), native);
    assert_eq!(screen.title_output(), native);
    for redraw in [
        screen.redraw(false, true),
        screen.redraw_for_attach(false, true),
        screen.redraw_in_viewport(false, true),
        screen.redraw_in_viewport_update(),
    ] {
        assert!(redraw.ends_with(native));
    }

    let matching = "\x1b]0;✳ Claude Code\x07\x1b]2;✳ Claude Code\x1b\\".as_bytes();
    assert_eq!(screen.feed(matching).viewer_output, matching);
    assert_eq!(screen.set_status_glyph(None), native);
    assert_eq!(screen.set_status_glyph(Some("✳".into())), native);

    let titles = "\x1b]0;◐ Claude Code\x07\x1b]2;✳Claude Code\x1b\\".as_bytes();
    assert_eq!(
        screen.feed(titles).viewer_output,
        "\x1b]0;✳ ◐ Claude Code\x07\x1b]2;✳ ✳Claude Code\x1b\\".as_bytes()
    );
    let plain = screen.feed(b"\x1b]2;Claude Code\x1b\\");
    assert_eq!(plain.viewer_output, native);
    assert_eq!(plain.title_change.as_deref(), Some("Claude Code"));
}

#[test]
fn blank_titles_leave_viewers_without_a_cli_title_alone() {
    let mut screen = Screen::new(20, 4, 100);
    assert!(screen.set_status_glyph(Some("✳".into())).is_empty());
    assert!(screen.title_output().is_empty());
    let fed = screen.feed(b"\x1b[22;0t\x1b]0;\x07\x1b]2;\x1b\\");
    assert_eq!(fed.viewer_output, b"\x1b[22;0t");
    assert_eq!(fed.title_change.as_deref(), Some(""));
    assert!(screen.title_output().is_empty());
    assert!(screen.set_status_glyph(Some("◐".into())).is_empty());

    let blank = b"\x1b]2;   \x1b\\";
    assert!(screen.feed(blank).viewer_output.is_empty());
    // Seeding a saved title keeps its spaces, which the OSC parser would trim.
    screen.restore_title("   ");
    assert!(screen.title_output().is_empty());
    for redraw in [
        screen.redraw(false, false),
        screen.redraw_for_attach(false, false),
        screen.redraw_in_viewport(false, false),
        screen.redraw_in_viewport_update(),
        screen.redraw_with_all_scrollback(),
    ] {
        assert!(!redraw.windows(4).any(|bytes| bytes == b"\x1b]2;"));
    }
    assert!(screen.set_status_glyph(Some("◑".into())).is_empty());

    screen.feed(b"\x1b]7501;?\x07");
    assert_eq!(
        screen.feed(b"\x1b]2;topic\x07").viewer_output,
        "\x1b]2;◑ topic\x07".as_bytes()
    );
    let reset = screen.feed(b"\x1b[23;0t");
    assert_eq!(reset.viewer_output, b"\x1b[23;0t");
    assert_eq!(reset.title_change.as_deref(), Some(""));
    assert!(screen.title_output().is_empty());
    assert!(screen.set_status_glyph(None).is_empty());
}

#[test]
fn a_blank_title_resets_a_live_viewer_after_a_nonblank_title() {
    let mut screen = Screen::new(20, 4, 100);
    let title = screen.feed(b"\x1b]0;\x07\x1b]2;topic\x07");
    assert_eq!(title.viewer_output, b"\x1b]2;topic\x07");

    let reset = screen.feed(b"\x1b]0;\x07\x1b]2;\x1b\\");
    assert_eq!(reset.viewer_output, b"\x1b]0;\x07");
    assert_eq!(reset.title_change.as_deref(), Some(""));
    assert!(screen.title_output().is_empty());

    assert!(screen.set_status_glyph(Some("*".into())).is_empty());
    screen.feed(b"\x1b]7501;?\x07");
    let batch = screen.feed(b"\x1b]0;topic\x07\x1b]2;   \x1b\\\x1b]0;\x07");
    assert_eq!(batch.viewer_output, b"\x1b]0;* topic\x07\x1b]2;   \x1b\\");
    assert_eq!(batch.title_change.as_deref(), Some(""));
}

#[test]
fn trust_title_stays_plain_until_the_cli_sets_a_title_after_negotiating() {
    let mut screen = Screen::new(20, 4, 100);
    let process_title = b"\x1b]0;claude\x07";
    let plain = b"\x1b]2;claude\x1b\\";
    assert_eq!(screen.feed(process_title).viewer_output, process_title);
    let reported = screen.feed(b"\x1b]7501;state=idle\x07");
    assert!(reported.viewer_output.is_empty());
    assert!(screen.set_status_glyph(Some("✳".into())).is_empty());
    let answered = screen.feed(b"\x1b]7501;?\x1b\\");
    assert!(answered.viewer_output.is_empty());
    assert!(!answered.query_replies.is_empty());
    assert_eq!(screen.title_output(), plain);
    let blocked = screen.feed(b"\x1b]7501;state=blocked:kind=permission\x07");
    assert!(blocked.viewer_output.is_empty());
    assert_eq!(screen.title_output(), plain);
    for redraw in [
        screen.redraw(false, true),
        screen.redraw_for_attach(false, true),
        screen.redraw_for_attach(true, true),
        screen.redraw_in_viewport(false, true),
        screen.redraw_in_viewport_update(),
    ] {
        assert!(redraw.ends_with(plain));
    }

    let checkpoint = screen.redraw_with_all_scrollback();
    let mut restored = Screen::new(20, 4, 100);
    restored.feed(&checkpoint);
    restored.restore_title("claude");
    assert!(restored.set_status_glyph(Some("✳".into())).is_empty());
    assert_eq!(restored.title_output(), plain);
    for screen in [&mut screen, &mut restored] {
        let fed = screen.feed(b"\x1b]0;Claude Code\x07");
        assert_eq!(fed.viewer_output, "\x1b]0;✳ Claude Code\x07".as_bytes());
        assert_eq!(fed.title_change.as_deref(), Some("Claude Code"));
    }
}

#[test]
fn titles_in_one_feed_follow_the_query_in_stream_order() {
    let mut screen = Screen::new(20, 4, 100);
    screen.set_status_glyph(Some("✳".into()));
    let fed = screen.feed(b"\x1b]0;claude\x07\x1b]7501;?\x07\x1b]2;Claude Code\x1b\\");
    assert_eq!(
        fed.viewer_output,
        "\x1b]0;claude\x07\x1b]2;✳ Claude Code\x1b\\".as_bytes()
    );
    assert_eq!(fed.title_change.as_deref(), Some("Claude Code"));
}

#[test]
fn replayed_restart_requires_fresh_title_negotiation() {
    let mut screen = Screen::new(20, 4, 100);
    screen.feed(b"\x1b]7501;?\x07\x1b]2;old topic\x07");
    let checkpoint = screen.redraw_with_all_scrollback();
    assert_eq!(
        screen.set_status_glyph(Some("✳".into())),
        "\x1b]2;✳ old topic\x1b\\".as_bytes()
    );
    let leave = screen.leave_for_restart();
    screen.feed(&leave);
    let reset = screen.reset_for_restart();
    let mut replay = Screen::new(20, 4, 100);
    replay.feed(&checkpoint);
    replay.feed(&leave);
    for screen in [&mut screen, &mut replay] {
        let restarted = screen.feed(&reset);
        assert!(restarted.query_replies.is_empty());
        assert!(restarted.status.is_empty());
        assert_eq!(screen.title_output(), b"\x1b]2;old topic\x1b\\");
        assert!(screen.set_status_glyph(Some("◑".into())).is_empty());
        let next_title = b"\x1b]0;claude\x07";
        assert_eq!(screen.feed(next_title).viewer_output, next_title);
        assert_eq!(screen.title_output(), b"\x1b]2;claude\x1b\\");
        let negotiated = screen.feed(b"\x1b]7501;?\x07\x1b]2;new topic\x07");
        assert_eq!(
            negotiated.viewer_output,
            "\x1b]2;◑ new topic\x07".as_bytes()
        );
    }
}

#[test]
fn viewer_redraws_write_the_glyph_and_a_checkpoint_keeps_the_cli_title() {
    let mut screen = Screen::new(20, 4, 100);
    screen.feed(b"\x1b]7501;?\x07");
    let mut before_title = Screen::new(20, 4, 100);
    before_title.feed(&screen.redraw_with_all_scrollback());
    assert!(before_title.set_status_glyph(Some("◑".into())).is_empty());
    assert_eq!(
        before_title.feed(b"\x1b]2;topic\x07").viewer_output,
        "\x1b]2;◑ topic\x07".as_bytes()
    );

    screen.feed(b"\x1b]2;topic\x07");
    let native = b"\x1b]2;topic\x1b\\";
    let checkpoint = screen.redraw_with_all_scrollback();

    let decorated = "\x1b]2;◑ topic\x1b\\".as_bytes();
    assert_eq!(screen.set_status_glyph(Some("◑".into())), decorated);
    assert_eq!(screen.title_output(), decorated);
    for redraw in [
        screen.redraw(false, true),
        screen.redraw_for_attach(false, true),
        screen.redraw_for_attach(true, true),
        screen.redraw_in_viewport(false, true),
        screen.redraw_in_viewport_update(),
    ] {
        assert!(redraw.ends_with(decorated));
    }
    assert_eq!(screen.redraw_with_all_scrollback(), checkpoint);
    let mut restored = Screen::new(20, 4, 100);
    let fed = restored.feed(&checkpoint);
    assert_eq!(fed.title_change.as_deref(), Some("topic"));
    restored.restore_title("topic");
    assert_eq!(restored.title_output(), native);
    assert_eq!(restored.set_status_glyph(Some("◑".into())), decorated);
    assert!(restored.feed(b"\x1b]7501;?\x07").viewer_output.is_empty());
    assert_eq!(restored.title_output(), decorated);
}

#[test]
fn frame_writes_follow_printed_rows_through_scrolling() {
    for (scroll, row) in [
        (&b"\x1b[4;1H\n\x1b[2;4H"[..], 1),
        (&b"\x1b[1;1H\x1bM\x1b[4;4H"[..], 3),
    ] {
        for fresh in [false, true] {
            let mut screen = Screen::new(8, 4, 0);
            screen.feed(b"\x1b[3;3Hx");
            screen.mark_pending_frame_earlier();
            if fresh {
                screen.feed(b"\x1b[3;3Hx");
            }
            screen.feed(scroll);
            let view = screen.view();
            assert_eq!(view.rows[row][2].text(), "x");
            assert_eq!(
                screen.frame_row_writes(row) == crate::CursorRowWrites::Current,
                fresh
            );
            assert_eq!(screen.frame_printed_cell(row, 2), fresh);
        }
    }
}

#[test]
fn a_redraw_with_all_scrollback_restores_every_retained_row() {
    let mut screen = Screen::new(20, 3, 2000);
    for n in 0..1500 {
        screen.feed(format!("row-{n:04} \x1b[3{}mcolour\x1b[0m\r\n", n % 8).as_bytes());
    }
    let old_checkpoint = screen.redraw_with_all_scrollback();
    screen.restore_title("native title");
    assert!(screen.feed(b"").title_change.is_none());
    let mut recovered = Screen::new(20, 3, 2000);
    recovered.feed(&old_checkpoint);
    recovered.restore_title("native title");
    let restored_title = recovered.feed(b"\x1b[22;0t\x1b]2;temporary\x07\x1b[23;0t");
    assert_eq!(restored_title.title_change.as_deref(), Some("native title"));
    let mut copy = Screen::new(20, 3, 2000);
    let restored = copy.feed(&recovered.redraw_with_all_scrollback());
    assert_eq!(restored.title_change.as_deref(), Some("native title"));
    assert_eq!(copy.text(2000), screen.text(2000));
    assert_eq!(
        copy.text(2000).first().map(String::as_str),
        Some("row-0000 colour"),
        "the oldest retained row must come back"
    );
    assert_eq!(
        copy.redraw_with_all_scrollback(),
        screen.redraw_with_all_scrollback()
    );
}

#[test]
fn a_clean_point_is_the_main_screen_between_units_outside_a_synchronized_update() {
    let mut screen = Screen::new(20, 4, 100);
    assert!(screen.at_clean_point());
    for (unfinished, rest) in [
        (&b"\x1b[3"[..], &b"1m"[..]),
        (b"\xe2\x82", b"\xac"),
        (b"\x1b]0;title", b"\x07"),
        (b"\x1b[?2026hframe", b"\x1b[?2026l"),
        (b"\x1b[?1049h", b"\x1b[?1049l"),
    ] {
        screen.feed(unfinished);
        assert!(!screen.at_clean_point(), "{unfinished:?}");
        screen.feed(rest);
        assert!(screen.at_clean_point(), "{unfinished:?}{rest:?}");
    }
}

#[test]
fn the_history_scrolled_off_the_screen_is_read_and_redrawn() {
    let mut screen = Screen::new(20, 3, 100);
    for n in 0..10 {
        screen.feed(format!("line {n}\r\n").as_bytes());
    }
    assert_eq!(screen.text(4), vec!["line 6", "line 7", "line 8", "line 9"]);
    let mut copy = Screen::new(20, 3, 100);
    copy.feed(&screen.redraw(false, true));
    assert_eq!(copy.text(20), screen.text(20));
}

/// Captures the screen state that a redraw must preserve.
fn state(
    screen: &Screen,
) -> (
    Vec<u8>,
    bool,
    Vec<String>,
    kept_modes::TabStops,
    kept_modes::ModifyOtherKeys,
) {
    let filter = &screen.modes;
    (
        screen.redraw(false, true),
        screen.on_alternate_screen(),
        screen.text(200),
        screen.tab_stops.clone(),
        filter.modify_other_keys,
    )
}

/// Checks that a redraw after `prefix`, followed by the remaining output, restores the agent's
/// state. `dirty` is the viewer's initial terminal content.
fn assert_redraw_continuation(prefix: &[u8], suffix: &[u8], cols: u16, rows: u16, dirty: &[u8]) {
    let mut source = Screen::new(cols, rows, 100);
    source.feed(prefix);
    // Do not redraw inside a synchronized update; the actor waits for the frame to finish.
    if source.synchronized_update_deadline().is_some() {
        return;
    }
    let mut viewer = Screen::new(cols, rows, 100);
    viewer.feed(dirty);
    viewer.feed(&source.redraw(false, true));
    let fed = source.feed(suffix);
    viewer.feed(
        if fed.redraw_viewers {
            source.redraw(false, true)
        } else {
            fed.viewer_output
        }
        .as_slice(),
    );
    let shown = |bytes: &[u8]| {
        String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(60)..]).into_owned()
    };
    assert_eq!(
        state(&viewer),
        state(&source),
        "after {:?}, then {:?}",
        shown(prefix),
        shown(suffix)
    );
    let mut whole = Screen::new(cols, rows, 100);
    whole.feed(&[prefix, suffix].concat());
    assert_eq!(
        state(&source),
        state(&whole),
        "source state differs after prefix {:?}",
        shown(prefix)
    );
}

/// Runs [`assert_redraw_continuation`] at every split of `stream`.
fn assert_redraw_at_every_split(stream: &[u8], cols: u16, rows: u16, dirty: &[u8]) {
    for split in 0..=stream.len() {
        assert_redraw_continuation(&stream[..split], &stream[split..], cols, rows, dirty);
    }
}

#[test]
fn redraw_preserves_state_for_continued_output() {
    let dirty: &[u8] =
        b"\x1b[>4;2m\x1b[3g\x1b[1;3H\x1bH\x1b[?1049h\x1b[33mold\x1b(0\x0e\x1b[2;3r\x1b[?\
          6h\x1b[4h\x1b]8;;http://old\x1b\\x";
    let streams: [&[u8]; 17] = [
        // The active pen must keep subsequent text red.
        b"hello \x1b[31mred \x1b[1;4;38;2;1;2;3;48;5;200mmore\x1b[0m plain",
        // Split an escape sequence or UTF-8 character.
        b"before\x1b[31mAFTER \xe4\xbd\xa0\xe5\xa5\xbd \x1b]0;title\x07 done",
        // Leave an alternate screen that the viewer never entered, then enter it again.
        b"main\x1b[?1049hALT\x1b[?1049lMAIN\x1b[?1049hagain",
        // Preserve soft wraps in the screen and scrollback, including a pending wrap at the
        // margin.
        b"0123456789abcdef\r\n0123456789",
        b"one\r\ntwo\r\n0123456789abcdefghijklmnopqrstuvwxyz\r\nend 0123456789",
        // Preserve the scrolling region and origin mode.
        b"\x1b[2;4rtop\x1b[4;1Hx\ny\nz\n\x1b[?6h\x1b[1;1Hin",
        // Preserve line-drawing charsets in G0 and G1, selected by SO and SI.
        b"\x1b(0lqqk\x1b(B \x1b)0\x0eabc\x0fdef",
        // Restore the saved cursor with its pen and charset.
        b"\x1b[3;3H\x1b[1m\x1b7\x1b[0m\x1b[5;5Hx\x1b8y",
        // Preserve insert and newline modes with wrapping disabled.
        b"abcdef\x1b[1;2H\x1b[4hXY\x1b[4l\x1b[20hl1\nl2\x1b[20l\x1b[?7l0123456789abcdef",
        // Preserve hyperlinks, including one open at the split.
        b"\x1b]8;id=1;http://a\x1b\\link\x1b]8;;\x1b\\ \x1b]8;;http://b\x1b\\open",
        // Filter terminal queries from viewer output.
        b"q\x1b[6nr\x1b[cs\x1b]11;?\x07t",
        // Preserve a synchronized update.
        b"\x1b[?2026hframe\r\nline\x1b[?2026l after",
        // Preserve tab stops after clearing, setting, and clearing them again.
        b"A\x1b[3g\tZ\r\x1b[5G\x1bH\x1b[8G\x1bH\r\tB\tC\x1b[5G\x1b[g\r\tD",
        // Apply a shift to G1 immediately, even inside a CSI sequence.
        b"\x1b)0\x1b[\x0emqq\x0fqq",
        // Preserve modifyOtherKeys through set, reset, and disable sequences.
        b"A\x1b[>4;2mB\x1b[>4mC\x1b[>4;1mD\x1b[>4nE\x1b[>4;2mF",
        // Set tab stops at the cursor position inside synchronized updates, including an update
        // that returns to the main screen.
        b"\x1b[?2026h\x1b[3g\x1b[1;6H\x1bH\x1b[?2026l\r\tZ",
        b"MAIN\x1b[?1049hALT\x1b[?2026h\x1b[?1049l\x1bH\x1b[?2026lTAIL",
    ];
    for stream in streams {
        assert_redraw_at_every_split(stream, 10, 5, b"");
        assert_redraw_at_every_split(stream, 10, 5, dirty);
    }
}

/// modifyOtherKeys distinguishes a level, including zero, from the terminal's initial setting
/// and from disabled. A redraw must preserve the selected state.
#[test]
fn a_redraw_restores_the_modify_other_keys_state_the_program_left() {
    use kept_modes::ModifyOtherKeys::{Disabled, Initial, Level};
    let cases: [(&[u8], kept_modes::ModifyOtherKeys, &[u8]); 7] = [
        (b"", Initial, b""),
        (b"\x1b[>4;2m", Level(2), b"\x1b[>4;2m"),
        (b"\x1b[>4;0m", Level(0), b"\x1b[>4;0m"),
        (b"\x1b[>4;2m\x1b[>4m", Initial, b""),
        (b"\x1b[>4;2m\x1b[>m", Initial, b""),
        (b"\x1b[>4;2m\x1b[>4n", Disabled, b"\x1b[>4n"),
        (b"\x1b[>4;2m\x1bc", Initial, b""),
    ];
    for (written, state, restored) in cases {
        let mut screen = Screen::new(20, 4, 100);
        screen.feed(written);
        assert_eq!(
            screen.modes.modify_other_keys,
            state,
            "{}",
            String::from_utf8_lossy(written)
        );
        let redraw = screen.redraw(false, false);
        // Reset to the viewer's initial setting, then restore the CLI's selected state.
        let reset = redraw
            .windows(5)
            .position(|w| w == b"\x1b[>4m")
            .expect("redraw must reset modifyOtherKeys before restoring its state");
        let after = &redraw[reset + 5..];
        let set: Vec<&[u8]> = [&b"\x1b[>4;"[..], &b"\x1b[>4n"[..]]
            .into_iter()
            .filter(|seq| after.windows(seq.len()).any(|w| w == *seq))
            .collect();
        if restored.is_empty() {
            assert!(
                set.is_empty(),
                "{}: redraw must preserve the initial modifyOtherKeys setting",
                String::from_utf8_lossy(written)
            );
        } else {
            assert!(
                after.windows(restored.len()).any(|w| w == restored),
                "{}: not restored",
                String::from_utf8_lossy(written)
            );
        }
    }
}

/// A redraw gives a viewer the kitty keyboard flags in force on the screen in use, as the CLI
/// left them with pushes, pops and changes, each screen keeping its own, so that a viewer that
/// comes later encodes keys as one that saw them. The CLI's query for the flags stays
/// unanswered and unseen, and its push reaches viewers.
#[test]
fn a_redraw_restores_the_kitty_keyboard_flags_the_program_left() {
    let cases: [(&[u8], u8, u8); 10] = [
        (b"", 0, 0),
        (b"\x1b[>7u", 7, 0),
        (b"\x1b[>7u\x1b[>1u\x1b[<u", 7, 0),
        (b"\x1b[>7u\x1b[<5u", 0, 0),
        (b"\x1b[=5u\x1b[>7u\x1b[<u", 5, 0),
        (b"\x1b[>1u\x1b[=4;2u", 5, 0),
        (b"\x1b[>7u\x1b[=2;3u", 5, 0),
        (b"\x1b[>7u\x1b[?1049h\x1b[>3u", 7, 3),
        (b"\x1b[>7u\x1b[?1049h\x1b[>3u\x1b[?1049l", 7, 3),
        (b"\x1b[>7u\x1b[?1049h\x1b[>3u\x1bc", 0, 0),
    ];
    for (written, main, alternate) in cases {
        let shown = String::from_utf8_lossy(written);
        let mut screen = Screen::new(20, 4, 100);
        screen.feed(written);
        let keyboard = &screen.modes.keyboard;
        assert_eq!(
            (keyboard.main(), keyboard.alternate()),
            (main, alternate),
            "{shown}"
        );
        let (in_force, viewer_in_force): (u8, fn(&Screen) -> u8) = if screen.on_alternate_screen() {
            (alternate, |viewer| viewer.modes.keyboard.alternate())
        } else {
            (main, |viewer| viewer.modes.keyboard.main())
        };
        let redraw = screen.redraw(false, false);
        let restored = format!("\x1b[={in_force};1u");
        assert!(
            redraw
                .windows(restored.len())
                .any(|w| w == restored.as_bytes()),
            "{shown}: {}",
            String::from_utf8_lossy(&redraw)
        );
        let mut viewer = Screen::new(20, 4, 100);
        viewer.feed(&redraw);
        assert_eq!(
            viewer_in_force(&viewer),
            in_force,
            "{shown}: a viewer of the redraw"
        );
    }
    let fed = Screen::new(20, 4, 100).feed(b"\x1b[>7u\x1b[?u");
    assert!(
        fed.query_replies.is_empty(),
        "{:?}",
        String::from_utf8_lossy(&fed.query_replies)
    );
    assert_eq!(fed.viewer_output, b"\x1b[>7u");
}

/// A tab-stop change inside a synchronized update must not expose a partial frame.
#[test]
fn a_tab_stop_inside_an_update_leaves_the_update_open() {
    let mut screen = Screen::new(20, 4, 100);
    screen.feed(b"\x1b[?2026hhalf\x1bH");
    assert!(
        screen.synchronized_update_deadline().is_some(),
        "the update must remain open after setting a tab stop"
    );
    screen.feed(b" frame\x1b[?2026l");
    assert!(screen.synchronized_update_deadline().is_none());
    assert_eq!(screen.text(1), vec!["half frame"]);
}

#[test]
fn a_redraw_inside_an_unfinished_sequence_continues_correctly() {
    let long = |start: &[u8], filler: u8, count: usize| [start, &vec![filler; count]].concat();
    let cases: Vec<(Vec<u8>, &[u8])> = vec![
        // Drop an oversized string as a whole.
        (long(b"\x1b]0;", b'a', 65_540), b"TAIL\x07Z"),
        (long(b"\x1b]52;c;", b'a', 1_100_000), b"TAIL\x1b\\Z"),
        // Hold a long CSI sequence until complete.
        (long(b"\x1b[", b'0', 300), b"mZ"),
        // Apply a C0 control inside a sequence exactly once.
        (b"A\x1b[31\n".to_vec(), b"mB"),
        (b"A\x1b(\n".to_vec(), b"0q"),
        // ESC abandons the pending sequence; CAN and SUB cancel it and take effect themselves.
        (b"A\x1b[31\x1b".to_vec(), b"[32mB"),
        (b"A\x1b[3\x18".to_vec(), b"1mB"),
        (b"A\x1b[3\x1a".to_vec(), b"1mB"),
        // ESC ends a string even without ST.
        (b"A\x1b]0;t\x1b".to_vec(), b"[1mZ"),
    ];
    for (prefix, suffix) in cases {
        assert_redraw_continuation(&prefix, suffix, 40, 8, b"");
        assert_redraw_continuation(&prefix, suffix, 40, 8, b"\x1b[?1049h\x1b[33mold");
    }
}

/// A tab only moves the cursor, so readers and viewers get what the screen shows without it. The
/// terminal itself keeps the tab in the blank cell it started at.
#[test]
fn a_tab_kept_in_a_cell_draws_nothing() {
    let cases: [(&[u8], &[u8]); 6] = [
        (b"a\tb", b"a\x1b[9Gb"),
        // To a row's end, as Antigravity moves there to erase it.
        (
            b"  Line 2 of the message\r\t\t\x1b[K\x08",
            b"  Line 2 of the message\x1b[17G\x1b[K\x08",
        ),
        // From cells that draw without a character.
        (
            b"\x1b[7m          \x1b[0m\r\tX",
            b"\x1b[7m          \x1b[0m\x1b[9GX",
        ),
        (
            b"\x1b[44;4m          \x1b[0m\r\tX",
            b"\x1b[44;4m          \x1b[0m\x1b[9GX",
        ),
        // Past a row's last drawn cell.
        (b"end\t\t", b"end\x1b[17G"),
        // In rows that scrolled out of the screen.
        (
            b"\ta\r\n\tb\r\n\tc\r\n\td\r\n\te\r\n\tf",
            b"\x1b[9Ga\r\n\x1b[9Gb\r\n\x1b[9Gc\r\n\x1b[9Gd\r\n\x1b[9Ge\r\n\x1b[9Gf",
        ),
    ];
    for (tabbed, moved) in cases {
        let shown = String::from_utf8_lossy(tabbed).into_owned();
        let screen_after = |output: &[u8]| {
            let mut screen = Screen::new(24, 4, 100);
            screen.feed(output);
            screen
        };
        let (tabbed, moved) = (screen_after(tabbed), screen_after(moved));
        assert_eq!(tabbed.view(), moved.view(), "{shown:?}");
        assert_eq!(tabbed.text(50), moved.text(50), "{shown:?}");
        assert_eq!(tabbed.read(50), moved.read(50), "{shown:?}");
        assert_eq!(
            tabbed.selection_view(0).text((1, 1), (24, 4)),
            moved.selection_view(0).text((1, 1), (24, 4)),
            "{shown:?}"
        );
        let redraws = |screen: &Screen| {
            [
                screen.redraw(false, true),
                screen.redraw_in_viewport(false, true),
                screen.redraw_in_viewport_update(),
                screen.redraw_for_attach(false, true),
                screen.redraw_for_attach(true, true),
                screen.redraw_scrollback_view(0),
                screen.redraw_with_all_scrollback(),
            ]
        };
        let given = redraws(&tabbed);
        assert_eq!(given, redraws(&moved), "{shown:?}");
        for redraw in [&given[0], &given[6]] {
            let copy = screen_after(redraw);
            assert_eq!(copy.view(), tabbed.view(), "{shown:?}");
            assert_eq!(copy.text(50), tabbed.text(50), "{shown:?}");
        }
    }
}

#[test]
fn mouse_modes_put_the_active_mode_of_each_group_last() {
    let mut screen = Screen::new(10, 2, 0);
    for (output, modes) in [
        (
            b"".as_slice(),
            b"\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?1005l".as_slice(),
        ),
        (
            b"\x1b[?1000h\x1b[?1002h\x1b[?1006h",
            b"\x1b[?1000l\x1b[?1003l\x1b[?1002h\x1b[?1005l\x1b[?1006h",
        ),
        (
            b"\x1b[?1003h\x1b[?1005h",
            b"\x1b[?1000l\x1b[?1002l\x1b[?1003h\x1b[?1006l\x1b[?1005h",
        ),
    ] {
        screen.feed(output);
        assert_eq!(
            String::from_utf8(screen.mouse_modes()).unwrap(),
            String::from_utf8_lossy(modes)
        );
    }
}

#[test]
fn a_selection_takes_no_blanks_at_a_line_s_end() {
    let mut screen = Screen::new(40, 3, 0);
    screen.feed("see 你好 x   \r\nnext".as_bytes());
    let view = screen.selection_view(0);
    assert_eq!(view.text((5, 1), (40, 2)), "你好 x\nnext");
}

#[test]
fn a_cleared_screen_is_not_kept_as_scrollback() {
    let mut screen = Screen::new(20, 3, 100);
    screen.feed(b"one\r\ntwo\r\nthree\r\nfour");
    screen.feed(b"\x1b[2J\x1b[Hnext");
    assert_eq!(screen.text(10), ["one", "next"]);
}

/// A CLI measures an emoji with a skin tone or a zero width joiner sequence as one glyph two
/// columns wide, as kitty, WezTerm and Ghostty draw it. The screen keeps the whole sequence in one
/// wide cell, so the CLI's cursor and its text agree; other widths stay as they were.
#[test]
fn an_emoji_sequence_takes_the_columns_of_one_emoji() {
    let cases = [
        ("👋🏽", 2, "skin tone"),
        ("👨\u{200d}👩\u{200d}👧", 2, "zero width joiners"),
        (
            "👩\u{200d}❤\u{fe0f}\u{200d}👨",
            2,
            "a joined emoji with a presentation selector",
        ),
        ("🧪", 2, "a single emoji"),
        ("🇨🇳", 2, "a flag"),
        ("中", 2, "a CJK character"),
        ("e\u{301}", 1, "a combining accent"),
    ];
    for (text, width, what) in cases {
        let mut screen = Screen::new(20, 3, 0);
        screen.feed(format!("{text}|").as_bytes());
        assert_eq!(screen.cursor(), (width + 1, 0), "{what}");
        assert_eq!(screen.text(1), vec![format!("{text}|")], "{what}");
        let view = screen.selection_view(0);
        assert_eq!(
            view.text((1, 1), (20, 1)),
            format!("{text}|"),
            "{what}: copy"
        );
        let mut copy = Screen::new(20, 3, 0);
        copy.feed(&screen.redraw(false, true));
        assert_eq!(copy.text(1), screen.text(1), "{what}: redraw");
        assert_eq!(copy.cursor(), screen.cursor(), "{what}: redraw");
    }

    // A joiner after a letter or a modifier after a letter joins nothing.
    let mut screen = Screen::new(20, 3, 0);
    screen.feed("a\u{200d}👩|".as_bytes());
    assert_eq!(screen.cursor(), (4, 0));
    let mut screen = Screen::new(20, 3, 0);
    screen.feed("a🏽|".as_bytes());
    assert_eq!(screen.cursor(), (4, 0));
}

/// TERM-45: for a CLI that draws it so, U+FE0F leaves the emoji one column wide, while a skin tone
/// still widens it.
#[test]
fn term_45_a_screen_for_a_cli_that_draws_it_so_keeps_a_selected_emoji_narrow() {
    for (emoji, narrow, after) in [
        ("✈\u{fe0f}", true, 1),
        ("✈\u{fe0f}", false, 2),
        ("1\u{fe0f}\u{20e3}", true, 1),
        ("✌\u{1f3fd}", true, 2),
        ("😀", true, 2),
    ] {
        let mut screen = Screen::new(20, 2, 0);
        screen.set_narrow_selector(narrow);
        screen.feed(format!("{emoji}x").as_bytes());
        let view = screen.view();
        let x = view.rows[0].iter().find(|cell| cell.text() == "x").unwrap();
        assert_eq!(x.column, after, "{emoji:?} narrow {narrow}");
    }
}

/// TERM-45: a CLI that redraws only what changed counts the cell after a selected emoji as the
/// emoji's, so on its screen the selector clears an old character there and leaves the cursor.
#[test]
fn term_45_a_narrow_selected_emoji_clears_an_old_character_after_it() {
    let row = |narrow: bool, old: &str, redraw: &str| -> String {
        let mut screen = Screen::new(12, 2, 0);
        screen.set_narrow_selector(narrow);
        screen.feed(old.as_bytes());
        screen.feed(redraw.as_bytes());
        let view = screen.view();
        view.rows[0].iter().map(|cell| cell.text()).collect()
    };
    // A flag's two letters take a cell each. The emoji drawn over the first leaves out the second.
    let flag = "a \u{1f1e7}\u{1f1f7} bc";
    assert_eq!(
        row(true, flag, "\x1b[1;3H\u{2601}\u{fe0f}\x1b[1;6Hbc").trim_end(),
        "a \u{2601}\u{fe0f}  bc"
    );
    // What the CLI writes there right after still shows, with the cursor next to the emoji.
    assert_eq!(
        row(true, "abcdef", "\x1b[1;2H\u{2601}\u{fe0f}X").trim_end(),
        "a\u{2601}\u{fe0f}Xdef"
    );
    // A two-column character that starts there goes with both its cells.
    assert_eq!(
        row(true, "a \u{6f22}z", "\x1b[1;2H\u{2601}\u{fe0f}").trim_end(),
        "a\u{2601}\u{fe0f}  z"
    );
    // An emoji that is two columns wide by itself keeps what follows it.
    assert_eq!(
        row(true, "abcdef", "\x1b[1;2H\u{1f600}\u{fe0f}").trim_end(),
        "a\u{1f600}\u{fe0f}def"
    );
    // A screen that widens covers the cell with the emoji, as before.
    assert_eq!(
        row(false, "abcdef", "\x1b[1;2H\u{2601}\u{fe0f}").trim_end(),
        "a\u{2601}\u{fe0f}def"
    );
}

/// TERM-45: a CLI that draws a flag as one character two columns wide redraws it as one, so on its
/// screen the two letters share a cell, and writing over either column takes the whole flag.
#[test]
fn term_45_a_screen_for_such_a_cli_keeps_a_flag_in_one_cell() {
    let (br, pl) = ("\u{1f1e7}\u{1f1f7}", "\u{1f1f5}\u{1f1f1}");
    // The row's characters that are not blank, each with its column.
    let shown = |narrow: bool, writes: &[&str]| -> Vec<(usize, String)> {
        let mut screen = Screen::new(10, 2, 0);
        screen.set_narrow_selector(narrow);
        for bytes in writes {
            screen.feed(bytes.as_bytes());
        }
        let view = screen.view();
        view.rows[0]
            .iter()
            .filter(|cell| !cell.text().trim().is_empty())
            .map(|cell| (cell.column, cell.text().to_string()))
            .collect()
    };
    let at = |cells: &[(usize, &str)]| -> Vec<(usize, String)> {
        cells
            .iter()
            .map(|&(column, text)| (column, text.to_string()))
            .collect()
    };
    let flags = format!("a{br}{pl}z");
    assert_eq!(
        shown(true, &[&flags]),
        at(&[(0, "a"), (1, br), (3, pl), (5, "z")])
    );
    // Without it each letter has a cell of its own.
    assert_eq!(shown(false, &[&flags])[1], (1, "\u{1f1e7}".to_string()));
    // A letter written over either column leaves the other blank.
    for (column, x) in [("\x1b[1;2Hx", 1), ("\x1b[1;3Hx", 2)] {
        assert_eq!(
            shown(true, &[&flags, column]),
            at(&[(0, "a"), (x, "x"), (3, pl), (5, "z")])
        );
    }
    // As Codex redraws an emoji one column before a flag: it writes past the two columns it counts
    // as the emoji's, and the flag leaves both its cells.
    let redraw = "\x1b[1;2H\u{2601}\u{fe0f}\x1b[1;5Hd";
    assert_eq!(
        shown(true, &[&format!("a {br}b"), redraw]),
        at(&[(0, "a"), (1, "\u{2601}\u{fe0f}"), (4, "d")])
    );
    // A third letter does not join a whole flag.
    assert_eq!(
        shown(true, &[&format!("{br}\u{1f1f5}z")]),
        at(&[(0, br), (2, "\u{1f1f5}"), (3, "z")])
    );
}

/// TERM-45: only a flag's two letters written one after the other widen a cell, so a joiner between
/// them leaves a screen that does not count flags so as it was.
#[test]
fn term_45_a_joiner_between_two_flag_letters_widens_no_cell() {
    let mut screen = Screen::new(10, 2, 0);
    screen.feed("\u{1f1fa}\u{200d}\u{1f1f8}x".as_bytes());
    let view = screen.view();
    let x = view.rows[0].iter().find(|cell| cell.text() == "x").unwrap();
    assert_eq!(x.column, 1);
}

/// TERM-45: the cell cleared after a narrow emoji is blank. The CLI printed nothing there, so it
/// takes none of the style the emoji was written in, and a mark on an old space goes too.
#[test]
fn term_45_the_cell_cleared_after_a_narrow_emoji_takes_no_text_style() {
    for old in ["abcdef", "ab \u{301}def"] {
        let mut screen = Screen::new(12, 2, 0);
        screen.set_narrow_selector(true);
        screen.feed(old.as_bytes());
        screen.feed("\x1b[1;2H\x1b[4;7;9m\u{2601}\u{fe0f}\x1b[0m".as_bytes());
        use alacritty_terminal::index::{Column, Line};
        let cell = &screen.terminal.term.grid()[Line(0)][Column(2)];
        assert!(crate::read::is_blank(cell), "{old:?}: {cell:?}");
    }
}

/// U+FE0F turns a one-column emoji character into a color emoji two columns wide, as the CLIs
/// measure it and kitty, WezTerm and Ghostty draw it. The screen widens that cell. A skin tone on
/// a one-column emoji character widens it too, and the joined sequences built on them stay in it.
#[test]
fn a_presentation_selector_widens_a_one_column_emoji() {
    let cases = [
        ("❤\u{fe0f}", 2, "a heart"),
        ("⚠\u{fe0f}", 2, "a warning sign"),
        ("✔\u{fe0f}", 2, "a check mark"),
        ("➡\u{fe0f}", 2, "an arrow"),
        ("✌🏽", 2, "a skin tone on a one-column hand"),
        ("❤\u{fe0f}\u{200d}🔥", 2, "a joined heart"),
        ("🏳\u{fe0f}\u{200d}🌈", 2, "a joined flag"),
        ("1\u{fe0f}\u{20e3}", 2, "a keycap"),
        ("❤", 1, "a heart without the selector"),
        ("❤\u{fe0e}", 1, "a heart with the text selector"),
        ("a\u{fe0f}", 1, "a letter with the selector"),
    ];
    for (text, width, what) in cases {
        let mut screen = Screen::new(20, 3, 0);
        screen.feed(format!("{text}|").as_bytes());
        assert_eq!(screen.cursor(), (width + 1, 0), "{what}");
        assert_eq!(screen.text(1), vec![format!("{text}|")], "{what}");
        let view = screen.selection_view(0);
        assert_eq!(
            view.text((1, 1), (20, 1)),
            format!("{text}|"),
            "{what}: copy"
        );
        let mut copy = Screen::new(20, 3, 0);
        copy.feed(&screen.redraw(false, true));
        assert_eq!(copy.text(1), screen.text(1), "{what}: redraw");
        assert_eq!(copy.cursor(), screen.cursor(), "{what}: redraw");
    }
}

/// A widened emoji follows the rules of a wide character at the right margin.
#[test]
fn a_widened_emoji_keeps_to_the_margins() {
    // In the last column, the emoji moves to the next row like a wide character that does not fit.
    let mut screen = Screen::new(10, 3, 0);
    screen.feed("123456789❤\u{fe0f}|".as_bytes());
    assert_eq!(screen.cursor(), (3, 1));
    assert_eq!(screen.text(2), vec!["123456789❤\u{fe0f}|"]);
    let view = screen.selection_view(0);
    assert_eq!(view.text((1, 1), (10, 2)), "123456789❤\u{fe0f}|");
    let mut copy = Screen::new(10, 3, 0);
    copy.feed(&screen.redraw(false, true));
    assert_eq!(copy.text(2), screen.text(2));
    assert_eq!(copy.cursor(), screen.cursor());

    // In the column before the last, it fills the row and the next character wraps.
    let mut screen = Screen::new(10, 3, 0);
    screen.feed("12345678❤\u{fe0f}|".as_bytes());
    assert_eq!(screen.cursor(), (1, 1));
    assert_eq!(screen.text(2), vec!["12345678❤\u{fe0f}|"]);

    // Without automatic wrapping, an emoji in the last column stays one column wide.
    let mut screen = Screen::new(10, 3, 0);
    screen.feed("\x1b[?7l123456789❤\u{fe0f}".as_bytes());
    assert_eq!(screen.cursor(), (9, 0));
    assert_eq!(screen.text(1), vec!["123456789❤\u{fe0f}"]);

    // Its second column clears a wide character it overwrites.
    let mut screen = Screen::new(10, 3, 0);
    screen.feed("中中\rx❤\u{fe0f}|".as_bytes());
    assert_eq!(screen.cursor(), (4, 0));
    assert_eq!(screen.text(1), vec!["x❤\u{fe0f}|"]);
}
