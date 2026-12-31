# Kernel agent

The [kernel](kernel.md) runs one Tokio task per managed agent. This task, the actor, coordinates the terminal,
screen, state, startup, input and viewers for each successive run. Guests have no actor.

Read this page before you change how an agent handles terminal input, reports its state, delivers a message or
recovers a screen. For the lifetime of a run, see [kernel runs](kernel-runs.md#runtime).

## What it owns

Paths below are relative to `framework/crates/kernel/src/runtime/agent/`.

| Module | Responsibility |
| --- | --- |
| `actor/` | Wait for commands, terminal I/O, tool connections and timers. Route output through the screen to viewers, state, readiness and the typist. |
| `person.rs`, `enter.rs`, `card.rs` | Classify the person's keys, check whether the CLI accepted Enter and read the person's line for the agent card. |
| [Terminal](#terminal) | Hold the terminal and queue input. |
| [Screen](#screen) | Log changes and recover the screen. |
| [State](#state) | Interpret reports and screen readings and keep the state file. |
| [Terminal input](#terminal-input) | Combine what the driver reads with the order of writes and observations. |
| [Typist](#typist) | Type calls and messages one at a time and settle deliveries. |
| [Viewers](#viewers) | Send snapshots and updates to clients. |
| [Readiness](#readiness) | Schedule the start keys and authorized startup answers. |

## Boundaries

During a run, only the actor can change the shared `Status`. Its handles read the status under a leaf lock. The
actor knows nothing about other agents, writes only to its own terminal and leaves run transitions to `runtime`.
The daemon owns the database, including the [agent record](daemon.md#the-listed-record), and implements
`Ledger`. The actor uses the kernel's driver interface to interpret a frame.

## Interface

`mod.rs` exposes the actor to `runtime`, which wraps its handle in the daemon's `Agent`.

- `spawn(ActorStart, rx, tx, events) -> anyhow::Result<AgentHandle>`. `ActorStart` includes the agent's ID, initial
  `Status`, optional `PtyMaster`, `ScreenStart`, optional rule name, `Ledger`, `StateStart` and initial terminal colors.
  Its `allow_auto_answer` flag controls whether Facade Framework may answer the CLI's startup question. `events` is
  the first run's stream. `InstallRun` carries the next run's stream and `Option<TerminalColors>`. `None` leaves the
  screen's colors in use and `Some` replaces all of them, before the actor reads the run's terminal.
- `AgentHandle` provides the current `status()`, `run()`, `rule()`, `exit()` and `settled()`, which turns true once
  viewers were told the exit after the run's last output. `mark_status_shown()` also notes the state that clients see
  (MSG-48). `send(AgentCommand)` addresses the actor. `refuse_input(run) -> Option<Refusal>` keeps a run from taking
  input until the `Refusal` drops (LIFE-12). `note_relay_connected(run, at)` records when the
  run's first verified relay connected, which can give its CLI more time to start (START-44).
- `Status::incident` numbers what a run needs someone for: a wait for the person or an error. The number tells one
  trouble from the next of its kind. The daemon times it for the creator's notice (LIFE-31).
- `AgentCommand` includes `WriteInput` and `ResizeTerminal`, `AttachViewer`, `ResizeViewer` and `RemoveViewer`,
  `ReadScreen` and `Inspect`, along with run transitions and paste settlement. `Input` is `Raw`
  keys, `Typed` text or keys, or a `Message`.
- `Screens`: `new(folder)`, `folder(id)`, `remove(id)`, `delete_without_records(kept)`.
- For recovery: `recover_screen`, `saved_size`, `screen_writes`, `Kept::read` and `instant_of`.

## How it works

### Input order

- Input and exits reach only the run they name. Each run has a number, starting at `FIRST_RUN`; `WriteInput`, `ProcessExited` and `StartPrompt` for any other run are refused as ended or dropped. An exit of a run whose terminal is not installed yet waits until it is.
- Automatic input never interleaves. Messages wait behind the first prompt and
  the start keys. Calls wait while the start keys are planned. The person's keys also wait
  once the plan has taken the input ([readiness](#readiness)). Held keys and calls go on in the
  order they came, after prior startup strokes, ordered sequences and the person's Enter.
  Enter can hold later input until the terminal shows where it went.
- An ordered input sequence enters the typist once. Earlier accepted input runs first. Later calls and raw Attach input wait until the sequence's last write.
- Buffer the person's keys in order during a delivery for at most the transfer estimate plus
  2.7 seconds, bounded by its deadline. When a question opens, the actor immediately forwards the
  keys it held during the paste to the CLI in the order it received them (MSG-30, MSG-39). A partially
  written paste may still need its closing marker before the person's next key (MSG-37, MSG-39).
  During a takeover, the outgoing daemon's actor immediately sends the closing marker before
  forwarding the person's keys, even if a question is open (MSG-42).
- A reported wait or a recognized dialog blocks the automatic writes. A complete ordinary
  frame after withdrawal reopens delivery. If the last complete frame preceded withdrawal,
  an ordinary frame releases the person's keys immediately. Automatic
  delivery allows 200 ms without a new wait (MSG-30).
- Before each automatic write, the actor reads all CLI output that was available on its first attempt
  at that write. This applies to the symbol, the Backspace that takes it back, each part of the body,
  the closing paste marker and Enter. It checks the latest input against the same conditions it used
  to prepare the write. A pending keystroke, a draft, an incomplete frame or a startup keystroke can
  block the write. Even after the display timeout, a synchronized update stays incomplete for delivery
  until the CLI closes it or the daemon closes it on recovery (MSG-43).
- The actor passes complete frames and native reports to the typist in order. The first
  symbol, the body and the submission each need separate evidence (MSG-33 to MSG-35).
  A native report of work after Enter confirms delivery only if the CLI was not reporting work when
  the typist pressed Enter. A frame read after Enter can also confirm delivery if it shows the same
  input box without the message (MSG-35). The person's Enter cannot prove delivery.
  When the terminal writes a key, it records how much output the CLI has produced. The actor
  checks the output up to that point to tell whether the key answered a question or arrived after
  the question closed. An answer does not replace the typist's Enter. If the daemon sends two or
  more keys after the CLI last displays or reports the question but before the daemon sees it
  close, the typist presses Enter only if the visible characters in the box match those of the
  entire message (MSG-39).
- `CardReader` reads the person's line from the input box in each complete frame. It uses the box
  stored after a delivery or learns one from the person's first keystroke. It keeps up to 256
  Unicode code points. If the last frame showed no box, Enter records no line (MSG-56, MSG-60,
  MSG-61).
  A new run inherits neither the stored box nor the learned box (MSG-35, MSG-61).
- After Enter, `TypedLine` waits up to four seconds for a frame that shows the box empty. A new
  keystroke can end that wait. A tool write, a message paste, the end of the person's input or a new
  run discards the unfinished line (MSG-58). The actor follows the person's
  keys: the exact line, the number of characters known to remain, or an uncertain line
  (MSG-39). A saved flag leaves the line uncertain after takeover (MSG-41).

### Frames and recovery

The actor notifies the session follower after it processes each batch of CLI output, including bytes
waiting in the terminal at takeover. A session reported in that batch needs no later output to wake the
follower (START-16).

- Each frame is read from the screen once. `LoggedScreen::frame` gives the
  [Frame](../../../framework/crates/kernel/src/interface/reading.rs) that the input, wait, state, card and startup
  readers share. Within a turn of its loop the actor reads the screen again only after output, a synchronized
  update's end or a resize (`Screen::revision`). It hands the frame to them in the order of the terminal's
  events. The typist keeps the last frame and the one before its symbol (MSG-33), and the card the one before a line's
  first key (MSG-61). Which rows a read wrote stays with the screen.
- The frames can reuse row allocations. At the end of a turn the actor lets go of a frame that no
  reader keeps. The daemon keeps up to four reusable views, each with up to 160 KiB of storage. It
  drops a frame's cell contents before returning the storage.
- The actor releases an ended run's terminal engine and closes its screen log after output has drained and the last
  viewer has left. Released screens share a read-only blank screen until a caller needs their saved content. When the
  last managed run is let go, `runtime` releases the unused view storage and the daemon its SQLite pager memory.
- A question taller than the screen, such as Kiro's trust-all-tools warning, pushes its top into
  the scrollback, where the CLI's redraw after the answer cannot reach. When the person or Facade Framework
  answers a question of the CLI's own before anything was said in a new session, the actor erases
  the scrollback (`CSI 3 J`, logged and shown) if it holds at most a screenful.
- The status shows a run's end before anything waiting on the run learns it. The installed run number changes when its
  terminal is installed. Input is fenced from the previous run as soon as restart preparation begins.
- Restart preparation reserves the next run and its requested size, waits for screen log room,
  and keeps the ended screen. Once the replacement run is committed and its terminal opens,
  the actor finishes the old viewer frame, logs an empty screen with fresh terminal modes,
  and applies the requested size and any supplied colors before reading the new run's output.
  The native title carries across the reset.
- When the actor recovers a running record, it continues from the replayed screen. If the log ends
  partway through a frame and the terminal has no unread output, the actor closes the frame at the
  end of the log. The next message's symbol makes the CLI redraw the input (MSG-43). When recovery
  adopts a Keeper run for an ended record with a different PID, the actor clears the replayed
  screen before reading output and uses the replacement terminal's size when available, or the
  replayed size. The replacement run's state reading starts without evidence from the old grid.

### Attach and status

- An admitted Attach reports its viewer name for the life of its watch. The actor reads the CLI
  title from the terminal and restores the last title from the screen log.
- Shared Attach uses the minimum column and row counts of live viewers with a valid capacity.
  The actor recomputes on join, resize and detach. It applies PTY size and the logged screen
  size before delivering a full redraw. The grid stays at its last size when the last viewer
  leaves.
- After validating a viewer resize, the actor applies any supplied editor color sample to the
  named foreground, background and cursor slots. The indexed ANSI palette stays in use.
- A screen snapshot carries the process state and any recorded exit from the actor. The daemon adds the agent's name
  from its record. An exact final snapshot waits for the existing exit drain and admits no live viewer. A dedicated
  Shell viewer signals the watched run's terminal exit independently of queued screen changes. Inspect includes the
  authenticated client kind and source machine of shell and editor viewers.
- The actor reports each change of the status as `Event::StatusChanged`, and the daemon then reads the status and
  publishes the record. A CLI waiting for the person or reporting an error is reported at once; other changes within
  200 ms go out together.
- The actor puts the state into the status through `UnknownHold` (MSG-48). Startup and the window title use the state
  the actor just read, before `UnknownHold` applies. Message delivery depends on whether the input box is ready. What
  decides from the published record, such as notices, viewers and session-name following, looks for `Starting`,
  `Working`, `WaitingForYou`, `Error`, a change from `Working` or a first input; the hold neither shows, makes nor hides
  any of them. After a person's keys from an attached terminal, until the typist next writes or a new run starts, the
  hold also compares the state that `Shared::show` last gave the daemon to publish, so a state recorded since and not
  yet sent, such as Claude's `Working` for `/exit`, does not end it. The topic never carried that state and the hold
  still puts back only `Idle` or `JustDone`, so this too neither shows, makes nor hides any of them.
- If a configured Facade Framework server fails to connect by the managed run's startup deadline, the
  actor logs the configuration path supplied when the run was prepared.

### Input capacity and shutdown

- At most `MAX_INPUT_BYTES` (1 MiB) of input waits, counted as the CLI's terminal takes it.
  Each byte of a message being typed counts toward this limit until the terminal accepts it
  (TERM-17).
  The first prompt reserves room for its rendered text before the agent is listed. Later
  messages use the remaining room. If the first prompt settles while startup still waits,
  its run releases this reservation so following messages can reach the composer. The actor
  gives back input that must wait for room and refuses input that is too large to fit on its own.
- Quiet replies once issued input has drained and the last reads have gone through the screen
  log. A reply held behind a raw escape can still follow its tail while the quiet actor owns
  the terminal. EOF discards the held replies along with the terminal's unwritten input.
  If the terminal has yet to accept the symbol, the daemon clears the stored `paste` field at a
  clean takeover or when the input no longer allows delivery. The message can be offered again
  under its original deadline. `LetGoBeforeStop` releases the signal pipe.

### Terminal

The terminal, as a `PtyIo`, and the input waiting for it.

- **Owns:** the `PtyIo` (none between runs or once the run's output ended), the input queue, the last output read, the bytes written so far and when.
- **Keeps:** Input is written in order, at most 64 KiB at a time; a read takes at most 64 KiB. The count of bytes written never resets, across runs too: the typist finds its own bytes by it. Letting go of the terminal, as a read that finds the end of its output does, drops the queued input and the last output. `ready` can be cancelled safely. A write under way is given the same head of the queue until it returns; clearing the queue keeps those bytes. `stop_reading` leaves no read under way.
- An automatic intent can reach the system after earlier accepted input drains. Before the first
  write attempt, the terminal advances through the ready output prefix and returns it to the actor
  for revalidation. For a paste over 4 KiB, the terminal buffers the remaining text. Before each later
  part and the closing marker, it passes the output available on the first attempt at that write to the
  actor for revalidation. The actor owns the unissued intent and its original deadline. `DeliveryIssued`
  registers the system's delivery range. `KeyWriteIssued` gives the actual offset of a startup
  stroke at system handoff, and `KeyWriteExpired` identifies an unissued stroke that reached
  its deadline. `Wrote` confirms
  pending writes. A write the system takes in part keeps the rest in order.
- **Never does:** parse output, decide what input may wait, or select a submission key.
- The actor checks the current frame before allowing an automatic write (MSG-33). On a new or
  resumed run, the actor waits for the CLI to draw a complete frame with visible text. A recovered
  run can use the screen reconstructed from the log. The current frame must be complete and no
  synchronized update may be open. If the CLI has disabled bracketed paste after enabling it, the
  actor waits for the CLI to enable it again. Startup, pending input from the person, a dialog or a
  reported wait can block the write. When the CLI withdraws a reported wait, automatic writes remain
  on hold until the CLI updates the cursor's row in an ordinary frame or 200 ms pass without another
  reported wait (MSG-30). The actor rechecks the input before offering the write to the terminal. A
  redraw or the end of the 200 ms interval wakes the actor.
- **Interface**
  - Lifecycle — `new(Option<PtyMaster>)`, `install(PtyMaster)`, `detach()`,
    `stop_reading()` (async), `let_go_before_stop()`, `is_open()`, `is_closed()`
    and `set_size(cols, rows)`.
  - `ready` and `ready_with_input` return `Read`, `Closed`, `Wrote`, `DeliveryIssued`,
    `KeyWriteIssued`, `KeyWriteExpired`, `ReadFailed` or `WriteFailed`.
    Read the last output with `read_now() -> Option<usize>` and `output() -> &[u8]`.
    Input methods are `push(&[u8])`, `clear()`, `queued()`, `written()` and `written_at()`.

### Screen

`LoggedScreen`: the agent's screen and its screen log, in memory or left in its files. `Screens`
manages `framework/screens/`, which contains one folder per agent.

- **Owns:** the `Screen`, the frame its readers share, the open screen log, the checkpoint being written and the count of checkpoints being written. The files in `framework/screens/<id>/`: `<g>.checkpoint` (size, a redraw with scrollback, a SHA-256 checksum), `<g>.log` (output, resize and synchronized-update-end records), and `current`, which names the published generation.
- **Keeps:** Every change is logged before the screen takes it. After 4 MiB of output a clean screen requests a checkpoint slot in arrival order. It keeps logging while it waits. The released slot wakes the oldest eligible request, and that checkpoint holds the slot from capture through publication. At the log's 64 MiB cap a checkpoint is forced, and the log says what a recovery from it loses (TERM-48). A full log reads no output until its checkpoint is written. A retry that confirms a published generation still rotates a full log before taking more output. A quiet agent cancels its queued optional request. The exit barrier closes optional admission before counting the writers already active. A checkpoint is synced before `current` names it, and the folder is synced before older generations are deleted. Recovery starts from the published checkpoint or a valid older one. Folders and files are private through base (0700 and 0600 on Unix); a folder is synced through base, which needs nothing on Windows.
- **Never does:** touch the terminal, read CLI rules or track viewers. Only `Screens` deletes an agent's screen folder, and only at the request of `runtime`.
- **Interface:** `create(folder, id, cols, rows)` (async), `recovered(folder, id, screen, log)`, `released(folder, id)`; changes: `feed(bytes) -> ParsedOutput`, `resize(cols, rows)`, `end_synchronized_update()`, `set_colors(TerminalColors)` for the screen it holds and every screen it holds later; reads: `screen() -> &Screen`, `is_held()`; checkpoints: `checkpoint_if_due()`, `is_full()`, `checkpoint_waiting()`, `checkpoint_running()`, `checkpoint_waits()` (admission and completion futures), `admit_checkpoint(slot)`, `finish_checkpoint(written)`; memory: `let_go()`, `hold()`, `hold_with_log()`, `finish()` (async). Recovery uses `recover_screen` and `saved_size`. `Runtime::close` waits for `screen_writes()` to reach 0 before the daemon exits or a newer build takes over.
- `set_named_colors(&mut self, colors: TerminalColors)` replaces the three named slots, including
  any absent slot, and retains all indexed ANSI slots. Like `set_colors`, it updates the held Screen
  and the sample used when the same Logged Screen opens a Screen again.
- `word_title(TitleWords) -> Vec<u8>` forwards to the held screen and returns the title
  bytes for viewers. The screen log and checkpoints keep the CLI's own title.

### State

`StateTracker`: which of the 8 states the agent is in, from what its CLI reports and shows and from Facade Framework's own facts.

- **Owns:** what the CLI reported and its screen showed, the turn, a question the CLI asks, whether the run got its tools, how the run ended and who asked for the stop that ended it (LIFE-15), what was last said to the agent, and the file `framework/screens/<id>/state`.
- **Keeps:**
  - `Ended` takes priority, followed by the CLI's own `WaitingForYou` or `Error`, a question in
    place of the input box (`WaitingForYou`), and unavailable tools (`Error`). Current work reads
    `Working` and retains any unseen completion. Next come `JustDone`, the brief `Working` hold,
    `Starting`, `Idle`, a failed start (`Error`), and `Unknown`.
  - A recognized input interaction supplies its wait kind when known. Other input interactions use `unknown`.
  - `CardReader` compares complete frames before and after the person's first keystroke on a line. An advancing
    cursor and text at its previous position can identify the input even when the CLI shows no prompt. The card
    reads the text from the screen and waits for the input to clear after Enter (MSG-58, MSG-60, MSG-61).
    At a line's first key, the reader remembers the color of the hint before the cursor, to tell that hint
    from the person's text while the cursor is hidden. After Enter, if the cursor is at the start of the box,
    `TypedLine` takes the text there for a hint, in whatever color, unless it starts with the line.
  - `UnknownHold` keeps a published `Idle` or `JustDone` for up to two seconds after the reading falls from it to
    `Unknown`, as when a CLI clears its screen to exit (MSG-48). It changes only what the status shows.
  - The daemon continues to show `Working` for two seconds after work stops unless a higher-priority
    state takes over. Enter counts as a request in every supported encoding unless the person is answering a
    question or choosing from a menu. The card need not have read the line yet. If a requested turn ends with
    no viewer attached, the daemon shows Just finished until a viewer attaches (MSG-49).
  - When a report supplies a state, the actor calls `Reading::on_report` before the typist checks whether the
    message was delivered (MSG-35). Claude Code's driver treats a `Working` report as `Idle` if only background
    work remains after a turn. Antigravity's driver checks what was on screen when the report arrived. While
    the sign-in spinner is on the last nonblank line, a `Working` report counts as part of startup. A sign-in request still blocks
    input immediately, even while the driver waits for the sign-in check to finish before showing the request
    (START-45). Later screen readings can correct the state without changing the report saved for recovery.
  - Codex's `working` report is narrowed to idle evidence while the screen shows a finished turn over
    the count of commands still running. This applies regardless of the CLI's installed version.
  - A `blocked` report closes the input gate before any automatic write, even when the driver defers showing the
    wait on the card. The actor keeps the original wait for recovery. Only a subsequent report or a complete
    ordinary frame drawn after the report can resolve it. A timeout, a replayed screen and an update already
    open at handover cannot resolve it (MSG-30, MSG-43).
  - When checking a reported wait, the actor passes `written` to `Reading::state` if a complete live frame
    began after the report and the CLI wrote or erased cells in it. The driver can call `written(row)` to check
    a physical row. If the driver returns `Idle` or `Done` and the input state is `Usable` or `Draft`, the actor
    saves the new state and updates the input gate before reading the frame for the card (MSG-48, MSG-60).
  - For Muse Code, the actor changes a reported question to `Done` only when the CLI redraws the upper border,
    prompt and lower border of the input box in a single complete frame that began after the report. The model
    footer may appear later. A permission request still needs an answer.
  - Another run with native reports needs a live, complete input row after recovery before
    delivery. A native wait or dialog still blocks typing.
  - The CLI gets 30 seconds to show native readiness. The actor checks the identified process's CPU time and live
    terminal bytes in the five seconds before expiry (START-44). Startup progress can add five seconds at a time. The
    first verified relay of that run can allow another 120 seconds from that connection. Both allowances end by the
    150-second cap. A recognized startup question pauses the timer. An answer starts a new window (START-45).
  - The actor drops the launch's `StartSlot`, which gives its place back, when the run reaches readiness, needs the
    person, errors or ends (START-63).
  - On Linux, when the start deadline passes before the CLI has shown native readiness, the actor publishes the startup
    Error at the deadline (START-70). It checks inotify capacity in the background and adds
    the result to the existing detail text while the same run still has that startup error. Each failing run confirms
    that the kernel refuses another instance for the account. Concurrent failures share a count of visible inotify
    descriptors for the daemon's account for up to one second. The diagnosis relies on the Linux inotify limit and
    `/proc`. [Startup diagnosis](../../../framework/crates/kernel/src/runtime/agent/startup.rs)
  - At startup the actor reads the first complete screen with a usable composer at once (START-42, START-44, START-45).
    Other screen status reads are scheduled 200 ms after the first pending output.
  - The first prompt enters the delivery queue once the CLI has started and is idle, and no question shows. A CLI that is
    not idle by the start's deadline gets it then (START-42). The typist checks whether it can safely write the prompt
    (MSG-33).
  - Only `keep` writes the state file, through a private temporary file and a rename. What the screen shows is read again, never kept.
  - The state file keeps who asked for the stop beside `stopped`, so the next daemon still names them (LIFE-15). A
    file that Facade Framework 0.0.4 or earlier wrote has no stopper and reads `stopped` alone. Those builds ignore
    the stopper and drop it when they save the state again.
- **Never does:** touch the terminal; change the agent's status; report a change.
- **Interface:** `new(cli, started, kept, exit, screen)`; evidence: `take_event(event)`, `reads_screen()`, `has_report_evidence()`, `observe(&Frame)`, `observe_wait(&Frame, ordinary, written)`, `asks(kind: Option<WaitKind>, now)`, `native_wait()`, `reported_wait()`; run: `ended(exit, stopped, stopped_by)`, `restarted(started, tools)`; people: `said(Submission)`, `asked()`, `seen()`; tools: `relay_connected(at)`; reads: `read(now, Viewing) -> StateReading`, `said_line()`, `kept()`, `started()`, `works()`, `is_idle()`, `start_bound()`, `tools_given()`. The actor runs `keep(file, changes)`. Start and recovery use `Kept::new_run`, `Kept::read` and `instant_of`.

### Window title

The driver can format the CLI's window title for viewers. When the actor records a state,
it gives the screen a function for formatting nonblank titles. If a CLI report supplies the state and the screen has not
overridden it, the function calls `reading::window_title` with the original title, the state and a counter. The driver
returns a complete title or `None` to keep the original. Without an active report, or if the screen overrides it,
viewers see the original title. The screen uses the function for later output and redraws. If the current title changes,
the actor sends it through `Viewers::show`. The screen applies the new formatting as soon as the CLI sends a nonblank
title, even during a synchronized update. If the CLI sends no title during the update, the screen waits until the
update ends or times out before refreshing the existing title. This keeps the status glyph visible when Claude Code
stops supplying its own.

While an active CLI report puts the agent in `Working` and at least one viewer is watching or waiting for a redraw, the
actor increments the counter once a second and refreshes the title. This lets a driver alternate between two glyphs. CLI
output does not reset the timer. The count starts at 0 in each run and keeps its value while the agent rests.

### Terminal input

A busy CLI can accept a message while an idle CLI can show a menu. The typist checks for a wait and reads the
input box independently of [busy and idle status](kernel.md#state). A blocked screen counts as a dialog (MSG-30).
Within an observation, all readers share one [`Frame`](../../../framework/crates/kernel/src/interface/reading.rs).
They see the same physical rows (including blank rows), cells and cursor position.

| Question | Where to look |
| --- | --- |
| Does the CLI need an answer? | [`read_wait`](kernel.md#dialogs) looks for a dialog or a blocked state. |
| Where is the input box? | [`Shape::find` and `Shape::content`](kernel.md#input-box) use the stored prompt, surrounding rows and cursor. |
| Is a blank line part of a draft? | When no stored box is visible, `text_on_other_rows` follows the left border above and below the cursor or symbol to look for text. |
| Where did the symbol land? | `new_symbol`, `Shape::landing` and `plain_landing` determine whether the symbol appeared alone in an empty box, beside existing text or outside the box. |
| Did the message leave the box? | `Shape::cleared` requires a visible box that looks empty or shows a possible hint. Its text must either match the original box text exactly or contain neither the symbol nor eight consecutive visible characters from the message (MSG-35). |

[`reading.rs`](../../../framework/crates/kernel/src/runtime/agent/reading.rs) reports unknown input for an
incomplete frame and gives a question priority over a draft. Startup and agent cards use that reading.
The [input gate](../../../framework/crates/kernel/src/runtime/agent/typist/input_gate.rs) can hold a write
during startup or a reported wait. The [input box reader](../../../framework/crates/kernel/src/interface/input_box.rs)
supplies the evidence for delivery (MSG-29, MSG-33).

### Typist

`Typist`: types calls and messages into the input box, one at a time, and settles each message.

- **Owns.** The calls and messages waiting, the paste in the input until the input holds none of it,
  where its bytes are in the terminal, its pauses, and what it submitted. It gives each
  message its own first write and keeps the before and occupied frames for that delivery.
- **Keeps:**
  - Each call goes in whole and in order; a pause counts from when its bytes reached the terminal.
  - `Ledger::begin_paste` records the start of the paste before the typist offers the symbol to the terminal. Until the
    terminal accepts it, the typist rechecks the input at each step. If the checks fail, the typist calls
    `Ledger::give_back`. On success, the typist returns the message to the queue with its original deadline. If the call
    fails, the typist writes nothing and retries. The attempt does not count as a probe. The symbol follows the
    terminal's current bracketed paste mode, as do direct text calls. A symbol that does not show is never written
    again. Only the body uses the delivery encoding in the CLI rule (MSG-33). `framework/crates/kernel/src/interface/typing.rs`
    encodes every write.
  - For each write, the actor reads the output available on the first attempt and checks the input again
    before the terminal accepts the write. If the input still permits the write, the actor proceeds
    without waiting for later output (MSG-33, MSG-38).
    `input_gate` checks reports and dialogs across the screen. When a full-height divider separates a left
    sidebar from the rest of the screen, the typist and the card read the input only in the pane containing
    the cursor (MSG-30, MSG-33).
    The typist waits for the current frame to be complete, then calls `before_typing` with the entire screen,
    including any sidebar (MSG-33). It uses an older frame only to check where the symbol landed.
    Before starting a message, `posting` waits until at least 2.5 seconds have passed since the person's last
    key and the watched rows have been still for 200 ms. If the driver requests bytes before typing can begin,
    the typist writes those bytes once. Until the driver allows typing, the message stays in the queue and
    input remains available through Attach and `type_text`. If the driver's answer changes after the typist
    reserves input but before the terminal accepts the symbol, the typist releases the reservation and checks
    again. If the stored box
    reads empty, the typist writes the symbol. If the box reads as text, the message waits. If the box may
    show a hint, is out of view or was never stored, the typist may use the symbol as a probe once
    per message. If the cursor is visible but no stored box is visible, the typist calls
    `text_on_other_rows` before probing. If the function finds text on another row of the same box,
    the message waits (MSG-29, MSG-33). The typist may probe again only if the previous probe landed
    beside text and the input reader confirms that the same box is now empty. The typist can recognize
    an empty box by comparing it with the frame just before the person's first keystroke on this line.
    The prompt, cursor column and every row of the hint must match. The typist pastes the
    body only after the symbol appears alone in an empty box. It presses Enter once the box's rows
    have changed after the paste and stayed still for 200 ms, or for the CLI's `typing.enter_ms` if
    that is longer, unless the box is already clear (MSG-34, MSG-36).
  - A native report of work after Enter confirms delivery only if the CLI was not reporting work when
    the typist pressed Enter. A frame read after Enter can also confirm delivery if it shows the same
    input box without the message (MSG-35). The box is then stored for the next message.
    A synchronized update stays open for confirmation until the CLI closes it, even after the
    viewer sees its contents.
    With performance records enabled, `c1.typist.header` records the first character's write
    and `c1.typist.enter` the Enter receipt. At `c1.typist.confirm`, `n` is 1 if the
    frame shows the box cleared and 0 if only the native report confirms delivery.
    Press Enter only once (MSG-36).
  - The agent keeps the stored box in its existing state file, for a replacement daemon (MSG-41).
    It keeps no draft text there.
  - Check where the initial symbol landed only after it appears. Do not mistake an earlier message's
    symbol for the new one just because the surrounding text changes. Retract only the new symbol.
    Wait for its row to show its previous contents or for the draft beside the symbol to disappear
    and the same box to read empty. In either case, return the message to the queue only when no new
    symbol is visible on the screen and the watched rows have been still for 200 ms (MSG-33). Any
    remaining draft holds the message (MSG-29).
  - Leave a failed body paste alone. What it left in the box holds the next message like any
    draft (MSG-37). A new daemon never types for that unfinished paste (MSG-41).
  - The first prompt is pasted alone. On restart, Messages settles a running agent's unfinished
    paste as unconfirmed before it offers any later message to the typist (MSG-41).
  - On Windows, `typing::console` selects the encoding and delay together. It returns `None` for ordinary pastes.
  - With console typing, characters above U+FFFF go as key-down records, a text's line breaks as presses of the rule's line break key, a key-down and a key-up record each, where it names one, and the wait before a call's Enter adds `per_char` for each UTF-16 code unit.
  - In `key_records` mode, the typist encodes the entire paste, including paste markers and line breaks, as
    key-down records. It still sends the Enter that submits the message as a carriage return (MSG-33).
  - In both `console` and `key_records` modes on Windows, the typist encodes a standalone Escape as a key-down
    record followed by a key-up record. Outside a paste, the actor holds a trailing Escape byte from an attached
    terminal for up to 50 ms to see whether it starts a longer sequence. While it waits, it reserves room for
    both records (MSG-39, TERM-17).
- **Never does:** write the terminal (it hands its bytes to the actor); read the screen except through the reading the actor gives it; take the person's keys; touch the database.
- **Interface.** The daemon builds `Typing::text(text, enter, sender)`, `Typing::keys(names)` and
  `Typing::sequence(steps)`, and `starting_by(deadline)` says until when the typing may start. `runtime` makes a
  `MessageTyping::{new, start_prompt}(text, number, deadline, submission)` of each `PendingMessage`. The actor uses
  `new(cli, typing, Arc<dyn Ledger>)`, `push`, `deliver`, `deliver_first`, `fail_all(written, why)`,
  `hold_pastes()`, and
  `step(now, written, queued, modes, writes, observe) -> Step { write, wake, delivery, start_key_deadline }`. The
  startup deadline accompanies the stroke that the actor will offer to the terminal. `key_write_issued(offset)`
  establishes the stroke's receipt position at handoff. A terminal query reply can use the queue while the stroke awaits
  handoff. `note_key_write(written, written_at)` records when the terminal finishes writing the entire keystroke.
  It returns the time at which the delay for that keystroke ends. The actor passes that time to Readiness before
  the typist processes the next receipt. `withdraw_key_writes`
  drops startup calls still waiting in the typist and the receipt for a revoked actor intent. The actor supplies a
  complete frame and the current native wait, and calls `input_edited()` when an outside key can change the text. It
  reads `take_submitted()`, `take_entered()`, `held_bytes()`, `typing()`, `busy()`, `pasting()`, `occupies_input()`,
  `paste_hold_until()`, `types_calls()` and `reads_input()`.
- `runtime/ledger.rs` states what the typist asks and tells the daemon's messages: `Ledger`, which they implement as
  `DeliveryHandle`. Its calls are `still_to_type(number)`; `begin_paste(number, now, deadline, needs) -> PasteDecision`,
  which answers until when the delivery may last, that the message is gone, or that it could not be recorded;
  `give_back(number)`, false where that could not be recorded; and `settle(numbers, outcome) -> Settlement`, which names
  the deliveries that were open before and says whether to settle them again, because the `Outcome` could not be
  recorded. The typist says how long its text takes to write, and messages set the deadline from it. It calls the ledger
  in its agent's turn and holds no lock. The actor does not settle a first prompt that it cannot take:
  `PromptHold::enqueue` tells the daemon why, and the daemon settles it.

### Viewers

`Viewers`: sends the agent's screen changes to the clients watching it.

- **Owns:** the viewers and those waiting for their first snapshot, each shared viewer's capacity,
  the bytes queued for each, the redraws and exits they are owed, and the signal that drops a viewer too far behind.
- **Keeps:** A viewer is marked behind when adding an incremental update would push its queue past 1 MiB. It later gets one
  complete redraw, which can exceed that threshold (TERM-34). Parsed output is packaged for delivery while there are admitted
  viewers. Waiting viewers start with a snapshot (TERM-33). Snapshots and redraws wait for a synchronized update to end. A viewer
  behind gets its redraw before the exit. When the new terminal is installed on resume, a viewer still behind with more than
  1 MiB queued is disconnected so its client can reconnect (TERM-35). `Removed` comes last.
- **Never does:** change the screen; read the terminal; decide when the exit goes out.
- **Interface:** the actor: `new()`, `request(ViewerRequest)`, `admit(&Screen, exit, process)`, `remove(viewer)`, `show(&ParsedOutput)`, `redraw_all()`, `catch_up(&Screen, exit) -> bool`, `send_exit(&Screen, exit)`, `finish_run(&Screen, exit)`, `finish(&Screen, exit)`, `is_watched()`, `is_behind()`. The daemon's screen watches, in the `Viewer` that `Agent::attach` returns: `ViewerReceiver::{recv, stalled}`, `ViewerSnapshot`, `ViewerChange`.

### Readiness

`Readiness` schedules the driver's start keys and plans answers to the CLI's startup question. The daemon permits an
automatic answer on any unattended start or resume (MCP `start_agent`, `facade start -d`, `facade resume -d`) when the
target home has YOLO on. On a foreground start or resume, the CLI's startup question stays for the person.

While the actor answers the configured startup question, the card stays at Starting and no wait notification
goes out (SEC-4, START-45). A complete screen must show both the question and its expected answer. If the CLI
also reports a wait, it must be a permission request while the menu is visible. The actor still blocks delivery
and treats the confirmation key as an answer (MSG-30, MSG-49). The person must answer if the question or expected
answer changes, the person presses a key, or the time allowed for selection or confirmation runs out.

If a CLI needs keys before its first message, its driver can supply a `StartKeys` plan (START-73).
The actor owns this plan for one run. It calls `step` on output and at the requested wake time.
The plan reports whether it is watching, has taken the input or has finished.

- **Before the plan takes the input**, Person classifies complete keys,
  focus and mouse reports, key releases and standalone modifiers, and holds incomplete sequences
  for classification. Up or Down from a terminal app's mouse wheel arrives as a key. The actor
  yields passive startup to the first complete key when no recognized question owns the input.
  Calls and messages wait during this check. A recognized question takes keys
  and calls. A question observed during startup suspends its deadlines until the native wait
  clears, then starts a new window of the same duration. The actor releases held input in its
  accepted order.
  After the person takes over, the actor presses none of the plan's keys in that run. The next run
  asks for a new plan.
- **While the plan owns the input**, the actor holds keys and calls. It reads available output and checks
  `can_write` on a complete frame before each stroke. To type in the input box, the actor also requires
  a usable input box, an open input gate and no work in progress. The actor sends a key to a dialog only
  if the plan names the dialog as the key's target and recognizes it as opened by its keys. Through `issued`, the plan
  sees the frame as it was when the actor sent the request to the terminal. Through `written`, it learns
  when the delay after the write ends. When a question appears, the actor cancels any pending request from
  the plan, even if `interrupt` returns no warning. If the actor has already sent the final key, it
  keeps later input queued until it has received the write receipt and the pause after the write has
  elapsed.
  The actor releases held input in order. The plan can still hold messages while command text remains.

The actor passes a `KeyView` to the driver's plan. The plan chooses the next step but cannot write to the
terminal. `Readiness::step` forwards a `KeyPress` as `Press::Plan` and rejects another request while one is
pending. The actor converts the deadline when it queues the input. It checks the request before writing to the
terminal. The plan checks the echo of its text, its dialog and its time limits. On timeout or interruption, it
says whether unsubmitted text may remain in the input box.

- **Owns:** the run's plan, its next wake time and the progress of the authorized startup answer.
- **Keeps:** The driver evaluates command echoes, readiness and timeouts. The kernel logs the result.
  Each key that answers the startup question needs one second of stillness and the last one needs an
  authorized, selected answer (SEC-4).
- **Never does:** type (it hands each `Press` to the actor, which gives it to the typist); read the terminal; hold input; change the state.
- **Interface:** `new(cli, agent_id)`, `begin(started, tools, allow_auto_answer) -> Option<Instant>`, `end()`,
  `step(now, &StartView, press) -> StartStep`, `key_write_matches(frame, input, composer_allowed)`,
  `key_write_issued(frame)`, `key_write_arrived(ready_at)`, `holds_input(InputState)`,
  `waiting_for_input()`, `yield_to_input(InputState)`, `presses_keys()`, `holds_delivery()`, `is_under_way()`,
  `answer_changed()`, `check_answer()` and `answering_question(now, report, visible)`.

## Not done

**Known limit.** A quoted instruction can resemble a dialog, and a narrow screen can hide the instructions.
A search field can show a symbol alone between steady rows. An unrecognized dialog can accept more text.
Check the [delivery outcome](../spec/messaging.md#delivery-outcomes) and inspect the screen before resending.
A failed attempt can leave a symbol or an entire message behind (MSG-36, MSG-37, MSG-41).

## Change guide

- For a new dialog, follow [Adding a CLI](../drivers/README.md#adding-a-cli). Change `reading.dialogs` in
  `framework/crates/drivers/src/<cli>/<cli>.json`. Use `menus` for named waits. Include the complete
  terminal output and an ordinary screen that looks similar. Check delivery, the card, startup and the failure reason.
- Before changing how the typist finds the input box, read the [kernel's change guide](kernel.md#change-guide).
  It explains how to fix a bug that shows up in one CLI without adding a separate code path for it.
- Keep terminal encoding and direct typing in `typing`. For every CLI, automatic delivery uses the same input box
  checks and presses Enter at most once. Check [dialog variants](../../../framework/crates/drivers/tests/reading.rs),
  [recorded boxes](../../../framework/crates/drivers/tests/input_box.rs) and the
  [actual key stream](../../../framework/tests/tests/messages.rs).
- From `framework/`, run `scripts/test-all.sh target/actor.log -- --locked -p facade-kernel --test runtime`.
  For scenarios, use `-p facade-scenarios --test reliability --test prompts --test 'attach*'` after `--locked`.
  Follow [acceptance](../quality/acceptance.md) for real CLI changes (ENG-24).
- Update [messaging](../spec/messaging.md) and [terminals](../spec/terminals.md) when sender or viewer behavior changes.
