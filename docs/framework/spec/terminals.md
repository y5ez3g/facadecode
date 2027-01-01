# Terminals

Use TERM for Attach, keys, sizes, scrolling, colors and screen recovery. See [messaging](messaging.md)
for automatic input, [storage](interfaces/storage.md#screen-and-state-files) for the log and [Shell](interfaces/shell.md) or [MCP](interfaces/mcp.md) for callers.

## Rules

| ID | Rule |
| --- | --- |
| TERM-1 | WHEN `facade attach` runs without an interactive terminal on standard input and output, THE Shell MUST refuse with "'facade attach' requires an interactive terminal." and name `facade screen` for that agent. |
| TERM-2 | WHEN the person presses Ctrl+] (0x1D, kitty `CSI 93;5u`, modifyOtherKeys `CSI 27;5;93~` or a win32-input-mode key-down record of 0x1D), THE Shell MUST send the keys typed before it, waiting at most 1 s, end the attachment, print "Detached from <agent>. The agent is still running." and exit 0. |
| TERM-3 | Retired. See SHELL-6. |
| TERM-4 | WHEN an attachment ends for any reason, THE Shell MUST restore the person's terminal exactly once (leave the alternate screen it entered; reset pen, cursor visibility, bracketed paste, cursor keys, keypad, mouse, focus, win32-input-mode, kitty flags, modifyOtherKeys, synchronized updates, wrapping, charset and scrolling region; restore title and colors) before printing the result; WHEN a termination signal arrives, THE Shell MUST do so without waiting for queued keys and exit 128 plus the signal number. |
| TERM-5 | WHILE the agent's main screen is blank and Attach has not entered the host's alternate screen, THE Shell MUST leave the shell page on display; WHEN the first frame with main-screen content or the first alternate-screen frame arrives, THE Shell MUST enter the host's alternate screen (twice in VS Code) and draw there. |
| TERM-6 | THE Shell MUST NOT pass the CLI's mouse modes, cursor key mode or erase of saved lines (`CSI 3 J`) to the host, and MUST write the host's mouse and cursor key modes itself, only when they change. |
| TERM-7 | WHILE the CLI has set no title, THE Shell MUST keep the host's title; WHEN the attachment ends, THE Shell MUST clear the title only if it showed a CLI title and MUST restore the host's title from the terminal's title stack. |
| TERM-8 | WHEN the connection to the daemon closes, THE Shell MUST reconnect by the agent's stored reference every 500 ms within the takeover time (handover time plus 10 s), draw the new snapshot before it sends keys again, and discard and count the keys still queued or typed while disconnected, reporting the count. |
| TERM-9 | IF a client other than a terminal or an editor asks to watch `attach`, or a client other than a terminal asks for `attach.shell`, THEN THE daemon MUST refuse it. |
| TERM-10 | Retired. See SHELL-15. |
| TERM-11 | WHEN a screen is read, THE daemon MUST join wrapped rows into one line, drop blanks at line ends and empty rows at the end, give a wide character once and a tab cell as a space, and report `alternate`, `older` and `trimmed`; an ended agent's screen MUST be loaded from its files. |
| TERM-12 | WHEN a model calls `read_screen`, THE daemon MUST return the same lines with `[[ ]]` around inverse text, `{{ }}` around dim text and a backslash before the screen's own `\ [ ] { }`, with `buffer`, `older_lines` and `trimmed`. |
| TERM-13 | Retired. See SHELL-16. |
| TERM-14 | THE daemon MUST accept the keys Enter, Esc, Tab, Shift+Tab, Backspace, Delete, Up, Down, Left, Right, Home, End, PageUp, PageDown, Space, Ctrl+A to Ctrl+Z and any single printable character, ignoring case, and MUST send arrows, Home and End as `ESC O` sequences once the CLI turned on application cursor keys and as `ESC [` sequences otherwise. |
| TERM-15 | WHEN typed text goes to a CLI that turned on bracketed paste, THE daemon MUST wrap it in paste markers with line breaks as carriage returns; otherwise it MUST send the text as it is, except that on a Windows console a rule's `typing.windows.line_break` key stands in for each line break. |
| TERM-16 | WHEN a model calls `type_text` or `press_keys`, THE daemon MUST type at once into whatever has the cursor. THE daemon MUST allow tabs and line breaks in `text` for `type_text` and accept 1 to 100 keys for `press_keys`. IF typing has not started within 30 seconds, THEN THE daemon MUST return `timeout`. |
| TERM-17 | THE daemon MUST apply Attach keys, `agent.type` calls and `attach.resize` from one connection to one agent in the order received, and WHEN the agent has no room for input (1 MiB waiting, or a size waiting to apply), MUST refuse a typing call with `capacity_exceeded` and hold Attach keys until there is room. THE daemon MUST count each pending byte of a message exactly once toward the input limit, using the encoding for the CLI's terminal. |
| TERM-18 | WHEN a person starts or resumes an agent through the Shell, in the foreground or with `-d`, THE Shell MUST give the run the size of the interactive terminal if available, otherwise 120×30. |
| TERM-19 | IF a start, resume, watch or resize names fewer than 2 columns or 1 row, THEN THE daemon MUST refuse it as an invalid argument; THE Shell MUST NOT report a console narrower than 2 columns. |
| TERM-20 | WHEN a viewer joins, reports a new size or leaves, THE daemon MUST set the agent's size to the smallest column count and the smallest row count among the live viewers that reported a size. |
| TERM-21 | WHEN no live viewer has a reported size, THE daemon MUST keep the agent's last size. |
| TERM-22 | WHEN the shared size changes, THE daemon MUST resize the screen and log the size before it sets the terminal's size, and MUST send every viewer a full redraw with the new size; a report that leaves the shared size unchanged MUST NOT redraw anyone. WHEN the same-size redraw path selects no scrollback and has erased the grid, IT MUST omit trailing rows containing only default cells that neither wrap nor continue a wrapped row, while restoring cursor and terminal state. |
| TERM-23 | WHILE the run is not running or its terminal is closed, THE daemon MUST NOT change the size, and MUST answer a resize with "Reopen the terminal watch to resize it". |
| TERM-24 | WHEN the person's console is larger than the shared grid, THE Shell MUST draw the grid at the top left and keep the margins blank; WHEN it is smaller, THE Shell MUST show "The shared terminal size is C×R. Enlarge this terminal to see the current screen." instead of the grid. |
| TERM-25 | IF `attach.resize` names anything but a live Attach watch of the same connection, THEN THE daemon MUST answer `not_found`; a resize MUST also need the right to type into the agent, and a remote viewer's resize MUST go to the machine that holds the agent. |
| TERM-26 | WHILE the screen log is full and waits for its checkpoint writer, THE daemon MUST hold a new size until the checkpoint is written, and MUST NOT let input that follows the size reach the CLI before it. |
| TERM-27 | WHEN a run starts, THE daemon MUST set `TERM=xterm-256color` and `COLORTERM=truecolor` and remove inherited terminal variables (`TERM_SESSION_ID`, `WT_SESSION`, `STY`, `TERMINAL_EMULATOR`, `ITERM_*`, `KITTY_*`, `GHOSTTY_*`, `WEZTERM_*`, `ALACRITTY_*`, `TMUX*`, `LC_TERMINAL*`), keeping `TERM_PROGRAM`. |
| TERM-28 | THE Shell MUST give the mouse to the CLI when the CLI tracks the mouse and the grid fits the console; otherwise to the terminal app where it sends the wheel as arrow keys and the keyboard can be read (Windows, macOS Terminal, VS Code); otherwise to Attach, with SGR button, drag and wheel reports. |
| TERM-29 | WHILE the CLI shows its main screen and leaves the mouse alone, THE Shell MUST scroll the wheel through the agent's scrollback in its own view (3 rows a step, 1 in macOS Terminal) without typing into the CLI, and MUST return to the live view on typing, scrolling to the bottom, a clear of history, a full redraw or a change of mouse owner. |
| TERM-30 | WHILE the CLI shows its alternate screen without mouse reporting, THE Shell MUST turn the wheel into Up and Down keys in the cursor key form the CLI asked for, and in macOS Terminal only once the CLI asked for application cursor keys. |
| TERM-31 | WHILE the CLI tracks the mouse, THE Shell MUST pass the terminal app's mouse reports through unchanged and encode native wheel events in the CLI's mouse encoding (SGR, UTF-8 or legacy). |
| TERM-32 | WHILE Attach owns the mouse, a drag MUST select cells of the painted view, releasing the button MUST copy them through OSC 52 and the computer's clipboard, Ctrl+C or a right press MUST copy them again, and a selection of blank cells MUST copy nothing. |
| TERM-33 | WHEN a viewer opens a watch, THE daemon MUST reply with a snapshot (a redraw with up to 1,000 scrollback rows, the size and the process state) before any change, waiting while a synchronized update is open; IF the snapshot takes more than 10 s, THEN THE daemon MUST fail the watch as unavailable. |
| TERM-34 | WHEN more than 1 MiB of output waits for a viewer, THE daemon MUST stop queueing output for it and send it one full redraw once its queue is down to 512 KiB with no synchronized update open; a viewer owed a redraw MUST get it before the exit, and `Removed` MUST come last. |
| TERM-35 | WHEN a resumed run starts in the same terminal, THE daemon MUST give each viewer the old run's final frame and exit first, and MUST disconnect a viewer still more than 1 MiB behind so its client reconnects. |
| TERM-36 | THE daemon MUST NOT send a viewer a terminal query, an OSC 7501 sequence or an OSC 7577 sequence; THE screen MUST answer the CLI's queries, and THE daemon MUST write the replies into the CLI's input. WHILE a daemon handover is in progress, THE daemon MAY leave a query unanswered or write its reply in the middle of a person's input that spans the handover. |
| TERM-37 | WHEN a person asks `facade status <agent>` of a running agent, THE Shell MUST list its live attachments as "VS Code" or "Shell (<machine>)". |
| TERM-38 | WHEN a person starts or resumes an agent in the foreground, THE Shell MUST ask the terminal for OSC 10, 11, 12 and OSC 4 0 to 15, end with DA1, wait at most 1 s and pass the `rgb:` colors that arrived as launch colors; WHERE the launch uses `-d`, it MUST ask only when it owns the terminal's foreground and `TERM` is not `dumb`, and MUST give the keys typed meanwhile back to the shell. |
| TERM-39 | WHEN the CLI asks OSC 10, 11, 12 or OSC 4 0 to 15, THE screen MUST answer with the supplied color as `rgb:rrrr/gggg/bbbb` and the query's own terminator, in output order among its other replies. IF that color was not supplied, or OSC 4 names an index above 15, THEN it MUST NOT answer. It MUST NOT answer the kitty keyboard query. |
| TERM-40 | WHEN an agent starts without launch colors (no console, a start by a Guest, or a start from an editor), THE daemon MUST leave its colors empty; WHEN a resume carries colors, they MUST replace all of the agent's colors; WHEN it carries none, the agent MUST keep its colors. |
| TERM-41 | WHEN an editor's `attach.resize` carries colors, THE daemon MUST replace the foreground, background and cursor colors (clearing one left out) and keep the 16 palette colors; IF any other caller sends colors, THEN THE daemon MUST refuse with "Only an editor sets terminal colors". |
| TERM-42 | WHEN a managed agent calls `start_agent`, THE daemon MUST give the new run the caller's current colors and size; a Guest's start MUST get neither. |
| TERM-43 | WHEN Attach opens on a running agent from a console that answers queries, THE Shell MUST ask the host for its three named colors before drawing and take every reply to its own queries out of the keys. WHEN such an Attach opens, or a person starts or resumes an agent in the foreground from a console that answers queries (TERM-38), THE Shell MUST ask for XTVERSION before its DA1, and MUST ask for DEC 2027, followed by DA1 again, only after an XTVERSION reply that came before the first DA1 reply. WHEN the attachment ends, it MUST restore those colors if the CLI changed them, send `CSI ?2031l` if the CLI left color scheme reports on, and restore DEC 2027 if the CLI changed it. |
| TERM-44 | WHEN the CLI prints a skin tone modifier (U+1F3FB to U+1F3FF) after an emoji, or an emoji after a zero width joiner that follows an emoji, THE screen MUST put it in the first emoji's cell like a combining character, so the sequence takes that emoji's columns. WHEN two consecutive regional indicators form a flag, THE screen MUST keep them in one cell and apply the width and wrapping rules in TERM-45. Writing over either column of a two-column flag MUST remove the whole flag. |
| TERM-45 | WHEN U+FE0F follows a one-column character with an emoji presentation (such as ❤, ⚠ or a keycap digit), or a skin tone follows a one-column emoji (such as ✌), THE screen MUST widen the cell to two columns unless the character is in the last column and automatic wrapping is off. IF the character is in the last column, THEN THE screen MUST move the emoji to the next row if automatic wrapping is on and MUST leave it one column wide if automatic wrapping is off. |
| TERM-46 | THE screen MUST keep alacritty's widths for every other character, including joined emoji outside U+1F000 to U+1FAFF and U+2600 to U+27BF (such as ⬛ or ↔), U+FE0E and CJK. Reads, redraws and copies MUST give each wide character once. |
| TERM-47 | WHEN the CLI writes, the size changes or the daemon ends a synchronized update, THE daemon MUST append an `output`, `resize` or `sync_end` record to the agent's screen log before the screen applies the change. |
| TERM-48 | WHEN 4 MiB of output has been logged since the last checkpoint AND the screen is at a clean point (main screen, no half-written unit, no open synchronized update), THE daemon MUST request a checkpoint slot. WHEN fewer than two checkpoints are being prepared or written, THE daemon MUST admit the earliest eligible request to write a checkpoint (size, title, a redraw with the whole scrollback, SHA-256). WHILE a clean checkpoint waits, THE daemon MUST keep logging AND recheck eligibility at admission. WHEN an agent goes quiet for takeover, IT MUST cancel its waiting request AND refuse new optional checkpoints. WHEN the log comes within one record of 64 MiB, including when retrying an already published checkpoint, THE daemon MUST force a checkpoint before reading output and warn what a recovery from it loses. WHILE a full log waits for its writer, it MUST NOT read output. |
| TERM-49 | WHEN a checkpoint is published, THE daemon MUST sync it before `current` names it and sync the folder before deleting older generations; WHEN a daemon recovers a screen, it MUST start from the newest checkpoint up to `current` that decodes, fall back to the one before on a bad checksum, replay the logs after it, and stop after the last whole record. |
| TERM-50 | IF no checkpoint can be decoded, THEN THE daemon MUST start the screen empty at the terminal's size (80×24 without one) and warn in its log; IF the files fail to read, THEN it MUST leave them for the next recovery. |
| TERM-51 | WHILE no daemon reads a CLI's terminal, THE keeper MUST NOT read it, so the output waits in the terminal; WHEN a daemon recovers a running agent, it MUST set the terminal back to the logged size and read up to 4 MiB of the waiting output into the screen and its log before it admits any viewer. |
| TERM-52 | Retired. See MSG-43. |
| TERM-53 | WHEN a daemon recovers an agent with a paste left in its input, THE daemon MUST NOT erase it, and MUST NOT resize the terminal for it. |
| TERM-54 | WHEN a screen is recovered, THE daemon MUST restore its CLI title from the checkpoint and log, work the status glyph out again from the restored state, and start the agent with no terminal colors. |
| TERM-55 | WHEN an ended agent's screen is read, watched for its final frame or inspected, THE daemon MUST load it read-only from its files and answer `unavailable` if they cannot be read; WHEN an ended run's output is drained, its viewers are told and none watches, THE daemon MUST let its screen leave memory. |
| TERM-56 | THE daemon MUST use common terminal and delivery checks. CLI rules MAY specify input encoding and patterns for recognizing states and waits. A CLI's driver MAY supply a status glyph. |
| TERM-57 | WHILE a synchronized update is open, THE daemon MUST hold snapshots, redraws and automatic input. After 150 ms it MUST release the display and log the timeout. Automatic delivery MUST wait for the terminal to close the update unless the daemon closes it on recovery under MSG-43. WHEN a new run starts in a terminal, THE screen MUST stop waiting for any synchronized update that the previous run left open. |

### Details

- (TERM-5) In VS Code, the first time Attach enters the alternate screen after a resize, the screen still has its
  previous size. Attach enters it a second time to get the new size.
- (TERM-8) The person could not see the screen when typing those keys. Sending them after reconnection could affect a
  menu that opened in the meantime.
- (TERM-20) The CLI draws a single screen. Using the smallest reported width and the smallest reported height lets
  every viewer see the whole screen.
- (TERM-22) A size change reaches the screen, its log and the CLI together, and everyone watching gets a full redraw;
  a report that does not move the shared size redraws nobody. On the same-size redraw path, a frame that replays no
  scrollback leaves already-erased, entirely plain trailing grid rows unwritten, so their line breaks cannot push
  visible content into a shorter viewer's history. Styled rows, wrapped rows and their continuations remain, and cursor
  and terminal state are restored.
- (TERM-27) Facade Framework keeps `TERM_PROGRAM` and `TERM_PROGRAM_VERSION` because a CLI can adapt its display to
  the terminal app.
- (TERM-36) Viewers never receive the CLI's terminal queries; the daemon answers them. During a daemon handover, a
  query may get no reply; the CLI then continues after its own timeout. A reply may also arrive in the middle of a
  person's input that spans the handover. CLIs often send terminal queries when no viewer is connected. If several
  viewers are connected, their replies could differ. Each query gets at most one reply. Replies follow the order of the
  queries, with one exception described under Known limits.
- (TERM-39) The daemon answers OSC 4 queries for supplied palette indices 0 to 15. OSC 10, 11 and 12 query the
  supplied foreground, background and cursor colors. It stays silent when the requested color is missing.
- (TERM-40) An agent without sampled colors gets no color answers, so its CLI uses its default theme; a resume with
  colors replaces them, one without keeps them.
- (TERM-41) The Facade Extension can send foreground, background and cursor colors with a resize; the last editor to
  send them wins.
- (TERM-43) macOS Terminal does not support the DEC 2027 query and prints its last character. It also does not answer
  XTVERSION, so the Shell skips the DEC 2027 query.
- (TERM-44) Pi draws its own caret and treats each emoji cluster as a single two-column emoji, as do kitty, WezTerm
  and Ghostty. With a different width, Facade Framework could not locate the caret in Pi's input box.
- (TERM-45) U+FE0F after a one-column emoji character, or a skin tone on a one-column emoji, makes it two columns
  wide unless it starts in the last column with automatic wrapping off. The daemon and Attach use the same widths
  when processing live output and replaying saved screens.
- (TERM-48) After 4 MiB of output, a clean screen requests a checkpoint slot. The daemon takes eligible requests in
  arrival order when fewer than two checkpoints are being prepared or written. It keeps logging while a request waits
  and wakes the next request when a slot opens. Near 64 MiB a checkpoint is forced, with a warning of what recovery from
  it loses. If a retry finds its generation already published, the daemon checks the current log's limit again before
  reading output. An agent going quiet for takeover drops its optional request. Already started writers can finish
  before exit.
- (TERM-56) All CLIs share the terminal environment, resize rules and terminal replies. CLI rules can specify how to
  encode input and how to recognize the CLI's state and what it is waiting for. The CLI's driver can supply a
  status glyph. Neither the rules nor the driver can change how the daemon confirms delivery.
- (TERM-57) The timeout alone cannot confirm a submission.

## Differences between CLIs

Use the table to choose a CLI for testing. It shows the terminal features observed in the recordings replayed by the
driver tests.

| Feature | CLIs |
| --- | --- |
| Alternate screen | Antigravity, Claude Code, Codex, Copilot, Grok Build, Kimi Code, Oh My Pi, OpenCode, Pi and Qwen Code |
| Mouse reporting | Claude Code, Codex, Copilot, Grok Build, Kimi Code, Kiro, Oh My Pi, OpenCode, Pi and Qwen Code |
| Focus reports | All except Antigravity and Oh My Pi |
| Synchronized updates | All except Muse Code |
| Grapheme mode (DEC 2027) | OpenCode |
| Color scheme reports (DEC 2031) | Claude Code, Kimi Code, Muse Code, OpenCode and Pi |
| Automatic wrapping turned off | Antigravity, Copilot, Kimi Code, Oh My Pi and Pi |
| Pushes Kitty keyboard flags | Antigravity, Codex, Kimi Code, Muse Code and Pi |
| Color queries (OSC 4, 10 or 11) | All except Grok Build |

When changing the screen engine, the replies to a CLI or how Facade Framework determines an agent's state, also consider
the following behaviors.

- **Antigravity** checks the saved sign-in each time it starts. During the check, it reports `Sign in required` over
  OSC 7501, even if the person is signed in, and the last line on its screen is `Signing in...`. The driver holds the
  report back until the screen shows something else. The agent remains in the Starting state, and no message goes in,
  until then or until Antigravity's next report (MSG-28, START-45). On Windows, that report comes before the input
  box shows.
- **Codex** hides its cursor while the person browses its transcript.
- **Copilot** positions its cursor immediately after it ends a synchronized update. It reports Idle before it asks about
  the folder and shows its input box. While its screen is empty or ends with its tabs or its logo, no message goes in
  (MSG-28).
- **Devin** can ask at startup: "Detected dark theme but configured for light. Switch?"
- **Grok Build** can show its prompt before its session is ready.
- **Kimi Code** runs in full-screen mode. It hides the terminal's cursor and draws its own caret in reverse video. It
  reports its state via OSC 7501 and its session via OSC 7577 (START-16). While its screen is empty or shows only a
  spinner with its words, such as `Restoring session…`, no message goes in (MSG-28).
- **Kiro** may show hints without color if it receives no reply to OSC 11. In recordings, it reports its state via OSC
  7501.
- **Muse Code** updates only the cells that changed and responds to a resize after about 280 ms.
- **Oh My Pi** has reported its state via OSC 7501 since version 18.8.7. Earlier versions do not report state, so the
  agent shows Error (`NotReady`) after the startup deadline (START-44). In versions 18.8.7 through 18.18.8, the agent
  still shows Waiting for you after the person approves a tool call. This state lasts until the call finishes.
- **Pi** hides the terminal's cursor and draws its own caret in reverse video.
- **Qwen Code** reports its state via OSC 7501. It reports Idle before it draws its input box. While its screen is empty
  or ends with a spinner and its words, such as `Initializing...`, no message goes in (MSG-28).

## Not done

- On Windows, Codex 0.178.0 and earlier can write an extra space after an emoji containing U+FE0F, such as ❤️ or ⚠️.
  In agent cards, `read_screen` output and windows opened or resized later, text after the emoji may shift one
  column to the right or an old character may remain visible. Facade Framework may also report delivery as
  unconfirmed even if Codex received the message. Upgrading Codex to 0.179.0 or later fixes this problem.
- No replies to OSC 13 through 19 or to ENQ.
- No scrollback for a CLI's alternate screen.
- Neither `facade type -k` nor `press_keys` supports function keys, Insert or Alt key combinations.
- No signal that makes a CLI redraw. The daemon only changes the terminal's size.
- Query replies share the CLI's 1 MiB input queue. If a batch does not fit, the daemon drops it and logs the drop once.

Known limits (TERM-16, TERM-22, TERM-36, TERM-47):

- If a CLI asks for the cursor position and then sends an OSC 7501 query in the same synchronized update, the reply to
  the OSC 7501 query arrives first. We found this by reading the code and have not seen it in use.
- A full redraw restores the default tab stops, eight columns apart. A viewer can get a full redraw when it connects or
  falls behind, when the terminal is resized, when the CLI leaves the alternate screen or when the daemon restarts. If a
  custom CLI has set a tab stop (`ESC H`), cleared one (`CSI g`) or cleared them all (`CSI 3 g`), text separated by tabs
  may no longer line up after the redraw. This can last until the CLI sends the same sequences again. All 12 built-in
  CLIs use the default tab stops and are unaffected.
- On Windows, an agent's CLI can start and display output even though nothing typed into the terminal reaches it. The
  agent can show Idle. Messages to the agent fail with `submission_unconfirmed`. Facade Framework never reports them as
  delivered. Try stopping the agent and resuming it. If `facade resume` says the agent has no saved session to resume,
  start a new agent. We have seen this only once, on a computer under heavy load. The agent's screen log suggests that
  the console host never started reading input. Facade Framework does not check for this at startup. On a busy computer,
  such a check could mistake a slow start for a failure.
- If the daemon crashes after reading terminal output but before logging it, the recovered screen and scrollback lack
  that output, and nothing marks the gap. The CLI's next full redraw restores the screen but not the scrollback. We
  found this by reading the code and have not seen it in use.

## Change guide

- **Attach, the mouse and the host's colors.** See `framework/crates/facade/src/attach/`. Run the `facade` unit tests
  and the scenarios `attach`, `attach_scroll_and_copy`, `recovery` and `takeover`. No test checks that Attach restores
  the terminal's colors (TERM-43), so check that by hand.
- **Size and viewers.** Exercise the kernel and daemon together. Resize with multiple viewers,
  including Attach and a remote watch. Check Windows input as well as output.
- **The screen engine.** See `framework/crates/screen/src/` and the vendored code in `framework/vendor/`. Run the
  `facade-screen` unit tests. For vendored code, also run those of `alacritty_terminal` and `vte` and update
  `framework/vendor/README.md`.
- **Screen recovery.** Test daemon takeover, recovery and memory limits together. Keep
  [storage](interfaces/storage.md) in sync with changes to the on-disk format.
- **Reading and typing.** Exercise both Shell and MCP input. Check the tool descriptions
  against supported keys. For message delivery use the [typing checks](messaging.md#typing-checks).
- **A CLI's terminal behavior.** Compare the affected driver's recordings with the cases
  above. Update those observations when the behavior changes.
