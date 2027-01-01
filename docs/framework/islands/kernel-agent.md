# Terminal input and message delivery

Use this page to decide [which screen to trust](#screen), [who gets the next key](#terminal-input)
and [what a state change means](#state-tracker). The [messaging rules](../spec/messaging.md)
define what callers can rely on. See [run ownership](kernel.md) for start, exit and recovery.

## Screen

One actor (`framework/crates/kernel/src/runtime/agent/`) owns a managed agent's terminal.
Guests have none. A single read can contain a whole question that has already closed by the end
of the read. It can also stop halfway through a redraw. Preserve both the order of events and the
frame each decision used. Input, card, startup and status readers must see the same rows and cursor
for one observation.

On a fresh start or resume, wait for visible output and a complete frame. A recovered run can
use its replayed screen. A native wait still needs fresh evidence to clear (MSG-30, MSG-43).

| Decision | Evidence to use | Trap |
| --- | --- | --- |
| Can a write begin? | Current complete screen, including the sidebar. Look for dialogs across the whole screen. | A timer can make partial output visible to a viewer while the synchronized update still blocks writes. |
| Is there a draft? | The pane containing the cursor. Include other rows of the box even if the cursor sits on a blank row. | A moved cursor can be the only sign of spaces. A sidebar or moving footer can look like text in the box. |
| Is this a new 📨? | Compare with the pre-write screen. Only for landing, a recent earlier frame can supply context if the cursor row and everything below it went blank during redraw. | An old message can scroll next to the cursor. A new symbol can displace a hint or push a draft to the next row. |
| Did the box empty? | The original box and its contents, including any restored hint. | A missing box, a folded paste or a partial line cannot prove the whole message is intact or submitted. |

When extending recognition, use evidence of what changed after a key or the symbol. People can type
the same characters a CLI uses for borders and controls. Do not extend the older shortcuts
in `text_on_other_rows`, `plain_landing`, `emptied` or `empty_prompt` based on horizontal lines,
borders or character classes. Check both a new dialog and an ordinary lookalike
in [recordings](../quality/testing.md#recordings). A match can block input, affect startup, change
the card and change the failure reason. It can never authorize a response.

### Which screen survives?

Log changes before applying them. A quiet terminal may never produce another byte. It must still
get a checkpoint slot. The session reader must see the last batch without waiting for more output.
A full log stops reading until the checkpoint is safe, even on a retry after publication.
Close admission before waiting for writers at exit or takeover.
Apply TERM-48 to TERM-50 when saving checkpoints, publishing a generation and recovering the screen.

- **Same run.** Replay the published screen or a valid earlier generation. Close an unfinished frame
  at the log boundary only if the terminal has no unread output (MSG-43). A replay cannot prove
  an outstanding question has closed. A missing piece of unlogged output will not be sent again.
- **New run.** Block stale input as soon as replacement starts. Preserve the ended screen until
  the replacement commits. Finish the old viewer frame, clear the grid, reset modes and use the
  new size and colors before reading output. Keep the native title. Do not inherit the previous
  box or evidence of its state. This also applies when the keeper has a different process for
  a record already marked ended.
- **Exit.** Show the end before waking callers waiting on it. Drain output before the viewer's
  exit and send removal last. Final snapshots wait for the drain. Keep the screen available to
  remaining viewers. Once released, saved content must still be readable on demand.

### Viewers

Use the smallest valid width and height across live viewers. Apply terminal and logged sizes
before a full redraw. Keep the last size when everyone leaves. Missing launch colors leave earlier
colors in place. A replacement sample clears omitted named slots but keeps the indexed palette.
Wait for a stable snapshot for a new or lagging viewer. A viewer that falls behind gets a complete
redraw before exit, even when it exceeds the incremental queue limit. On resume, disconnect one
still over that limit so it can reconnect to the right run (TERM-33 through TERM-35).

A tall startup question once left its top in scrollback beyond the CLI's repaint, as with Kiro's
trust warning. Clearing scrollback after an answer is limited to a new session before anything
has been said and at most one screenful of history. Log the clear so replay and viewers agree.

### Window title

Keep the native title in logs and checkpoints. Claude Code can omit its status glyph. Let a driver
format a nonblank title for viewers while an active report supplies the state. Revert to the original
if the screen overrides it or the driver declines. A new title takes effect at once even mid-redraw.
To refresh an old one, wait for the update to end or time out. Send only changes.

During reported work with a viewer watching or awaiting a redraw, advance the title once a second.
Output must not restart that timer. Rest pauses the count and a new run resets it. A title change
cannot clear a wait or prove delivery.

## State tracker

Apply the priority in MSG-48. Three different questions matter when the CLI changes its mind.

1. **What did the CLI report?** Interpret a report where it occurred in the output. A driver can
   distinguish background work or a sign-in spinner from a new model turn. Make that distinction
   before using work to confirm delivery. Retain the original evidence for recovery.
2. **What changed since then?** A blocked report stops automatic input immediately even if the
   card has yet to show it. A fresh report can withdraw it. For a screen correction, require a
   complete live frame begun after the report, evidence of rows actually written or erased and
   ordinary input showing idle or completion. A saved screen, an unchanged prompt, a timer or a
   redraw already open at handover cannot supply that evidence.
3. **What did the client see?** The two-second Working hold and the two-second display hold on
   a fall to Unknown have different purposes. The second preserves Idle or Just finished through
   a transient clear. After attached input, an unpublished Working state on an exit command must
   not cancel it. Never feed that display choice back into startup, title or delivery decisions.

Report a new wait or error promptly and distinguish successive incidents for creator notices
(LIFE-31). Ordinary updates can be batched over 200 ms. An Enter outside a question can count as
a request with no safe text for the card (MSG-49). Save facts a redraw cannot restore, including
who stopped a run. Builds through 0.0.4 lack that identity and drop it on the next save (LIFE-15).

## Terminal input

### Who gets the next key?

- **Startup.** A fresh plan belongs to one run. Before it owns input, a complete personal key
  outside a question cancels its remaining keys for the run. A mouse wheel translated to an
  arrow counts. A terminal report does not. Hold incomplete sequences until they can be classified.
  Once startup owns input, keep keys and calls in arrival order. Recheck the target before each
  stroke. A plan may address only a dialog its own keys opened. A question cancels pending strokes
  even without a warning. Keep later input behind the final write and its pause. Leftover command
  text must still block messages (START-73).
- **Ordered input.** Let previously accepted input finish. A sequence, including pauses measured
  from actual writes, must stay together. A person's Enter may need a redraw before later input.
  Preserve the unfinished part of a write when clearing later input. A terminal reply can precede a stroke
  that has yet to reach the system. Count a pause only after the whole stroke went through.
- **Delivery.** Reserve capacity for the first prompt before listing and release it on settlement
  even if startup continues. Count bytes until the terminal accepts them (TERM-17). Waiting for
  space differs from a request that cannot fit on its own. Waiting for a driver's permission must
  leave Attach and `type_text` usable. Otherwise the person can be trapped inside the program
  that needs their next key to exit.
- **A question interrupts a paste.** Release the person's keys in order. Close an open paste
  when safe. At takeover close it immediately before forwarding those keys, even in a question
  (MSG-42). Check the output already
  available when a key reached the CLI. A key sent after the question closed may have edited the
  message. A separately issued tool answer needs its own receipt (MSG-37, MSG-39).

### What may startup answer?

Only an unattended start or resume with YOLO enabled at the target can answer the configured
startup question (SEC-4). Require the question and expected answer together on a complete screen.
A concurrent native wait must be a permission request with its menu visible. Each answer key needs
a second of stillness. Confirm only the selected authorized answer. Changed evidence, a person's
key or an expired selection or confirmation leaves the choice to the person.

Keep the card at Starting and delivery blocked while answering. A question pauses startup and a
completed answer starts a fresh window. A verified relay can buy more startup time but cannot make
the box safe. Release startup capacity at readiness, a need for human input, failure or exit
(START-44, START-45, START-63). A late Linux inotify diagnosis may annotate only that run's
still-current startup error. Never delay the error to count descriptors (START-70).

### What can be repeated?

Revalidate **each** proposed write after reading the output already available on its first attempt.
This includes the closing marker and Backspace. Waiting for all future output could starve a busy
CLI. Skipping a read can put Enter into a new question (MSG-38).

| Boundary | Safe response |
| --- | --- |
| Input changes before the terminal takes 📨 | Release the recorded attempt before requeueing with the original deadline. If release fails, retry release without writing. Only an accepted symbol counts as a probe. |
| The system has a write but has yet to report its result | Keep it in order. Treat progress as unknown. Never infer a refusal from missing evidence. |
| The daemon cannot record the result | Retry settlement only while the delivery remains open. Never repeat input. Call the ledger without holding a lock. |
| A new daemon finds a begun paste | Settle it before offering later messages. The stored box identifies a location without saving draft text. Replay cannot prove Enter is safe. |

### Which waits change together?

The typist waits for `QUIET` (**200 ms**) before 📨, before the body and on both
sides of Backspace. Before sending Qwen Code's focus report (`ESC[I`), `begin`
requires the same stillness as for 📨 (MSG-33). This interval sets the minimum wait
before Enter and the wait after a native question closes. It also affects how long
the typist can hold the person's keys.

Keep enough history for the longest wait that needs evidence of stillness. The
typist looks back one `QUIET` interval and can ignore changes totaling less than
`QUIET / 2` (100 ms). If the watched rows repeatedly change and return, a longer
wait can outlast the retained history. Each redraw can then move the start of the
wait forward until delivery times out. Identical consecutive readings keep the
original start time.

At startup, the Antigravity driver waits for a fresh `/mcp` echo on the cursor row to stay
visible for `QUIET` before Enter (START-47). The
[one-second check for each automatic answer key](#what-may-startup-answer) is separate.

When no delivery deadline remains during a partial paste, finish only a partly
written character and the closing marker (MSG-37). Each check that permits that
write gives it another `QUIET` interval. A daemon taking over closes the paste directly.

The 200 ms update interval and the screen state delay are also independent.
Separate a wait from `QUIET` before changing that wait alone. Check the actual
writes and the sender's result during repeated partial redraws with the
[typing checks](../spec/messaging.md#typing-checks).
