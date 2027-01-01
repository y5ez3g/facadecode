# Storage

Use STORE for the Facade home, SQLite schema, screen files and retention. [Settings](settings.md) owns `facade.json`.
Check ENG-8 and STORE-15 before changing a stored value.

## Rules

| ID | Rule |
| --- | --- |
| STORE-1 | THE daemon and keeper MUST keep a home's state under that home: `facade.json` and `framework/`. |
| STORE-2 | WHILE the daemon holds the service lock, IT MUST be the only writer of `facade.db`, through one WAL connection with full synchronization. THE Shell, including its hooks, MAY open the store read-only and MUST NOT create, migrate or write to it. |
| STORE-3 | THE store MUST record its format in `user_version`, independent of the API versions. |
| STORE-4 | WHEN the store's schema version is at least 7 but less than `SCHEMA_VERSION`, THE daemon MUST migrate the store and update `user_version` in a single transaction. IF the migration fails, THEN THE daemon MUST roll back the transaction and MUST NOT open the store. WHEN creating a store, THE daemon MUST create the tables and set `user_version` in a single transaction. |
| STORE-5 | IF a row cannot be read, THEN THE daemon MUST leave it as it is and keep its agent ID reserved. |
| STORE-6 | IF a store contains tables and its schema version is below 7, THEN THE daemon MUST refuse it before WAL setup and MUST leave its files unchanged. |
| STORE-7 | THE store MUST NOT reuse an agent number. WHEN the daemon creates a store, THE store MUST assign its first agent a number greater than every agent number the keeper still holds. |
| STORE-8 | WHEN a message is saved, THE store MUST assign its number in the same transaction. |
| STORE-9 | Retired. See TERM-49. |
| STORE-10 | Retired. See SEC-24 and START-56. |
| STORE-11 | Retired. See LIFE-45. |
| STORE-12 | Retired. See LIFE-20 and LIFE-46. |
| STORE-13 | Retired. See LIFE-20, LIFE-45 and LIFE-46. |
| STORE-14 | WHEN Facade Framework creates a file or folder in the home, IT MUST make it readable by its user alone. |
| STORE-15 | WHEN a stored format changes, THE change MUST have the owner's approval, a migration or refusal, and a reopen test with a store from a supported earlier build. |
| STORE-16 | THE daemon MUST NOT keep copies of project files or records of its writes to them. WHEN the daemon starts, IT MUST keep all `.original` files in `framework/project-entries/` and MUST delete the other files left there by versions 0.1.0 and 0.1.1 without reading them. |

### Details

- (STORE-1) Facade Extension keeps its files in the home's `extension/` folder.
  The [VS Code storage contract](../../../extension/spec/interfaces/storage.md) defines the files that client uses.
- (STORE-2) The page cache target is 2,000 KiB on every platform. While no daemon runs, `facade start --help` reads
  this machine's name from the store. A session hook reads the process ID and birth token for its run (LIFE-48). If a
  hook command from an earlier version omits the CLI's name, the hook reads that name too (START-17). Both the command
  and the hook open the store read-only and continue without any value they cannot read.
- (STORE-4) The daemon opens a store at version 10 or later without a migration.
- (STORE-5) The daemon logs each row it skips. If it cannot read an optional value, it lists the agent without that
  value. If it cannot read the database at all, it does not start.
- (STORE-7) If a start fails after the store assigns an agent number, the store does not reuse that number. A
  reference such as `a3@devbox` must never be reassigned to another agent.
- (STORE-14) The person chooses the mode of the home folder itself. The daemon makes `framework/` and
  `framework/logs/` private even if they already exist.
- (STORE-16) An `.original` file may be the only remaining copy of a project file's original contents.

## Home layout

The owner of a path is the island whose code writes to it (ARCH-3).

| Path in the home | Owner | Holds |
| --- | --- | --- |
| `facade.json` | `base` | The settings |
| `framework/facade.db`, `-wal`, `-shm` | `daemon/records` | The SQLite store |
| `framework/screens/<agent>/` | `kernel/runtime/agent` | An agent's [screen and state](#screen-and-state-files) |
| `framework/runs/<agent>/<random>/` | `kernel/runtime/runs` | The private folder of an agent's run (SEC-24, START-56) |
| `framework/runs/<agent>/creator-stop` | `keeper` | The process ID and birth token of the CLI process the keeper agreed to stop at the creator's request |
| `framework/project-entries/` | `kernel/runtime/runs` | `.original` files from 0.1.0 and 0.1.1 (STORE-16) |
| `framework/logs/` | `daemon/records`, `keeper`, `facade` | `daemon.log`, `keeper.log` and the hooks' `hook.log` (LIFE-45) |
| `framework/daemon.lock`, `framework/keeper.lock` | `base/bootstrap` | Each service's lock file contains the process ID and birth token of the lock holder. Neither file is ever replaced. |
| `framework/startup/` | `base/bootstrap` | A folder for each attempt to start the services, with its progress and outcome (LIFE-49). `current` names the latest attempt. |
| `framework/clean-end` | `base/bootstrap` | The previous daemon's build ID. The daemon writes it if it stops reading every agent's terminal in time for takeover (NET-39). The next daemon removes the file at startup. |
| `framework/bin/` | `base/bootstrap` | The installed builds, the `facade` and `facade-mcp` launchers and, on macOS, the keeper's program (START-66). On macOS and Linux, each launcher is a symbolic link to the corresponding program in the selected build. On Windows, each launcher is a copy of that program (NET-43), and `current-build` names the selected build. |
| `framework/programs.lock` | `base/bootstrap` | The lock held while a build is installed or selected |
| `framework/ssh/` | `base/bootstrap` | This home's SSH key pair, `id_ed25519` and `id_ed25519.pub` (SEC-32) |

Sockets are outside the home (SEC-14, NET-58).

## Store tables

| Tables | Key | Contents |
| --- | --- | --- |
| `machine` | one row | This machine's ID and name |
| `numbers`, `message_numbers` | one row each | The next agent number and the next message number |
| `agents` | `agent_id` | Managed agents: launch facts and options, session and session name (DAPI-17), creation tree, YOLO, exit, start receipt, and the process birth and token digest of the run |
| `agent_removals` | `agent_id` | Why the agent's record is gone: `expired` (LIFE-20) or `removed` (LIFE-21) |
| `guests` | `agent_id` | Each Guest's relay process, join time and YOLO setting at the time it joined (SEC-7) |
| `native_relay_bindings` | `(scope, relay_pid, relay_birth)` | The agent and CLI process of each relay without a token (SEC-25). On Linux, the scope includes the boot ID and the PID namespace because process births count from the boot. |
| `messages` | `number` | Messages, delivery status, replies and the message numbers reserved for start results from 0.1.0 and 0.1.1 |
| `send_routes` | `(sender, request_id, target)` | The destination of each send, so a repeated request reaches the same recipient (DAPI-28) |
| `saved_connections` | `machine_id` | SSH destination, arguments, remote home and `remote_reader`. The value of `remote_reader` is `unix_command`, `unix_shell` or `windows_shell`. A null value triggers discovery on the next connection (NET-54). |
| `known_machines` | `machine_id` | Each machine's last known name and time of last contact. When the daemon saves its routes, it updates the time for every machine with a live route. |
| `remembered_routes` | `machine_id` | The path to each machine through other machines (NET-4) |

This release does not read the tables and columns below. Versions 0.1.0 and 0.1.1 can open the same store, so it retains
the tables and columns their queries refer to. Two other tables, `legacy_machines` and `integration_files`, remain even
though neither version uses them.

- Tables: `windows`, `agent_windows`, `legacy_machines` and `integration_files`.
- Columns of `agents`: `creator_stop`, `location_machine_id`, `location_window_id`, `result_message_id`,
  `result_message_machine_id` and `run_auth_version`. The daemon still writes 3 to `run_auth_version`.
- Columns of `messages`: `call_id`, `from_window`, `request_window_id`, `human_windows`, `result`,
  `result_owed_machine_id`, `paste_draft` and `paste_header`. The daemon still writes 2 to `paste_header` when a paste
  starts and clears `paste_draft`.

The daemon only reads `result_owed` in `messages`. Versions 0.1.0 and 0.1.1 set it on a first prompt whose failure its
sender is told of. This version sets `notify_failure` instead, as for any other message.
- Columns of `machine`: `legacy_relay_scope` and `legacy_relay_cutoff`.

## Screen and state files

Each agent's screen folder contains numbered generations. Each generation consists of a checkpoint and a log of what
happened after it. TERM-49 and TERM-50 explain how the daemon publishes a generation and recovers a screen.

| File | Holds |
| --- | --- |
| `<n>.checkpoint` | The terminal size, the window title and a redraw that includes scrollback. A SHA-256 checksum covers all three. If the CLI suspended bracketed paste, the redraw turns mode 2004 on and then off. A checkpoint from an earlier version that recorded only the final mode cannot restore the suspension. |
| `<n>.log` | `output`, `resize` and `sync_end` records. If the first line ends with `requires-own-checkpoint`, the log cannot be replayed as a continuation of the previous log. Replay it only after restoring its own checkpoint. |
| `current` | The number of the published generation. The daemon writes the number to `current.next` and renames the file to `current`. |
| `state` | A JSON object with the facts that a replacement daemon needs, such as the state the CLI last reported, the latest submission and who stopped the run. If the daemon cannot read the file, it logs the reason and starts without these facts. |

The optional `input_box` in `state` is the box of the last message delivered, so that a replacement daemon finds it
(MSG-33, MSG-41). It is `{"left", "above", "below"}`: the text left of the message's symbol in its row, and the rows
right above and below that row.

If `state.input_box` is missing, as it is on the first upgrade from 0.1.1, no box is stored. The typist can then use the
next message's symbol as a probe (MSG-33). A box that does not read as `{"left", "above", "below"}` counts as missing,
and the other facts stay. Older daemons ignore the field and can drop it on their next write. This field changes neither
the SQLite schema nor the wire format.

## Retention

The following rules specify the retention periods for these records: ended agents (LIFE-20), messages (LIFE-46), Guests
(ARCH-14), run folders (START-56), logs (LIFE-45), startup attempts (LIFE-49), saved connections (NET-19, SEC-48) and
remembered routes (NET-4). The table below covers the remaining retention and deletion details.

| Record | Kept | Deleted |
| --- | --- | --- |
| Guest that was listed when the daemon ended | While its relay process lives | At the next daemon start if the relay has ended |
| Start receipt | Until the agent's record is deleted. The receipt is valid for one hour (DAPI-28). | With the record |
| Send route | One hour plus the longest delivery time | At daemon start and in the hourly cleanup |
| Withdrawn message or receipt retained after the message's recipient was removed | One hour after the send | At daemon start and in the hourly cleanup |
| Native relay binding | While the relay process is alive and its scope is unchanged | At daemon startup or during hourly cleanup if the process has ended or the scope has changed |
| Name and last contact of a machine, or the cause of a removal | For the lifetime of the store | Never |

## Migrations

| From version | Adds |
| --- | --- |
| below 8 | `saved_connections.remote_reader` (NET-54) and `agents.session_name` (DAPI-17) |
| below 9 | The `native_relay_bindings` table, `machine.legacy_relay_scope` and `machine.legacy_relay_cutoff` |
| below 10 | `messages.seen` (MSG-54) |

New columns are null in existing rows. To create a store, the daemon creates the version 7 tables and applies the same
migrations. New and migrated stores therefore have the same tables. Releases 0.0.2, 0.0.3 and 0.0.4 wrote store versions
7, 8 and 9, respectively. All releases since then have written version 10, so 0.1.0 and 0.1.1 can open a store written
by this release.

## Not done

- No conversion of a store to an earlier version. To go back, restore a copy of the whole Facade home that was made
  while Facade Framework was stopped. The store, its `-wal` file and the screens belong together.
- No store shared between homes or machines.
- No import of the earlier implementation's runtime store. It stays where it was.

Known limit after an interrupted first start (STORE-6):

- On the first start of version 0.1.1 or earlier, the daemon creates the store's tables in one transaction and sets the
  schema version in another. If the daemon stops between the two, for example during a power failure, the schema version
  remains 0. The store contains no agents, messages or saved machines yet. This release refuses to open the store and
  incorrectly reports that an early development build created it.
  - If you have not yet upgraded, start the same release again to finish creating the store before you upgrade.
  - If you have already upgraded and see this error after an interrupted first start, move the database named in the
    error to another folder. Move any `facade.db-wal` and `facade.db-shm` files beside it to the same folder. Then
    start Facade Framework again.

  We reproduced this with versions 0.1.0 and 0.1.1 but have not seen it in normal use.

## Change guide

- For table or column changes, raise the schema version in
  `framework/crates/daemon/src/records/store/`. Leave the version 7 starting tables intact.
  Add a migration that applies to both new and existing stores, update the tables on this page
  in the same commit and test reopening a store from a supported earlier build (STORE-15).
- Screen and state files belong to the kernel's `runtime/agent/`. Run folders belong to
  `runtime/runs/`. Check store, screen and run tests together with takeover, resume, recovery,
  retries and provider behavior.
