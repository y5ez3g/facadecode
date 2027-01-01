# Screen

Use this page to change how terminal output becomes cells and how Attach and tests replay it.
See [terminal rules](../spec/terminals.md) for visible behavior and [kernel](kernel-agent.md#screen) for input decisions.

## What it owns

Keep unfinished characters and control sequences across reads. A redraw must reproduce even the
modes the parser keeps private. Preserve the native title for checkpoints and format nonblank
titles only for viewers.

Keep one extra history row to tell whether a read lost anything. Exclude it from selections.
The terminal patch tracks paint during input observations at one byte per visible cell.

## Boundaries

The crate works in memory. It owns no files, sockets, processes, threads or shared locks. It has no dependency on
another Facade Framework crate and knows nothing about agents, runs, CLIs or the screen log.
Screen does not read the clock. The caller handles the deadline for a synchronized update.
Only supplied colors can produce color replies.
Screen ignores OSC 4 indices above 15, other unsupported color queries, the kitty keyboard query and ENQ.
A frame stays hidden while an open synchronized update holds it back.

The vendored terminal (`framework/vendor/`) hands history back to the grid on resize,
tracks writes to the cursor row and handles flags and joined emoji (TERM-44, TERM-45). Clearing
the main page in place keeps earlier scrollback. A synchronized frame can span reads. Release
its buffers before allocating another frame, even when both arrive in one read.

## Interface

Follow the screen implementation (`framework/crates/screen/src/`) for method signatures. The contracts below explain what each caller needs.

### Which writes belong to a frame

- Keep 10,000 rows for the agent. Viewers have a separate limit.
- Inspect complete frames in order, including each applied
  synchronized update when several finish in one read. `CursorRowWrites` indicates whether the frame
  wrote or erased any cells on the cursor's row. If so, it also indicates whether the frame began
  before the marked input boundary. Those facts stay with the frame when the PTY splits its output,
  including a split cursor movement.
  If a synchronized update ends with the cursor hidden, the CLI can immediately set the cursor's
  absolute position and then show it. In that case, `feed_observing` reports the same frame's writes
  again with the cursor visible at its new position. Any intervening output unit, input boundary or
  resize cancels this second observation.
  A status observation borrows the screen at the point where the parser reached the event. For OSC it also
  carries the offset of the opening escape, which can precede the read that completed it.
- Reset row evidence at each state report. Supply none for an unchanged grid or an update
  already open at the report, even if the cursor returns on a later read.
- For OSC 4, 10, 11 and 12 use the supplied colors only. Repeat each eight-bit channel to give
  four hex digits and preserve the query’s BEL or ST ending.
- Take a checkpoint at a clean boundary, including all scrollback rows. Check
  the alternate buffer and unfinished units to determine what a forced checkpoint would lose.
- Restore the saved title before
  replaying later output. It produces no title change for viewers.
- A synchronized update opened after a frame holds nothing back until it receives output.
  Its start and end must have the same effect across separate reads.

### What viewers may see

Send replies to the CLI and status to the actor. Preserve complete OSC 9;4 sequences in order
when replacing incremental updates with a redraw. Moving the cursor alone proves no cells were
written or erased. Keep the original input boundary for an unfinished unit or synchronized update.
A new frame in the same read starts fresh evidence.

Apply pending title formatting when a new nonblank title arrives. To refresh the existing
title, wait until a synchronized update ends or times out and send only a changed result.
For a missing Claude Code status glyph, check [when the driver formats the title](kernel-agent.md#window-title).

- A display timeout releases buffered output but cannot confirm delivery (MSG-35). An update
  can still await its closing sequence until the CLI sends it, the actor closes the update
  during recovery (MSG-43) or a new run starts.
- A timed-out update becomes visible. Writes from that
  update do not count toward a new frame. The observer can receive frames again when the CLI closes
  the update or starts another one. An input boundary, screen switch, reset or resize can also end
  the wait (TERM-57).
- Distinguish suspended bracketed paste from a mode never enabled. A checkpoint must replay both
  transitions. Clear that history when a new run starts (MSG-33).
- Reset the terminal in two parts when a new run starts in the same terminal.
  The actor feeds them to the screen in order, just as it feeds CLI output. The first part closes a
  synchronized update only if it is still holding back the display (TERM-57). It also leaves the
  alternate screen if active. The second part restores the default modes and tab stops, moves the
  cursor home and clears the visible rows and scrollback. Replaying the log applies the same output.
  The private marker `OSC 7501 ; facade-title-reset ST` tells Screen that a new run starts. Screen
  then no longer waits for the end of an update that the earlier run left open (TERM-57), and
  forgets whether that run used bracketed paste (MSG-33). The native title stays.
  Screen consumes the marker without a status event, query reply or viewer output.

### Redraw for Attach

Defer a redraw during a synchronized update. A viewer can keep its own history or receive up to
1,000 rows of agent history.

- Each viewer replays a redraw and later output on its own screen. It
  keeps up to 1,000 rows of scrollback, the most a redraw can include.
- Redraw the entire grid in the buffer Shell selected. Omit the agent’s
  scrollback and preserve the host’s. To draw in a viewport, place the grid at the top left
  of the host terminal, which must have at least as many rows and columns as the grid.
- A redraw overwrites visible rows in the selected buffer of a larger
  console, erases stale row tails, and restores the cursor, nonblank title and modes. Shell feeds later
  output to its screen of the shared size before drawing.
- Scrollback covers the active grid's readable row positions, ending at the top of
  the live viewport. It excludes the extra retained row used to detect trimmed reads. The compact
  store counts dropped rows so Shell can keep a row selected across feeds at the same size. Shell
  resets the selection on a redraw or explicit scrollback clear.
- Capture the styled viewport before selection. Clamp to readable history. The alternate grid has
  none. Hide the cursor, clear unused margins and preserve input modes. Accept either endpoint
  order, include both endpoints and whole wide characters, trim trailing blanks and join soft wraps.
- A redraw uses the live sanitized nonblank title. If Attach must show buffered output before an
  update ends, continue drawing from that result.
- Set each group’s active mouse mode last. A terminal can treat any reset as disabling the whole
  group. Use the active encoding and one-based coordinates. Without tracking send nothing.

### Separate presentation from input evidence

A display timeout exposes partial output to viewers. Keep waiting for the end of the synchronized
update when judging delivery (TERM-57, MSG-43). Preserve equal color identities and distinguish
the default background. Plain screen checks keep soft wraps as row breaks and omit wide-cell
spacers and trailing spaces.

## Not done

- **Known limit.** On Windows, Attach ignores `narrow_selector` in
  older snapshots. If a Codex session started with `narrow_selector` set to
  `true`, text following an emoji that contains U+FE0F can shift one column to the right until Codex redraws the
  line. This can happen when Attach reads an older snapshot or when a new daemon takes over that session, even
  with newer versions of Codex. On Codex 0.178.0 and earlier, distinguish this from the
  [extra space written by Codex](../spec/terminals.md#not-done).
- **Known limit.** A forced checkpoint can lose state during an unfinished unit, an open synchronized update or
  use of the alternate screen. The log records the loss (TERM-48).

## Invariants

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
  still take their own columns. Writing over either column of a two-column flag removes the whole flag
  (TERM-44). Other widths follow alacritty.
- Viewers get whole characters, sequences and strings only, and never a terminal query, an OSC 7501
  sequence or an OSC 7577 sequence. The filter applies the actor's formatting function to nonblank
  OSC 0 and OSC 2 titles. A blank title has only whitespace or control characters. A blank OSC 0 or
  OSC 2 reaches live viewers as a reset only if the CLI currently has a nonblank title. The filter
  starts with the screen's title before `feed` and follows OSC titles in stream order.
- A viewer that takes `redraw` and then every later `viewer_output` and title update (or a new
  redraw when `redraw_viewers` is set) gets the screen's cells, cursor, title when known, modes,
  modifyOtherKeys and keyboard flags. After a title reset, a viewer that gets its title
  from a redraw or `title_output` keeps its last CLI title until the CLI sets another or the
  attachment ends. This includes Attach on a console larger or smaller than the shared grid and
  viewers that fell behind.
- At a clean point (`at_clean_point`: main screen, no unit half-written, no open synchronized
  update), replaying the output of `redraw_for_checkpoint` on an empty screen of the same size and scrollback capacity
  rebuilds the rows, cursor, pen, nonblank native title, charsets and modes.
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

## Change guide

Record terminal patches in `framework/vendor/`. For visible changes check `../spec/terminals.md`
and exercise both Screen and Attach.
