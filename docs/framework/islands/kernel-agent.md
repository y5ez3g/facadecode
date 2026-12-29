# Kernel: agent

## Guide

The agent child island of the [kernel](kernel.md) runs one tokio task per managed agent, the actor. The actor owns the
agent's terminal copy, its screen and screen log, its state, the typist that types calls and delivers messages, the
clients watching it and the startup that readies the CLI's tools. [`runtime`](kernel-runs.md#runtime) starts it on a run
of [kernel: runs](kernel-runs.md) and reaches it only through its handle. The daemon has the `Agent` that `runtime`
makes of that handle.

```mermaid
flowchart LR
    T["terminal<br/>PtyIo and input queue"] -->|output| S["screen<br/>LoggedScreen"]
    S --> V["viewers"]
    S --> ST["state"]
    S --> R["readiness"]
    S --> TY["typist"]
    ST -->|status glyph| S
    R -->|keys to press| TY
    TY -->|bytes| T
    H["AgentHandle<br/>AgentCommand"] --> A(("actor"))
    A -.owns.- T & S & ST & TY & V & R
```

| Child | Owns |
| --- | --- |
| [terminal](#terminal) | The `PtyIo` and the input waiting for it |
| [screen](#screen) | `LoggedScreen` holds the agent's screen and its log in `framework/screens/<id>/`. `Screens` manages the per-agent folders under `framework/screens/`. |
| [state](#state) | `StateTracker`: which of the 8 states the agent is in, and the state file |
| [typist](#typist) | Typing calls and messages into the input box, one at a time, and settling each message |
| [viewers](#viewers) | Sending the agent's screen changes to the clients watching it |
| [readiness](#readiness) | The keys that ready the CLI's tools and those that answer its startup question |

- **Boundaries.** The actor never touches the database, knows other agents, decides when a run starts or ends, or
  types into a terminal that is not Facade Framework's. Each child's own boundaries are under its "Never does".
- **Talks to.** `runtime`, which sends it an `AgentCommand` through its `AgentHandle` and gives it the run's event
  stream; the daemon's screen watches, through the viewer channel; the daemon's messages, through the `Ledger` they
  implement; [screen](screen.md) and [drivers](drivers.md) for reading what the CLI draws.

## Reference

### agent

One tokio task per agent, the actor, that owns the agent's terminal and screen, and the handle `runtime` reaches it through.

- **Owns:** one actor per agent the daemon started (a guest has none). The actor holds the terminal (a `PtyIo`), the input waiting for it, the screen and its screen log, the state, the typist, the viewers and the start of each run. The agent's `Status` is shared with its handles under a leaf lock; only the actor changes it while it runs. The rest of the agent's record, such as its name and creator, is the daemon's ([daemon](daemon.md#the-listed-record)). `framework/screens/<id>/`: one folder per agent, deleted through `Screens`.
- **Keeps:**
  - Input and exits reach only the run they name. Each run has a number, starting at `FIRST_RUN`; `WriteInput`, `ProcessExited` and `StartPrompt` for any other run are refused as ended or dropped. An exit of a run whose terminal is not installed yet waits until it is.
  - Automatic input never interleaves (RULES 1.10). Messages wait behind the start prompt and
    tool startup. Calls wait during automatic tool setup. Keys also wait
    once the startup owns the input ([readiness](#readiness)). Held keys and calls go on in the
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
  - Every screen change goes into the screen log before the screen takes it.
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
  - The actor puts the state into the status through `UnknownHold` (MSG-48). Startup and the title glyph go by the
    reading itself, and delivery by the input. What decides from the published record, such as notices, viewers and
    session-name following, looks for `Starting`, `Working`, `WaitingForYou`, `Error`, a change from `Working` or a
    first input; the hold neither shows, makes nor hides any of them. After a person's keys from an attached terminal,
    until the typist next writes or a new run starts, the hold also compares the state that `Shared::show` last gave the
    daemon to publish, so a state recorded since and not yet sent, such as Claude's `Working` for `/exit`, does not end
    it. The topic never carried that state and the hold still puts back only `Idle` or `JustDone`, so this too neither
    shows, makes nor hides any of them.
  - If a configured Facade Framework server fails to connect by the managed run's startup deadline, the
    actor logs the configuration path supplied when the run was prepared.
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
- **Never does:** touch the database; know other agents; decide when a run starts or ends; type into a terminal that is not Facade Framework's.
- **Interface:**
  - `spawn(ActorStart, rx, tx, events) -> anyhow::Result<AgentHandle>`. `ActorStart` includes the agent's ID, initial
    `Status`, optional `PtyMaster`, `ScreenStart`, optional rule name, `Ledger`, `StateStart` and initial terminal colors.
    Its `allow_auto_answer` flag controls whether Facade Framework may answer the CLI's startup question. `events` is
    the first run's stream. `InstallRun` carries the next run's stream and `Option<TerminalColors>`. `None` leaves the
    screen's colors in use and `Some` replaces all of them, before the actor reads the run's terminal.
  - `AgentHandle` provides the current `status()`, `run()`, `rule()`, `exit()` and `settled()`, which turns true once
    viewers were told the exit after the run's last output. `mark_status_shown()` also notes the state that clients see
    (MSG-48). `send(AgentCommand)` addresses the actor. `refuse_input(run) -> Option<Refusal>` keeps a run from taking
    input until the `Refusal` drops (LIFE-12). `hold_tools_connection(run: u64) -> Option<ToolsConnection>` counts one
    verified relay connection toward the current run's tool readiness. Dropping the guard removes that connection from
    the count.
  - `Status::incident` numbers what a run needs someone for: a wait for the person or an error. The number tells one
    trouble from the next of its kind. The daemon times it for the creator's notice (LIFE-31).
  - `AgentCommand` includes `WriteInput` and `ResizeTerminal`, `AttachViewer`, `ResizeViewer` and `RemoveViewer`,
    `ReadScreen` and `Inspect`, along with run transitions and paste settlement. `Input` is `Raw`
    keys, `Typed` text or keys, or a `Message`.
  - `Screens`: `new(folder)`, `folder(id)`, `remove(id)`, `delete_without_records(kept)`.
  - For recovery: `recover_screen`, `saved_size`, `screen_writes`, `Kept::read` and `instant_of`.

The agent layer includes `agent/mod.rs` (the interface above), `agent/actor/` (the task's loop), `agent/person.rs` (the
person's keys), `agent/enter.rs` (whether the CLI accepted the text the person submitted with Enter) and `agent/card.rs`
(the person's line as the message box shows it). The actor owns the six components described below and passes
information between them. Its loop waits on commands, the terminal, tools connections and timers. Output goes from the
terminal into the screen, then to viewers, state, readiness and the typist. Readiness hands the keys it wants pressed to
a closure that turns them into typist calls. The typist's output goes into the terminal's input queue. When the state
comes from the CLI's own report, the actor asks the CLI's driver for a [status glyph](#status-glyph). The actor sends
any title update through `viewers`. Only the actor changes the status and reports that it changed.

#### terminal

The terminal, as a `PtyIo`, and the input waiting for it.

- **Owns:** the `PtyIo` (none between runs or once the run's output ended), the input queue, the last output read, the bytes written so far and when.
- **Keeps:** Input is written in order, at most 64 KiB at a time; a read takes at most 64 KiB. The count of bytes written never resets, across runs too: the typist finds its own bytes by it. Letting go of the terminal, as a read that finds the end of its output does, drops the queued input and the last output. `ready` can be cancelled safely. A write under way is given the same head of the queue until it returns; clearing the queue keeps those bytes. `stop_reading` leaves no read under way.
- An automatic intent can reach the system after earlier accepted input drains. Before the first
  write attempt, the terminal advances through the ready output prefix and returns it to the actor
  for revalidation. For a paste over 4 KiB, the terminal buffers the remaining text. Before each later
  part and the closing marker, it passes the output available on the first attempt at that write to the
  actor for revalidation. The actor owns the unissued intent and its original deadline. `DeliveryIssued`
  registers the system's delivery range. `ToolWriteIssued` gives the actual offset of a startup
  stroke at system handoff, and `ToolWriteExpired` identifies an unissued stroke that reached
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
    `ToolWriteIssued`, `ToolWriteExpired`, `ReadFailed` or `WriteFailed`.
    Read the last output with `read_now() -> Option<usize>` and `output() -> &[u8]`.
    Input methods are `push(&[u8])`, `clear()`, `queued()`, `written()` and `written_at()`.

#### screen

`LoggedScreen`: the agent's screen and its screen log, in memory or left in its files. `Screens`
manages `framework/screens/`, which contains one folder per agent.

- **Owns:** the `Screen`, the frame its readers share, the open screen log, the checkpoint being written and the count of checkpoints being written. The files in `framework/screens/<id>/`: `<g>.checkpoint` (size, a redraw with scrollback, a SHA-256 checksum), `<g>.log` (output, resize and synchronized-update-end records), and `current`, which names the published generation.
- **Keeps:** Every change is logged before the screen takes it. After 4 MiB of output a clean screen requests a checkpoint slot in arrival order. It keeps logging while it waits. The released slot wakes the oldest eligible request, and that checkpoint holds the slot from capture through publication. At the log's 64 MiB cap a checkpoint is forced, and the log says what a recovery from it loses (TERM-48). A full log reads no output until its checkpoint is written. A retry that confirms a published generation still rotates a full log before taking more output. A quiet agent cancels its queued optional request. The exit barrier closes optional admission before counting the writers already active. A checkpoint is synced before `current` names it, and the folder is synced before older generations are deleted. Recovery starts from the published checkpoint or a valid older one. Folders and files are private through base (0700 and 0600 on Unix); a folder is synced through base, which needs nothing on Windows.
- **Never does:** touch the terminal, read CLI rules or track viewers. Only `Screens` deletes an agent's screen folder, and only at the request of `runtime`.
- **Interface:** `create(folder, id, cols, rows)` (async), `recovered(folder, id, screen, log)`, `released(folder, id)`; changes: `feed(bytes) -> ParsedOutput`, `resize(cols, rows)`, `end_synchronized_update()`, `set_colors(TerminalColors)` and `set_narrow_selector(bool)` (TERM-45), each for the screen it holds and every screen it holds later; reads: `screen() -> &Screen`, `is_held()`; checkpoints: `checkpoint_if_due()`, `is_full()`, `checkpoint_waiting()`, `checkpoint_running()`, `checkpoint_waits()` (admission and completion futures), `admit_checkpoint(slot)`, `finish_checkpoint(written)`; memory: `let_go()`, `hold()`, `hold_with_log()`, `finish()` (async). Recovery uses `recover_screen` and `saved_size`. Before replaying the log, `recover_screen` calls `narrows_selector(rule)` to determine how the screen counts columns (TERM-45). `Runtime::close` waits for `screen_writes()` to reach 0 before the daemon exits or a newer build takes over.
- `set_named_colors(&mut self, colors: TerminalColors)` replaces the three named slots, including
  any absent slot, and retains all indexed ANSI slots. Like `set_colors`, it updates the held Screen
  and the sample used when the same Logged Screen opens a Screen again.
- `set_status_glyph(Option<String>) -> Vec<u8>` forwards to the held screen and returns the title
  bytes for viewers. The screen log and checkpoints keep the CLI's own title.

#### state

`StateTracker`: which of the 8 states the agent is in, from what its CLI reports and shows and from Facade Framework's own facts.

- **Owns:** what the CLI reported and its screen showed, the turn, a question the CLI asks, the tools' connection, how the run ended and who asked for the stop that ended it (LIFE-15), what was last said to the agent, and the file `framework/screens/<id>/state`.
- **Keeps:**
  - `Ended` takes priority, followed by the CLI's own `WaitingForYou` or `Error`, a question in
    place of the input box (`WaitingForYou`), and unavailable tools (`Error`). Current work reads
    `Working` and retains any unseen completion. Next come `JustDone`, the brief `Working` hold,
    `Starting`, `Idle`, a failed start (`Error`), and `Unknown`.
  - A recognized input interaction supplies its wait kind when known. Other input interactions use `unknown`.
  - `CardReader` compares complete frames before and after the person's first keystroke on a line. An advancing
    cursor and text at its previous position can identify the input even when the CLI shows no prompt. The card
    reads the text from the screen and waits for the input to clear after Enter (MSG-58, MSG-60, MSG-61).
    After delivery, the actor passes the card the hint shown in the cleared input box. After the person
    presses Enter, the card can use that hint to recognize an empty box without relying on color.
  - `UnknownHold` keeps a published `Idle` or `JustDone` for up to two seconds after the reading falls from it to
    `Unknown`, as when a CLI clears its screen to exit (MSG-48). It changes only what the status shows.
  - The daemon continues to show `Working` for two seconds after work stops unless a higher-priority
    state takes over. Enter counts as a request in every supported encoding unless the person is answering a
    question or choosing from a menu. The card need not have read the line yet. If a requested turn ends with
    no viewer attached, the daemon shows Just finished until a viewer attaches (MSG-49).
  - Claude Code's `working` report whose words name work left in the background becomes idle evidence.
  - Codex's `working` report is narrowed to idle evidence while the screen shows a finished turn over
    the count of commands still running. This applies regardless of the CLI's installed version.
  - A CLI can use the same report for an interactive prompt and a finished reply. The driver
    specifies the wait kind, the replacement state and how to recognize a fresh input area.
    The actor tells the driver which rows the CLI wrote in the current frame. Only a complete frame
    that began after the report and shows ordinary input can resolve the wait. If a frame was
    already open when the report arrived, a timeout closes that frame without resolving the wait.
    The actor saves the replacement state and updates the input gate before reading the frame for
    the card (MSG-48, MSG-60). Neither replayed output nor a frame already in progress at handover
    can resolve the wait (MSG-43).
  - Another run with native reports needs a live, complete input row after recovery before
    delivery. A native wait or dialog still blocks typing.
  - Native readiness and the tools' connection each get 30 seconds. The actor checks the
    identified process's CPU time and live terminal bytes in the five seconds before expiry
    (START-44, START-46). Startup progress can add five seconds at a time. The first verified
    relay of that run can allow another 120 seconds from that connection. Both allowances end
    by the 150-second cap. A recognized startup question pauses the timers. An answer starts
    a new window (START-45).
  - The actor drops the launch's `StartSlot`, which gives its place back, when the run reaches readiness, needs the
    person, errors or ends (START-63).
  - On Linux, when the start deadline passes before the CLI has shown native readiness, the actor publishes the startup
    Error and the tool state at the deadline (START-70). It checks inotify capacity in the background and adds
    the result to the existing detail text while the same run still has that startup error. Each failing run confirms
    that the kernel refuses another instance for the account. Concurrent failures share a count of visible inotify
    descriptors for the daemon's account for up to one second. The diagnosis relies on the Linux inotify limit and
    `/proc`. [Startup diagnosis](../../../framework/crates/kernel/src/runtime/agent/startup.rs)
  - At startup the actor reads the first complete screen with a usable composer as soon as the
    input and tool gates are open (START-42, START-44, START-45, START-46). Other screen status reads
    are scheduled 200 ms after the first pending output.
  - When its last verified relay disconnects, a run keeps the tools' reading it had for two seconds (START-71), so a CLI
    that exits by itself ends without showing Error. The connection watch records the disconnect and the time the hold
    expires, even if the actor misses an intermediate update. The actor checks again when the hold expires. A relay that
    connects within the two seconds ends the hold. A stop that has begun, or that begins within the two seconds, keeps
    the reading until the run ends, and a refused stop gives back the actual reading. The hold applies independently of
    the startup deadline and the daemon does not renew it on recovery.
  - The start prompt enters the delivery queue as soon as `tools_state` is no longer `connecting`, regardless of what
    the screen shows (START-42). The typist checks whether it can safely write the prompt (MSG-33).
  - Only `keep` writes the state file, through a private temporary file and a rename. What the screen shows is read again, never kept.
  - The state file keeps who asked for the stop beside `stopped`, so the next daemon still names them (LIFE-15). A
    file that Facade Framework 0.0.4 or earlier wrote has no stopper and reads `stopped` alone. Those builds ignore
    the stopper and drop it when they save the state again.
- **Never does:** touch the terminal; change the agent's status; report a change.
- **Interface:** `new(cli, started, kept, exit, screen)`; evidence: `take_event(event, sync_open)`, `reads_screen()`, `has_report_evidence()`, `observe(&Frame)`, `asks(kind: Option<WaitKind>, now)`, `observe_question_composer(redrawn)`, `native_wait()`; run: `ended(exit, stopped, stopped_by)`, `restarted(started, tools)`, `recovered(now)`; people: `said(Submission)`, `asked()`, `seen()`; tools: `tools_connections(connections: ToolsConnections)`, `tools_not_started()`; reads: `read(now, Viewing) -> StateReading`, `said_line()`, `kept()`, `started()`, `works()`, `start_bound()`, `tools_given()`. The actor runs `keep(file, changes)`. Start and recovery use `Kept::new_run`, `Kept::read` and `instant_of`.

#### status glyph

The actor tracks the current status glyph. When the agent's state comes from the CLI's own report, the actor passes that
state and the current glyph frame number to `Cli::status_glyph`. The driver returns a glyph with an optional duration or
`None` for no glyph. The actor shows no glyph before the first report, after the CLI withdraws its report or after the
run ends. Each run starts at glyph frame 0. Only the glyph timer advances the frame.

The actor arms the timer only if the glyph has a duration and at least one viewer is watching or waiting for a redraw.
CLI output does not reset the timer. The timer disarms when it fires or when either condition ceases to hold. The screen
adds the glyph to the CLI's window title for viewers. The actor sends title changes through `Viewers::show`. The next
redraw also includes the current glyph. When the actor closes a synchronized update at its deadline, it sends any title
bytes the screen returns.

#### typist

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
    Before starting a message, `posting` waits until at least 2.5 seconds have passed since the
    person's last key and the watched rows have been still for 200 ms. If the stored box reads
    empty, the typist writes the symbol. If the box reads as text, the message waits. If the box may
    show a hint, is out of view or was never stored, the typist may use the symbol as a probe once
    per message. If the cursor is visible but no stored box is visible, the typist calls
    `text_on_other_rows` before probing. If the function finds text on another row of the same box,
    the message waits (MSG-29, MSG-33). The typist may probe again only if the previous probe landed
    beside text and the input reader confirms that the same box is now empty. The typist can recognize
    an empty box by comparing it with the frame just before the person's first keystroke on this line.
    The prompt, cursor column and every row of the hint must match. The typist pastes the
    body only after the symbol appears alone in an empty box. It presses Enter once the box's rows
    have changed after the paste and stayed still for 200 ms, unless the box is already clear
    (MSG-34, MSG-36).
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
  - The start prompt is pasted alone. On restart Messages settles a running agent's unfinished
    paste as unconfirmed before it offers any later message to the typist (MSG-41).
  - With console typing, characters above U+FFFF go as key-down records, a text's line breaks as presses of the rule's line break key, a key-down and a key-up record each, where it names one, and the wait before a call's Enter adds `per_char` for each UTF-16 code unit.
  - With key-records typing, which a CLI without console typing gets on Windows where its rule asks, the whole paste, its brackets and line breaks too, goes as key-down records; keys, Enter among them, go as before (MSG-33).
- **Never does:** write the terminal (it hands its bytes to the actor); read the screen except through the reading the actor gives it; take the person's keys; touch the database.
- **Interface.** The daemon builds `Typing::text(text, enter, sender)`, `Typing::keys(names)` and
  `Typing::sequence(steps)`, and `starting_by(deadline)` says until when the typing may start. `runtime` makes a
  `MessageTyping::{new, start_prompt}(text, number, deadline, submission)` of each `PendingMessage`. The actor uses
  `new(cli, console, Arc<dyn Ledger>)`, `push`, `deliver`, `deliver_first`, `fail_all(written, why)`,
  `hold_pastes()`, and
  `step(now, written, queued, modes, writes, observe) -> Step { write, wake, delivery, tool_start_deadline }`. The
  startup deadline accompanies the stroke that the actor will offer to the terminal. `tool_write_issued(offset)`
  establishes the stroke's receipt position at handoff. A terminal query reply can use the queue while the stroke awaits
  handoff. `note_tool_write(written, written_at)` uses Terminal's byte progress to return the write time once for that
  stroke. The actor gives Readiness this time before the typist advances to another receipt. `withdraw_tool_writes`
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
  in its agent's turn and holds no lock. The actor does not settle a start prompt that it cannot take:
  `PromptHold::enqueue` tells the daemon why, and the daemon settles it.

#### viewers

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

#### readiness

`Readiness` schedules the driver's tool requests and plans answers to the CLI's startup question. The daemon permits an
automatic answer on any unattended start or resume (MCP `start_agent`, `facade start -d`, `facade resume -d`) when the
target home has YOLO on. On a foreground start or resume, the CLI's startup question stays for the person.

If a CLI needs interactive input to start its tools, its driver can supply a `ToolStartup` plan (START-47).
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
  The tools count as not started after the person takes over, and become available once the
  relay connects. The next run tries startup again.
- **While the plan owns the input**, the actor holds keys and calls. It reads available output and checks
  `can_write` on a complete frame before each stroke. To type in the input box, the actor also requires
  a usable input box, an open input gate and no work in progress. The actor can send only the configured
  close key to a dialog the plan opened, and only when that dialog is ready. Through `issued`, the plan
  sees the frame as it was when the actor sent the request to the terminal. Through `written`, it learns
  when the terminal finished the write. When a question appears, the actor cancels any pending request from
  the plan, even if `interrupt` returns no warning. If the actor has already sent the final key, it
  keeps later input queued until it has received the write receipt and the pause after the write has
  elapsed.
  The actor releases held input in order. The plan can still hold messages while command text remains.

- **Owns:** the run's plan, its next wake time and the progress of the authorized startup answer.
- **Keeps:** The driver evaluates command echoes, readiness and timeouts. The kernel logs the result.
  Each key that answers the startup question needs one second of stillness and the last one needs an
  authorized, selected answer (SEC-4).
- **Never does:** type (it hands each `Press` to the actor, which gives it to the typist); read the terminal; hold input; change the state.
- **Interface:** `new(rule, id)`, `begin(started, tools, allow_auto_answer) -> Option<Instant>`, `end()`,
  `step(now, &StartView, press) -> StartStep`, `tool_write_matches(screen, input, composer_allowed)`,
  `tool_write_issued(screen)`, `tool_write_arrived(written_at)`, `holds_input(InputState)`,
  `waiting_for_input()`, `yield_to_input(InputState)`, `readies_tools()` and `is_under_way()`.
  The actor gives the composer to the person's complete key using Person's classification.

### Change guide

- **Files.** `framework/crates/kernel/src/runtime/agent/`: `mod.rs` (the interface), `actor/` (the loop), `person.rs`
  (the person's keys), `enter.rs` (whether the CLI accepted the text the person submitted with Enter), `card.rs` (the
  person's line from the message box) and one module per child.
- **Tests.** `cargo test --locked -p facade-kernel --test runtime` for the actor's unit tests, and the scenarios that
  type, deliver and attach (`--test reliability`, `--test prompts`, `--test 'attach*'`) from `framework/`. A change to
  delivery or typing for a real CLI needs real-CLI acceptance as [acceptance](../quality/acceptance.md) describes.
- **Docs.** This page; the [messaging spec](../spec/messaging.md) and the [terminals spec](../spec/terminals.md) when
  what a sender or viewer sees changes.

### Pitfalls

- **Recovery that waits for a redraw the CLI never gives.** Idle Muse Code (`be1f47d1c`) and Oh My Pi (`28479902e`)
  took no messages after a restart or takeover until someone attached or a new prompt came, because the gate waited
  for a whole live redraw of the input row.
- **A probe space left behind.** Kiro kept a probe space in its input after working (fixed in 0.0.2, `e0b958694`,
  `d0ff6a99c`): delivery now starts with the message’s own symbol (MSG-33).
- **Long pastes that stayed in the box.** A 40-line paste stayed in Kiro's and Muse Code's input boxes: Kiro's focus-out
  response restored only the cursor before its disclosure, and Muse Code counts each tab as four spaces in its paste
  marker ([FW-70](../changes/0.0.2.md#fw-70--submit-a-long-paste-after-a-focus-report),
  [FW-71](../changes/0.0.2.md#fw-71--count-tabs-as-four-spaces-in-muse-code-paste-summaries)).
