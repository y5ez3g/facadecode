# Daemon: agent

## Guide

The agent child island of the [daemon](daemon.md) runs one tokio task per managed agent, the actor. The actor owns
the agent's terminal copy, its screen and screen log, its state, the typist that types calls and delivers messages,
the clients watching it and the startup that readies the CLI's tools. The rest of the daemon reaches it only through
its handle. This page was split from the daemon page because of its size.

```mermaid
flowchart LR
    T["terminal<br/>PtyIo and input queue"] -->|output| S["screen<br/>LoggedScreen"]
    S --> V["viewers"]
    S --> ST["state"]
    S --> R["readiness"]
    S --> TY["typist"]
    ST --> G["glyph"]
    G -->|title bytes| V
    R -->|keys to press| TY
    TY -->|bytes| T
    H["AgentHandle<br/>AgentCommand"] --> A(("actor"))
    A -.owns.- T & S & ST & G & TY & V & R
```

| Child | Owns |
| --- | --- |
| [terminal](#terminal) | The `PtyIo` and the input waiting for it |
| [screen](#screen) | `LoggedScreen`: the agent's screen and its screen log in `framework/screens/<id>/` |
| [state](#state) | `StateTracker`: which of the 8 states the agent is in, and the state file |
| [glyph](#glyph) | The status glyph from the run's rule and reported state |
| [typist](#typist) | Typing calls and messages into the input box, one at a time, and settling each message |
| [viewers](#viewers) | Sending the agent's screen changes to the clients watching it |
| [readiness](#readiness) | The keys that ready the CLI's tools, and the trust answer |

- **Boundaries.** The actor never touches the database, knows other agents, decides when a run starts or ends, or
  types into a terminal that is not Facade Framework's. Each child's own boundaries are under its "Never does".
- **Talks to.** The daemon layer, through `AgentHandle` and `AgentCommand`; the server's screen watches, through the
  viewer channel; messages, through `DeliveryHandle`; [screen](screen.md) and [rules](rules.md) for reading what the
  CLI draws.

## Reference

### agent

One tokio task per agent, the actor, that owns the agent's terminal and screen, and the handle the rest of the daemon reaches it through.

- **Owns:** one actor per agent the daemon started (a guest has a handle with no actor). The actor holds the terminal (a `PtyIo`), the input waiting for it, the screen and its screen log, the state, the typist, the viewers and the start of each run. The agent's record (`AgentInfo`) is shared with its handles under a leaf lock; only the actor changes it while it runs. `framework/screens/<id>/`: one folder per agent, deleted through `Screens`.
- **Keeps:**
  - Input and exits reach only the run they name. Each run has a number, starting at `FIRST_RUN`; `WriteInput`, `ProcessExited` and `StartPrompt` for any other run are refused as ended or dropped. An exit of a run whose terminal is not installed yet waits until it is.
  - Automatic input never interleaves (RULES 1.10). Messages wait behind the start prompt and
    tool startup. Calls wait while the startup watches for a usable input box. Keys also wait
    once the startup owns the input ([readiness](#readiness)). Held keys and calls go on in the
    order they came, after prior startup strokes, ordered sequences and the person's Enter.
    Enter can hold later input until the terminal shows where it went.
  - An ordered input sequence enters the typist once. Earlier accepted input runs first. Later calls and raw Attach input wait until the sequence's last write.
  - The person's keys wait for a message from its paste until a complete reading shows the paste has
    left, and while it is erased. A menu or question of the CLI's own takes the keys immediately.
    Before the submission key reaches the terminal, the hold budget is the time to read the paste,
    the settle time and `SLOWEST_DRAW`. Once the submission key reaches the terminal, a hold still
    in effect lasts up to the CLI's `submit_clear_ms`. A rule without this value uses `SLOWEST_DRAW`.
    Held keys go on as far apart as they came, for at most `ESCAPE_DELAY`. Mouse events, focus
    changes, key releases and standalone modifiers do not wait for a message.
  - A current-run `Blocked` report or a completed interaction frame releases the delivery hold
    on the person's keys and suspends automatic paste, submission, retry and erasure. An active
    report must be withdrawn before a completed ordinary input frame can reopen delivery. The
    frame shows an empty box or the same owned draft. The actor observes reports and frames in
    output order, even when one read contains several of them.
  - A message's paste, probe, submission key and erasing wait for the person's queued keys, the rest of a paste or escape sequence they started, and what the input has yet to show of their keys in order. Text leaves a draft. Enter or another key that can clear it leaves an empty input. A slow CLI that still shows an earlier line has yet to show the next one. What never shows is waited for until neither a key went in nor the input changed for `SLOWEST_DRAW`.
  - The line last said to the agent takes the draft a person's Enter went over once a complete frame
    after it reads the input empty. Where the rule has a `submission_hint`, that hint in the input
    counts too, except after an Enter sent while a message's paste is or may be in the input: there
    only the empty input counts, so the delivery is proved as below (MSG-35).
  - A person's Enter can prove delivery from two frames in output order. After the paste is issued,
    a complete frame shows the whole message. A complete frame on the Enter's side of the output
    then writes or erases cells on the input cursor's row and reads empty. Buffered frames can prove
    this sequence after reads resume. An interaction frame discards a pending draft as evidence.
    A new complete draft can start another sequence before the delivery deadline. Missing evidence
    at that deadline leaves delivery unconfirmed.
    Base samples the readable prefix on issue of the paste, Enter and first following edit.
    Terminal splits its reads at those positions. The actor applies all output. Screen carries a
    pending character, sequence or synchronized frame across the Enter boundary. The write receipt
    accounts for the key even when its frames arrived before it. The first following edit ends the
    interval that can confirm the Enter. Frames already in that prefix still count, including an
    empty frame waiting to be read. Issued Enters retain their output boundaries in input order
    as later Enters wait or go on. An incomplete control sequence has a provisional boundary
    until it is classified. A completed terminal report removes that boundary, and any editing
    key that follows it has its own byte position. An unclassified escape sequence in the input box
    defers probes, automatic submission and cleanup. The actor preserves the sequence's original
    input context through later frames, including menus. An active probe keeps arriving keys and
    calls in their original order until it settles. The actor then gives the released keys to
    Person for classification. A confirmed editing key disowns the paste. A completed terminal
    report lifts the provisional restriction. A sequence still incomplete at the input wait
    bound counts as an edit. A subsequent empty input allows new delivery. Messages waiting
    during classification still reach their original deadlines.
    An already visible interaction takes the Escape itself. The actor offers confirmed frames
    to the typist before retiring their Enter. Later keys wait within the paste's hold limit.
    A native wait also interrupts an unfinished proof. A complete frame after withdrawal must show
    the original draft again. A report that began after the most recent edit's write boundary, or a
    complete menu frame whose anchor was printed after that boundary, can establish where that
    edit went. A subsequent Enter can start another proof for the same delivery.
  - Every screen change goes into the screen log before the screen takes it.
  - Input and state readings can reuse screen-view row allocations. The daemon keeps up to four
    reusable views, each with up to 160 KiB of storage. It refreshes a borrowed view before a read
    and drops its cell contents before returning the storage.
  - The actor releases an ended run's terminal engine and closes its screen log after output has
    drained and the last viewer has left. Released screens share a read-only blank screen until
    a caller needs their saved content.
    When the last managed run settles, the daemon releases its unused view storage and SQLite
    pager memory.
  - A question taller than the screen, such as Kiro's trust-all-tools warning, pushes its top into
    the scrollback, where the CLI's redraw after the answer cannot reach. When the person or Facade Framework
    answers a question of the CLI's own before anything was said in a new session, the actor erases
    the scrollback (`CSI 3 J`, logged and shown) if it holds at most a screenful.
  - The record shows a run's end before anything waiting on the run learns it. The installed run
    number changes when its terminal is installed. Input is fenced from the previous run as soon
    as restart preparation begins.
  - Restart preparation reserves the next run and its requested size, waits for screen log room,
    and keeps the ended screen. Once the replacement run is committed and its terminal opens,
    the actor finishes the old viewer frame, logs an empty screen with fresh terminal modes,
    and applies the requested size and any supplied colors before reading the new run's output.
    The native title carries across the reset.
  - Recovery of a running record continues its replayed screen and nudges the CLI to redraw as
    TERM-52 says. When recovery adopts a Keeper run for an ended record with a different PID, the
    actor clears the replayed screen before reading output and uses the replacement terminal's
    size when available, or the replayed size. The replacement run's state reading starts without
    evidence from the old grid.
  - An admitted Attach reports its viewer name for the life of its watch. The actor reads the CLI
    title from the terminal and restores the last title from the screen log.
  - Shared Attach uses the minimum column and row counts of live viewers with a valid capacity.
    The actor recomputes on join, resize and detach. It applies PTY size and the logged screen
    size before delivering a full redraw. The grid stays at its last size when the last viewer
    leaves.
  - After validating a viewer resize, the actor applies any supplied editor color sample to the
    named foreground, background and cursor slots. The indexed ANSI palette stays in use.
  - A screen snapshot carries the agent name, process state and any recorded exit from the actor.
    An exact final snapshot waits for the existing exit drain and admits no live viewer.
    A dedicated Shell viewer signals the watched run's terminal exit independently of queued screen changes.
    Inspect includes the authenticated client kind and source machine of shell and editor viewers.
  - A CLI waiting for the person or reporting an error is published at once; other changes of the record within 200 ms go out together.
  - The actor publishes the state through `UnknownHold` (MSG-48). Startup and the title glyph go by
    the reading itself, and delivery by the input. What decides from the published record, such as
    notices, viewers and session-name following, looks for `Starting`, `Working`, `WaitingForYou`,
    `Error`, a change from `Working` or a first input; the hold neither shows, makes nor hides
    any of them. After a person's keys from an attached terminal, until the typist next writes or a
    new run starts, the hold also compares the state `Record::publish` last sent, so a state
    recorded since and not yet sent, such as Claude's `Working` for `/exit`, does not end it. The
    topic never carried that state and the hold still puts back only `Idle` or `JustDone`, so this
    too neither shows, makes nor hides any of them.
  - If a configured Facade Framework server fails to connect by the managed run's startup deadline, the
    actor logs the configuration path supplied when the run was prepared.
  - At most `MAX_INPUT_BYTES` (1 MiB) of input waits, counted as the CLI's terminal takes it.
    The first prompt reserves room for its rendered text before the agent is listed. Later
    messages use the remaining room. If the first prompt settles while startup still waits,
    its run releases this reservation so following messages can reach the composer. The actor
    gives back input that must wait for room and refuses input that is too large to fit on its own.
  - Quiet replies once issued input has drained and the last reads have gone through the screen
    log. A reply held behind a raw escape can still follow its tail while the quiet actor owns
    the terminal. EOF discards the held replies along with the terminal's unwritten input.
    At clean takeover, a first paste still awaiting issue releases its durable reservation.
    Recovery can offer that message again under its original deadline. `LetGoBeforeStop` releases
    the signal pipe.
- **Never does:** touch the database; know other agents; decide when a run starts or ends; type into a terminal that is not Facade Framework's.
- **Interface:**
  - `spawn(ActorStart, rx, tx, changes) -> anyhow::Result<AgentHandle>`. `ActorStart` carries the
    record, `PtyMaster`, `ScreenStart`, rule name, `DeliveryHandle`, `StateStart` and initial colors.
    `InstallRun` carries `Option<TerminalColors>`. `None` leaves the screen's colors in use and `Some`
    replaces all of them, before the actor reads the run's terminal.
  - `AgentHandle` provides the current `info()`, `title()`, `rule()`, `exit()` and `installed_record()`.
    `lock_run_change()` serializes run transitions. `send(AgentCommand)` addresses the actor.
    `hold_tools_connection(run: u64, stage: ToolsStage) -> Option<ToolsConnection>` counts a verified
    connection for the current installed run until its guard drops. A Guest has methods for
    applying its committed name and updating its online state.
  - `AgentCommand` includes `WriteInput` and `ResizeTerminal`, `AttachViewer`, `ResizeViewer` and `RemoveViewer`,
    `ReadScreen` and `Inspect`, along with run transitions and paste settlement. `Input` is `Raw`
    keys, `Typed` text or keys, a `Message`, or a `BegunPaste` to finish.
  - `Screens`: `new(folder)`, `folder(id)`, `remove(id)`, `delete_without_records(kept)`.
  - For recovery: `recover`, `recover_after_clean_end`, `saved_size`, `screen_writes`, `state_file`, `read_kept`, `instant_of`.

The agent layer is `agent/mod.rs` (the interface above), `agent/actor.rs` (the task's loop) and
`agent/person.rs` (the person's keys). The seven child islands are plain values the actor owns.
They have no task or lock. The actor passes what each child learns to the next. Its loop waits on
commands, the terminal, tools connections and timers. Output goes from the terminal into the screen, then to
viewers, state, readiness and the typist. Readiness hands the keys it wants pressed to a closure
that turns them into typist calls. The typist's output goes into the terminal's input queue.
The actor feeds each state reading to the status glyph and sends any title update through viewers.
Only the actor publishes the record.

#### terminal

The terminal, as a `PtyIo`, and the input waiting for it.

- **Owns:** the `PtyIo` (none between runs or once the run's output ended), the input queue, the last output read, the bytes written so far and when.
- **Keeps:** Input is written in order, at most 64 KiB at a time; a read takes at most 64 KiB. The count of bytes written never resets, across runs too: the typist finds its own bytes by it. Letting go of the terminal, as a read that finds the end of its output does, drops the queued input and the last output. `ready` can be cancelled safely. A write under way is given the same head of the queue until it returns; clearing the queue keeps those bytes. `stop_reading` leaves no read under way.
- An automatic intent can reach the system after earlier accepted input drains. Before the first
  write attempt, the terminal advances through the ready output prefix and returns it to the actor
  for revalidation. The actor owns the unissued intent and its original deadline. `DeliveryIssued`
  registers the system's delivery range. `ToolWriteIssued` gives the actual offset of a startup
  stroke at system handoff, and `ToolWriteExpired` identifies an unissued stroke that reached
  its deadline. `Wrote` confirms
  pending writes. Framed input keeps its ordered suffix. Independent
  erase keys beyond the range accepted by the system return to the typist for admission again.
- **Never does:** parse output, decide what input may wait, or select a submission key.
- **Interface**
  - Lifecycle — `new(Option<PtyMaster>)`, `install(PtyMaster)`, `detach()`,
    `stop_reading()` (async), `let_go_before_stop()`, `is_open()`, `is_closed()`
    and `set_size(cols, rows)`.
  - `ready` and `ready_with_input` return `Read`, `Closed`, `Wrote`, `DeliveryIssued`,
    `ToolWriteIssued`, `ToolWriteExpired`, `ReadFailed` or `WriteFailed`, or request a probe check.
    Read the last output with `read_now() -> Option<usize>` and `output() -> &[u8]`.
    Input methods are `push(&[u8])`, `clear()`, `queued()`, `written()` and `written_at()`.

#### screen

`LoggedScreen`: the agent's screen and its screen log, in memory or left in its files.

- **Owns:** the `Screen`, the open screen log, the checkpoint being written and the count of checkpoints being written. The files in `framework/screens/<id>/`: `<g>.checkpoint` (size, a redraw with scrollback, a SHA-256 checksum), `<g>.log` (output, resize and synchronized-update-end records), and `current`, which names the published generation.
- **Keeps:** Every change is logged before the screen takes it. After 4 MiB of output a clean screen requests a checkpoint slot in arrival order. It keeps logging while it waits. The released slot wakes the oldest eligible request, and that checkpoint holds the slot from capture through publication. At the log's 64 MiB cap a checkpoint is forced, and the log says what a recovery from it loses (TERM-48). A full log reads no output until its checkpoint is written. A retry that confirms a published generation still rotates a full log before taking more output. A quiet agent cancels its queued optional request. The exit barrier closes optional admission before counting the writers already active. A checkpoint is synced before `current` names it, and the folder is synced before older generations are deleted. Recovery starts from the published checkpoint or a valid older one. Folders and files are private through base (0700 and 0600 on Unix); a folder is synced through base, which needs nothing on Windows.
- **Never does:** touch the terminal; read CLI rules; know viewers; delete the agent's folder.
- **Interface:** `create(folder, id, cols, rows)` (async), `recovered(folder, id, screen, log)`, `released(folder, id)`; changes: `feed(bytes) -> ParsedOutput`, `resize(cols, rows)`, `end_synchronized_update()`, `set_colors(TerminalColors)` (for the screen it holds and every screen it holds later); reads: `screen() -> &Screen`, `is_held()`; checkpoints: `checkpoint_if_due()`, `is_full()`, `checkpoint_waiting()`, `checkpoint_running()`, `checkpoint_waits()` (admission and completion futures), `admit_checkpoint(slot)`, `finish_checkpoint(written)`; memory: `let_go()`, `hold()`, `hold_with_log()`, `finish()` (async). Recovery uses `recover`, `recover_after_clean_end` and `saved_size`. The daemon's lifecycle waits for `screen_writes()` to reach 0 before it exits or a newer build takes over.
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
  - `UnknownHold` keeps a published `Idle` or `JustDone` for up to two seconds after the reading falls
    from it to `Unknown`, as when a CLI clears its screen to exit (MSG-48). It changes only what the
    actor publishes.
  - When no earlier state wins, work that stops reads `Working` for one more second. A turn
    someone asked for that ends unwatched records a completion until a terminal shows the agent.
  - Under `background_report`, a `working` report with matching words becomes idle evidence.
  - Under `background_correction`, a `working` report is narrowed to idle evidence while the screen
    matches the rule's idle anchors. The rule applies regardless of the CLI's installed version.
  - Under `answers_ask`, a reported question becomes done when a complete frame prints the
    ordinary composer's borders, prompt and visible text after the report and input boundary.
    The actor supplies reports and frames in output order. State keeps the completed report as
    done across handover. For an `answers_ask` run with native reports, recovery uses the same
    whole-composer evidence before delivery. The actor puts replayed paint and any open frame on
    the earlier side of the boundary before consuming live output. A question still awaiting
    composer evidence after recovery requests one redraw. Permission reports keep their own wait.
  - Another run with native reports needs a live, complete input row after recovery before
    delivery. When that redrawn row shows only a hint, the probe may prove it empty, as after a
    menu closes, including a menu opened during the recovery. A draft or a menu on the row keeps
    delivery waiting without a probe.
  - Native readiness and the tools' connection each get 30 seconds. The actor checks the
    identified process's CPU time and live terminal bytes in the five seconds before expiry
    (START-44, START-46). Startup progress can add five seconds at a time. The first verified
    relay of that run can allow another 120 seconds from that connection. Both allowances end
    by the 150-second cap. A recognized startup question pauses the timers. An answer starts
    a new window (START-45).
  - The actor returns its daemon's startup slot when the run reaches readiness, needs the
    person, errors or ends (START-63). Readiness can include an authenticated initializer of a
    CLI that defers listing its tools.
  - On Linux, when the start deadline passes before the CLI has shown native readiness, the actor
    publishes the startup Error and the tool state at the deadline (START-44, START-46). It checks
    inotify capacity in the background and adds the result to the existing detail text while the
    same run still has that startup error. Each failing run confirms that the kernel refuses
    another instance for the account. Concurrent failures share a count of visible inotify
    descriptors for the daemon's account for up to one second. The diagnosis relies on the Linux
    inotify limit and `/proc`. [Startup diagnosis](../../../framework/crates/daemon/src/agent/startup_diagnostic.rs)
  - At startup the actor reads the first complete screen with a usable composer as soon as the
    input and tool gates are open (START-42, START-44, START-45, START-46). Other screen status reads
    are scheduled 200 ms after the first pending output.
  - When its last verified relay disconnects, a run keeps the tools' reading it had for two seconds
    (START-46), so a CLI that exits by itself ends without showing Error. The connection watch keeps the
    disconnected stage and the hold's end even if the actor misses an intermediate snapshot, and the actor
    checks again at that end. A relay that connects within the two seconds ends the hold. A stop that has
    begun, or that begins within the two seconds, keeps the reading until the run ends, and a refused stop
    gives back the actual reading. The hold applies independently of the startup deadline and the daemon
    does not renew it on recovery.
  - For a CLI that defers its tool catalog, a live authenticated initializer keeps the tools `Connecting`
    without adding a startup overlay or tools timeout. Native startup keeps its own deadline. The initial
    prompt can proceed when native startup is shown and no question is open, or after the existing
    native startup deadline if it fails. The typist still checks whether it can write the prompt safely.
  - Only `keep` writes the state file, through a private temporary file and a rename. What the screen shows is read again, never kept.
  - The state file keeps who asked for the stop beside `stopped`, so the next daemon still names them (LIFE-15). A
    file that Facade Framework 0.0.4 or earlier wrote has no stopper and reads `stopped` alone. Those builds ignore
    the stopper and drop it when they save the state again.
- **Never does:** touch the terminal; change the agent's record; publish.
- **Interface:** `new(rule, started, kept, exit, screen)`; evidence: `take_event(event, sync_open)`, `reads_screen()`, `has_report_evidence()`, `observe(&Screen)`, `asks(kind: Option<WaitKind>, now)`, `observe_question_composer(redrawn)`, `native_wait()`; run: `ended(exit, stopped, stopped_by)`, `restarted(started, tools)`, `recovered(now)`; people: `said(Submission)`, `asked()`, `seen()`; tools: `tools_connections(connections: ToolsConnections)`, `tools_not_started()`; reads: `read(now, Viewing) -> StateReading`, `said_line()`, `kept()`, `started()`, `works()`, `start_bound()`, `tools_given()`. The actor runs `keep(file, changes)`. Start and recovery use `Kept::new_run`, `state_file`, `read_kept` and `instant_of`.

#### glyph

`Glyph` selects the status glyph from the run's rule and reported state. Each run starts with no
glyph. `Working` starts with the last working glyph frame shown, or the first frame when work
begins for the first time. Only the glyph timer advances the frame. With report evidence,
`Starting`, `Idle`, `JustDone`, `WaitingForYou` and `Error` share the resting glyph. Other states,
reports taken back, and screen evidence leave the glyph hidden.

The actor arms the glyph timer `frame_ms` ahead while the glyph is working and a viewer is watching
or waiting for a redraw. Output leaves the armed deadline in place. The timer disarms when it fires
or either condition stops holding. The actor sends title changes through `Viewers::show` and the
current glyph also appears in the next viewer redraw. When the actor ends a synchronized update
at its deadline, it sends any title bytes returned by the screen.

The actor uses `new(rule)`, `restart()`, `update(state, has_report)`, `frame_interval()` and
`advance()`. The screen composes the viewer's title.

#### typist

`Typist`: types calls and messages into the input box, one at a time, and settles each message.

- **Owns.** The calls and messages waiting, the paste in the input until the input holds none of it,
  where its bytes are in the terminal, its pauses, and what it submitted. It also owns the probe
  under way, the last probe awaiting a late echo (`late_probe`), and the findings for the rows
  probed in this run (`probed`).
- The actor allows unstyled hint probes for automatic delivery to a freshly launched input. Up,
  Down and a final Enter sent through Attach or a named key call to a recognized startup menu before
  the input box appears keep the probe available. A complete ordinary box drawn over that menu
  lets the first probe run. Terminal reports, including reports received in pieces, preserve this
  eligibility. Other keys, starting with a session, recovery, resume and an unconfirmed paste
  leave plain writing on the normal draft path.
- **Keeps:**
  - Each call goes in whole and in order; a pause counts from when its bytes reached the terminal.
  - `DeliveryHandle::begin_paste` records the paste before the typist writes the complete message in one paste.
    Automatic delivery takes its paste brackets from the CLI rule, including after a daemon restart.
    A direct text call follows the screen's bracketed paste mode.
  - The actor holds a revocable intent for each automatic paste, Kiro's expansion Tab, submission
    and erase. A native wait or complete interaction frame pauses those writes and releases the
    delivery hold on human keys. A later ordinary composer frame reopens the input after the native
    wait clears.
    Under `answers_ask`, a fresh complete ordinary frame can settle the native question itself.
    The terminal reads the finite prefix of output already available before it tries an automatic
    write. The actor uses those bytes to check the intent again.
    The typist changes the delivery phase only when the system takes the first write.
    If the check changes an empty input to an ambiguous one, the typist can probe before the
    first write. The message keeps the same reservation, queue position and deadline (MSG-31).
    The probe uses the ordinary priority for a person's input.
  - Attach keys and structured typing share the actor's edit check (MSG-39). An automatic write
    waits for a complete composer frame after the edit's terminal write. Once a complete frame shows
    the input empty, keys that leave no text stop holding it 2.5 seconds after their write, and keys a
    menu could take or text written while a complete frame could not read the input stop holding it
    once the frames after them have shown the input empty for 2.5 seconds. A key that can bring earlier
    text back, such as Up or Tab, written while a complete frame showed the input empty, stops holding
    it once the input has read empty for 2.5 seconds since the key. The messages then waiting, and
    after keys that wrote or could bring back text those that come within the next 2.5 seconds, count
    as overlapping the edit. The actor follows
    clears and drafts in input order when the CLI displays earlier lines first. A complete empty
    frame can account for typed text and the Backspaces that undo it, using the CLI rule's erase
    unit. A later history key needs evidence of its own frame. The actor continues to read the
    evidence for an Enter that was already issued.
  - An ordinary message paste carries one trailing ASCII space when the message ends in a non-whitespace
    character. The stored message and initial prompt use their original text.
  - The submission key goes over a complete reading of the draft once it has shown for the CLI's settle
    time. A live paste into a verified empty input owns what appears while the typist is its only writer.
    Console input checks the visible draft painted after the first paste write, with a logical
    ending or a paste marker. The typist takes that evidence from Rules, including the written
    tail when a changed last glyph needs a following space or line break. For live Windows console
    submission from a prompt composer, a complete draft with its caret at the end can supply the
    evidence when the completed paste is still the terminal's last input. That draft is either an
    unstyled draft whose entire literal text matches, or the whole message as the CLI's
    placeholders, alone or among typed text, each number counting the characters of its run. A
    message whose own text reads as a placeholder still needs the paint (MSG-34). The CLI folds
    console keys into its placeholder as it takes them. A placeholder that counted the message
    without its trailing space can therefore grow into one that also counts the space, and both
    are the message's own draft (MSG-34).
    Recovery matches the text or paste placeholder.
    A delivery that overlaps a possible composer edit needs a complete frame with the original draft
    or one paste placeholder. An exact size must match. A placeholder without an exact size also
    needs the last composer write to end at the paste's last byte. The actor keeps this requirement
    after the pending edit has drawn, checks for a frame after the last actual composer or delivery
    byte, and checks the available output again at terminal handoff. Replies to terminal
    queries and recognized input reports leave the composer boundary in place. The actor keeps query
    replies in arrival order within the input limit while a raw
    Attach escape awaits classification. It queues the reply after the escape's remaining bytes
    or when the existing classification deadline expires, even without further output.
    The same evidence is needed to retry Enter, even under `retry_undrawn`. At the deadline the actor
    leaves an unconfirmed draft in place and settles the sender's receipt (MSG-39).
    A person's Enter can still prove that they submitted the whole message. If the draft disappears
    while the actor checks that Enter, the delivery stays pending (MSG-35, MSG-39). Unread frames keep
    settle time running. A partial redraw ending inside the same live paste marker also keeps
    that time. Submission still requires the whole marker. A readable change restarts the wait.
    Enter submits a checked draft during Working, at rest, at startup and after recovery.
  - For Kiro's collapsed paste, the typist can press Tab once after writing its fresh bracketed
    paste, with the same person-input generation and the native disclosure drawn after the paste.
    A focus report before the paste can leave the empty input as drawn. Earlier person input and
    any pending submission confirmation must settle before Tab. The typist applies the normal
    whitespace comparison to the full revealed draft before Enter. On the main screen, the part
    that scrolls above the viewport can be read from the disclosure's original row. The frame
    must still draw the live input after Tab. An unconfirmed reveal leaves the draft to the
    person. Recovered collapsed pastes retain the existing refusal.
  - What the typist put into the input box is its own from the paste through submission or cleanup.
    No other paste or probe begins meanwhile. After the submission key goes in, the typist keeps
    that ownership until a complete frame reads as an empty input. A menu, question, unread frame
    or cropped draft keeps the paste under the typist's care.
    Cleanup keeps the last paste number it observed through a menu or an ambiguous row.
  - Automatic Enter, Tab and erase keys use the terminal's output boundary at write issue. A complete
    empty frame after the submission boundary and before any external editing key can confirm
    delivery. Before settling, the actor drains the finite PTY prefix sampled when the empty frame
    is considered. A disconnected peer is read through EOF, with write boundaries retained until
    the receipt has been settled. A read error stops input and the pending receipt fails. The actor
    waits through an unfinished update. If a synchronized update times out during an automatic
    submission, the actor uses its composer row writes as empty evidence only when the CLI closes
    the same update and the composer reads empty, as it does for other frames: a probed hint or
    the rule's `submission_hint` counts (MSG-35, TERM-57).
    A redraw of this draft or its same-numbered paste marker
    invalidates the pending empty frame. A person's Enter applies the same finite-prefix check
    to the whole-message evidence
    described under the actor. Evidence established before an edit remains available.
  - Repeating the submission key requires the current draft to have been drawn after that key's
    write boundary and still belong to the typist. Where the rule sets `retry_undrawn`, an input the
    CLI has not drawn since that key was issued counts as still showing the same draft. A configured
    retry interval permits up to three submission keys per live delivery. The deadline can use the
    same proof to erase an undrawn draft even when the rule has no retry interval (MSG-37).
    A fully readable changed draft with an established erase range, which still begins as the paste does or is its
    placeholder (MSG-57), can be erased once and pasted
    again after a complete frame drawn empty after the erase write boundary. Both actions use the
    original deadline and hold limit.
  - A native Question report that begins after the paste or submission key reached the terminal,
    or a complete question or menu frame after that write, records `interaction_after_write`
    when it precedes proof of delivery. The receipt says the paste or key may have answered the
    CLI's question and tells the sender to check the terminal.
  - After its deadline the typist can erase only a draft whose ownership and erase range it can
    establish. It follows the erase until a complete reading shows that the paste left the input.
    Short writes leave their unsent keys under the same gate. A key that may edit the draft
    suspends the tail until a report or fully redrawn menu accounts for it. After withdrawal, a
    fresh composer frame must show the owned remainder before the tail can pass the gate.
    Before passing a possible edit, the actor revokes persisted recovery evidence. The next
    paste's grant commits the revocation and the new paste record together (MSG-10). When the
    CLI is waiting, the live cleanup stays available for revalidation by later output.
    A deadline in an unread frame can wait for a complete frame within the existing grace.
    A receipt is given once, by two `RESPONSE_GRACE` after the deadline, and says what is known then.
    A later confirmed erase, including one confirmed after a daemon replacement, withdraws
    ordinary messages whose receipts already reported the full paste and no submission key.
    The recorded delivery outcome stays available for replay.
  - The start prompt is pasted alone; a paste an earlier daemon began is never typed again.
  - With console typing, characters above U+FFFF go as key-down records, a text's line breaks as presses of the rule's line break key, a key-down and a key-up record each, where it names one, and the wait before a call's Enter adds `per_char` for each UTF-16 code unit.
  - With key-records typing, which a CLI without console typing gets on Windows where its rule asks, the whole paste, its brackets and line breaks too, goes as key-down records; keys, Enter among them, go as before (MSG-33).
  - An input whose row may be a hint or a draft (it reads unsure) is probed by its child `probe`.
    The typist remembers the verdict until external input edits or a new run. The probe types a
    Space where the input starts. Space and Backspace pass the same
    output check at system handoff. The actor reads the available prefix, compares the current
    complete ordinary box with the probe's input, and checks for native waits. A complete ordinary
    input drawn after withdrawal of a native wait can authorize a probe while delivery still needs
    a proved empty box. A frame already open at withdrawal cannot supply that probe's evidence.
    The first complete composer redraw after startup consent can also authorize a probe,
    including a prompt row that still may hold a hint or draft.
    After Space and before its echo, consecutive complete redraws can move that input between
    rows, at startup or as a turn's output pushes it down. The cursor's place in the input must
    match at each redraw, and the whole line too unless both rows show a hint the rule names (its
    placeholder or submission hint), as Kiro's working hint counts its seconds. A complete frame where
    the input disappears, changes or becomes an interaction ends that evidence. The Space echo
    and Backspace restoration still need their own evidence.
    When a person dismisses a menu during the run, a fresh complete redraw of an ambiguous
    input row lets the typist use a previous hint verdict or apply the same reversible probe.
    A confirmed hint provides the empty reading. A later complete frame with a draft gives the
    delivery deadline its draft reason while the input remains protected.
  - From the write receipt for Space or Backspace, the probe waits up to two seconds for that key's
    redraw. A synchronized update closed by the CLI after the write, with a visible caret and
    the matching input drawn in that update, can establish the verdict immediately (MSG-31).
    A synchronized Backspace redraw must restore the original row or show the empty composer at
    its original caret. Other output needs two matching complete readings at least 100 ms apart.
    The probe releases the person's queued input when restoration is proved or the key's echo
    budget expires. A complete late Backspace redraw can still settle the verdict if another key
    has not gone in (MSG-32). It must restore the input at its original visible caret. The CLI's
    synchronized close or two matching ordinary readings settle it. When a synchronized update
    after the Backspace write times out in the viewer, the actor retains its input writes even
    while the probe is active. The CLI's later close can supply the first ordinary reading.
    The probe keeps a matching first reading and its time across the echo deadline, and schedules
    its second read at the original 100 ms interval.
    Automatic delivery waits while restoration is pending, even if an earlier message expires.
    A recognized draft in a complete frame still gives an expiring message its draft reason.
    Backspace requires evidence of the space while the probe is active. A Space that shows only
    after its budget, as a CLI busy
    with startup hooks draws it, resumes the probe when a complete frame shows it at the original
    position: Backspace goes and the row gets its verdict. Once the person's edits or a call go
    into the input after the Space, a late Space is left as it is; terminal reports such as focus
    or mouse edit nothing and keep it pending. A Space that never shows gets no key. The row can
    be probed again after the input changes or a new run starts.
  - An open synchronized update cannot authorize a write. A resize clears pending approval so an
    unissued key uses the new box. An unissued Space that loses its box is withdrawn, and the row
    can still be probed when the ordinary box returns. Backspace needs a complete frame drawn after
    Space that shows the verified input position and the space, with no question, menu or
    intervening external edit. The probe checks that Backspace restored the input before offering
    delivery.
    New output sends an unissued erase back to the actor for a fresh reading of the available
    prefix. Any contradictory complete frame after Space discards the hint verdict for this
    probe, including an intermediate frame in the prefix. The original text shifted by Space can
    prove a draft from the first paint, before a step can recognize a hint. The final reading still
    determines whether Backspace can erase its Space.
    A blank paint on the same line with the caret one cell past the written Space's starting
    caret reads unknown until restoration. The typist leaves unrelated empty readings alone.
    A person's edit or a key call clears remembered verdicts. An interrupted probe supplies no
    new verdict for the edited input.
- **Never does:** write the terminal (it hands its bytes to the actor); read the screen except through the reading the actor gives it; take the person's keys; touch the database.
- **Interface.** The daemon builds `Typing::text(text, enter, sender)`, `Typing::keys(names)` and
  `MessageTyping::{new, start_prompt}(text, number, deadline, submission)`. The actor uses
  `new(agent, rule, console_typing, DeliveryHandle)`, `push`, `deliver`, `deliver_first`, `finish_paste`,
  `fail_prompt(prompt, reason)`, `fail_all(written, why)`, `hold_pastes()`, and
  `step(now, written, queued, modes, writes, observe) -> Step { write, wake, delivery, tool_start_deadline }`.
  The startup deadline accompanies the stroke that the actor will offer to the terminal.
  `tool_write_issued(offset)` establishes the stroke's receipt position at handoff. A terminal
  query reply can use the queue while the stroke awaits handoff. `note_tool_write(written, written_at)`
  uses Terminal's byte progress to return the write time once for that stroke. The actor gives
  Readiness this time before the typist advances to another receipt. `withdraw_tool_writes` drops
  startup calls still waiting in the typist and the receipt for a revoked actor intent.
  The `writes` argument (`BoxWrites`) tells the typist whether it may write into the input box on
  its own. The `observe`
  callback gives the current reading, the current native wait and complete-frame requirements
  in `InputObservation`. It also gives the draft proved submitted by the person's Enter in
  output order. Evidence can come from earlier frames in the same read. A pending observation
  after an interaction can retain the original delivery deadline. The actor calls
  `input_edited()` where the person's keys may change the input. For probes, `recall(reading)`
  uses a prior probe's result, `want_probe()`
  requests a probe and `clear_probes()` starts a run with fresh probe evidence. The actor reads
  `take_submitted()`, `take_entered()`, `held_bytes()`, `typing()`, `paste_rule()`, `busy()`,
  `pasting()`, `occupies_input()`, `paste_hold_until()`, `types_calls()`, `reads_input()` and
  `probing()`. Through `DeliveryHandle` it asks `still_to_type(number)`, records
  `begin_paste(numbers)` and settles a delivery with `settle(numbers, outcome)`.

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
- **Interface:** the actor: `new()`, `request(ViewerRequest)`, `admit(&Screen, exit, process)`, `remove(viewer)`, `show(&ParsedOutput)`, `redraw_all()`, `catch_up(&Screen, exit) -> bool`, `send_exit(&Screen, exit)`, `finish_run(&Screen, exit)`, `finish(&Screen, exit)`, `is_watched()`, `is_behind()`. The server's screen watches: `viewer_channel()`, `ViewerReceiver::{recv, stalled}`, `ViewerSnapshot`, `ViewerChange`.

#### readiness

`Readiness`: decides which keys ready the CLI's tools. The daemon permits an automatic trust answer on any
unattended start or resume (MCP `start_agent`, `facade start -d`, `facade resume -d`) when the target home has
YOLO on. On a foreground start or resume, the CLI's trust question stays for the person.

The tool startup has two parts, the same for every rule with `ReadyTools`.

- **Before it owns the input** it watches for the composer. Person classifies complete keys,
  focus and mouse reports, key releases and standalone modifiers, and holds incomplete sequences
  for classification. Up or Down from a terminal app's mouse wheel arrives as a key. The actor
  yields passive startup to the first complete key when no recognized question owns the input.
  Calls and messages wait while startup watches the composer. A recognized question takes keys
  and calls. A question observed during startup suspends its deadlines until the native wait
  clears, then starts a new window of the same duration. The actor releases held input in its
  accepted order.
  The tools count as not started after the person takes over, and become available once the
  relay connects. The next run tries startup again.
- **Once it owns the input** the actor holds keys and calls through the startup strokes. The
  startup pastes its command into the complete, empty input of a CLI at rest. When the startup
  finishes or yields, the actor releases held input in its accepted order.

- **Owns:** the rule's `ReadyTools` and `TrustQuestion`, how far each has got, and when each wait ends.
- **Keeps:** The startup deadline for a usable box also bounds the command echo and panel phases. The command must show alone in a complete input frame before Enter. The open panel must show the tools ready in a complete frame before Escape. The actor validates the current complete composer for the command and Enter, and the open ready panel for Escape. It reads the available terminal output before attempting each stroke. A question releases the person and withdraws unissued startup strokes. The same deadline fences each handoff. At the deadline the typist and actor withdraw unissued startup strokes, and the start reports any possible remaining command and that the first turn may lack the tools. An issued close key's interval starts at the write time recorded by Terminal. The actor waits for confirmation and releases the person's input as soon as that interval has elapsed. Each key of the trust answer waits for the screen to be still for 1 second. The trusting answer goes once per run while it is selected.
- **Never does:** type (it hands each `Press` to the actor, which gives it to the typist); read the terminal; hold input; change the state.
- **Interface:** `new(rule, id)`, `begin(started, tools, allow_auto_trust) -> Option<Instant>`, `end()`,
  `step(now, &StartView, press) -> StartStep`, `tool_write_matches(screen, input, draft, composer_allowed)`,
  `tool_write_issued()`, `tool_write_arrived(written_at)`, `holds_input(InputState)`,
  `waiting_for_input()`, `yield_to_input(InputState)`, `readies_tools()` and `is_under_way()`.
  The actor gives the composer to the person's complete key using Person's classification.

### Change guide

- **Files.** `framework/crates/daemon/src/agent/`: `mod.rs` (the interface), `actor.rs` (the loop), `person.rs` (the
  person's keys) and one module per child.
- **Tests.** `cargo test --locked -p facade-daemon` for the actor's unit tests, and the scenarios that type, deliver
  and attach (`--test reliability`, `--test prompts`, `--test attach`) from `framework/`. A change to delivery or
  typing for a real CLI needs real-CLI acceptance as [acceptance](../quality/acceptance.md) describes.
- **Docs.** This page; the [messaging spec](../spec/messaging.md) and the [terminals spec](../spec/terminals.md) when
  what a sender or viewer sees changes.

### Pitfalls

- **Recovery that waits for a redraw the CLI never gives.** Idle Muse Code (`be1f47d1c`) and Oh My Pi (`28479902e`)
  took no messages after a restart or takeover until someone attached or a new prompt came, because the gate waited
  for a whole live redraw of the input row.
- **A probe space left behind.** Kiro kept a probe space in its input after working (fixed in 0.0.2, `e0b958694`,
  `d0ff6a99c`): the probe now follows an input that moves between rows.
- **Long pastes that stayed in the box.** A 40-line paste stayed in Kiro's and Muse Code's input boxes: Kiro's focus-out
  response restored only the cursor before its disclosure, and Muse Code counts each tab as four spaces in its paste
  marker ([FW-70](../changes/0.0.2.md#fw-70--submit-a-long-paste-after-a-focus-report),
  [FW-71](../changes/0.0.2.md#fw-71--count-tabs-as-four-spaces-in-muse-code-paste-summaries)).
