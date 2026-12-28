# Storage

## Guide

Facade Framework keeps its state in files of the Facade home. This document is their contract: the layout of the
home, the SQLite store and its tables, each agent's screen and state files, the private run folders, the logs and
locks, how long each kind of record is kept, and the rules that let a newer build open an older home. The settings
file is in [settings](settings.md); the meaning of records (agents, messages, machines) is in the behavior specs,
mainly [lifecycle](../lifecycle.md), [messaging](../messaging.md) and [network](../network.md). Changing any format
here is a published contract change.

```mermaid
flowchart TD
  H["Facade home"] --> S["facade.json (settings)"]
  H --> F["framework/"]
  F --> DB["facade.db: SQLite, WAL, user_version 10"]
  F --> SC["screens/AGENT/: checkpoints, logs, current, state"]
  F --> RU["runs/AGENT/RANDOM/: private run folder"]
  F --> LO["logs/daemon.log, logs/keeper.log, logs/hook.log"]
  F --> LK["daemon.lock, keeper.lock, startup/, clean-end"]
  F --> BI["bin/: installed builds and launchers"]
```

The daemon owns the store, the screens and the run folders, and writes them only while it holds the home's
service lock. The keeper owns its log and lock. Each home is independent: two homes never share a store.

### Rules

1. **STORE-1** Everything Facade Framework keeps for a home is under that home: `facade.json` at its root and the
   rest in `framework/`. Facade Extension's files are under `extension/` and are not part of this contract.
2. **STORE-2** The store is `framework/facade.db`, SQLite in WAL mode with full synchronization, opened by the
   daemon that holds the home's service lock through one write connection. The Shell may open it read-only to name
   machines while no daemon runs. A shared session hook also reads only the active run's existing rule, PID
   and birth identity through the daemon library; it neither migrates nor writes the database. The daemon's connection uses a 2,000 KiB page-cache target on all three platforms.
3. **STORE-3** The store's format version is SQLite's `user_version`, now 10. It is independent of the daemon and
   keeper API versions.
4. **STORE-4** An older store migrates in one transaction that also writes the new `user_version`. A failed
   migration rolls back and the store does not open.
5. **STORE-5** A store at version 10 or later opens without migration. A row this build cannot read stays as it is,
   and its agent ID stays reserved. Earlier releases read the tables and columns they understand.
6. **STORE-6** A nonempty development store without `saved_connections` is refused before anything is written, and
   its database and WAL are left as they were.
7. **STORE-7** Numbers only go up: an agent number or a message number is never handed out twice in a home, and a
   new store starts above the agent numbers its keeper still holds.
8. **STORE-8** An agent's start writes its record and first message before the agent is published; a message takes
   its number in the transaction that saves it; removing an agent removes its record and inbox together.
9. **STORE-9** Each agent's screen lives in `framework/screens/<agent>/`: numbered checkpoint and log generations,
   `current` naming the published generation, and `state`. A damaged checkpoint falls back to the generation before
   it. A crash inside the last log record drops only that record. The optional `input_box` in `state` is the box
   of the last message delivered, so that a replacement daemon finds it (MSG-33, MSG-41). It is
   `{"left", "above", "below"}`: the text left of the message's symbol in its row, and the rows right above and
   below that row.
10. **STORE-10** A run's private folder is `framework/runs/<agent>/<random>/`: the session file and the run's own
    settings and tool files. An agent has at most one; a resume removes the earlier one first, and a folder
    name is never reused. Once the run has ended, only the session file and the launch notes stay (START-56).
11. **STORE-11** The service logs are `framework/logs/daemon.log` and `framework/logs/keeper.log`. Lines older than 30 days
    are pruned; the daemon's clients can read its last 200 lines.
12. **STORE-12** Messages are kept 30 days from when they were sent. Ended agents are removed with their screens and
    inboxes 30 days after they ended. A request ID's receipt answers for one hour.
13. **STORE-13** Every hour, the daemon removes expired records for ended agents, deletes expired messages, removes
    stale relay bindings and prunes its log, in that order. It also removes expired data at startup.
14. **STORE-14** Files Facade Framework creates in the home are readable by their user alone.
15. **STORE-15** A change to a stored table, encoding, ID or receipt key needs the owner's approval, a migration or
    a defined refusal, and a test that reopens a store written by a supported earlier build.
16. **STORE-16** The daemon keeps no copies of project files. Each driver recognizes the entries its CLI's runs share,
    including entries written by versions 0.1.0 and 0.1.1 (SEC-42). After recovering its runs at startup, the daemon
    checks each listed agent's project folder. If no run of that agent's CLI remains there, the driver removes the
    shared entries (START-39). If cleanup fails, the daemon logs the reason and tries again at the next startup if the
    agent is still listed. Versions 0.1.0 and 0.1.1 recorded their writes in `framework/project-entries/`. At startup,
    the daemon deletes those records without reading them. It keeps all `.original` files because each may be the only
    copy of a project's original file.

### Home layout

| Path in the home | Owner | Holds |
| --- | --- | --- |
| `facade.json` | Base settings | Settings ([settings](settings.md)) |
| `framework/facade.db`, `-wal`, `-shm` | Daemon store | The SQLite store |
| `framework/screens/<agent>/` | Daemon agent screen and state | `<g>.checkpoint` (size, redraw with scrollback, SHA-256), `<g>.log` (output, resize and update-end records), `current`, `state` including `input_box` |
| `framework/runs/<agent>/<random>/` | Daemon runs | Private run folder: session file, launch notes and, until the run ends, its settings and tool files |
| `framework/runs/<agent>/creator-stop` | Keeper | The keeper's receipt for a stop by the agent's creator |
| `framework/plugin-claims/` | Daemon runs | Ownership records of Antigravity project plugins placed by Facade Framework 0.0.1 |
| `framework/project-entries/` | Daemon runs | Records of changes that 0.1.0 and 0.1.1 made to project files. At startup, the daemon deletes all files here except `.original` files (STORE-16) |
| `framework/logs/` | Daemon lifecycle, keeper | `daemon.log`, `keeper.log`, `hook.log` |
| `framework/daemon.lock`, `framework/keeper.lock` | Base service | Each service's lock: its process ID and birth |
| `framework/startup/`, `framework/clean-end` | Base platform | Service start coordination and the clean-end note |
| `framework/bin/` | Installer | Installed builds, the `facade` and `facade-mcp` launchers and, on macOS, `.keeper/facade`, which every keeper starts from (START-66) |

Sockets are outside the home: `/tmp/facade-framework-<uid>/daemon-<key>.sock` and the keeper's beside it, or named
pipes on Windows (DAPI-1). On macOS and Linux, the `ssh-<key>/` folder beside the daemon and keeper sockets holds
the control sockets for shared SSH connections (NET-58).

### Store tables

| Tables | Key | Keeps |
| --- | --- | --- |
| `machine`, `numbers`, `message_numbers` | singletons | This machine's UUID, name and optional native-relay migration cutoff. The next agent and message numbers. |
| `agents`, `agent_removals` | `agent_id` | Managed runs: launch facts and options (`launch_options`, `launch_command`), session and its nullable native `session_name` (DAPI-17), creation tree, YOLO, exit, start receipt, run authentication (birth, credential digest, and `run_auth_version`, always 3); removals marked expired or removed |
| `guests` | `agent_id` | Guests: relay process, when it joined, YOLO read when it joined |
| `native_relay_bindings` | `(scope, relay_pid, relay_birth)` | The original agent ID and CLI process identity of a native MCP relay (SEC-25). The scope includes the boot ID and PID namespace on Linux, where process births are boot-relative. |
| `messages`, `send_routes` | number; `(sender, request_id, target)` | Inbox, delivery, paste and result facts, reply markers; repeat-send routes for the request hour |
| `saved_connections`, `known_machines`, `remembered_routes` | `machine_id` | SSH destination, remote home, normalized arguments and nullable `remote_reader` (`unix_command`, `unix_shell` or `windows_shell`); last name and contact; remembered hops. A null reader uses discovery on the next dial (NET-54). |
| `windows`, `agent_windows`, `legacy_machines`, `integration_files` | logical IDs | Kept from earlier builds. 0.1.0 and 0.1.1 read `agent_windows` with every agent record. `legacy_machines` is filled during old-format migration and has no current reader |

Each route publication writes the observed peers' names, last contact times and remembered paths and deletes
the paths disproved by that publication in one transaction (NET-4, STORE-2). Last contact advances for each
remote peer with a live route in that publication. A retired path's last known machine name and contact stay
in `known_machines`. Restored paths follow the same retirement rule once the daemon receives a complete
authenticated table for the hop in question.

### Retention

| Record | Kept | Removed by |
| --- | --- | --- |
| Message and its delivery facts | 30 days from sending | Hourly sweep and daemon start |
| Ended managed agent: record, screen, inbox | 30 days from its end | Hourly sweep |
| Guest: record and inbox | Until its relay ends | The end of its relay; restore at daemon start |
| Native relay binding | While the original relay process lives | Hourly sweep and daemon start after the process has ended or its scope has changed |
| Start and send receipts by request ID | 1 hour (send routes: plus the longest delivery) | Lookups ignore older ones |
| Run folder: session file and launch notes | While its agent's record exists, until the next resume | Resume, removal, recovery cleanup |
| Run folder: settings and tool files | Until the run ends (START-56) | The run's end; a resume that could not start its CLI; daemon start |
| Log lines | 30 days | Hourly prune by each service |
| `startup/` attempts | Until the next daemon startup at which the folder is no longer needed (LIFE-49) | Daemon start |

### Migrations

| From `user_version` | Adds |
| --- | --- |
| below 3 | Snapshots machine names into `legacy_machines`; normalized SSH arguments and last-seen times with remembered routes; send routes and the private receipt field; Guest `yolo` (from 0 only); message withdrawal and the request index (below 2 only); agent `started_at`, run authentication, `creation_source`, `launch_options` and `agent_removals`; the launch choices of agents without them, from the configured model and effort, with empty original arguments |
| below 4 | `agents.launch_command` |
| below 5 | `messages.command_line_reply`, default false |
| below 6 | `messages.notify_failure`, default false |
| below 7 | `agents.creator_stop`, `messages.paste_header`, `messages.paste_draft` |
| below 8 | 8 adds `saved_connections.remote_reader` and `agents.session_name`, both nullable (NET-54, DAPI-17) |
| below 9 | `native_relay_bindings` and the nullable `machine.legacy_relay_scope` and `machine.legacy_relay_cutoff`. A version 8 home with a surviving keeper run saves the new daemon's process-birth cutoff for old relays (SEC-25). |
| below 10 | `messages.seen`, nullable: what Facade Framework saw of the recipient's input, which a delivery's `seen` gives |

Delivery keeps schema 10, including the `paste_draft` column, and daemon protocol version 1.
A new paste writes `paste_header` 2 and leaves `paste_draft` NULL. Recovery ignores old values,
including 32- and 37-byte digests. For a paste already started on a running recipient, report
an unconfirmed submission without retyping the text or pressing Enter (MSG-41).

If `state.input_box` is missing, as it is on the first upgrade from 0.1.1, no box is stored. The typist can
then use the next message's symbol as a probe (MSG-33). A box that does not read as
`{"left", "above", "below"}` counts as missing, and the other facts stay. Older daemons ignore the field and
can drop it on their next write. This field changes neither the SQLite schema nor the wire format.

The checkpoint redraw turns mode 2004 on then off to preserve a suspension. An earlier checkpoint that only
recorded the final mode cannot restore this history.

A failed delivery now leaves `messages.seen` NULL (MSG-54). The column stays, and a value an earlier daemon wrote is
still read and shown as before.

CLI rule files ship with their reader. The current reader rejects the retired
`input` and `paste.bracketed` fields.

The steps run in this order in one transaction (`migrate`), which then writes `user_version` 10.
A new store creates the first tables and then runs the same steps, so a new store and a migrated
one have the same tables. A store at version 7 keeps its rows, and `agents.session_name` starts
null until the daemon reads the name again.
Facade Framework 0.0.1 through 0.0.3 skip that transaction for a store at or above their own
`user_version`. Their saved-route queries, and their `INSERT` and `UPDATE` statements on `agents`,
name the columns they use, and they read agent rows by column name. Use a backup of the stopped home for
rollback. A native relay binding serves a daemon that understands schema 9. Facade Framework 0.0.4 also
skips the transaction at a higher `user_version`; its statements on `messages` name the columns they use, so it
neither reads nor writes `messages.seen`. When 0.0.4 starts, it rewrites the `state` file of each ended agent without
`stopped_by`, so `facade status` shows those agents as `Ended (stopped)` once 0.0.5 runs again. (NET-54, DAPI-17,
STORE-4, STORE-5, STORE-15, LIFE-15)

### Scenarios

- You upgrade from a build whose store is version 4. One transaction migrates it to 9 and preserves your saved
  machines, sessions and message receipts.
- You upgrade from Facade Framework 0.0.2 (version 7). Your ended agents keep their records; their session names
  stay empty until each is read again, at its resume's capture, a turn end or its end.
- You upgrade a live Facade Framework 0.0.3 home (version 8). A surviving native relay can prove its original
  run once. The next daemon uses the saved binding and verifies the same run again (SEC-25).
- You stop an agent and come back after 31 days. Its record, screen and inbox are gone; its reference reads as
  expired.
- Facade Framework crashes while writing a screen. On restart the agent's screen comes back from the last good
  checkpoint and log.

### Why it works this way

- One SQLite file with a single writer gives atomic multi-table changes (record and inbox, message and number).
- Screens are files, not rows: they are written often and recovered by generation.
- Numbers that only go up keep references such as `a3@devbox` and `m42@devbox` unambiguous for their lifetime.

### Not done

- No general rollback: opening a migrated store with older code is not guaranteed. Keep a copy of the stopped home
  before a format change.
- No sharing of one store between homes or machines.
- No import of the earlier implementation's runtime store: it stays where it was.
- No record in the home of a project shared entry (Devin's and Grok Build's `facade` server in a project file): the
  daemon keeps what the file held in memory, so after a daemon restart a run's end takes out only Facade's entry.

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| STORE-1 | THE daemon and keeper MUST keep a home's state under that home: `facade.json` and `framework/`. | `framework/crates/base/src/platform/paths/mod.rs` `framework_folder`; `framework/crates/base/src/settings.rs` `settings_file` | `framework/tests/tests/configuration.rs` `facade_home_selects_only_its_own_settings_and_agents` | implemented |
| STORE-2 | WHILE the daemon holds the service lock, IT MUST be the only writer of `facade.db`, through one WAL connection with full synchronization. A shared native session hook MAY read the existing active run identity read-only and MUST NOT migrate or write the store. | `framework/crates/daemon/src/records/store/mod.rs` `Store::open` | `framework/tests/tests/keeper.rs` `a_second_daemon_loses_the_home_lock_and_changes_nothing` | implemented |
| STORE-3 | THE store MUST record its format in `user_version`, independent of the API versions. | `framework/crates/daemon/src/records/store/mod.rs` `SCHEMA_VERSION` | `framework/crates/daemon/src/records/store/mod.rs` `records_numbers_and_exits_survive_a_reopen_and_a_number_is_never_handed_out_twice` | implemented |
| STORE-4 | WHEN the store is older than `SCHEMA_VERSION`, THE daemon MUST migrate it and write `user_version` in one transaction; IF the migration fails, THEN THE daemon MUST roll back and not open. | `framework/crates/daemon/src/records/store/mod.rs` `Store::open`, `migrate` | `framework/tests/tests/takeover.rs` `store_4_a_v4_store_keeps_its_routes_sessions_and_receipts_when_reopened`; `framework/tests/tests/resume.rs` `store_4_a_pre_snapshot_store_captures_the_launch_choices_once_and_uses_them_to_resume`; `framework/crates/daemon/src/records/store/mod.rs` `a_version_seven_store_gains_an_empty_session_name_and_matches_a_new_store` | implemented |
| STORE-5 | IF a row cannot be read, THEN THE daemon MUST leave it as it is and keep its agent ID reserved. | `framework/crates/daemon/src/records/store/mod.rs` `Store::open` | `framework/crates/daemon/src/records/store/mod.rs` `a_row_this_build_cannot_read_stays_as_it_is_and_still_names_its_agent`, `a_database_that_cannot_be_read_is_an_error_not_an_empty_store` | implemented |
| STORE-6 | IF a nonempty store lacks `saved_connections`, THEN THE daemon MUST refuse it before WAL setup and leave its files unchanged. | `framework/crates/daemon/src/records/store/mod.rs` `Store::open` | `framework/crates/daemon/src/records/store/mod.rs` `an_old_development_store_is_rejected_without_updating_it` | implemented |
| STORE-7 | THE store MUST NOT hand out an agent or message number twice, and a new store MUST start above the numbers the keeper holds. | `framework/crates/daemon/src/records/store/mod.rs` `Store::open` | `framework/crates/daemon/src/records/store/mod.rs` `a_new_store_numbers_agents_above_the_keeper_s_and_records_none_of_them`, `message_numbers_and_new_names_survive_a_reopen` | implemented |
| STORE-8 | WHEN a message is saved, THE store MUST assign its number in the same transaction; WHEN an agent is removed, THE store MUST remove its inbox with it. | `framework/crates/daemon/src/records/store/messages.rs`; `framework/crates/daemon/src/control/stop.rs` `remove` | `framework/crates/daemon/src/records/store/messages.rs` `a_local_shell_send_and_its_route_and_number_survive_together`, `an_agent_s_inbox_goes_with_its_record_and_what_it_sent_stays`; `framework/crates/daemon/src/records/store/guests.rs` `a_guest_s_record_is_kept_with_its_yolo_and_deleted_with_its_inbox` | implemented |
| STORE-9 | WHEN a published checkpoint is damaged, THE daemon MUST recover from the generation before it; IF a crash cut the last log record, THEN only that record MUST be lost. | `framework/crates/kernel/src/runtime/agent/screen/disk.rs`; `framework/crates/kernel/src/runtime/agent/screen/codec.rs` | `framework/crates/kernel/src/runtime/agent/screen/recovery.rs` `a_damaged_published_checkpoint_falls_back_to_the_generation_before_it`, `a_crash_inside_the_last_record_drops_only_that_record`, `framework/crates/kernel/src/runtime/agent/screen/mod.rs` `a_crash_at_any_step_of_publishing_a_checkpoint_loses_nothing` | implemented |
| STORE-10 | WHEN a run is prepared, THE daemon MUST create a new private folder for it and remove the agent's earlier folders first. | `framework/crates/kernel/src/runtime/runs/preparation/folder.rs`; `framework/crates/kernel/src/runtime/runs/preparation/mod.rs` `Preparation::prepare` | `framework/tests/tests/hooks.rs` `store_10_a_run_s_hooks_record_its_session_and_join_no_guest` | implemented |
| STORE-11 | THE daemon and keeper MUST prune their log lines older than 30 days. | `framework/crates/base/src/platform/log.rs` `KEPT_FOR`; `framework/crates/keeper/src/log.rs` `prune_log_if_due`; `framework/crates/daemon/src/records/lifecycle/mod.rs` | `framework/crates/base/src/platform/log.rs` `old_lines_go_with_the_lines_that_follow_them` | implemented |
| STORE-12 | WHEN a message is more than 30 days old, THE daemon MUST delete it. WHEN more than 30 days have passed since an agent ended, THE daemon MUST delete its record, files and inbox. | `framework/crates/daemon/src/records/time_limits.rs` `KEPT_FOR`; `framework/crates/daemon/src/control/stop.rs` `expire_agents` | `framework/tests/tests/messages_restart.rs` `life_46_store_12_messages_older_than_30_days_go_as_a_daemon_starts` | implemented |
| STORE-13 | WHILE the daemon runs, IT MUST sweep expired records every hour. | `framework/crates/daemon/src/lib.rs` `sweep_every_hour`, `SWEEP_INTERVAL` | `framework/tests/tests/messages_restart.rs` `life_46_store_12_messages_older_than_30_days_go_as_a_daemon_starts` | implemented |
| STORE-14 | WHEN Facade Framework creates a file or folder in the home, IT MUST make it readable by its user alone. | `framework/crates/base/src/platform/files/mod.rs` `private_options`, `create_private_folder_all` | `framework/tests/tests/lifecycle.rs` `a_writable_home_is_used_as_it_is_and_a_lock_keeps_its_inode_when_made_private` | implemented |
| STORE-15 | WHEN a stored format changes, THE change MUST have the owner's approval, a migration or refusal, and a reopen test with a store from a supported earlier build. | process: the compatibility review in [engineering](../../islands/engineering.md) | none | decided |
| STORE-16 | THE daemon MUST NOT keep copies of project files or records of its writes to them. WHEN the daemon has recovered its runs at startup, IT MUST check each listed agent's project folder. IF no run of that agent's CLI remains there, THEN THE daemon MUST have the driver remove the shared entries (START-39). IF the driver cannot remove an entry, THEN THE daemon MUST log the reason and MUST retry at the next startup if the agent is still listed. WHEN the daemon starts, IT MUST keep all `.original` files in `framework/project-entries/` and MUST delete the other files left there by versions 0.1.0 and 0.1.1 without reading them. | `framework/crates/kernel/src/runtime/runs/preparation/projects.rs` `Projects::unused`, `Projects::delete_records`, `framework/crates/kernel/src/runtime/recovery.rs` `KeeperReports::serve` | `framework/crates/kernel/src/runtime/runs/preparation/projects.rs` `store_16_the_records_of_earlier_versions_go_and_their_copies_stay`, `recovery_tells_each_driver_about_the_folders_of_its_cli`, `framework/crates/kernel/src/runtime/runs/preparation/mod.rs` `store_16_a_starting_daemon_takes_out_what_each_cli_shared`, `framework/tests/tests/providers.rs` `store_16_a_failed_cleanup_is_tried_again_as_the_next_daemon_starts`, `store_15_the_next_daemon_cleans_up_what_0_1_1_left_in_a_project`, `store_16_a_file_grok_saved_loses_only_facade_s_table_after_a_crash` | implemented |

### Invariants

- One writer per store, the daemon holding the home's lock.
- A migration is all or nothing.
- No number or run folder name is reused.
- A record and its inbox are written and removed together.

### Change guide

- Tables and migrations: `framework/crates/daemon/src/records/store/`. Raise `SCHEMA_VERSION`, add the step to the migration
  in `Store::open`, and add a fixture test that reopens an earlier store.
- Screen files: `framework/crates/kernel/src/runtime/agent/screen/`. Run folders:
  `framework/crates/kernel/src/runtime/runs/`.
- Run `cargo test -p facade-daemon --lib store` and
  `cargo test -p facade-scenarios --test takeover --test resume --test reliability`.
- Update this file's tables and the migrations table with the change.

### Pitfalls

- A home must be backed up whole while stopped before a format change: the store, its WAL and the screens belong
  together.
- `legacy_machines` is still created and filled during old-format migration though nothing reads it.

### Inconsistencies and open questions

- STORE-12's 30-day removal of ended agents has no test of its own. Options: a store test with an old exit time, or a
  scenario with a fake clock.
- `legacy_machines`, `windows`, `agent_windows` and `integration_files` have no current reader. Nor have the columns
  `run_auth_version`, `creator_stop`, `location_machine_id` and `location_window_id` of `agents`, and `from_window`,
  `request_window_id` and `human_windows` of `messages`. 0.1.0 and 0.1.1 name them in their queries. Options: keep
  them for rollback to older builds, or drop them in a later migration with the owner's approval.
- STORE-15 is a process rule; no check enforces it. Options: a CI check that a change under
  `framework/crates/daemon/src/records/store/` also changes a reopen fixture.
