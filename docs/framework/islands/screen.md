# Screen

## Guide

The headless terminal behind every agent: it takes a CLI's output and keeps the cells, scrollback and modes a real
terminal would. Crate `facade-screen`, folder `framework/crates/screen`. It is an island of its own because it is pure
computation that several islands share: the kernel runs one per agent and reads its views, Shell Attach draws with one,
and the scenario tests use it as a viewer's terminal.

```mermaid
flowchart LR
    O["CLI output"] --> S["Screen<br/>facade-screen"]
    S -->|query replies| T["the run's terminal"]
    S -->|viewer output, redraws| V["viewers: Shell Attach, VS Code"]
    S -->|status events, views| A["kernel runtime: state, readiness, typist"]
    S -->|ScreenView| K["kernel: Frame, input and state readers"]
    K --> A
```

### What it owns

All of it in memory, one set per `Screen`:

- **alacritty's terminal** (`alacritty_terminal` and its parser `vte`, vendored in
  `framework/vendor/`): the main and alternate grids, cursor and saved cursor, pen, charsets, modes,
  and the parser with the frame an open synchronized update holds back. The local terminal patch
  tracks paint during input observations, using one byte per visible cell while tracking is active.
- **The unit being written**: the bytes of a character, escape sequence or control string the CLI
  has started and not finished.
- **Supplied terminal colors**: optional RGB values for the foreground, background, cursor and the
  16 colors of the ANSI palette, used for replies to OSC 10, 11, 12 and 4 queries.
- **The native title**. The last title change reported by the terminal parser, used for
  `title_change` and checkpoint redraws.
- **The status glyph**. The value supplied by the agent actor. Viewer output and viewer redraws
  put it before a nonblank native title set after the CLI asked about OSC 7501. Screen remembers
  the question and whether it preceded the current title. A later question leaves the current
  title's eligibility as it was.
- **The modes alacritty keeps private**: scrolling region, active charset (G0 or G1),
  modifyOtherKeys, the kitty keyboard flags (a stack per screen, at most 8 entries), and the tab
  stops.
- **The scrollback**: the newest `SHORT_HISTORY` (100) rows in alacritty as full cells, older rows
  in the store as compact blocks of up to 256 rows of one width. A screen made with `scrollback`
  rows keeps `scrollback + 1`, so that a read can tell whether any row was let go of.

It owns no files, processes, sockets, threads or locks shared with anyone.

### Boundaries

It never does these:

- Depend on another Facade Framework crate, or know about agents, their states, CLIs, runs or the screen log.
- Touch the disk, start processes or threads, or read the clock. The only time it handles is the
  deadline alacritty puts on a synchronized update.
- Reply with a color it was not given, or reply to an OSC 4 query above index 15, any other color
  query, the kitty keyboard query, or ENQ.
- Show a frame that an open synchronized update is still holding back.

### Who it talks to

| Who | What it uses | Where |
| --- | --- | --- |
| Kernel, the agent's screen and its log | `Screen::new`, `feed`, `resize`, checkpoints, colors, titles | `kernel/src/runtime/agent/screen/` |
| Kernel, the agent actor | `feed_observing`, `ParsedOutput`, paint tracking, status glyph, `read`, restart output | `kernel/src/runtime/agent/actor.rs` |
| Kernel, viewers | `redraw` | `kernel/src/runtime/agent/viewers.rs` |
| Kernel, state and readiness | `StatusEvent`, `frame_row_writes`, `output_frame_complete` | `kernel/src/runtime/agent/state.rs`, `readiness.rs` |
| Kernel, the frame its readers share | `revision` | `kernel/src/runtime/agent/frames.rs` |
| Kernel | `ScreenView` and `refresh_view`, for a `Frame` | `kernel/src/rules/reading.rs` |
| Daemon | `TerminalColors`, for the colors a launch brings | `daemon/src/presence.rs` |
| Shell Attach | Viewport redraws, scrollback and selection views, mouse modes, wheel encoding | `facade/src/attach.rs` |
| Kernel and Drivers | `ScreenView`, through the kernel's `Frame`, for the message box, state and dialogs | `kernel/src/rules/input_box.rs`, `kernel/src/rules/reading.rs`, `drivers/src/<cli>/mod.rs` |
| Scenario tests | A `Screen` per viewer | `framework/tests` |

The [Interface](#interface) lists each call.

#### Depends on

- `alacritty_terminal` 0.26.0 from `framework/vendor/`, whose changes let a grid hand the rows its
  scrollback lets go of to a `HistoryKeeper` and take rows back (`vendor/README.md`), and that put
  an emoji's skin tone modifier and joined emoji in its cell and widen a one-column emoji that
  U+FE0F or a skin tone makes a color emoji, unless the screen is set to keep U+FE0F narrow, where
  U+FE0F clears an old character in the cell after the emoji and a flag's two letters share a cell two
  columns wide (TERM-45). A clear of
  the main screen erases the page in place, preserving only its earlier scrollback.
  The Screen queries the cursor row's damage as applied by the terminal parser.
- `vte` 0.15.0, alacritty's parser, from `framework/vendor/`. Complete synchronized frames are
  parsed from the incoming bytes. An open frame holds what it needs across reads in fixed-capacity
  blocks starting at 4 KiB, with 2 MiB total capacity. It releases those blocks when the frame ends,
  before a subsequent frame can allocate its own. The parser reports whether the current frame
  holds output beyond its opening marker and tracks a partial frame resumed after a tab-stop change.
- `arrayvec`, for single UTF-8 characters stored inside cells.
- `base64`, for the words in status reports.
- No Facade Framework crate.

### How it works

```mermaid
flowchart LR
    out[CLI output] --> units[units: Splitter]
    units --> seq[sequences: filter]
    seq -->|viewer_output| viewers[viewers]
    seq -->|marks| feed[Screen::feed]
    seq --> modes[kept_modes]
    feed --> term[terminal: alacritty]
    term -->|rows let go of| store[store / compact]
    term -->|replies, title| feed
```

The files:

- `lib.rs`: `Screen`, `ParsedOutput`, `feed` and the small queries.
- `terminal.rs`: `Terminal`, alacritty's `Term` and parser, and the queue of what alacritty asks
  to send (replies, title changes), with the current known title.
- `units.rs`: `Splitter`, which cuts output into `Piece`s and holds an unfinished one.
- `sequences.rs`: what each piece means: whether viewers get it, which mode it changes, and
  whether it is a `Mark` the screen must look at.
- `kept_modes.rs`: `KeptModes` (region, charset, modifyOtherKeys, keyboard flags) and `TabStops`.
- `program_status.rs`: OSC 7501 parsing and the public status types.
- `scrollback.rs`: `Scrollback`, how rows split between alacritty and the store, and what they
  cost.
- `store.rs`: `Store`, the older rows, and `reflow`. `compact.rs`: `Block`, the compact rows.
- `read.rs`, `view.rs`, `redraw.rs`, `restart.rs`, `resize.rs`: the public reads, redraws, restart
  output and resizes.
- `mouse.rs`: mouse tracking and wheel input reports.

#### feed

1. `sequences::filter` runs the splitter over the bytes. Each complete piece goes to viewers unless
   it is a query, a status sequence or a blank OSC title over no title. It adds the current glyph
   to eligible viewer titles and records mode changes in `KeptModes` at once. Screen switches,
   full resets, tab-stop changes and status events become marks at the offset just after them. A C0 control
   inside a sequence goes to viewers at once, because held back it would act again after a redraw
   that already shows it.
2. alacritty parses up to each mark, then the screen looks at its state there: whether the CLI
   left the alternate screen (viewers then need a redraw), and the cursor's column for a tab stop.
   For a tab stop inside an open synchronized update, the held frame is drawn first and the update
   opened again after, so the cursor is right and a redraw still waits for the whole frame.
3. `OSC 7501 ; ?` queues its reply among alacritty's. Then the screen takes alacritty's replies,
   color queries and title changes in order. Supplied colors go through alacritty's formatter into
   the same replies: OSC 10, 11 and 12 by their named colors, OSC 4 by its index in `ansi`. Other
   color queries get no reply. The screen remembers the latest title and
   returns the replies and title changes with the viewer output and status events.

#### resize

Without a store, alacritty resizes alone. With one, alacritty's result near the bottom depends on
the rows around the cursor and on how many scrollback rows it holds, so `resize_across_store`:

1. lets go of the rows the resize loses, then hands alacritty back the store's newest rows that
   decide the result: the start of a line alacritty holds the end of, the rows a taller screen pulls
   down, and on widening, whole lines enough to fill the screen twice once joined;
2. lets alacritty resize, while the store ignores the rows alacritty drops meanwhile;
3. reflows the store's other rows apart, through a scratch grid that runs alacritty's own reflow
   (`store::reflow`), and puts back alacritty's rows beyond its 100;
4. hands alacritty its 100 newest rows again, and sets the store's limits for the new width.

Tab stops stay, new columns get the default ones, and the scrolling region becomes the whole
screen.

#### view and read

`view` lists the visible cells of the grid in use, wide characters' spacers left out, with whether
each row continues the one above. `read` and `text` walk `AllRows`: the store's rows, alacritty's
scrollback, then the visible screen (the alternate screen has no scrollback). A store row is built
back a block at a time and cached while the walk stays in that block. Rows that wrap join into one
line; blank cells at a line's end and empty lines at the end are left out. A tab moves the cursor
and draws nothing: the cell alacritty keeps it in is a space in views, reads, copies and redraws.

#### redraw

`Redraw` writes, in order: a known start for any terminal (it erases from the top left down, which
no terminal moves into its scrollback, and clears tab stops), the tab stops, the rows with their
styles and links (a wrapped row is written to the margin so the viewer wraps too), the saved
cursor, the scrolling region and cursor (writing the margin cell again to restore a pending wrap),
then modes, keyboard flags, modifyOtherKeys, charsets, pen, and the title if it has text. Viewer
redraws use the same glyph rule as live output.

A checkpoint redraw writes a nonblank native title and the OSC 7501 question if the CLI asked it.
The question goes before an eligible title and after an earlier title. Each is written alone
when it is the only one present. The checkpoint reader discards the synthetic reply and status
event. Restoring a legacy redraw starts with the native title plain and learns from later
output in the log.

For a viewport redraw, each row starts at an explicit position and the cleared space to the right
and below stays blank. Scrollback replays one canonical row per console row. The redraw puts the
cursor at its grid position and applies the screen's scrolling region within the shared height.
Steady viewport updates use that same explicit row placement. They write each row's content and
erase its remaining tail with the default pen. They finish with the cursor, modes and known title.

A scrollback view ends any synchronized update on the host and clears the selected buffer's
visible area. It uses the same explicit row placement and cell drawing, starting in the active
grid's scrollback or visible rows. Shell keeps feeding output to its live screen while displaying
the selected rows.

A selection view keeps the captured rows while the live screen changes. It uses the same
positioned draw and reverses the selected cells' colours while preserving their other styles.
Copying reads from those rows, adding a line feed between rows at a hard line break.

#### The store

A block keeps its rows' characters in one string, the cells as runs that share a style from the
block's palette, combining characters apart, and per row its marks: wrapped, shows something,
carries into the next row on reflow. Reads use the marks without building rows. A full block is
sealed: its style map goes and its vectors shrink. `scrollback_bytes` counts alacritty's rows and
the 32 it reserves ahead as full cells, plus the store's blocks by capacity.
The store counts the oldest rows removed by the row and byte limits until scrollback is cleared.

## Reference

### Interface

`Screen` is the whole surface; the other public types supply its colors or hold its methods' results.

**Kernel, agent's screen** (`kernel/src/runtime/agent/screen/`, the screen and its screen log):

- `Screen::new(cols, rows, scrollback) -> Screen`; an agent's screen has 10,000 rows.
- `feed(&mut self, &[u8]) -> ParsedOutput`, `resize(&mut self, cols, rows)`.
- `feed_observing` lets its reader inspect complete frames in order, including each applied
  synchronized update when several finish in one read. `CursorRowWrites` indicates whether the frame
  wrote or erased any cells on the cursor's row. If so, it also indicates whether the frame began
  before the marked input boundary. Those facts stay with the frame when the PTY splits its output,
  including a split cursor movement.
  If a synchronized update ends with the cursor hidden, the CLI can immediately set the cursor's
  absolute position and then show it. In that case, `feed_observing` reports the same frame's writes
  again with the cursor visible at its new position. Any intervening output unit, input boundary or
  resize cancels this second observation.
  `frame_printed_cell` reports a glyph printed in the current frame after that boundary, including
  when its output spanned several reads. OSC status observations carry the offset of the opening
  escape, which can precede the read that completed it.
- `set_narrow_selector(&mut self, narrow: bool)` and `narrow_selector()`: one switch for a CLI that
  counts columns its own way. Where set, output after the call counts three things differently
  (TERM-45): U+FE0F leaves a one-column emoji one column wide; it then clears a character left in the
  cell after the emoji; and a flag's two letters share one cell two columns wide. A client that
  replays this screen's redraws sets its own screen the same.
- `set_colors(&mut self, colors: TerminalColors)` replaces the colors used for subsequent queries.
  `TerminalColors { foreground, background, cursor, ansi }` has three `Option<[u8; 3]>` fields and
  `ansi: [Option<[u8; 3]>; 16]`, indexed by OSC 4 color number; its default leaves every color
  `None`. OSC 4, 10, 11 and 12 replies use `rgb:rrrr/gggg/bbbb`, each 8-bit channel written twice,
  and the query's BEL or ST ending. No supplied colors means no color replies.
- `at_clean_point()`, then `redraw_with_all_scrollback() -> Vec<u8>` for a checkpoint;
  `on_alternate_screen()` and `has_unfinished_unit()` to say what a forced checkpoint loses.
- `restore_title(&mut self, title: &str)` seeds the title saved alongside a restored redraw before
  replaying later output. It preserves title eligibility from the redraw and produces no title
  change for viewers.
- `synchronized_update_deadline() -> Option<Instant>`, `end_synchronized_update() -> ParsedOutput`.
- `is_drawing() -> bool` reports whether an open synchronized update holds back a frame, as does
  `ScreenView::synchronized_update`. An update opened after a frame holds nothing back until it
  receives output. The parsed start and end of each update have the same effect across reads.
  An update reopened after a tab-stop change still holds back the rest of its frame.

**Kernel, agent actor** (`kernel/src/runtime/agent/actor.rs`):

- `feed_observing(&mut self, bytes, observe) -> ParsedOutput` reports status and complete frames in
  output order, including synchronized frames within one read. For each frame, the observer receives
  a `CursorRowWrites` value. It indicates whether the frame wrote or erased any cells on the
  cursor's row and, if so, whether the frame began before the caller's input boundary. A menu can
  appear outside the cursor's row. The observer uses `frame_row_writes(row)` to check whether the
  CLI wrote to that row in the current frame.
- `ParsedOutput { query_replies, title_change, cursor_row_cells_written, viewer_output, native_activity,
  redraw_viewers, status }`: replies are written to the run's terminal, viewer output goes to viewers, and
  status goes to the state. `title_change` carries the CLI's own title. `native_activity`
  carries the batch's complete OSC 9;4 sequences in order, so a viewer replacing the batch with a
  redraw can still receive them.
- `cursor_row_cells_written` reports cell writes and erasures on the cursor's current row from
  output applied in this call. Cursor moves affect the repaint and leave this evidence clear.
- `mark_pending_frame_earlier()` carries the older origin of an unfinished unit or synchronized
  update. A later feed applies it and starts counting cell writes at its completion boundary,
  including a new frame that follows the boundary within the same read.
- `observe_paint(bool)` starts or stops tracking cells explicitly set by the CLI after a write
  boundary. `has_painted(row, columns)` checks the whole range in a complete frame. The parser
  handles unit and synchronized-frame endings in stream order, including when one read finishes
  an old frame and carries a new one. Tracking starts at the old frame's ending and follows
  the cells if they scroll.
  Ending a synchronized update at its timeout keeps the earlier tracking and holds the update's
  own until the CLI closes it, forgetting it if another update begins first (TERM-57).
- `set_status_glyph(&mut self, glyph: Option<String>) -> Vec<u8>` sets or clears the glyph.
  When the glyph changes and the title is eligible, it returns a title sequence. It may
  repeat the title viewers already see if the CLI's title begins with the glyph and a space.
  During an open synchronized update, later title sequences use the new glyph immediately and
  the setter returns empty bytes. When `feed` or `end_synchronized_update` closes the update,
  its `viewer_output` ends with the eligible title and the current glyph, if set.
- A timer on `synchronized_update_deadline()` releases buffered output for display. `awaiting_sync_end()` stays true
  after that timeout until the CLI explicitly closes the synchronized update, the agent's actor closes it on recovery
  (MSG-43) or a new run starts. A display timeout cannot confirm delivery (MSG-35).
- `end_synchronized_update_retaining_input()` makes the timed-out update visible. Writes from that
  update do not count toward a new frame. The observer can receive frames again when the CLI closes
  the update or starts another one. An input boundary, screen switch, reset or resize can also end
  the wait (TERM-57).
- `read(lines) -> Reading { text, lines, alternate, older, trimmed }` is what `ReadScreen` gets.
- `bracketed_paste()` and `application_cursor_keys()` decide how typed input is encoded.
  `paste_suspended()` distinguishes a mode this run turned off from one it never enabled (MSG-33).
  A checkpoint replays both changes for a suspended mode. A run restart clears this history.
- `leave_for_restart()` then `reset_for_restart()`: output the actor feeds through the screen, like
  CLI output, when a new run starts in the same terminal. It closes a synchronized update still
  holding the display back, not one whose display timed out (TERM-57), and leaves the alternate
  screen. After restoring the default modes and tab stops, it moves the cursor home and erases the
  visible rows and scrollback. Log replay applies the same output. The private reset marker
  `OSC 7501 ; facade-title-reset ST` clears title negotiation and preserves the native title.
  Screen consumes the marker without a status event, query reply or viewer output.

**Kernel, viewers** (`kernel/src/runtime/agent/viewers.rs`): `redraw(keep_scrollback, include_scrollback)`, which
replays at most `REDRAW_SCROLLBACK_ROWS` (1,000) scrollback rows. A redraw waits while `synchronized_update_deadline()`
is set.

**Shell, Attach** (`facade/src/attach.rs`):

- `redraw_for_attach(viewport, include_scrollback)` is a full redraw in the buffer Shell has
  selected. It keeps host scrollback. `redraw_in_viewport(keep_scrollback, include_scrollback)`
  uses the ordinary redraw's buffer handling and scrollback options. Viewport draws place the
  grid at the top left of a terminal with at least as many rows and columns.
- `redraw_in_viewport_update()` overwrites visible rows in the selected buffer of a larger
  console, erases stale row tails, and restores the cursor, nonblank title and modes. Shell feeds later
  output to its screen of the shared size before drawing.
- `redraw_scrollback_view(offset)` draws one viewport in the selected host buffer, starting
  `offset` rows above the live view. It clamps the offset to the active grid's readable scrollback.
  The application alternate grid has no scrollback. The draw clears unused host margins, hides
  the cursor and preserves input modes. The host must be at least as large as the shared grid.
- `scrollback_range()` gives the active grid's readable row positions, ending at the top of
  the live viewport. It excludes the extra retained row used to detect trimmed reads. The compact
  store counts dropped rows so Shell can keep a row selected across feeds at the same size. Shell
  resets the selection on a redraw or explicit scrollback clear.
- `selection_view(offset) -> SelectionView` captures one viewport of styled cells at the same
  offset as `redraw_scrollback_view`. `SelectionView::redraw(selected)` paints that capture with
  optional selection endpoints. `SelectionView::text(anchor, end)` copies the highlighted cells
  without the blanks at the end of a line. The one-based `(column, row)` endpoints are inclusive and
  can be in either order. The selection includes whole wide characters and joins soft wraps in
  copied text.
- `title_output()` gives the sanitized title sequence for viewers using the same status glyph rule
  as viewer output. It is empty when the CLI has no nonblank title.
- `end_synchronized_update()` before a full frame, when Shell cannot wait for the update to end: the
  frame then includes the output held back, and what follows it continues from there.
- `reports_mouse()` follows the CLI's active tracking mode. `mouse_modes()` sets the CLI's tracking
  and encoding modes on a viewer, on or off, with each group's active mode last: a terminal can take
  any reset as turning the whole group off. Redraws use it too. `encode_wheel(col, row, delta, modifiers)`
  uses the current SGR, UTF-8 or legacy encoding. It takes one-based grid coordinates, 120 delta
  units per tick, positive for up, and Shift, Alt and Ctrl bits 4, 8 and 16. It returns `None`
  without tracking or when the input cannot produce a report.

**Kernel, state and readiness** (`kernel/src/runtime/agent/state.rs`, `readiness.rs`):

- `StatusEvent { Asked, Report(StatusReport), Reset, ShellPrompt }`,
  `StatusReport { state: Option<ReportedState>, kind: Option<BlockKind>, text: Option<String> }`. `BlockKind` keeps the
  word OSC 7501 uses; the kernel's agent state turns it into a `WaitKind`.
- `view() -> ScreenView`, and `revision()`, which changes whenever what a view shows can have changed.

**Kernel and Drivers** (`kernel/src/rules/reading.rs`, `drivers/src/<cli>/mod.rs`): `ScreenView { rows, cols, continues,
cursor, cursor_visible, synchronized_update }` and each cell's `text()`, `column`, and attributes identify
dialogs and the CLI state on screen. Cells with equal terminal colors have the same color ID.
`background` is absent for the default background. `output_frame_complete` checks for a
partial sequence or a synchronized update. A display timeout can expose the partial frame
to viewers. Delivery also checks `awaiting_sync_end()` until the update closes (TERM-57, MSG-43).

`visible_text()` returns plain text for screen checks, one line per visible row, including
line breaks at soft wraps. It skips wide cell spacers and trims trailing spaces.

`Screen::frame_row_writes(row: usize) -> CursorRowWrites` reports cell writes and erasures on a
zero-based viewport row in the observed complete frame. Writes follow their cells through
scrolling. `Current` marks writes in a frame after
the marked input boundary, `Earlier` marks writes in a frame that began before it, and `None`
means the frame left the row untouched. The kernel uses the row of a drawn caret when the terminal
cursor is elsewhere.

**Scenario tests** (`framework/tests`): a `Screen` per viewer, to check what a viewer would show.

OSC 7501 itself, the Program Status Protocol, is an outside protocol; `program_status.rs` holds the
limits it sets.

### Invariants

- Reads, views, redraws and resizes give exactly what a terminal keeping every scrollback row in
  alacritty would give. Where a row lives (alacritty or the store) never shows.
- Reads, views and redraws keep a single UTF-8 character inside its cell's text representation.
  A longer combining sequence keeps every character, and a wide cell keeps its first column.
- An emoji with a skin tone modifier, or emoji joined by zero width joiners, take one cell: the
  modifier and each joined emoji go into that cell like combining characters. U+FE0F after a
  one-column character with an emoji presentation, such as ❤, ⚠ or a keycap's digit, and a skin
  tone on a one-column emoji such as ✌, make that cell two columns wide, as a wide character: at
  the right margin the emoji moves to the next row, and without automatic wrapping it stays one
  column wide in the last column. The sequences then take the columns the CLIs count and kitty,
  WezTerm and Ghostty draw. Emoji outside the emoji blocks that a joiner adds, such as ⬛ or ↔,
  still take their own columns. A screen with `set_narrow_selector` leaves such a one-column
  character one column wide, clears a character left after it, and keeps a flag's two letters in
  one cell (TERM-45). Other widths are alacritty's own.
- Viewers get whole characters, sequences and strings only, and never a terminal query or an
  OSC 7501 sequence. Eligible OSC 0 and OSC 2 titles get the current glyph and a space unless
  they already begin with them. A blank title has only whitespace or control characters.
  A blank OSC 0 or OSC 2 reaches live viewers as a reset only if the CLI
  currently has a nonblank title. The filter starts with the screen's title before `feed` and
  follows OSC titles and the OSC 7501 question in stream order.
- A viewer that takes `redraw` and then every later `viewer_output` and glyph update (or a new
  redraw when `redraw_viewers` is set) gets the screen's cells, cursor, title when known, modes,
  tab stops, modifyOtherKeys and keyboard flags. After a title reset, a viewer that gets its title
  from a redraw or `title_output` keeps its last CLI title until the CLI sets another or the
  attachment ends. This includes Attach on a console larger or smaller than the shared grid and
  viewers that fell behind.
- At a clean point (`at_clean_point`: main screen, no unit half-written, no open synchronized
  update), `redraw_with_all_scrollback` fed to an empty screen of the same size and scrollback
  rebuilds the rows, cursor, pen, nonblank native title, title negotiation, charsets and modes.
- Query replies and status events come in the order the CLI wrote what caused them. The reply to
  `OSC 7501 ; ?` and replies to supplied terminal color queries stay among alacritty's own replies.
  Each query of a supplied color gets one reply; an omitted color gets none.
- `scrollback_bytes` stays within `SCROLLBACK_BUDGET` (2 MiB). Past it, whole blocks of the oldest
  rows go, and a read reports `trimmed`.
- Besides its scrollback a screen takes its two grids' cells and little more: the frame that a
  synchronized update holds back takes memory only while an update is open, and never more than the
  parser's 2 MiB limit.
- A status report that breaks any limit of the protocol is dropped whole. Its words are only ever
  text: base64 decoded, at most 2,048 bytes, no control characters.

### Change guide

- **Files.** `framework/crates/screen/src/`; the file list is in [How it works](#how-it-works). Changes to alacritty or
  vte go in `framework/vendor/` and are listed in `framework/vendor/README.md`.
- **Tests.** `cargo test --locked -p facade-screen --lib` from `framework/`, then the scenarios that draw through a
  viewer, such as `cargo test --locked -p facade-scenarios --test 'attach*'`. See [testing](../quality/testing.md).
- **Docs.** This page; the [terminals spec](../spec/terminals.md) when what a person sees changes.

Read the code in this order:

1. `lib.rs`: `Screen::new` and `Screen::feed`.
2. `sequences.rs`: `filter` and `read_piece`, then `units.rs`: `Splitter::take`.
3. `redraw.rs`: `Redraw::build`.
4. `read.rs`: `AllRows` and `Screen::last_lines`.
5. `resize.rs`: `resize_across_store`, with `store.rs` and `compact.rs` beside it.

### Pitfalls

- **Emoji widths.** A skin tone or zero width joiner sequence took several cells while the CLIs counted one, and a
  one-column character with U+FE0F drew narrower than the CLIs expected. The vendored alacritty now puts the
  modifier and joined emoji in one cell and widens such a character to two columns (`6086d4c8a`, `bf1558674`).
- **Clean points (a risk, not a recorded fix).** A checkpoint taken while a unit is half-written, a synchronized update is open or the alternate
  screen is in use loses state; only `at_clean_point` checkpoints are lossless, and a forced one says what it loses.
