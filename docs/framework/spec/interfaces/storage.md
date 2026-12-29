# Storage

This page describes the files in a Facade home, the tables in the SQLite store, how Facade Framework saves an agent's
screen and how long it keeps each type of record. [Settings](settings.md) covers `facade.json`. The specifications of
[agents](../lifecycle.md), [messages](../messaging.md) and [machines](../network.md) say what the records mean.

Read this page before you change a file, a table, a column or a stored value in the home. ENG-8 and STORE-15 specify the
requirements for these changes.

## Rules

| ID | Rule | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| STORE-1 | THE daemon and keeper MUST keep a home's state under that home: `facade.json` and `framework/`. | `framework/crates/base/src/platform/paths/mod.rs` `framework_folder`; `framework/crates/base/src/settings.rs` `settings_file` | `framework/tests/tests/configuration.rs` `facade_home_selects_only_its_own_settings_and_agents` | implemented |
| STORE-2 | WHILE the daemon holds the service lock, IT MUST be the only writer of `facade.db`, through one WAL connection with full synchronization. A shared native session hook MAY read the existing active run identity read-only and MUST NOT migrate or write the store. | `framework/crates/daemon/src/records/store/mod.rs` `Store::open` | `framework/tests/tests/keeper.rs` `a_second_daemon_loses_the_home_lock_and_changes_nothing` | implemented |
| STORE-3 | THE store MUST record its format in `user_version`, independent of the API versions. | `framework/crates/daemon/src/records/store/mod.rs` `SCHEMA_VERSION` | `framework/crates/daemon/src/records/store/mod.rs` `records_numbers_and_exits_survive_a_reopen_and_a_number_is_never_handed_out_twice` | implemented |
| STORE-4 | WHEN the store's schema version is at least 7 but less than `SCHEMA_VERSION`, THE daemon MUST migrate the store and update `user_version` in a single transaction. IF the migration fails, THEN THE daemon MUST roll back the transaction and MUST NOT open the store. WHEN creating a store, THE daemon MUST create the tables and set `user_version` in a single transaction. | `framework/crates/daemon/src/records/store/mod.rs` `Store::open`, `initialize`, `migrate`, `apply_migrations` | `framework/crates/daemon/src/records/store/mod.rs` `a_migrated_store_keeps_every_row`, `a_version_seven_store_gains_an_empty_session_name_and_matches_a_new_store` | implemented |
| STORE-5 | IF a row cannot be read, THEN THE daemon MUST leave it as it is and keep its agent ID reserved. | `framework/crates/daemon/src/records/store/mod.rs` `Store::open` | `framework/crates/daemon/src/records/store/mod.rs` `a_row_this_build_cannot_read_stays_as_it_is_and_still_names_its_agent`, `a_database_that_cannot_be_read_is_an_error_not_an_empty_store` | implemented |
| STORE-6 | IF a store contains tables and its schema version is below 7, THEN THE daemon MUST refuse it before WAL setup and MUST leave its files unchanged. | `framework/crates/daemon/src/records/store/mod.rs` `Store::open` | `framework/crates/daemon/src/records/store/mod.rs` `a_store_older_than_version_seven_is_rejected_without_changing_its_files` | implemented |
| STORE-7 | THE store MUST NOT hand out an agent or message number twice, and a new store MUST start above the numbers the keeper holds. | `framework/crates/daemon/src/records/store/mod.rs` `Store::open` | `framework/crates/daemon/src/records/store/mod.rs` `a_new_store_numbers_agents_above_the_keeper_s_and_records_none_of_them`, `message_numbers_and_new_names_survive_a_reopen` | implemented |
| STORE-8 | WHEN a message is saved, THE store MUST assign its number in the same transaction; WHEN an agent is removed, THE store MUST remove its inbox with it. | `framework/crates/daemon/src/records/store/messages.rs`; `framework/crates/daemon/src/control/stop.rs` `remove` | `framework/crates/daemon/src/records/store/messages.rs` `a_local_shell_send_and_its_route_and_number_survive_together`, `an_agent_s_inbox_goes_with_its_record_and_what_it_sent_stays`; `framework/crates/daemon/src/records/store/guests.rs` `a_guest_s_record_is_kept_with_its_yolo_and_deleted_with_its_inbox` | implemented |
| STORE-9 | WHEN a published checkpoint is damaged, THE daemon MUST recover from the generation before it; IF a crash cut the last log record, THEN only that record MUST be lost. | `framework/crates/kernel/src/runtime/agent/screen/disk.rs`; `framework/crates/kernel/src/runtime/agent/screen/codec.rs` | `framework/crates/kernel/src/runtime/agent/screen/recovery.rs` `a_damaged_published_checkpoint_falls_back_to_the_generation_before_it`, `a_crash_inside_the_last_record_drops_only_that_record`, `framework/crates/kernel/src/runtime/agent/screen/mod.rs` `a_crash_at_any_step_of_publishing_a_checkpoint_loses_nothing` | implemented |
| STORE-10 | Retired. See SEC-24 and START-56. | | | retired |
| STORE-11 | Retired. See LIFE-45. | | | retired |
| STORE-12 | Retired. See LIFE-20 and LIFE-46. | | | retired |
| STORE-13 | Retired. See LIFE-20, LIFE-45 and LIFE-46. | | | retired |
| STORE-14 | WHEN Facade Framework creates a file or folder in the home, IT MUST make it readable by its user alone. | `framework/crates/base/src/platform/files/mod.rs` `private_options`, `create_private_folder_all` | `framework/tests/tests/lifecycle.rs` `a_writable_home_is_used_as_it_is_and_a_lock_keeps_its_inode_when_made_private` | implemented |
| STORE-15 | WHEN a stored format changes, THE change MUST have the owner's approval, a migration or refusal, and a reopen test with a store from a supported earlier build. | process: the compatibility review in [engineering](../../islands/engineering.md) | none | decided |
| STORE-16 | THE daemon MUST NOT keep copies of project files or records of its writes to them. WHEN the daemon has recovered its runs at startup, IT MUST check each listed agent's project folder. IF no run of that agent's CLI remains there, THEN THE daemon MUST have the driver remove the shared entries (START-39). IF the driver cannot remove an entry, THEN THE daemon MUST log the reason and MUST retry at the next startup if the agent is still listed. WHEN the daemon starts, IT MUST keep all `.original` files in `framework/project-entries/` and MUST delete the other files left there by versions 0.1.0 and 0.1.1 without reading them. | `framework/crates/kernel/src/runtime/runs/preparation/projects.rs` `Projects::unused`, `Projects::delete_records`, `framework/crates/kernel/src/runtime/recovery.rs` `KeeperReports::serve` | `framework/crates/kernel/src/runtime/runs/preparation/projects.rs` `store_16_the_records_of_earlier_versions_go_and_their_copies_stay`, `recovery_tells_each_driver_about_the_folders_of_its_cli`, `framework/crates/kernel/src/runtime/runs/preparation/mod.rs` `store_16_a_starting_daemon_takes_out_what_each_cli_shared`, `framework/tests/tests/providers.rs` `store_16_a_failed_cleanup_is_tried_again_as_the_next_daemon_starts`, `store_15_the_next_daemon_cleans_up_what_0_1_1_left_in_a_project`, `store_16_a_file_grok_saved_loses_only_facade_s_table_after_a_crash` | implemented |

### Details

Facts the rules above do not state:

- **STORE-1** Facade Extension keeps its files in the home's `extension/` folder. Its
  [storage page](../../../extension/spec/interfaces/storage.md) defines them.
- **STORE-2** The page cache target is 2,000 KiB on every platform. While no daemon runs, `facade start --help` reads
  this machine's name from the store. A session hook reads the process ID and birth token for its run (LIFE-48). If a
  hook command from an earlier version omits the CLI's name, the hook reads that name too (START-17). Both the command
  and the hook open the store read-only and continue without any value they cannot read.
- **STORE-4** The daemon opens a store at version 10 or later without a migration.
- **STORE-5** The daemon logs each row it skips. If it cannot read an optional value, it lists the agent without that
  value. If it cannot read the database at all, it does not start.
- **STORE-7** If a start fails after the store assigns an agent number, the store does not reuse that number. In a new
  store, message numbers start at 1. A reference such as `a3@devbox` or `m42@devbox` must never be reassigned to another
  agent or message.
- **STORE-8** Messages sent by a removed agent stay in the recipients' inboxes.
- **STORE-14** The person chooses the mode of the home folder itself. The daemon makes `framework/` and
  `framework/logs/` private even if they already exist.
- **STORE-16** An `.original` file may be the only remaining copy of a project file's original contents.

## Home layout

The owner of a path is the island whose code writes to it (ARCH-3).

| Path in the home | Owner | Holds |
| --- | --- | --- |
| `facade.json` | `base` | The [settings](settings.md) |
| `framework/facade.db`, `-wal`, `-shm` | `daemon/records` | The SQLite store |
| `framework/screens/<agent>/` | `kernel/runtime/agent` | An agent's [screen and state](#screen-and-state-files) |
| `framework/runs/<agent>/<random>/` | `kernel/runtime/runs` | The private folder of an agent's run (SEC-24, START-56) |
| `framework/runs/<agent>/creator-stop` | `keeper` | The process ID and birth token of the CLI process the keeper agreed to stop at the creator's request |
| `framework/project-entries/` | `kernel/runtime/runs` | `.original` files from 0.1.0 and 0.1.1 (STORE-16) |
| `framework/logs/` | `daemon/records`, `keeper`, `facade` | `daemon.log`, `keeper.log` and the hooks' `hook.log` (LIFE-45) |
| `framework/daemon.lock`, `framework/keeper.lock` | `base/bootstrap` | Each service's lock file contains the process ID and birth token of the lock holder. Neither file is ever replaced. |
| `framework/startup/` | `base/bootstrap` | A folder for each attempt to start the services, with its progress and outcome (LIFE-49). `current` names the latest attempt. |
| `framework/clean-end` | `base/bootstrap` | The previous daemon's build ID. The daemon writes it if it stops reading every agent's terminal in time for takeover (NET-39). The next daemon removes the file at startup. |
| `framework/bin/` | `base/bootstrap` | The installed builds, the `facade` and `facade-mcp` launchers and, on macOS, the keeper's program (START-66) |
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
| `messages` | `number` | Messages, delivery status, replies, results and the message numbers reserved for pending start results |
| `send_routes` | `(sender, request_id, target)` | The destination of each send, so a repeated request reaches the same recipient (DAPI-28) |
| `saved_connections` | `machine_id` | SSH destination, arguments, remote home and `remote_reader`. The value of `remote_reader` is `unix_command`, `unix_shell` or `windows_shell`. A null value triggers discovery on the next connection (NET-54). |
| `known_machines` | `machine_id` | Each machine's last known name and time of last contact. When the daemon saves its routes, it updates the time for every machine with a live route. |
| `remembered_routes` | `machine_id` | The path to each machine through other machines (NET-4) |

This release does not read the tables and columns below. Versions 0.1.0 and 0.1.1 can open the same store, so it retains
the tables and columns their queries refer to. Two other tables, `legacy_machines` and `integration_files`, remain even
though neither version uses them.

- Tables: `windows`, `agent_windows`, `legacy_machines` and `integration_files`.
- Columns of `agents`: `creator_stop`, `location_machine_id`, `location_window_id` and `run_auth_version`. The daemon
  still writes 3 to `run_auth_version`.
- Columns of `messages`: `from_window`, `request_window_id`, `human_windows`, `paste_draft` and `paste_header`. The
  daemon still writes 2 to `paste_header` when a paste starts and clears `paste_draft`.
- Columns of `machine`: `legacy_relay_scope` and `legacy_relay_cutoff`.

## Screen and state files

Each agent's screen folder contains numbered generations. Each generation consists of a checkpoint and a log of what
happened after it. TERM-49 and TERM-50 explain how the daemon publishes a generation and recovers a screen.

| File | Holds |
| --- | --- |
| `<n>.checkpoint` | The terminal size, the window title and a redraw that includes scrollback. A SHA-256 checksum covers all three. If the CLI suspended bracketed paste, the redraw turns mode 2004 on and then off. A checkpoint from an earlier version that recorded only the final mode cannot restore the suspension. |
| `<n>.log` | `output`, `resize` and `sync_end` records. If the first line ends with `requires-own-checkpoint`, the log cannot be replayed as a continuation of the previous log. Replay it only after restoring its own checkpoint. |
| `current` | The number of the published generation. The daemon writes the number to `current.next` and renames the file to `current`. |
| `state` | A JSON object with the facts that a replacement daemon needs, such as the state the CLI last reported, the latest submission, who stopped the run and whether its tools became ready. If the daemon cannot read the file, it logs the reason and starts without these facts. |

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

- To change a table or a column, raise `SCHEMA_VERSION` in `framework/crates/daemon/src/records/store/mod.rs` and add
  the step to `apply_migrations`. Leave the version 7 tables that `initialize` creates as they are. Add a test that
  reopens a store created by a supported earlier build (STORE-15).
- The code that manages screen files is in `framework/crates/kernel/src/runtime/agent/screen/`. For the `state` file,
  see `framework/crates/kernel/src/runtime/agent/state.rs`. For run folders, see
  `framework/crates/kernel/src/runtime/runs/preparation/`.
- Update the tables on this page in the same commit.
- Run the `store` unit tests of `facade-daemon`, the `screen` and `runs` unit tests of `facade-kernel`, and the
  scenarios `takeover`, `resume`, `recovery`, `reliability` and `providers`.
