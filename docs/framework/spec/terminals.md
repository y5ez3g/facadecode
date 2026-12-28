# Terminals

## Guide

Every agent's CLI runs in a terminal that no person owns. The keeper holds a copy of that terminal so the run
outlives the daemon. The daemon reads the CLI's output into a headless screen per agent (alacritty underneath,
crate `facade-screen`), writes every change to a screen log on disk, answers the CLI's terminal queries and sends
the screen to whoever watches it. This document covers how people and models see and drive that terminal:
`facade attach` and Ctrl+] to detach, `facade screen`, `facade type` and its keys, the MCP tools `read_screen`,
`type_text` and `press_keys`; who sets the window size when several people watch at once; scrolling, the mouse and
copying; terminal colors and themes; emoji widths; how the screen comes back after the daemon is replaced or
crashes; and how the CLIs differ on screen. Message delivery through the terminal belongs to `messaging.md`, and
the exact command and tool parameters to the interface documents.

```mermaid
flowchart LR
    cli[CLI] <-->|PTY| pty((terminal))
    keeper[Keeper: keeps a copy of the master, reads nothing] -.- pty
    pty <-->|output, input, size| actor
    subgraph daemon[Daemon: one actor per agent]
        actor[Agent actor] --> screen[Screen: cells, scrollback, modes]
        actor --> log[(Screen log: checkpoints and logs)]
        screen -->|query replies| actor
        actor --> viewers[Viewers: one queue per watch]
    end
    viewers -->|snapshot, output, redraw, exit| shell[facade attach]
    viewers -->|snapshot, output, redraw, exit| ext[Facade Extension]
    shell -->|raw keys, attach.resize| actor
    ext -->|keys, attach.resize with colors| actor
    tools[facade screen / type, MCP read_screen / type_text / press_keys] -->|agent.screen, agent.type| actor
```

The actor logs each piece of output, applies it to the screen and hands the parsed output to the viewers. A viewer
gets a snapshot (a redraw of the screen and its recent scrollback) and then live output. The agent's size is the
smallest console among the people watching; the actor sets it on the screen, in the log and on the terminal
together. When a daemon starts again, it rebuilds each screen from the newest checkpoint and the logs after it,
reads what the CLI wrote meanwhile and makes the CLI repaint, unless the old daemon handed over cleanly and
nothing needs a redraw.

### Rules

1. **TERM-1** `facade attach` needs an interactive terminal; without one it stops and points to `facade screen <agent>`.
2. **TERM-2** Ctrl+] detaches, whether the terminal sends it plain, in kitty or modifyOtherKeys form, or as a Windows key record. The keys typed before it go first (at most 1 s), the agent keeps running and the command exits 0.
3. **TERM-3** When the watched run ends, `facade attach` exits with the CLI's exit code (128 + n for a signal); a removed or unreachable agent ends it with 1.
4. **TERM-4** However an attachment ends, even by a signal, your terminal is restored once: main screen, modes, title, colors.
5. **TERM-5** Attach draws in your terminal's alternate screen from the first frame that shows something; a blank start keeps your shell page.
6. **TERM-6** Attach sets your terminal's mouse and cursor key modes itself and never lets the CLI erase your terminal's scrollback.
7. **TERM-7** Your terminal keeps its own title until the CLI sets one, and gets it back at the end.
8. **TERM-8** If the daemon goes away (a newer build takes over, or it crashes), Attach reconnects by itself and redraws before your keys flow again; keys typed in between are dropped and counted, never sent late.
9. **TERM-9** Only people watch terminals (the Shell and the Facade Extension); models read them with `read_screen`.
10. **TERM-10** `facade screen` prints the last 50 lines (1 to 2,000 with `--lines`) of the screen and its scrollback as plain text.
11. **TERM-11** A read joins wrapped rows, trims trailing blanks, shows a wide character once, and also works for an ended agent.
12. **TERM-12** `read_screen` gives a model the same lines with inverse and dim text marked, and says whether older lines exist or were dropped.
13. **TERM-13** `facade type` sends text and `-k` keys in the order given; text cannot hold control characters; at most 100 keys and 1 MiB.
14. **TERM-14** Keys are Enter, Esc, Tab, Shift+Tab, Backspace, Delete, the arrows, Home, End, PageUp, PageDown, Space, Ctrl+A to Ctrl+Z or one character; arrows follow the CLI's cursor key mode.
15. **TERM-15** Typed text arrives as a bracketed paste when the CLI turned bracketed paste on.
16. **TERM-16** `type_text` and `press_keys` type at once into whatever has the cursor; `text` may hold tabs and line breaks; typing that cannot start within 30 s fails.
17. **TERM-17** Keys, typing and resizes from one connection reach an agent in the order sent; a typing call is refused when the agent has no room for it, while Attach keys wait.
18. **TERM-18** A new agent gets the size of the terminal it was started from (120×30 without one); an agent started by another agent gets its parent's size.
19. **TERM-19** The smallest terminal size is 2 columns by 1 row.
20. **TERM-20** People watching one agent share one grid: the smallest width and the smallest height among them.
21. **TERM-21** When the last person with a size stops watching, the agent keeps its size.
22. **TERM-22** A size change reaches the screen, its log and the CLI together, and everyone watching gets a full redraw; a report that does not move the shared size redraws nobody. On the same-size redraw path, a frame that replays no scrollback leaves already-erased, entirely plain trailing grid rows unwritten, so their line breaks cannot push visible content into a shorter viewer's history. Styled rows, wrapped rows and their continuations remain, and cursor and terminal state are restored.
23. **TERM-23** An ended run's size never changes.
24. **TERM-24** A larger terminal shows the grid in its top left; a smaller one shows "The shared terminal size is C×R. Enlarge this terminal to see the current screen."
25. **TERM-25** You can resize only your own watch, and only of an agent you may type into.
26. **TERM-26** While the screen log is full, a new size waits for its checkpoint, and no input gets ahead of it.
27. **TERM-27** The CLI sees `TERM=xterm-256color` and `COLORTERM=truecolor`; variables naming your terminal app are removed, except `TERM_PROGRAM`.
28. **TERM-28** The mouse goes to the CLI when the CLI asks for it and the grid fits; to your terminal app in macOS Terminal, VS Code and on Windows, where Attach can read the keyboard; to Attach elsewhere.
29. **TERM-29** The wheel over a main-screen CLI scrolls its history inside Attach without typing anything; typing returns to the live screen.
30. **TERM-30** The wheel over a full-screen CLI that ignores the mouse presses Up and Down.
31. **TERM-31** A CLI that tracks the mouse gets your mouse reports, the wheel included, in its own encoding.
32. **TERM-32** Drag to select; releasing copies (clipboard and OSC 52); Ctrl+C or a right click copies again.
33. **TERM-33** A new viewer first gets the whole screen and up to 1,000 rows of scrollback, never a half-drawn frame, within 10 s.
34. **TERM-34** A viewer that falls 1 MiB behind skips the missed output and gets one full redraw.
35. **TERM-35** On a resume, viewers see the old run end; a viewer still far behind is disconnected and reconnects.
36. **TERM-36** Viewers never receive the CLI's terminal queries; the daemon answers them.
    During a daemon handover, a query may get no reply; the CLI then continues after its own timeout.
    A reply may also arrive in the middle of a person's input that spans the handover.
37. **TERM-37** `facade status <agent>` names who is attached: VS Code, or Shell and its machine.
38. **TERM-38** A start or resume from your terminal samples its colors (foreground, background, cursor, 16-color palette) for the CLI.
39. **TERM-39** The daemon answers OSC 4 queries for supplied palette indices 0 to 15. OSC 10, 11 and 12 query the
    supplied foreground, background and cursor colors. It stays silent when the requested color is missing.
40. **TERM-40** An agent without sampled colors gets no color answers, so its CLI uses its default theme; a resume with colors replaces them, one without keeps them.
41. **TERM-41** The Facade Extension can send foreground, background and cursor colors with a resize; the last editor to send them wins.
42. **TERM-42** An agent started by another agent through MCP inherits its parent's colors and size.
43. **TERM-43** Attach gives your terminal back the colors, color scheme reports and grapheme mode the CLI changed.
    Only a terminal that reports its version is asked for its grapheme mode.
44. **TERM-44** An emoji with a skin tone, or emoji joined by zero width joiners, take the columns of one emoji.
45. **TERM-45** U+FE0F after a one-column emoji character, or a skin tone on a one-column emoji, makes it two columns wide.
    Codex on Windows is the exception for U+FE0F: it counts such an emoji one column wide itself,
    writing the emoji and then its second column without moving the cursor between them, and the
    console bundled with Facade Framework hands those bytes on unchanged. Its rule says so, and its
    screen there keeps the emoji one column, clears a character left after it, and keeps a flag's two
    letters in one cell two columns wide, as that CLI counts them; a Shell Attach's own screen counts
    the same way. Codex on macOS and Linux likely writes the same bytes;
    no delivery failed there, so its screen widens as every other CLI's does.
46. **TERM-46** All other widths are alacritty's, apart from what TERM-45 says; reads, redraws and copies show each wide character once.
47. **TERM-47** Every change to a screen is written to its log before the screen takes it.
48. **TERM-48** After 4 MiB of output, a clean screen requests a checkpoint slot. The daemon takes eligible
    requests in arrival order when fewer than two checkpoints are being prepared or written. It keeps
    logging while a request waits and wakes the next request when a slot opens. Near 64 MiB a checkpoint
    is forced, with a warning of what recovery from it loses. If a retry finds its generation already
    published, the daemon checks the current log's limit again before reading output. An agent going
    quiet for takeover drops its optional request. Already started writers can finish before exit.
49. **TERM-49** A checkpoint is on disk before it is named current; recovery uses the newest readable one and replays the whole records after it.
50. **TERM-50** Without a readable checkpoint, recovery starts the screen empty and leaves unreadable files for the next attempt.
51. **TERM-51** The keeper reads nothing; a recovered agent first gets its logged size back, then the daemon reads up to 4 MiB of what the CLI wrote meanwhile, before anyone watches.
52. **TERM-52** After recovery the terminal is one column narrower until the CLI draws (at most 200 ms unless the input box needs a whole redraw); a clean handover with nothing to redraw has no nudge.
53. **TERM-53** A paste left in the input through a recovery gets no key to erase it and no resize of its own.
54. **TERM-54** A recovered screen keeps its title; the status glyph is worked out again; terminal colors are not kept.
55. **TERM-55** An ended agent's screen is read back from disk when someone asks, and leaves memory when no one does.
56. **TERM-56** Every CLI gets the same terminal; a CLI's rule only changes how its input box is read (`drawn_background_cursor` places the caret from a drawn background cell when the terminal cursor stays hidden and parked), how it is typed into, which startup menus wait, its title glyph and, on Windows, how its screen counts the columns TERM-45 names.
57. **TERM-57** While a CLI holds a synchronized update open, its input box reads as unknown and viewers wait; the daemon closes an update left open for 150 ms. Where the daemon follows what a paste draws, ending an update this way takes nothing from what earlier updates drew, and what the ended update held back counts once the CLI closes it.

### Ways in

| Entry | What it does | You get | Limits |
| --- | --- | --- | --- |
| `facade attach <agent>` | Watches the live screen, sends raw keys and the console's size | The agent full screen in your terminal | Needs a terminal; Ctrl+] detaches |
| `facade screen <agent> [--lines N]` | Reads the last N lines (`agent.screen`) | Plain text | N from 1 to 2,000, default 50 |
| `facade type <agent> (<text> \| -k <key>)...` | Types text and presses keys in order (`agent.type`) | A receipt | 100 keys, 1 MiB, no control characters in text |
| MCP `read_screen` `{agent, lines}` | Reads, as `facade screen` | Marked text, `buffer`, `older_lines`, `trimmed` | `lines` 1 to 2,000, default 50 |
| MCP `type_text` `{agent, text, enter}` | Types at the cursor | `{status: success}` | Tabs and line breaks allowed; 30 s to start |
| MCP `press_keys` `{agent, keys}` | Presses keys in order | `{status: success}` | 1 to 100 keys |
| Facade Extension | Watches with `attach`; sends keys and `attach.resize` with colors | An editor terminal per agent | Same size rules as Attach |

### Per CLI

The screen modes come from the recorded sessions in `framework/crates/rules/tests/input/` (Kiro 3.6.2, OpenCode
2.1.4, Pi 1.5.1, Qoder 1.1.98); the cursor entries from each CLI's rule in `framework/rules/<cli>.json`. "Not
recorded" means nothing in the repository shows it. Every rule sets `paste.bracketed: true`, so message deliveries
always use paste markers, while `facade type` and `type_text` bracket only when the CLI turned bracketed paste on.

| CLI | Screen, synchronized updates (DEC 2026) | Cursor the rule reads | Terminal notes and quirks |
| --- | --- | --- | --- |
| Antigravity (`agy`) | Not recorded | No cursor field | Nothing terminal-specific in its rule |
| Claude Code (`claude`) | Not recorded | Hidden terminal cursor inside a complete frame (`hidden_cursor_in_frame`). Menus can overlay the frame. | The upper input border can show history on the left or a session or custom agent name on the right (TERM-56). The title has a status glyph (`status_glyph`). First run asks "Choose the text style that looks best with your terminal". |
| Codex (`codex`) | Not recorded | No cursor field | Paced typing on Windows (`console`); hides its cursor while you browse its transcript; "Select Syntax Theme" menu |
| Copilot (`copilot`) | Not recorded | Visible terminal cursor (`hardware_cursor`); a hidden cursor parked in its rail after focus loss | Places its cursor right after closing a synchronized update |
| Devin (`devin`) | Not recorded | No cursor field | Startup question "Detected dark theme but configured for light. Switch?" |
| Grok Build (`grok`) | Not recorded | No cursor field: the terminal's own cursor where the input ends | Rounded input box with a side at each end of every row (`sides`) and a scrollbar inside the right side (`scrolled`); `Starting session…` above the box until it takes input; startup question "Do you trust the contents of this directory?"; paced typing on Windows (`console`) |
| Kiro (`kiro-cli`) | Main screen; DEC 2026; mouse modes on and off; focus reports; asks `CSI ?u` and OSC 11 | Drawn caret inside the synchronized frame (`drawn_cursor`) | Draws its hints without color when no terminal answers OSC 11 (`plain_hints`); reports state with OSC 7501 |
| Kimi Code (`kimi`) | Main screen; DEC 2026; focus and bracketed-paste modes; pushes `CSI >7u`; asks `CSI ?u` and OSC 11 | Hidden, parked terminal cursor; rule reads the unique isolated background caret space inside the frame (`drawn_background_cursor`) | Rounded frame with `│` sides and `>` prompt (`!` in shell mode); scroll counts sit on the upper and lower rules; `PI_PROGRAM_STATUS=1` enables native OSC 7501 reports, so the rule sets neither `status` nor `status_glyph` |
| Muse Code (`muse`) | Not recorded | No cursor field | Prints only changed cells and answers a resize after about 280 ms, so the recovery nudge lasts until it draws; paced typing on Windows; Theme menu |
| Oh My Pi (`omp`) | Not recorded | Visible terminal cursor (`hardware_cursor`), band layout | None recorded |
| OpenCode (`opencode`) | Alternate screen; DEC 2026; mouse; focus; DEC 2027 and 2031 | No cursor field | Asks OSC 10/11, `?2026$p`, `CSI ?u`, XTGETTCAP, `CSI 14t`, OSC 7501; one-space gap below 44 columns (`narrow_below`) |
| Pi (`pi`) | Alternate screen; DEC 2026; mouse 1000/1002/1003/1006; focus; DEC 2031; autowrap off; kitty flags pushed | Hides the terminal cursor and draws its own inverse caret (no `hardware_cursor`) | The caret identifies the input frame below the `Package Updates Available` notice, also once the notice has scrolled up so that only its last rows or its closing rule stay on the screen (TERM-56). Asks OSC 10, 11, the 16 palette colors and OSC 7501. Pi uses the emoji width patch. |
| Qoder (`qoder`) | Main screen; DEC 2026; focus reports | Hidden terminal cursor inside a complete frame (`hidden_cursor_in_frame`) | Asks `CSI ?u`, OSC 11, `CSI >q`, `CSI >4;?m`, DA1, OSC 7501; terminal-setup menu |

### Scenarios

- You run `facade attach a3` in a 150×45 terminal while a colleague watches in 80×24. Facade Framework keeps the
  agent at 80×24. You see the screen in the top left of your terminal with blank margins.
- Your colleague presses Ctrl+]. Facade Framework sets the agent to 150×45 and sends you a full redraw. You see
  the CLI repaint to fill your terminal, and your colleague sees "Detached from … The agent is still running."
- You watch alone and shrink your terminal to 70×20. Facade Framework resizes the agent to 70×20 and redraws.
  When someone at 80×24 joins, you see no change, and they see the 70×20 grid in the top left of their terminal.
- A newer build takes over while you are attached and you keep typing. Facade Framework's Attach reconnects and
  redraws. You see the screen again, then "Reconnected to …." with the warning "12 bytes typed while
  disconnected were not sent." and the tip "Check the terminal and type the missing input again if needed."
- You turn the wheel over a CLI on its main screen. Facade Framework scrolls that agent's history inside Attach
  and sends the CLI nothing. You type a key and see the live screen again.
- You start Pi from your terminal. Facade Framework samples your terminal's colors and answers Pi's questions
  for the foreground, background and palette (OSC 10, 11 and 4) with them. You see Pi use your colors wherever
  it takes them from the terminal.
- A script starts Kiro with `-d` and no terminal. Facade Framework has no colors to give, so Kiro's OSC 11
  question gets no answer. You see Kiro's hints drawn without color, which Facade Framework still reads.
- The daemon crashes while Muse Code is idle. The keeper starts a new daemon, which replays the screen log, reads
  Muse's waiting output, and narrows the terminal by one column until Muse draws. You see Muse take messages
  again without anyone attaching.
- A model calls `read_screen` on an agent that ended yesterday. Facade Framework loads the saved screen from
  disk. The model sees its last lines, with `trimmed` saying whether the oldest are gone.

### Why it works this way

- **One grid, the smallest size.** A CLI draws at one size. The smallest width and height let everyone see the
  whole screen; a larger terminal shows the grid in its top left rather than asking the CLI to draw twice.
- **The daemon answers queries, not the viewers.** CLIs ask for colors and modes at startup, often with nobody
  watching, and several viewers would answer differently. The screen answers once, in output order.
- **Attach keeps its own copy of the screen.** The Shell feeds the same output into a local `Screen`, so it can
  place the shared grid in a larger console, browse history and select text without asking the daemon.
- **Keys typed while disconnected are dropped.** They were typed against a screen the person could not see and
  could land in a menu that opened meanwhile; the notice gives the count and asks the person to retype.
- **The redraw nudge.** A replayed screen can be stale, and a recovered input box needs a whole live frame before
  a message goes in. A size change makes every CLI repaint, so the daemon narrows the terminal by one column and
  gives the size back when the CLI writes. It sends no signal itself: the size change tells the CLI (SIGWINCH
  on Unix, a console resize on Windows).
- **Emoji widths follow the CLIs.** Pi draws its own caret and counts an emoji cluster as one emoji two columns
  wide, as kitty, WezTerm and Ghostty draw it. With upstream widths the caret and the terminal cursor disagreed
  and Facade Framework could not read Pi's input box.

### Not done

- No per-viewer size: one grid per agent; a larger terminal gets margins and a smaller one a notice.
- Models never watch a terminal; they read it with `read_screen` and type with `type_text` and `press_keys`.
- Keys typed while Attach was disconnected are never replayed.
- The daemon stays silent for missing colors, OSC 4 indices above 15, OSC 13 to 19, the kitty keyboard query and ENQ.
- No scrollback for a CLI's alternate screen; the wheel there becomes arrow keys.
- No F-keys, Insert or Alt combinations through `facade type -k` and `press_keys`.
- The daemon sends no signal to make a CLI repaint; it only changes the terminal's size.
- Query replies get no queue of their own: they share the CLI's 1 MiB of waiting input, and a batch that does not
  fit is dropped and logged once (`queue_replies()`).

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| TERM-1 | WHEN `facade attach` runs without an interactive terminal on standard input and output, THE Shell MUST refuse with "'facade attach' requires an interactive terminal." and name `facade screen` for that agent. | `framework/crates/facade/src/main.rs` `require_console()`, `read_screen_tip()` | `framework/tests/tests/cli.rs` `attach_without_a_console_explains_how_to_read_the_screen` | implemented |
| TERM-2 | WHEN the person presses Ctrl+] (0x1D, kitty `CSI 93;5u`, modifyOtherKeys `CSI 27;5;93~` or a win32-input-mode key-down record of 0x1D), THE Shell MUST send the keys typed before it, waiting at most 1 s, end the attachment, print "Detached from <agent>. The agent is still running." and exit 0. | `framework/crates/facade/src/attach.rs` `detach_position()`, `is_detach_record()`, `AgentInput::detach_after_sending()`, `result_line()` | `framework/tests/tests/attach.rs` `attach_forwards_input_and_ctrl_bracket_detaches`, `detach_delivers_preceding_input`; `framework/crates/facade/src/tests/attach.rs` `the_line_before_the_screen_says_how_to_detach` | implemented |
| TERM-3 | WHEN the watched run ends, THE Shell MUST exit with the CLI's exit code, 128 plus the signal number for a signal, or 1 when no status is known; WHEN the agent is removed or cannot be reached again, THE Shell MUST exit 1. | `framework/crates/facade/src/attach.rs` `AttachEnd::code()`, `exit_code()`, `show_until_closed()` | `framework/tests/tests/attach.rs` `foreground_attach_returns_the_selected_process_exit_status`; `framework/crates/facade/src/tests/attach.rs` `the_line_after_the_screen_says_how_the_attachment_ended` | implemented |
| TERM-4 | WHEN an attachment ends for any reason, THE Shell MUST restore the person's terminal exactly once (leave the alternate screen it entered; reset pen, cursor visibility, bracketed paste, cursor keys, keypad, mouse, focus, win32-input-mode, kitty flags, modifyOtherKeys, synchronized updates, wrapping, charset and scrolling region; restore title and colors) before printing the result; WHEN a termination signal arrives, THE Shell MUST do so without waiting for queued keys and exit 128 plus the signal number. | `framework/crates/facade/src/attach.rs` `finish_attachment()`, `restoration()`, `follow_signals()` | `framework/tests/tests/attach.rs` `attach_restores_main_screen_on_detach_or_signal`, `attach_restores_bracketed_paste_and_cooked_mode_on_signal`; `framework/tests/tests/recovery.rs` `attach_ends_at_once_on_a_signal_or_ctrl_bracket_while_its_input_is_blocked` | implemented |
| TERM-5 | WHILE the agent's main screen is blank and Attach has not entered the host's alternate screen, THE Shell MUST leave the shell page on display; WHEN the first frame with main-screen content or the first alternate-screen frame arrives, THE Shell MUST enter the host's alternate screen (twice in VS Code) and draw there. | `framework/crates/facade/src/attach.rs` `Display::draw()` | `framework/tests/tests/attach.rs` `attach_keeps_the_host_page_until_a_blank_main_screen_draws`, `foreground_alternate_first_start_hands_the_same_shell_page_back` | implemented |
| TERM-6 | THE Shell MUST NOT pass the CLI's mouse modes, cursor key mode or erase of saved lines (`CSI 3 J`) to the host, and MUST write the host's mouse and cursor key modes itself, only when they change. | `framework/crates/facade/src/attach.rs` `filter_host_output()`, `Display::set_mouse()` | `framework/crates/facade/src/attach.rs` `the_host_keeps_its_saved_lines_and_mouse_modes` | implemented |
| TERM-7 | WHILE the CLI has set no title, THE Shell MUST keep the host's title; WHEN the attachment ends, THE Shell MUST clear the title only if it showed a CLI title and MUST restore the host's title from the terminal's title stack. | `framework/crates/facade/src/attach.rs` `ConsoleLease::promote()`, `restoration()` | `framework/tests/tests/attach.rs` `the_console_keeps_its_own_title_until_the_attached_cli_sets_one`, `the_host_shows_the_attached_cli_s_title_and_gets_its_own_back` | implemented |
| TERM-8 | WHEN the connection to the daemon closes, THE Shell MUST reconnect by the agent's stored reference every 500 ms within the takeover time (handover time plus 10 s), draw the new snapshot before it sends keys again, and discard and count the keys still queued or typed while disconnected, reporting the count. | `framework/crates/facade/src/attach.rs` `follow_agent()`, `reconnect_screen()`, `AgentInput::push_keys()`, `reconnected_line()` | `framework/tests/tests/recovery.rs` `attach_reconnects_without_leaving_or_duplicating_the_view`, `keys_typed_while_attach_is_disconnected_are_reported_after_the_redraw`; `framework/tests/tests/upgrade.rs` `an_attached_terminal_reconnects_through_a_takeover_and_its_keys_arrive_once` | implemented |
| TERM-9 | IF a client other than a terminal or an editor asks to watch `attach`, or a client other than a terminal asks for `attach.shell`, THEN THE daemon MUST refuse it. | `framework/crates/base/src/protocol/api_v1/daemon/registry.rs` `require_access()`, `AttachTopic`; `framework/crates/daemon/src/topics.rs` `start_attach_watch()` | none | implemented |
| TERM-10 | WHEN `facade screen <agent>` runs, THE Shell MUST print the last N logical lines (default 50, 1 to 2,000) of the screen and its scrollback as plain text, and IF there is no output, THEN print "<agent> has no terminal output yet." on standard error. | `framework/crates/facade/src/cli.rs` `Command::Screen`; `framework/crates/facade/src/commands.rs` `screen()` | `framework/tests/tests/mcp.rs` `a_long_screen_is_complete_and_inline` | implemented |
| TERM-11 | WHEN a screen is read, THE daemon MUST join wrapped rows into one line, drop blanks at line ends and empty rows at the end, give a wide character once and a tab cell as a space, and report `alternate`, `older` and `trimmed`; an ended agent's screen MUST be loaded from its files. | `framework/crates/screen/src/read.rs` `Screen::read()`, `Screen::last_lines()`; `framework/crates/daemon/src/service.rs` `read_screen_of()`; `framework/crates/daemon/src/agent/screen/mod.rs` `LoggedScreen::hold()` | `framework/crates/screen/src/tests.rs` `soft_wraps_join_into_one_logical_line`, `reads_text_and_redraws_it_identically`; `framework/tests/tests/memory.rs` `an_ended_agent_s_screen_leaves_memory_and_comes_back_when_read_or_shown` | implemented |
| TERM-12 | WHEN a model calls `read_screen`, THE daemon MUST return the same lines with `[[ ]]` around inverse text, `{{ }}` around dim text and a backslash before the screen's own `\ [ ] { }`, with `buffer`, `older_lines` and `trimmed`. | `framework/crates/base/src/texts/tools.json` `read_screen`; `framework/crates/daemon/src/mcp/verified_tools.rs` `screen()`; `framework/crates/screen/src/read.rs` `write_marked()` | `framework/crates/screen/src/tests.rs` `a_read_marks_styles_and_escapes_the_screen_s_own_marks`; `framework/tests/tests/mcp.rs` `a_long_screen_is_complete_and_inline` | implemented |
| TERM-13 | WHEN `facade type <agent>` gets text and `-k`/`--key` keys, THE Shell MUST send them in argument order as one call, and MUST refuse before contacting the daemon empty text, text with a control character, an unknown key, more than 100 keys or more than 1 MiB of input. | `framework/crates/facade/src/cli.rs` `TypeOperands::validate()`, `validate_type_text()`, `validate_type_keys()`; `framework/crates/base/src/key_input.rs` `key_problems()` | `framework/tests/tests/input.rs` `type_pastes_text_and_presses_keys`, `public_keys_have_a_limit_and_api_v1_keeps_its_existing_keys`; `framework/crates/facade/src/cli.rs` `type_rejects_return_as_an_unknown_key` | implemented |
| TERM-14 | THE daemon MUST accept the keys Enter, Esc, Tab, Shift+Tab, Backspace, Delete, Up, Down, Left, Right, Home, End, PageUp, PageDown, Space, Ctrl+A to Ctrl+Z and any single printable character, ignoring case, and MUST send arrows, Home and End as `ESC O` sequences once the CLI turned on application cursor keys and as `ESC [` sequences otherwise. | `framework/crates/base/src/key_input.rs` `NAMED_KEYS`, `public_key()`, `Key::write()` | `framework/tests/tests/input.rs` `keys_follow_the_cli_s_cursor_mode`; `framework/crates/base/src/key_input.rs` `the_mcp_schema_advertises_the_public_keys_and_limit` | implemented |
| TERM-15 | WHEN typed text goes to a CLI that turned on bracketed paste, THE daemon MUST wrap it in paste markers with line breaks as carriage returns; otherwise it MUST send the text as it is, except that on a Windows console a rule's `console.line_break` key stands in for each line break. | `framework/crates/daemon/src/agent/typist/mod.rs` `write_paste()`; `framework/crates/daemon/src/agent/actor.rs` `type_next()` | `framework/crates/daemon/src/agent/typist/mod.rs` `a_paste_is_bracketed_with_carriage_returns_only_when_the_cli_asked_for_bracketed_paste`; `framework/tests/tests/input.rs` `shell_type_writes_exact_paste_and_enter_bytes_to_its_target` | implemented |
| TERM-16 | WHEN a model calls `type_text` or `press_keys`, THE daemon MUST type at once into whatever has the cursor, allow tabs and line breaks in `text`, take 1 to 100 keys, and fail with `operation_timeout` if typing has not started within 30 s. | `framework/crates/daemon/src/mcp/verified_tools.rs` `dispatch()`, `type_into()`; `framework/crates/daemon/src/mcp/terminal_tools.rs` `check_text()`, `check_keys()` | `framework/tests/tests/mcp.rs` `press_keys_checks_normalized_batches_before_typing`, `a_relay_replay_past_its_first_deadline_writes_no_keys` | implemented |
| TERM-17 | THE daemon MUST apply Attach keys, `agent.type` calls and `attach.resize` from one connection to one agent in the order received, and WHEN the agent has no room for input (1 MiB waiting, or a size waiting to apply), MUST refuse a typing call with `capacity_exceeded` and hold Attach keys until there is room. | `framework/crates/daemon/src/server/lanes.rs` `Lanes::queue()`, `Lanes::wait_for_input()`; `framework/crates/daemon/src/delivery.rs` `hand_input()` | `framework/tests/tests/input.rs` `input_from_one_connection_preserves_order`, `one_typed_call_carries_at_most_1_mib`, `queued_calls_resume_when_input_room_returns` | implemented |
| TERM-18 | WHEN a person starts or resumes an agent from an interactive terminal, in the foreground or with `-d`, THE Shell MUST give the run that console's size, and 120×30 without a console; WHEN a managed agent starts another with MCP, THE daemon MUST give the new run the parent's size. | `framework/crates/facade/src/main.rs` `launch_console()`; `framework/crates/base/src/model/terminal.rs` `DEFAULT_TERMINAL_SIZE`; `framework/crates/daemon/src/mcp/verified_tools.rs` `start()` | none | implemented |
| TERM-19 | IF a start, resume, watch or resize names fewer than 2 columns or 1 row, THEN THE daemon MUST refuse it as an invalid argument; THE Shell MUST NOT report a console narrower than 2 columns. | `framework/crates/daemon/src/service.rs` `check_size()`; `framework/crates/base/src/protocol/api_v1/frame.rs` `Size`; `framework/crates/facade/src/attach.rs` `watch_screen()`, `Outgoing::line()` | none | implemented |
| TERM-20 | WHEN a viewer joins, reports a new size or leaves, THE daemon MUST set the agent's size to the smallest column count and the smallest row count among the live viewers that reported a size. | `framework/crates/daemon/src/agent/viewers.rs` `Viewers::shared_size()`; `framework/crates/daemon/src/agent/actor.rs` `admit_viewers()`, `resize_viewer()`, `end_turn()`, `take_size()` | `framework/tests/tests/attach.rs` `attach_views_share_the_smallest_grid_and_resize_only_owned_watches` | implemented |
| TERM-21 | WHEN no live viewer has a reported size, THE daemon MUST keep the agent's last size. | `framework/crates/daemon/src/agent/actor.rs` `take_size()` | none | implemented |
| TERM-22 | WHEN the shared size changes, THE daemon MUST resize the screen and log the size before it sets the terminal's size, and MUST send every viewer a full redraw with the new size; a report that leaves the shared size unchanged MUST NOT redraw anyone. WHEN the same-size redraw path selects no scrollback and has erased the grid, IT MUST omit trailing rows containing only default cells that neither wrap nor continue a wrapped row, while restoring cursor and terminal state. | `framework/crates/daemon/src/agent/actor.rs` `apply_requested_size()`, `resize()`; `framework/crates/daemon/src/agent/screen/mod.rs` `LoggedScreen::resize()`; `framework/crates/screen/src/redraw.rs` `write_rows()` | `framework/tests/tests/watches.rs` `screen_redraw_after_resize_carries_the_new_size`; `framework/tests/tests/recovery.rs` `a_resize_survives_the_daemon_with_what_was_drawn_at_it`; `framework/crates/screen/src/tests.rs` `blank_grid_tails_do_not_scroll_old_content_when_the_viewer_is_shorter`, `a_redraw_keeps_styled_or_wrapped_tail_rows`, `a_redraw_replaying_history_keeps_its_blank_grid_tail` | implemented |
| TERM-23 | WHILE the run is not running or its terminal is closed, THE daemon MUST NOT change the size, and MUST answer a resize with "Reopen the terminal watch to resize it". | `framework/crates/daemon/src/agent/actor.rs` `can_resize()`, `resize_viewer()` | none | implemented |
| TERM-24 | WHEN the person's console is larger than the shared grid, THE Shell MUST draw the grid at the top left and keep the margins blank; WHEN it is smaller, THE Shell MUST show "The shared terminal size is C×R. Enlarge this terminal to see the current screen." instead of the grid. | `framework/crates/facade/src/attach.rs` `fits()`, `show_too_small()`, `Display::draw()`; `framework/crates/screen/src/redraw.rs` `Screen::redraw_for_attach()`, `Screen::redraw_in_viewport_update()` | `framework/tests/tests/attach.rs` `attach_views_share_the_smallest_grid_and_resize_only_owned_watches`; `framework/crates/screen/src/tests.rs` `a_redraw_kept_over_the_viewer_s_scrollback_adds_no_rows_to_it` | implemented |
| TERM-25 | IF `attach.resize` names anything but a live Attach watch of the same connection, THEN THE daemon MUST answer `not_found`; a resize MUST also need the right to type into the agent, and a remote viewer's resize MUST go to the machine that holds the agent. | `framework/crates/daemon/src/server/connection.rs` `Connection::resize_viewer()`, `check_shell_call()`; `framework/crates/daemon/src/topics.rs` `resize_active_viewer()`, `resize_local_viewer()` | `framework/tests/tests/attach.rs` `attach_views_share_the_smallest_grid_and_resize_only_owned_watches`; `framework/tests/tests/machines.rs` `a_forwarded_attach_maps_live_peer_changes_and_watch_end` | implemented |
| TERM-26 | WHILE the screen log is full and waits for its checkpoint writer, THE daemon MUST hold a new size until the checkpoint is written, and MUST NOT let input that follows the size reach the CLI before it. | `framework/crates/daemon/src/agent/actor.rs` `take_size()`, `take_input()`, `after_checkpoint()` | `framework/crates/daemon/src/agent/tests.rs` `a_full_log_waiting_for_its_checkpoint_holds_output_and_input_but_answers_commands` | implemented |
| TERM-27 | WHEN a run starts, THE daemon MUST set `TERM=xterm-256color` and `COLORTERM=truecolor` and remove inherited terminal variables (`TERM_SESSION_ID`, `WT_SESSION`, `STY`, `TERMINAL_EMULATOR`, `ITERM_*`, `KITTY_*`, `GHOSTTY_*`, `WEZTERM_*`, `ALACRITTY_*`, `TMUX*`, `LC_TERMINAL*`), keeping `TERM_PROGRAM`. | `framework/crates/daemon/src/runs/preparation/environment.rs` `build()`, `keep()` | `framework/crates/daemon/src/runs/preparation/environment.rs` `agent_environment_removes_session_state_and_preserves_user_settings` | implemented |
| TERM-28 | THE Shell MUST give the mouse to the CLI when the CLI tracks the mouse and the grid fits the console; otherwise to the terminal app where it sends the wheel as arrow keys and the keyboard can be read (Windows, macOS Terminal, VS Code); otherwise to Attach, with SGR button, drag and wheel reports. | `framework/crates/facade/src/attach.rs` `MouseOwner::for_screen()`, `host_tells_the_wheel()`, `Display::set_mouse()` | `framework/tests/tests/attach.rs` `attach_gives_the_mouse_to_a_cli_that_asks_for_it`, `the_wheel_scrolls_while_the_terminal_app_has_the_mouse` | implemented |
| TERM-29 | WHILE the CLI shows its main screen and leaves the mouse alone, THE Shell MUST scroll the wheel through the agent's scrollback in its own view (3 rows a step, 1 in macOS Terminal) without typing into the CLI, and MUST return to the live view on typing, scrolling to the bottom, a clear of history, a full redraw or a change of mouse owner. | `framework/crates/facade/src/attach.rs` `Display::scroll()`, `rows_per_tick()`, `Display::forward_ordinary_keys()`, `Display::write_output()` | `framework/tests/tests/attach.rs` `attach_wheel_browses_main_screen_history_without_typing_into_the_cli`, `attach_wheel_keeps_its_place_when_full_history_receives_output` | implemented |
| TERM-30 | WHILE the CLI shows its alternate screen without mouse reporting, THE Shell MUST turn the wheel into Up and Down keys in the cursor key form the CLI asked for, and in macOS Terminal only once the CLI asked for application cursor keys. | `framework/crates/facade/src/attach.rs` `Display::scroll()` | none | implemented |
| TERM-31 | WHILE the CLI tracks the mouse, THE Shell MUST pass the terminal app's mouse reports through unchanged and encode native wheel events in the CLI's mouse encoding (SGR, UTF-8 or legacy). | `framework/crates/facade/src/attach.rs` `Display::native_wheel()`; `framework/crates/screen/src/mouse.rs` `Screen::encode_wheel()`, `Screen::mouse_modes()` | `framework/tests/tests/attach.rs` `attach_gives_the_mouse_to_a_cli_that_asks_for_it`; `framework/crates/screen/src/tests.rs` `redraw_carries_the_modes_a_viewer_needs`, `mouse_modes_put_the_active_mode_of_each_group_last` | implemented |
| TERM-32 | WHILE Attach owns the mouse, a drag MUST select cells of the painted view, releasing the button MUST copy them through OSC 52 and the computer's clipboard, Ctrl+C or a right press MUST copy them again, and a selection of blank cells MUST copy nothing. | `framework/crates/facade/src/attach.rs` `Display::pointer()`, `Display::copy_selection()`, `Display::forward_keys()` | `framework/tests/tests/attach.rs` `attach_drag_selects_and_copies_live_text`, `attach_drag_selects_and_copies_scrollback`, `attach_kitty_ctrl_c_copies_only_a_completed_selection` | implemented |
| TERM-33 | WHEN a viewer opens a watch, THE daemon MUST reply with a snapshot (a redraw with up to 1,000 scrollback rows, the size and the process state) before any change, waiting while a synchronized update is open; IF the snapshot takes more than 10 s, THEN THE daemon MUST fail the watch as unavailable. | `framework/crates/daemon/src/agent/actor.rs` `add_viewer()`, `admit_viewers()`; `framework/crates/daemon/src/agent/viewers.rs` `Viewers::admit()`; `framework/crates/daemon/src/topics.rs` `watch_agent_screen()` | `framework/tests/tests/watches.rs` `screen_watch_delivers_snapshot_then_output`, `watch_response_precedes_changes`; `framework/tests/tests/windows.rs` `two_editors_attach_to_one_running_agent_at_once` | implemented |
| TERM-34 | WHEN more than 1 MiB of output waits for a viewer, THE daemon MUST stop queueing output for it and send it one full redraw once its queue is down to 512 KiB with no synchronized update open; a viewer owed a redraw MUST get it before the exit, and `Removed` MUST come last. | `framework/crates/daemon/src/agent/viewers.rs` `Viewers::show()`, `Viewers::catch_up()`, `Viewers::send_exit()`, `Viewers::finish()` | `framework/crates/daemon/src/agent/tests.rs` `a_viewer_behind_gets_a_redraw_before_the_exit`; `framework/tests/tests/watches.rs` `a_viewer_behind_gets_a_redraw_before_the_exit`, `remove_delivers_final_redraw_then_exit_then_removed` | implemented |
| TERM-35 | WHEN a resumed run starts in the same terminal, THE daemon MUST give each viewer the old run's final frame and exit first, and MUST disconnect a viewer still more than 1 MiB behind so its client reconnects. | `framework/crates/daemon/src/agent/viewers.rs` `Viewers::finish_run()`; `framework/crates/daemon/src/agent/actor.rs` `restart_screen()` | `framework/crates/daemon/src/agent/tests.rs` `viewers_get_the_ended_run_before_the_next_and_one_that_never_reads_is_dropped` | implemented |
| TERM-36 | THE daemon MUST NOT send a viewer a terminal query or an OSC 7501 sequence; THE screen MUST answer the CLI's queries, and THE daemon MUST write the replies into the CLI's input. WHILE a daemon handover is in progress, THE daemon MAY leave a query unanswered or write its reply in the middle of a person's input that spans the handover. | `framework/crates/screen/src/sequences.rs` `filter()`; `framework/crates/daemon/src/agent/actor.rs` `queue_replies()` | `framework/crates/screen/src/tests.rs` `a_status_query_is_answered_in_order_and_status_sequences_reach_only_the_daemon`, `replies_to_device_queries_pass_none_on_and_guess_no_colour` | implemented |
| TERM-37 | WHEN a person asks `facade status <agent>` of a running agent, THE Shell MUST list its live attachments as "VS Code" or "Shell (<machine>)". | `framework/crates/daemon/src/agent/viewers.rs` `Viewers::attachments()`; `framework/crates/facade/src/commands.rs` `inspect_text()` | `framework/tests/tests/cli.rs` `agent_list_inspect_and_status_agree_on_the_record` | implemented |
| TERM-38 | WHEN a person starts or resumes an agent in the foreground, THE Shell MUST ask the terminal for OSC 10, 11, 12 and OSC 4 0 to 15, end with DA1, wait at most 1 s and pass the `rgb:` colors that arrived as launch colors; WHERE the launch uses `-d`, it MUST ask only when it owns the terminal's foreground and `TERM` is not `dumb`, and MUST give the keys typed meanwhile back to the shell. | `framework/crates/facade/src/main.rs` `launch_console()`, `asks_colors()`; `framework/crates/facade/src/attach/palette.rs` `Probe::read()`, `Probe::read_colors()`, `rgb_color()`; `framework/crates/base/src/start.rs` `carry_terminal_colors()` | `framework/tests/tests/commands.rs` `start_and_resume_answer_the_first_cli_color_queries`; `framework/crates/facade/src/attach/palette.rs` `the_device_attributes_end_the_wait`, `color_replies_can_arrive_in_pieces_between_keys` | implemented |
| TERM-39 | WHEN the CLI asks OSC 10, 11, 12 or OSC 4 0 to 15, THE screen MUST answer with the supplied color as `rgb:rrrr/gggg/bbbb` and the query's own terminator, in output order among its other replies. IF that color was not supplied, or OSC 4 names an index above 15, THEN it MUST NOT answer. It MUST NOT answer the kitty keyboard query. | `framework/crates/screen/src/terminal.rs` `Terminal::take_requests()`; `framework/vendor/alacritty_terminal/src/term/mod.rs` `dynamic_color_sequence()`; `framework/vendor/vte/src/ansi.rs` `osc_dispatch()` | `framework/crates/screen/src/tests.rs` `replies_to_device_queries_pass_none_on_and_guess_no_colour`, `indexed_color_replies_keep_the_query_order_and_terminator` | implemented |
| TERM-40 | WHEN an agent starts without launch colors (no console, a start by a Guest, or a start from an editor), THE daemon MUST leave its colors empty; WHEN a resume carries colors, they MUST replace all of the agent's colors; WHEN it carries none, the agent MUST keep its colors. | `framework/crates/daemon/src/service.rs` `start_request()`, `shell_launch_colors()`; `framework/crates/daemon/src/agent/screen/mod.rs` `LoggedScreen::set_colors()`; `framework/crates/daemon/src/agent/actor.rs` `take_command()` | `framework/tests/tests/windows.rs` `an_editors_colors_survive_editor_and_detached_resumes`; `framework/crates/daemon/src/agent/screen/tests.rs` `editor_named_colors_preserve_indexed_replies_until_the_next_launch` | implemented |
| TERM-41 | WHEN an editor's `attach.resize` carries colors, THE daemon MUST replace the foreground, background and cursor colors (clearing one left out) and keep the 16 palette colors; IF any other caller sends colors, THEN THE daemon MUST refuse with "Only an editor sets terminal colors". | `framework/crates/daemon/src/service.rs` `terminal_colors()`; `framework/crates/daemon/src/presence.rs` `terminal_colors()`; `framework/crates/daemon/src/agent/actor.rs` `resize_viewer()`; `framework/crates/daemon/src/agent/screen/mod.rs` `LoggedScreen::set_named_colors()` | `framework/tests/tests/windows.rs` `an_agents_colors_follow_the_last_editor_to_resize` | implemented |
| TERM-42 | WHEN a managed agent calls `start_agent`, THE daemon MUST give the new run the caller's current colors and size; a Guest's start MUST get neither. | `framework/crates/daemon/src/mcp/verified_tools.rs` `start()`; `framework/crates/daemon/src/service.rs` `start_request()` | none | implemented |
| TERM-43 | WHEN Attach opens on a running agent from a console that answers queries, THE Shell MUST ask the host for its three named colors before drawing and take every reply to its own queries out of the keys. WHEN such an Attach opens, or a person starts or resumes an agent in the foreground from a console that answers queries (TERM-38), THE Shell MUST ask for XTVERSION before its DA1, and MUST ask for DEC 2027, followed by DA1 again, only after an XTVERSION reply that came before the first DA1 reply. WHEN the attachment ends, it MUST restore those colors if the CLI changed them, send `CSI ?2031l` if the CLI left color scheme reports on, and restore DEC 2027 if the CLI changed it. | `framework/crates/facade/src/attach/palette.rs` `Probe::read_named()`, `Probe::read_queries()`, `first_queries()`, `Replies::ask_grapheme_mode()`, `Replies::filter()`, `HostColors`; `framework/crates/facade/src/attach.rs` `ConsoleModes::forward_output()`, `finish_attachment()` | `framework/crates/facade/src/attach/palette.rs` `the_grapheme_mode_is_asked_only_after_a_version_reply`, `a_split_grapheme_mode_report_preserves_other_keys`; `framework/tests/tests/recovery.rs` `attach_reconnects_without_leaving_or_duplicating_the_view` | implemented |
| TERM-44 | WHEN the CLI prints a skin tone modifier (U+1F3FB to U+1F3FF) after an emoji, or an emoji after a zero width joiner that follows an emoji, THE screen MUST put it in the first emoji's cell like a combining character, so the sequence takes that emoji's columns. | `framework/vendor/alacritty_terminal/src/term/mod.rs` `Term::joins_emoji()`, `is_emoji()`, `Term::input()` | `framework/crates/screen/src/tests.rs` `an_emoji_sequence_takes_the_columns_of_one_emoji`; `framework/crates/rules/tests/input.rs` `pi_reads_its_draft_after_joined_emoji` | implemented |
| TERM-45 | WHEN U+FE0F follows a one-column character with an emoji presentation (such as ❤, ⚠ or a keycap digit), or a skin tone follows a one-column emoji (such as ✌), THE screen MUST make that cell two columns wide, moving the emoji to the next row at the right margin and leaving it one column wide in the last column without automatic wrapping. WHERE the CLI's rule sets `console.narrow_selector` AND the daemon runs on Windows, THE daemon MUST keep the cell one column wide after U+FE0F on the CLI's screen, also where it reads that screen again from its files, and the screen MUST then clear a character left in the cell after it, which the CLI counts as the emoji's, to a space on the cursor's background with no text style, and leave the cursor there; and there the screen MUST keep the two letters of a flag in one cell two columns wide, so that writing over either column takes the whole flag. A watch's snapshot MUST say that its screen counts so, and a Shell Attach's own screen MUST then count the same way. | `framework/vendor/alacritty_terminal/src/term/mod.rs` `Term::shows_as_color_emoji()`, `Term::widen_emoji()`, `has_emoji_presentation()`, `Term::set_selector_keeps_width()`, `Term::clear_after_narrow_emoji()`; `framework/crates/screen/src/lib.rs` `Screen::set_narrow_selector()`; `framework/crates/rules/src/lib.rs` `narrows_selector_on()`; `framework/crates/daemon/src/agent/screen/mod.rs` `LoggedScreen::set_narrow_selector()`; `framework/rules/codex.json` `narrow_selector`; `framework/crates/daemon/src/agent/viewers.rs` `Viewers::admit()`; `framework/crates/facade/src/attach.rs` `Display::watch_screen()` | `framework/crates/screen/src/tests.rs` `a_presentation_selector_widens_a_one_column_emoji`, `a_widened_emoji_keeps_to_the_margins`, `term_45_a_screen_for_a_cli_that_draws_it_so_keeps_a_selected_emoji_narrow`, `term_45_a_snapshot_says_how_its_screen_counts_columns` (`framework/crates/daemon/src/agent/viewers.rs`), `term_45_attach_counts_columns_as_the_daemon_s_screen_does` (`framework/crates/facade/src/attach.rs`), `term_45_a_narrow_selected_emoji_clears_an_old_character_after_it`, `term_45_the_cell_cleared_after_a_narrow_emoji_takes_no_text_style`, `term_45_a_joiner_between_two_flag_letters_widens_no_cell`, `term_45_a_screen_for_such_a_cli_keeps_a_flag_in_one_cell`, `framework/crates/rules/tests/input.rs` `term_45_codex_s_recorded_redraw_over_a_flag_shows_the_message_s_end`; `framework/crates/rules/tests/input.rs` `term_45_codex_s_recorded_pastes_with_emoji_show_their_ends`; `framework/crates/daemon/src/agent/screen/tests.rs` `term_45_a_screen_read_from_its_files_keeps_a_selected_emoji_narrow`; `framework/crates/daemon/src/agent/typist/mod.rs` `msg_34_codex_on_windows_submits_its_recorded_pastes`; `framework/tests/tests/input.rs` `term_45_the_windows_console_hands_a_program_s_output_on_unchanged` | implemented |
| TERM-46 | THE screen MUST keep alacritty's widths for every other character, including joined emoji outside U+1F000 to U+1FAFF and U+2600 to U+27BF (such as ⬛ or ↔), U+FE0E, CJK and, outside the screens TERM-45 names, flags; reads, redraws and copies MUST give each wide character once. | `framework/vendor/alacritty_terminal/src/term/mod.rs` `is_emoji()`; `framework/crates/screen/src/read.rs` `cell_text()`, `is_spacer()`; `framework/crates/screen/src/selection.rs` `SelectionView::text()` | `framework/crates/screen/src/tests.rs` `an_emoji_sequence_takes_the_columns_of_one_emoji`, `reads_text_and_redraws_it_identically` | implemented |
| TERM-47 | WHEN the CLI writes, the size changes or the daemon ends a synchronized update, THE daemon MUST append an `output`, `resize` or `sync_end` record to the agent's screen log before the screen applies the change. | `framework/crates/daemon/src/agent/screen/mod.rs` `LoggedScreen::feed()`, `LoggedScreen::resize()`, `LoggedScreen::end_synchronized_update()`; `framework/crates/daemon/src/agent/screen/codec.rs` `LogRecord` | `framework/crates/daemon/src/agent/screen/tests.rs` `a_resize_after_a_checkpoint_replays_at_the_sizes_the_output_had`, `a_synchronized_update_the_daemon_ended_is_replayed_where_it_ended` | implemented |
| TERM-48 | WHEN 4 MiB of output has been logged since the last checkpoint AND the screen is at a clean point (main screen, no half-written unit, no open synchronized update), THE daemon MUST request a checkpoint slot. WHEN fewer than two checkpoints are being prepared or written, THE daemon MUST admit the earliest eligible request to write a checkpoint (size, title, a redraw with the whole scrollback, SHA-256). WHILE a clean checkpoint waits, THE daemon MUST keep logging AND recheck eligibility at admission. WHEN an agent goes quiet for takeover, IT MUST cancel its waiting request AND refuse new optional checkpoints. WHEN the log comes within one record of 64 MiB, including when retrying an already published checkpoint, THE daemon MUST force a checkpoint before reading output and warn what a recovery from it loses. WHILE a full log waits for its writer, it MUST NOT read output. | `framework/crates/daemon/src/agent/screen/admission.rs` `Writers` and `Admission`; `framework/crates/daemon/src/agent/screen/mod.rs` `LoggedScreen::checkpoint_if_due()`, `forced_checkpoint_losses()`, `LoggedScreen::is_full()`; `framework/crates/screen/src/redraw.rs` `Screen::redraw_with_all_scrollback()` | `framework/crates/daemon/src/agent/screen/tests.rs` `a_later_checkpoint_cannot_take_the_first_waiters_slot`, `continuous_output_cannot_starve_an_earlier_checkpoint`, `a_log_at_its_cap_checkpoints_while_soft_slots_are_busy`, `confirming_a_published_retry_rotates_the_full_log_before_the_next_record`, `a_forced_checkpoint_names_what_a_recovery_from_it_loses`, `a_stalled_checkpoint_writer_stops_reading_only_at_the_cap`; `framework/crates/screen/src/tests.rs` `a_redraw_with_all_scrollback_restores_every_retained_row`; `framework/crates/daemon/src/agent/actor.rs` `quiesce_cancels_a_waiting_screen_checkpoint` | implemented |
| TERM-49 | WHEN a checkpoint is published, THE daemon MUST sync it before `current` names it and sync the folder before deleting older generations; WHEN a daemon recovers a screen, it MUST start from the newest checkpoint up to `current` that decodes, fall back to the one before on a bad checksum, replay the logs after it, and stop after the last whole record. | `framework/crates/daemon/src/agent/screen/disk.rs` `CheckpointJob::run()`; `framework/crates/daemon/src/agent/screen/recovery.rs` `choose_checkpoint()`, `Replay::walk()`; `framework/crates/daemon/src/agent/screen/codec.rs` `LogReader::next_record()` | `framework/crates/daemon/src/agent/screen/tests.rs` `a_crash_at_any_step_of_publishing_a_checkpoint_loses_nothing`, `a_damaged_published_checkpoint_falls_back_to_the_generation_before_it`, `a_crash_inside_the_last_record_drops_only_that_record` | implemented |
| TERM-50 | IF no checkpoint can be decoded, THEN THE daemon MUST start the screen empty at the terminal's size (80×24 without one) and warn in its log; IF the files fail to read, THEN it MUST leave them for the next recovery. | `framework/crates/daemon/src/agent/screen/recovery.rs` `unreadable()`, `Saved::fold()`; `framework/crates/daemon/src/agent/screen/mod.rs` `FALLBACK_SIZE` | `framework/crates/daemon/src/agent/screen/tests.rs` `a_recovery_whose_log_fails_inside_a_record_leaves_the_files_to_the_next_one`, `the_logged_size_is_the_agent_s_size_and_the_terminal_s_counts_only_without_a_checkpoint` | implemented |
| TERM-51 | WHILE no daemon reads a CLI's terminal, THE keeper MUST NOT read it, so the output waits in the terminal; WHEN a daemon recovers a running agent, it MUST set the terminal back to the logged size and read up to 4 MiB of the waiting output into the screen and its log before it admits any viewer. | `framework/crates/keeper/src/cli.rs` (module); `framework/crates/daemon/src/agent/actor.rs` `Actor::begin()`, `read_unread_output()`; `framework/crates/daemon/src/recovery.rs` `Daemon::recover()` | `framework/crates/daemon/src/agent/tests.rs` `a_recovered_agent_takes_the_reports_its_cli_wrote_while_no_daemon_read_them`; `framework/tests/tests/recovery.rs` `a_daemon_ending_inside_its_redraw_nudge_leaves_the_agent_s_size` | implemented |
| TERM-52 | WHEN a recovered running CLI did not come through a clean handover, or its input box needs a whole redraw, THE daemon MUST make the terminal one column narrower without logging it and give the logged size back when the CLI next writes or after 200 ms; IF the recovered composer needs a whole redraw, THEN the narrower width MUST last until the CLI writes; WHEN the handover was clean and nothing needs a redraw, THE daemon MUST NOT nudge. | `framework/crates/daemon/src/agent/actor.rs` `Actor::begin()`, `apply_output()`, `end_nudge()`, `REDRAW_NUDGE_TIMEOUT`; `framework/crates/daemon/src/agent/input_gate.rs` `InputGate::needs_recovery_redraw()` | `framework/tests/tests/recovery.rs` `the_redraw_nudge_shows_the_cli_a_narrower_terminal_and_then_its_own`, `a_recovered_cli_s_screen_reads_as_before_after_the_nudge_s_redraws`; `framework/crates/daemon/src/agent/actor.rs` `muse_wait_stays_settled_through_clean_handover` | implemented |
| TERM-53 | WHEN a daemon recovers an agent with a paste left in its input, THE daemon MUST NOT erase it, and MUST NOT resize the terminal for it beyond TERM-52's nudge. | `framework/crates/daemon/src/recovery.rs` `begun_paste()`; `framework/crates/daemon/src/agent/typist/mod.rs` `finish_paste()` | `framework/crates/daemon/src/agent/typist/mod.rs` `codex_leaves_an_expired_combining_draft_and_the_next_message_waits` | implemented |
| TERM-54 | WHEN a screen is recovered, THE daemon MUST restore its CLI title from the checkpoint and log, work the status glyph out again from the restored state, and start the agent with no terminal colors. | `framework/crates/daemon/src/agent/screen/recovery.rs` `Replay::walk()`; `framework/crates/daemon/src/agent/screen/mod.rs` `LoggedScreen::recovered()`; `framework/crates/daemon/src/recovery.rs` `recover_agent()`; `framework/crates/daemon/src/agent/actor.rs` `Actor::begin()` | `framework/crates/daemon/src/agent/screen/tests.rs` `a_crash_inside_the_last_record_drops_only_that_record` | implemented |
| TERM-55 | WHEN an ended agent's screen is read, watched for its final frame or inspected, THE daemon MUST load it read-only from its files and answer `unavailable` if they cannot be read; WHEN an ended run's output is drained, its viewers are told and none watches, THE daemon MUST let its screen leave memory. | `framework/crates/daemon/src/agent/screen/mod.rs` `LoggedScreen::released()`, `LoggedScreen::hold()`, `LoggedScreen::let_go()`; `framework/crates/daemon/src/agent/actor.rs` `screen_unneeded()` | `framework/tests/tests/memory.rs` `a_restarted_daemon_reads_an_ended_agent_s_screen_only_when_asked`, `an_ended_agent_whose_screen_files_cannot_be_read_is_unavailable`; `framework/crates/daemon/src/agent/screen/tests.rs` `released_screens_share_the_read_only_placeholder` | implemented |
| TERM-56 | THE daemon MUST give every CLI the same terminal environment, size rules and query answers, and the same screen except as TERM-45 says; a CLI's rule MUST only change how its input box is read (`hardware_cursor`, `drawn_cursor`, `hidden_cursor_in_frame`, `drawn_background_cursor` and the layouts), how input is typed (`paste`, `console`), which startup menus wait (`menus`), the title glyph (`status_glyph`) and how its screen counts columns (`console.narrow_selector`). | `framework/crates/rules/src/input/mod.rs` `Screen::read()`; `framework/crates/rules/src/lib.rs` `InputRule::check()`, `console_typing()` | `framework/crates/rules/tests/input.rs` `only_one_drawn_cursor_in_a_prompt_row_reads_it`, `grok_reads_its_input_between_the_sides_of_its_box`, `claude_focus_out_keeps_the_complete_input_frame_readable`, `oh_my_pi_reads_the_native_band_and_guards_the_full_viewport`, `kiro_reads_its_plain_hints_where_no_terminal_answered_its_colors`, `term_56_background_caret_is_unique_blank_and_opt_in`, `kimi_screens_read_as_recorded` | implemented |
| TERM-57 | WHILE a CLI holds a synchronized update open, THE daemon MUST read its input box as unknown and hold snapshots and redraws; IF the update stays open for 150 ms, THEN THE daemon MUST end it and log the end at that point. WHILE the daemon follows what a paste draws, THE daemon MUST keep what earlier updates drew when it ends one so, and MUST count what the ended update held back only once the CLI closes it, forgetting it IF the CLI begins another update first. | `framework/vendor/vte/src/ansi.rs` `SYNC_UPDATE_TIMEOUT`; `framework/crates/daemon/src/agent/actor.rs` `end_sync()`, `admit_viewers()`; `framework/crates/rules/src/input/mod.rs` `Screen::read()` | `framework/crates/screen/src/tests.rs` `a_synchronized_update_is_one_frame`, `term_57_a_timed_out_update_s_paint_counts_once_closed_and_takes_no_earlier_paint`; `framework/crates/rules/tests/input.rs` `msg_34_a_recorded_paste_drawn_through_timed_out_updates_shows_its_end`; `framework/crates/daemon/src/agent/tests.rs` `a_synchronized_update_timing_out_sends_its_glyph_with_the_new_title`; `framework/crates/daemon/src/agent/screen/tests.rs` `a_synchronized_update_the_daemon_ended_is_replayed_where_it_ended` | implemented |

### Invariants

- Every change to an agent's screen is in its screen log before the screen applies it (TERM-47).
- The terminal's size equals the logged screen size, except during a redraw nudge (TERM-22, TERM-52).
- No viewer receives a frame an open synchronized update holds back, a terminal query or OSC 7501 (TERM-33,
  TERM-36, TERM-57).
- A viewer gets its snapshot before any change, its owed redraw before the exit, and `Removed` last (TERM-33,
  TERM-34).
- Each query the CLI writes gets at most one reply, from the daemon's screen, in output order
  (TERM-36, TERM-39). During a daemon handover, a query may get no reply; the CLI then continues
  after its own timeout. A reply may also arrive in the middle of a person's input that spans
  the handover.
- The shared size never exceeds a live sized viewer's console in either dimension (TERM-20).
- Attach restores the person's terminal exactly once, and keys typed while disconnected never reach the CLI
  (TERM-4, TERM-8).
- A checkpoint is synced before `current` names it, and recovery reads no generation newer than `current`
  (TERM-49).

### Change guide

Run the tests from `framework/` with `scripts/test-all.sh <log> -- <cargo test arguments>`.

| To change | Touch | Run | Update |
| --- | --- | --- | --- |
| Attach, detach, mouse, colors on the host | `framework/crates/facade/src/attach.rs`, `attach/mouse.rs`, `attach/palette.rs`, `main.rs` | `-p facade`; `-p facade-scenarios --test attach --test recovery --test upgrade` | `docs/framework/islands/facade.md` |
| Size and viewers | `framework/crates/daemon/src/agent/viewers.rs`, `agent/actor.rs` (`take_size()`, `admit_viewers()`, `resize()`), `topics.rs`, `server/connection.rs`, `server/lanes.rs` | `-p facade-daemon`; `--test attach --test watches --test windows --test input --test machines` | `docs/framework/islands/daemon.md` |
| The screen engine | `framework/crates/screen/src/`; vendored code in `framework/vendor/` | `-p facade-screen`; for vendor changes `-p alacritty_terminal -p vte` | `docs/framework/islands/screen.md`, `framework/vendor/README.md` |
| Screen log and recovery | `framework/crates/daemon/src/agent/screen/`, `recovery.rs`, `agent/actor.rs` `Actor::begin()`, `agent/input_gate.rs` | `-p facade-daemon`; `--test recovery --test upgrade --test memory` | `docs/framework/islands/daemon.md` |
| Reading and typing | `framework/crates/base/src/key_input.rs`, `base/src/texts/tools.json`, `facade/src/cli.rs`, `daemon/src/mcp/`, `agent/typist/` | `-p facade-base -p facade -p facade-daemon`; `--test input --test mcp`; golden files in `framework/tests/golden/` | the interface documents |
| A CLI's terminal behavior | `framework/rules/<cli>.json`, `framework/crates/rules/src/` | `-p facade-rules`, with recordings in `framework/crates/rules/tests/input/` | the Per CLI table above |

Then update the rule table here; a removed rule keeps its ID retired.

### Pitfalls

- **Muse Code after a restart** took no messages: the nudge gave the width back after 200 ms, but Muse answers a
  resize after about 280 ms and prints only changed cells, so it printed nothing. A composer recovery now keeps
  the nudge until the CLI writes (`be1f47d1c`).
- **Oh My Pi after a restart**, showing its grey prediction, took no messages: the gate waited for a whole live
  redraw of a row the editor reading never named (`28479902e`).
- **Pi and emoji**: after a message with joined emoji, a skin tone or U+FE0F, every later delivery failed,
  because the screen's widths put Pi's caret off the terminal cursor (`6086d4c8a`, `bf1558674`).
- **Kiro without colors** draws its hints plain when no terminal answers OSC 11, and messages failed as drafts
  (`aaaec3256`).
- **macOS Terminal wheel**: it rounds partial wheel movement up to whole arrow keys, which reached the CLI as
  Up and Down. An arrow is now a key only when it is down on the keyboard or was within 150 ms (`795cccf99`,
  replacing `e32dbdce3`).
- **Host state after Attach**: changed foreground, background or cursor colors leaked to the shell
  (`fe1d886cd`), and color scheme reports or grapheme mode stayed on (`6ecd91efb`, `9b8c473d3`).
- **macOS Terminal and mode requests**: it implements no mode request (DECRQM) and prints its last character, so
  the grapheme mode request left a stray `p` before the agent's screen. It answers no XTVERSION and prints nothing
  for it, so the Shell asks for DEC 2027 only after an XTVERSION reply
  ([FW-263](../changes/0.0.5.md#fw-263--stop-printing-a-stray-p-in-macos-terminal-on-attach)).
- **Managed MCP starts** showed the CLI's default theme until colors joined the managed launch (`823dabafc`).
- **Copilot** puts its cursor right after closing a synchronized update; frame evidence now includes that
  cursor sequence (`0ac4ae41f`).
- **Fake CLI history** with wide characters wrapped into the input area and looked like a draft (`e677786f0`).
- **Upstream alacritty**: `Row::grow` kept an earlier background on reused rows (`framework/vendor/README.md`).
- **VS Code**: its first alternate buffer keeps the size from before a resize, so Attach enters the alternate
  screen twice (`Display::draw()`).

### Inconsistencies and open questions

2. **Colors are lost across a daemon restart.** `framework/crates/daemon/src/recovery.rs` `recover_agent()`
   starts each recovered actor with `TerminalColors::default()`. Effect: after a takeover or crash, later color
   queries get no reply until an editor resizes or a resume brings colors, and an MCP child of a recovered parent
   gets none (TERM-42). Options: keep launch colors with the agent record; accept, if CLIs ask only at startup.
3. **Editor starts carry no colors.** `framework/crates/daemon/src/service.rs` `start_request()` keeps launch
   colors only for terminal and agent callers. Effect: a CLI started from the Facade Extension that asks at
   startup picks its default theme; the editor's colors arrive with its first resize. Options: accept editor
   colors at start; keep as is.
4. **`TERM_PROGRAM` passes through.** `framework/crates/daemon/src/runs/preparation/environment.rs` `keep()`
   removes the other terminal variables but keeps `TERM_PROGRAM` and `TERM_PROGRAM_VERSION`. Effect: a CLI that
   adapts to, say, `vscode` or `iTerm.app` does so inside Facade Framework's xterm-256color terminal. Options:
   remove it; keep it and say why.
6. **`facade type` and `type_text` differ.** `framework/crates/facade/src/cli.rs` `validate_type_text()`
   refuses tabs and line breaks; `framework/crates/daemon/src/mcp/terminal_tools.rs` `check_text()` allows them.
   The `type` help page (`framework/tests/golden/help/type.txt`) omits `--enter`, which the CLI accepts and its
   own error example uses. Options: align the two; document the difference.
7. **Screen modes are known for four CLIs.** Alternate screen and DEC 2026 use come only from the Kiro, OpenCode,
   Pi and Qoder recordings; for the other CLIs the Per CLI table says "Not recorded". Option: add recordings.
8. **Output a crashed daemon read but did not log** is gone without a marker (inferred from
   `framework/crates/daemon/src/agent/mod.rs` `ScreenStart::Recovered` and
   `framework/crates/daemon/src/lifecycle/takeover.rs` `take_clean_end()`); the nudge's repaint restores the
   screen but not scrollback in that gap. Options: accept; log a gap marker.
9. **The nudge can go below the minimum.** `framework/crates/daemon/src/agent/actor.rs` `Actor::begin()`
   narrows to `cols - 1` with a floor of 1, below the 2-column minimum of `framework/crates/daemon/src/service.rs`
   `check_size()`; it matters only for a 2-column agent. Options: skip the nudge there; accept.
11. **Rules without a covering test:** TERM-9, TERM-18, TERM-19, TERM-21, TERM-23, TERM-30 and TERM-42. The host
    color restoration in TERM-43 has no test either. Options: add a test for each; accept for rare paths.
