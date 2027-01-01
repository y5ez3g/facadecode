# Keeper

Keep one small, rarely changed keeper per Facade home. It holds terminals so CLIs
survive a daemon crash, kill or upgrade. With live CLIs it runs its old build
until it exits. Put policies that must change on takeover in the daemon.

## Who owns a live terminal?

The daemon handles terminal I/O, screens, messages, settings and storage. The keeper holds
a spare copy for each CLI. Never read, write, resize or bind that copy to a completion port.
A link failure must leave the spare usable. Authenticate one daemon at a time and use the
[Keeper API](../spec/interfaces/keeper-api.md#sync) to recover the copies.

- After a daemon failure, `hello` lists the CLIs still held. An exit during disconnection
  leaves that CLI out of the list. There is no backlog of exit notices.
- After a keeper failure, the daemon keeps the terminals, client connections and Attach
  watches. Verify the replacement's PID and birth before syncing. An adopted CLI is
  not a child of its new keeper (KAPI-10).
- A failed start must leave no new CLI behind. A creator's stop needs a receipt before
  the signal (KAPI-9). Shutdown can finish a stop already in progress. It must spare
  the other live CLIs.

## Unix process groups

On macOS, XNU can free a PTY slot during allocation. Retry `openpty` once on `ENXIO`.
Other failures must remain visible.

Kill the remaining members of the CLI's own group before reaping its leader (LIFE-16).
Reaping first allows the system to reuse the ID for an unrelated group. For an adopted
CLI the leader may already be gone. Verify a surviving member recorded at takeover or
when signaling the group. Never infer group ownership from a PID alone.

A Unix keeper without a usable exit descriptor for an adopted CLI can discover the end
only at a later stop or sync. Windows refuses adoption if it cannot watch the CLI.

## The daemon

A silent daemon may still own a terminal. Apply the startup record's first ping deadline
even across keeper replacement. Without a record, allow 15 seconds from the start of the
watch. After the first ping, reconnecting does not reset the 15-second timeout (KAPI-11).

On Windows, requesting termination does not release pipe ends. Wait for the watched
process to exit before scheduling another daemon. If the process cannot be watched,
log why it was not killed and schedule a replacement without that wait.

## When the daemon changes

A replacement daemon uses the selected build. Keep the usual restart delay after a crash
and on Unix even after a clean upgrade. After a watch of at least 60 seconds it starts at
500 ms. Only Windows skips the delay on a clean takeover. The old daemon must have
completed its first ping, exited with code zero and left a clean-end note naming an older
build than the selected one. A change of authenticated daemon also replaces the watch.
The keeper must still reap any child it stopped watching.

## Windows terminal ownership

Use the [packaged ConPTY files](../../../framework/vendor/README.md). Loading a different
DLL or showing a system error dialog can leave startup outside the daemon's control.
Assign each CLI its own job without kill on close so the CLI survives keeper replacement.

A complete line including its newline transfers handle ownership. Reclaim duplicates on
an incomplete send. Close received handles even if a line is rejected or dropped. Never
reuse a completion key. A late completion must not affect a new connection.

## Invariants

- A single thread waits in `poll` or on a Windows completion port. No Tokio or locks
  between threads. Only a write to the daemon may block, for at most one second before
  the link is dropped. A log pruning error must never stop the keeper.
- Preserve the exact environment and folder from `agent.start`. On Unix reset every
  signal to its default, unblock all signals and give the CLI a new session with its
  PTY as the controlling terminal.
- On Unix, verify PID, birth and process group for the leader or a recorded member
  before signaling the group.
- Exit when no daemon runs and no CLI remains. The only other exits are SIGTERM or
  SIGINT, or failure to open the next Windows pipe instance. The Windows keeper
  has no console and receives no console control events.

Check both keeper recovery and daemon takeover in the scenarios (`framework/tests/`)
when terminal ownership changes. A wire change needs a
[compatibility review](../engineering.md#compatibility-contracts) against the old keeper.
