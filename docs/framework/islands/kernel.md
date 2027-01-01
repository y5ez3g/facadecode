# Kernel

Use this page to place a change and protect a run across start, stop and daemon handover.
For [terminal input and state](kernel-agent.md) follow the agent. For behavior visible to a caller
start with [lifecycle](../spec/lifecycle.md).

## Interface

**Would this branch still serve other CLIs if one driver disappeared?** Count the built-in CLIs
that actually take it. A call from every driver to the surrounding function proves little. Keep
behavior needed by only one or two in their drivers. For a shared defect, repair the
path the other CLIs use. Obtain and record the owner's approval for a new driver question or an
exception (ARCH-6). Select platform differences through base (ENG-6).

The driver interface (`framework/crates/kernel/src/interface/`) can describe a launch
without starting it. Outside the runtime the kernel holds no run state, starts no programs and
writes only the session file. Give drivers the effective environment and folders. Keep production
dependencies on the interface side of the [driver boundary](drivers.md#boundaries).

### Can one broken entry affect another?

Install the catalog before lookup. Validate entries independently. Distinguish an unknown name from
a disabled entry or a broken rule. Never let a new built-in silently take over an existing custom
entry. A bad value can be a secret. Identify the setting and location but print a string value only
for a fixed set of choices (SET-9).

Keep CLI-specific fields in the private section of the [rule format](../spec/interfaces/cli-rule-format.md).
Omitting it and supplying an invalid empty object have different meanings. Route nested fields through
their owning islands. If older readers could reject or misread the change, advance the format across
all rules (SET-19). Regenerate the schema and reference together from `framework/` with
`FACADE_REGENERATE=1 cargo test -p facade-kernel --lib the_schema`. Run again without the variable
to verify both.

## Runtime

The daemon owns durable records, reach, notices and client listings. The
runtime (`framework/crates/kernel/src/runtime/`) manages live runs for one home.
Only the keeper starts or signals the CLI. Loss of the daemon connection alone
says nothing about whether that CLI is still running.

### Which identity and settings survive a launch?

- Use the home supplied at connection. When a managed agent starts a local agent, use the creator's
  CLI environment. For a local start by a Guest, use its relay environment (SEC-29). A local resume
  uses the caller's environment when supplied. For a resume without one or a remote start or resume,
  use the executing machine's login environment (LIFE-25).
- When reusing a run's environment, undo its launch settings before applying the new entry. Restore
  values overridden by the source entry from a copy of the daemon's startup environment. Undo any
  inherited launch settings on that copy first. Preserve later shell edits. Keep inherited path or
  home values when the daemon lacks them. Never pass the previous run's token, plugins or private instructions to
  the child. Drop any inherited run setting whose old restoration data cannot be read (START-57, SEC-22, SEC-29).
- Resolve the executable in the effective folder and environment. Failure of an explicit path is
  final. Only suggest checking the login path when a name lookup fails. Keep explicit choices even if their
  values cannot be read. Restore only missing choices. Keep added options ahead of the argument
  separator. Never replay a first prompt, permission or session selection as a saved choice
  (NET-52, SET-12, SET-14, START-64).
- A shared entry outlives individual runs. Keep per-run credentials out of shared files and
  diagnostic output. An inherited token can attach a relay to the wrong run. Without one, require
  the process and session evidence of SEC-25. An agent name or session ID alone proves no ownership.
  Use the [security rules](../spec/security.md) for trust and the [driver guide](../drivers/README.md)
  for startup policy.

### What if launch fails halfway?

Prepare in memory. Both start and stop allow ten seconds for a ready keeper.
A failed wait must leave project and run files intact. Reject unsupported resumes before launch.
If the relay is missing, prepare a launch without tools even after an initial refusal. A failure to
add shared tools also requires a plan without them. A missing session hook alone must not disable
working tools. Explain the loss in launch notes and the log (START-18, START-19, START-39).

Keep shared paths from **both** attempts. On recovery identify shared files without editing them.
A recovered run may still read a file even if it did not create the entry. Pass a path for cleanup
only when no other run of that CLI might use it. Transfer responsibility to the remaining run.
Leave unreadable files and the person's edits intact (START-39, START-69, STORE-16).

After releasing shared entries, remove a failed initial run's folder. A failed resume or normal
exit must retain the session file, launch notes and any legacy refusal note for the next attempt
(START-55, START-56). A late hook may never recreate a removed folder.

### Which session can be resumed?

Check the full ID and project on the machine that owns the record using the original launch
context. Validate the selected CLI's format, normalize UUIDs to lowercase and read native history
without writing it. Prefer a saved name to a preview. A reported path can help locate a transcript,
but cannot make it eligible. A nonexistent transcript means unsaved. A CLI with a new-session
option starts fresh in that case. Exclude sessions already in use (LIFE-24).

Keep absent, unreadable and explicitly cleared reports distinct. A session report has an ID
on the first line and an optional absolute transcript path on the second, each newline-terminated.
Save the selected starting session before resuming. If the save fails, fail the start. An old hook without a CLI name uses the CLI in
the agent's record (START-17). A nested job must never replace its parent's session.
Save a reported ID before invoking a user's title command. That command can take a long time.

Two races matter for the run files.

- A hook and a terminal report can name the same ID. Serialize the read through replacement on
  the independent session lock so a duplicate preserves the transcript path. Older hooks can
  still write without that lock. Terminal reports require it. An empty file selects no session.
  Above 4 KiB the file is unreadable. Atomic replacement keeps partial reports out, but power
  loss can still restore the prior report because the directory is not synced.
- A replacement daemon must never accept an older sender or timestamp. Invalidate the old token
  state under lock before verification and persist the new state before the session ID (START-16).
  A missing token disables terminal reports. Warn once on an incomplete or unreadable token and
  try again on the next report. Stop accepting them if locking or updating fails. Never replay
  failed reports. File-based session tracking continues independently.

## Run ownership and daemon handover

### When can a client act?

Address every operation to its run. A resumed session is a new run even if the name and agent
reference stay the same. A late exit or key must never reach its replacement.

Keep the first exit even if the CLI exits before the start reply. Save a new or recovered run
before installation. Reserve the first prompt before listing and admit relays only after listing.
If the daemon abandons an uninstalled start, the keeper stops the CLI. From acceptance of a stop
until it settles, the run takes no input (LIFE-12).

### What if a reply is lost?

| Lost evidence | Safe action |
| --- | --- |
| Start reply | The CLI may exist. Close the link and reconcile before starting again. Stop unregistered runs found on reconnect. |
| Stop reply | Keep waiting for exit. Repeat the accepted stop on reconnect. |
| Keeper connection | Ignore late input from that link. Compare identities before declaring the new link ready. Return copies of missing terminals to the keeper. Disconnect on a process mismatch. |
| Exit receipt | Retain the installed run for the daemon's lifetime if the daemon drops the receipt. A run marked only for cleanup needs no saved exit. |

Reconnect immediately while a run needs the keeper. Otherwise wait for the next start. Only start
a keeper if none holds the lock. Back off on failure from half a second to 30 seconds.

### Recovery

Finish recovery before admitting clients. Reconcile keeper evidence
with the daemon's records before applying ordinary reconnect cleanup. A PID can be reused.

| Durable record | Terminal held | Decision |
| --- | --- | --- |
| Open | Yes | Continue the run and replay its screen. Failure to take back the terminal fails recovery. |
| Open | No | Record `terminal_closed` (LIFE-17). |
| Exit saved | Same process | Honor the exit but still drain output and final session reports. |
| Exit saved | Different process | A resume may have started before its record was saved. Adopt the replacement with a clean screen. |
| Exit saved | No | Preserve the files needed for resume. |
| Unreadable | Yes | Keep the run undisturbed and the daemon alive. This build cannot save the exit. |
| Absent | Yes | Stop the unclaimed CLI. |
| Absent | No | Remove orphaned run and screen folders (LIFE-47). |

### When can a run be released?

The first exit still counts if the actor stopped. Settle outstanding input and retain the run until
the daemon acknowledges the exit. Drain terminal output before the final session read. The last bytes
can supply a session ID. Finish shared-file cleanup before releasing the run for another launch.
Publish a changed session only after the daemon acknowledges it. Cleanup completion alone cannot
prove that last save. Resume and removal wait up to 30 seconds for cleanup (LIFE-25).

Hold no registry lock across calls to an agent, keeper, exit handler or message ledger. Only the
CLI project lock spans driver work on shared files. Exercise early exit, lost replies and immediate
resume across handover. For queued and uncertain messages see
[delivery outcomes](../spec/messaging.md#delivery-outcomes).
