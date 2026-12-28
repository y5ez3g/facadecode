# Facade Framework backlog

Work on branches whose changes are not in any release branch, as of 2026-12-02 18:20 PST.

The records in this file were reconstructed from the Git history. See [Files](README.md#1-files).

## Index

| ID | Type | Component | Title | Status |
| --- | --- | --- | --- | --- |
| FW-179 | `test` | Windows | Measure the stages of a CLI start on Windows | Implemented |
| FW-182 | `test` | Messages | Check that new pastes keep the header version 0.0.3 reads | Rejected |
| FW-183 | `bugfix` | Grok Build | Deliver long Grok Build drafts on Windows through its prompt editor | Implemented |
| FW-185 | `feature` | MCP | Tell a CLI how to reopen a relay that lost its binding | Implemented |
| FW-317 | `bugfix` | Codex | Stop answering Codex's model notice from a fixed list | Approved |
| FW-319 | `bugfix` | macOS | Start the keeper when macOS lacks the calls that FW-260 uses | Approved |
| FW-349 | `bugfix` | Machines | Name an older build as the reason a plain removal could not take the key back | Proposed |
| FW-350 | `bugfix` | Windows | Fail instead of waiting where nobody can answer Windows' permission prompt | Proposed |
| FW-351 | `bugfix` | Machines | Remove a machine through an older daemon | Proposed |
| FW-352 | `refactor` | Messages | Read a cut paste marker from the rule instead of a fixed bracket | Proposed |
| FW-353 | `bugfix` | Machines | Keep a removal from deleting a connection saved after it began | Proposed |
| FW-354 | `bugfix` | Terminals | Count a narrow screen's columns in an older Shell's Attach | Proposed |
| FW-355 | `bugfix` | Messages | End the messages behind a paste whose write stalls at their deadlines | Proposed |
| FW-356 | `refactor` | Machines | Keep the daemon's SSH removal with its network code | Proposed |
| FW-359 | `bugfix` | macOS | Stop logging a refused SIGKILL for a CLI that has just ended | Proposed |
| FW-420 | `bugfix` | MCP | Keep the agent list accurate when Guests join | Proposed |
| FW-466 | `bugfix` | Lifecycle | List a new agent even if its creator disconnects during startup | Proposed |
| FW-467 | `bugfix` | Resume | Ignore an earlier CLI's exit when reporting a resumed agent's state | Proposed |

## Records

### FW-179 · Measure the stages of a CLI start on Windows

**Problem.** No measurements showed how long each stage of a CLI start took on Windows.

**Change.** The keeper records QPC timestamps for command and environment preparation, ConPTY,
`CreateProcessW`, job assignment and resume. It tags them with the CLI's PID to match process traces to the
start (KAPI-4). The commit turns on `perf` in the `facade` and relay crates for a signed diagnostic package.
Release timings use a separate shipping package.

**Files.** `crates/keeper/src/windows/`: `console.rs`, `requests.rs`; `crates/facade/Cargo.toml`,
`crates/relay/Cargo.toml`; `docs/framework/quality/performance.md`.

**Verification.** None. No test was added.

**Commits.** `45ff3b750` on branch `feature/221-windows-start`.

### FW-182 · Check that new pastes keep the header version 0.0.3 reads

**Problem.** No test checked that new pastes keep the header version understood by Facade Framework 0.0.3. The spec did
not explain what happens when 0.0.2 opens a Facade home with a newer paste in flight.

**Change.** A test asserts that new pastes use the header version 0.0.3 understands. The storage spec explains the
compatible recovery paths for version 3. It also describes the unconfirmed receipt when 0.0.2 opens a Facade home with a
version 3 paste still in flight (MSG-11, MSG-41).
[FW-188](0.0.4.md#fw-188--write-new-message-headers-in-the-002-format-again), on a later branch, writes the 0.0.2 header
for new drafts instead.

**Files.** `crates/daemon/src/store/messages.rs`; `docs/framework/spec/interfaces/storage.md`;
`docs/framework/quality/performance.md`.

**Verification.** CI: `a_new_paste_uses_the_framework_0_0_3_header_version`.

**Commits.** `1d4c0a00f` on branch `feature/214-paste-header-version`.

**History.**

- 2026-12-04 Returned to Proposed: it contradicts
  [FW-188](0.0.4.md#fw-188--write-new-message-headers-in-the-002-format-again), released in 0.0.4, which writes the
  0.0.2 header for new drafts.
- 2026-12-04 Rejected by the TPM under the owner's 2026-12-04 delegation: it contradicts FW-188, released in 0.0.4.

### FW-183 · Deliver long Grok Build drafts on Windows through its prompt editor

**Problem.** On a fully loaded Windows machine, a message over about 500 characters to Grok Build cannot be
typed within the delivery limit and fails. Pull request #127 listed this as a known limit of 0.0.3.

**Cause.** Grok Build on Windows receives keys, not a paste. Facade Framework therefore types each message key
by key ([FW-158](0.0.3.md#fw-158--type-into-grok-build-on-windows-key-by-key)). Its input box can show only
part of a long draft.

**Change.** Facade Framework puts a long draft into Grok Build's prompt editor. It reads the whole draft back
before offering Enter, regardless of how much fits on the screen. Facade Framework serves as the run's private
editor and passes manual editing to the person's own editor command. Input from the person revokes an
automatic edit. An erase requires the complete draft to match (MSG-33, MSG-34, MSG-37, MSG-39).

**Files.** `crates/daemon/src/`: `agent/actor.rs`, `agent/mod.rs`, `agent/typist/editor.rs`, `agent/typist/mod.rs`,
`grok_editor.rs`, `lib.rs`, `operations.rs`, `recovery.rs`, `runs/mod.rs`, `runs/preparation/environment.rs`,
`runs/preparation/folder.rs`, `runs/preparation/mod.rs`; `crates/rules/src/`: `input/grok_editor.rs`, `input/mod.rs`,
`lib.rs`; `crates/facade/src/main.rs`; `crates/daemon/Cargo.toml`, `Cargo.lock`; `docs/framework/spec/messaging.md`.

**Verification.** CI: `grok_editor_submits_only_after_the_complete_draft_reads_back`,
`grok_editor_reads_back_a_tabbed_draft_through_the_terminal_gate`,
`grok_import_and_readback_keep_every_byte_except_its_tab_expansion`,
`grok_a_revoked_editor_cannot_import_or_leave_its_body_on_disk`,
`grok_preserves_the_editors_original_arguments_and_path`, `grok_palette_requires_one_visible_editor_action`.

**Source.** Known limit of 0.0.3.

**Commits.** `5da587e5a` on branch `feature/215-grok-windows-long`.

### FW-185 · Tell a CLI how to reopen a relay that lost its binding

**Problem.** When a CLI's MCP relay reconnects without its native binding, the CLI has no way to recover its
Facade Framework tools.

**Change.** The relay's client receives commands to recover the relay (MCP-6, SEC-25).

**Files.** `crates/daemon/src/`: `relays.rs`, `relays/bindings.rs`; `docs/framework/spec/interfaces/mcp.md`.

**Verification.** CI: the native MCP scenario in `tests/tests/mcp.rs`, with a daemon replacement and a fresh relay from
the same CLI.

**Commits.** `4f7d6e605` on branches `feature/230-native-relay-reconnect-help` and `feature/232-native-relay-recovery`.

### FW-317 · Stop answering Codex's model notice from a fixed list

**Problem.** In an unattended start with YOLO on, Facade Framework gives Codex `-c notice.model_migrations={…}` with
four pairs of model names, so that Codex does not ask whether to move to a newer model. The list was written by hand and
never updated: a later model change is not in it, so the setting stops doing anything once Codex moves on, and it takes
away a question that Codex asks a person who starts it alone.

**Cause.** START-12's table lists the setting among Codex's startup settings for unattended starts.

**Change.** Facade Framework no longer passes the setting; Codex's startup arguments only trust the starting folder
(START-12). When Codex moves to a new model, it asks its own question and the person answers it. The launch notes no
longer describe the setting or name it among the keys set by Facade Framework, and the startup documentation's tables
and scenario stop listing it. Still to do: the settings template's comment on Codex, with approved words, and a check
that Codex's rule reads the question as waiting for the person, with a rule that knows it by the menu's shape and no
model names if it does not.

**Files.** `rules/codex.json`, `crates/rules/src/args.rs`, `crates/rules/src/compose/launch_notes.rs`,
`tests/tests/yolo/launch.rs` and `docs/framework/spec/startup.md`; still to change:
`crates/base/src/texts/settings.jsonc`.

**Verification.** CI: the test of Codex's launches checks that no launch, attended or unattended, in either YOLO mode,
sets any of Codex's notice settings; before the change it found the setting. Not checked yet: no recorded screen and no
test shows Codex's question about switching to a newer model.

**Source.** The night's code review of 0.0.5's commits, 2026-12-06.

**Visible.** Yes: after Codex moves to a new model, an unattended Codex agent may wait once for an answer to its
question. The settings template's text changes once its words are approved (REL-11).

**DRI.** Boot-Opus, Senior Engineer (Claude Opus 5.5).

**Commits.** `3e92e8fe7` on branch `feature/386-codex-model-migrations`.

**History.**

- 2026-12-06 Proposed from the code review: the owner asked the night's code review of 0.0.5 to find shortcuts “such as
  hard-coding a version so that it stops working after an upgrade, or a hard hack around what is plainly a CLI's bug”
  (translated, relayed by the TPM). The review found the list hard-coded, with no approval of these model names.
- 2026-12-06 Approved by the TPM on the owner's words “None of these. If it does not work, fix it properly; and we do
  not handle CLI bugs” (translated, relayed by the TPM): the setting goes, with no trial of a real Codex, and the known
  issue says in general terms that Codex may ask once after a model change.
- 2026-12-06 Partly implemented in `3e92e8fe7`: the setting, the launch notes, the startup documentation and the launch
  test. The settings template's comment waits for approved words, and the question's screen is not checked.
- 2026-12-06 Taken out of 0.0.5 by the owner: “Publish the pre-release. Then put the cut corners into 0.0.6, not into
  0.0.5.” (translated, relayed by the TPM). Approved for 0.0.6. No work starts before the 0.0.5 pre-release; when it is
  done, and with how much quota, is the owner's decision.
- 2026-12-07 The owner renamed 0.0.6 to 0.1.0 (relayed by the TPM): approved for 0.1.0. Its priority is unchanged.

### FW-319 · Start the keeper when macOS lacks the calls that FW-260 uses

**Problem.** FW-260 starts the keeper on macOS as its own responsible process through two private libSystem calls,
`responsibility_spawnattrs_setdisclaim` and `responsibility_get_pid_responsible_for_pid`, so that macOS asks for folder
access for Facade Framework. When either call is missing, preparing the start fails with the start error that says the
keeper could not be verified, so a macOS that drops them would leave Facade Framework unable to start at all.

**Cause.** FW-260 treats a missing call like a keeper that cannot answer for itself, which stops the start.

**Change.** The responsibility module finds both calls together. Where macOS lacks either, the starter, which is the
Shell, a relay or the daemon, starts the keeper as 0.0.4 did, without changing its responsible process and without the
check, and writes one warning line to the keeper's log (START-66). Where both calls exist, the start and the check are
unchanged. Still to do: where both calls exist but macOS does not say which process is responsible for a running keeper,
or names another process, the keeper also starts as in 0.0.4 with the same warning and the start does not fail; and the
warning's words, approved.

**Files.** `crates/base/src/platform/responsibility.rs`, `crates/base/src/platform/service.rs`,
`crates/base/src/log.rs`, `tests/tests/keeper.rs` and `docs/framework/spec/startup.md`.

**Verification.** CI: a debug build acts as if both calls were missing where `FACADE_TEST_GATES` lists
`macos-responsibility-missing`. A scenario test starts Facade Framework that way and checks that the keeper, the daemon,
the CLI and a keeper the daemon starts again answer to the test's responsible process, with one warning for each keeper
start; before the change the start failed. A unit test checks that the interface needs both calls. The full suites and
the Linux and Windows checks have not run on it.

**Source.** The night's code review of 0.0.5's commits, 2026-12-06.

**Visible.** Only when macOS lacks the calls: Facade Framework starts, and the keeper's log says why folder access
follows the program that started it. The warning's words await approval (REL-11).

**DRI.** Resp-Opus, Senior Engineer (Claude Opus 5.5, high effort).

**Commits.** `121d25e68` on branch `feature/385-macos-responsibility-fallback`.

**History.**

- 2026-12-06 Proposed from the code review: the owner asked the night's code review of 0.0.5 to find shortcuts “such as
  hard-coding a version so that it stops working after an upgrade, or a hard hack around what is plainly a CLI's bug”
  (translated, relayed by the TPM). A macOS without the calls would stop Facade Framework from starting.
- 2026-12-06 Approved by the TPM on the owner's words “None of these. If it does not work, fix it properly; and we do
  not handle CLI bugs” (translated, relayed by the TPM): when the calls are missing, the keeper starts as in 0.0.4 with
  a warning, and a test makes the calls missing.
- 2026-12-06 The TPM decided the other two cases: where macOS does not say which process is responsible for a running
  keeper, or names another process, the keeper starts as in 0.0.4 with the same warning, and the start does not fail.
  The warning goes only to the keeper's log.
- 2026-12-06 Partly implemented in `121d25e68`: the fallback for missing calls, its warning and both tests. The other
  two cases and the warning's approved words remain.
- 2026-12-06 Taken out of 0.0.5 by the owner: “Publish the pre-release. Then put the cut corners into 0.0.6, not into
  0.0.5.” (translated, relayed by the TPM). Approved for 0.0.6. No work starts before the 0.0.5 pre-release; when it is
  done, and with how much quota, is the owner's decision.
- 2026-12-07 The owner renamed 0.0.6 to 0.1.0 (relayed by the TPM): approved for 0.1.0. Its priority is unchanged.

### FW-349 · Name an older build as the reason a plain removal could not take the key back

**Problem.** A 0.1.0 plain `machine remove` against a machine on 0.0.5 removes the saved connection, warns that the key could not be
removed because SSH closed before Facade Framework confirmed the result, and exits 1. The warning does not say that the
other machine's build is too old for this request, nor that adding it again upgrades it.

**Source.** The 0.1.0 review (Compatibility), 2026-12-08, read from the code.

**History.**

- 2026-12-08 Proposed; the owner left it out of 0.1.0 (relayed by the TPM).

### FW-350 · Fail instead of waiting where nobody can answer Windows' permission prompt

**Problem.** `machine add --bidirectional` and `machine remove --bidirectional` wait without a time limit for Windows' permission
prompt. In a session where nobody can see it, such as over SSH, the command can wait where 0.0.5 failed at once and
named an Administrator terminal.

**Source.** The 0.1.0 review (Compatibility), 2026-12-08, read from the code.

**History.**

- 2026-12-08 Proposed; the owner left it out of 0.1.0 (relayed by the TPM).

### FW-351 · Remove a machine through an older daemon

**Problem.** A 0.1.0 removal sends fields that a 0.0.5 daemon refuses as unknown, so it fails with `invalid_argument`. No normal path
reaches an older daemon: the Shell and Facade Extension take an older one over first.

**Source.** The 0.1.0 review (Compatibility), 2026-12-08, read from the code.

**History.**

- 2026-12-08 Proposed; the owner left it out of 0.1.0 (relayed by the TPM).

### FW-352 · Read a cut paste marker from the rule instead of a fixed bracket

**Problem.** `after_cut_marker` in `rules/src/input/paste.rs` takes the rest of a marker cut by the input's top edge to be a short
ASCII word and `]`, written in the code and not taken from the rule's placeholder, which can also end in a counter.

**Source.** The 0.1.0 review (Architecture and quality), 2026-12-08, read from the code.

**History.**

- 2026-12-08 Proposed; the TPM left it out of 0.1.0 (relayed by the TPM).

### FW-353 · Keep a removal from deleting a connection saved after it began

**Problem.** While a removal asks the other machine, the same machine can be added again; the removal then deletes the new
connection and, with both sides, its new key. Nobody has met this.

**Source.** The 0.1.0 review (Correctness and security), 2026-12-08, read from the code.

**History.**

- 2026-12-08 Proposed; the TPM left it out of 0.1.0 (relayed by the TPM).

### FW-354 · Count a narrow screen's columns in an older Shell's Attach

**Problem.** A 0.0.5 Shell can use a 0.1.0 daemon (NET-37), but it does not read the snapshot's `narrow_selector`. Its
Attach to a Codex on Windows whose screen draws a U+FE0F emoji or a flag counts them wide, so the rows there can shift.
A 0.1.0 Shell shows them right.

**Source.** The 0.1.0 review's second round (User-facing and compatibility), 2026-12-08, read from the code and not run.

**History.**

- 2026-12-08 Proposed. Not planned: by the owner's rule, it is fixed only when someone reports it (relayed by the TPM).

### FW-355 · End the messages behind a paste whose write stalls at their deadlines

**Problem.** Once a delivery whose write to the CLI's terminal has not finished is reported failed, the typist neither
ends the messages waiting behind it at their deadlines nor wakes for them. By reading the code, their sends still end
them as `timeout`; no test or run covers this case, and nobody has met it.

**Source.** The 0.1.0 review (Correctness and security, then its second round), 2026-12-08, read from the code.

**History.**

- 2026-12-08 Proposed; the TPM left it out of 0.1.0 (relayed by the TPM).

### FW-356 · Keep the daemon's SSH removal with its network code

**Problem.** The daemon controls the order of operations when removing a machine. When `facade` starts the daemon,
it supplies the function that contacts the remote machine over SSH (FW-406). A contributor tracing a single removal
has to read both crates. The SSH code remains in `facade` because `machine add` uses the same code to log in and
exchange requests and replies with the remote machine.

**Change.** Move the code that requests removal over SSH into the daemon's `network` module. Move the shared code
for SSH login and the exchange of requests and replies into the base crate so both `machine add` and the daemon can
use it. The daemon will no longer need a function from `facade` at startup. Behavior stays the same.

**Source.** The 0.1.0 review (Architecture and quality, then its second round), 2026-12-08, read from the code.

**History.**

- 2026-12-08 Proposed; the TPM left it out of 0.1.0 (relayed by the TPM).
- 2026-12-27 Updated Problem and Change to reflect FW-406. The daemon now receives a function at construction in
  place of the `OtherMachine` trait implementation. Only the move of the SSH code remains.

### FW-359 · Stop logging a refused SIGKILL for a CLI that has just ended

**Problem.** On macOS, stopping an agent can leave one warning in the keeper's log, `could not send SIGKILL: Operation not
permitted (os error 1)`, although the CLI has ended and no process is left. Seen twice with Devin, about 13 ms after
SIGHUP, in the millisecond the CLI ended.

**Cause.** The keeper already takes this refusal on macOS as an ended run where the process group has nothing left to
signal. At that instant the group did not yet read as empty.

**Source.** The smoke of the final 0.1.0 build on macOS, 2026-12-08.

**History.**

- 2026-12-08 Proposed. The owner: not fixed in 0.1.0, as it is one more log line (relayed by the TPM).

### FW-420 · Keep the agent list accurate when Guests join

**Problem.** The agent list can show a disconnected Guest or a Guest's old name. This can happen when a client
joins as a Guest on its first MCP tool call. The outcome depends on the timing of the disconnect or rename.

- **Disconnect before registration.** If the daemon looks for the Guest before it records which relay the Guest
  belongs to, it can miss the Guest during cleanup. The Guest then stays on the daemon's list until the daemon
  restarts. A person cannot stop or remove the Guest. Messages to it fail at their deadlines. As long as the Guest
  is listed, the daemon cannot exit for inactivity (LIFE-39).
- **Disconnect after registration.** If the relay disconnects after registration but before the daemon announces
  the Guest, the daemon removes the Guest from its list. Clients watching the list can still show the Guest until
  they reconnect.
- **Rename before the announcement.** If someone renames the Guest after the daemon lists it but before it
  announces the addition, the daemon records the new name. Clients watching the list can show the old name until
  the Guest's record changes again.

**Cause.** In `relays.rs`, `join_relay_guest()` adds the Guest to the agent list, calls `register_join()` to
associate the Guest's ID with the relay process and then announces the addition. Once `next_id().await` returns
the Guest's number, the task runs without another `await`, so a cancellation request cannot interrupt it.

When the connection closes, `serve()` in `server/relay.rs` requests cancellation of the relay's calls without
waiting for them to stop. If the relay disconnects without answering `closing`, `RelayConnection::ended()` looks
up the Guest by relay process to remove it (SEC-26).

- Before registration, the lookup finds no Guest. The join can still finish.
- After registration, the daemon can announce the removal before the addition. In `topics.rs`,
  `watch_agent_records()` skips the removal if the watch has not yet seen the Guest. It then forwards the late
  addition to the client.

The rename problem arises because `join_relay_guest()` announces a copy of the record it made before listing the
Guest. If the client has already received the new name, this update overwrites it with the old name.

**Change.** In `serve()`, `calls.shutdown().await` replaces `calls.abort_all()`. The daemon requests cancellation
and waits for the relay's calls to stop before looking up the Guest. If the relay disconnects without answering
`closing`, the daemon removes any Guest that joined on that connection (SEC-26). It announces the addition before
the removal (DAPI-19).

When a Guest joins, the daemon publishes the Guest's current record, including any name change made during the join.
The method in `daemon/records` that publishes the earlier copy is removed. The rules and all messages stay the same.

**Files.** The paths are those after FW-412.

- `crates/daemon/src/`: `access/server/relay.rs`, `control/guests/` and `records/`
- `tests/tests/`: `guests.rs` and `watches.rs`
- `docs/framework/spec/security.md`: the tests listed for SEC-26

**Verification.** CI: new scenario tests use a test gate to pause the daemon while a Guest joins. Write the tests
first and confirm that each fails for the expected reason before changing the daemon.

- In `tests/tests/guests.rs`, pause the join just before registration in one case and just after it in the other.
  In each case, disconnect the relay before the daemon announces the Guest, then let the join finish. Check that
  the Guest is absent from both the daemon's list and the list displayed by a client watching it.
- In `tests/tests/watches.rs`, rename the Guest after the daemon adds it to the list but before it announces the
  addition. Check that the client still shows the new name after the join finishes.

**Source.** On 2026-12-27, a review of `f8d10281a` during the design of FW-410 through FW-412 identified these
three possible outcomes. No one has observed or reproduced any of them.

**Visible.** Yes. A Guest that disconnects while joining disappears from the agent list. If someone renames a Guest
while it joins, the list shows the new name. No text changes.

**History.**

- 2026-12-27 Proposed. Screen-Mac left the fix out of 0.1.2 because no one has reproduced the problem and the
  disconnect or rename would have to occur within a few milliseconds.

### FW-466 · List a new agent even if its creator disconnects during startup

**Problem.** An agent's CLI can keep running in the project folder even though the agent never appears in the list. A
person cannot see, stop or remove the agent through Facade Framework.

This can happen when an agent calls `start_agent` and its MCP connection closes before the keeper replies. For example,
the calling agent's CLI may exit or reconnect to its MCP server. The keeper can still start the new CLI, but the daemon
never lists the new agent.

The daemon stops the unlisted CLI the next time it connects to a keeper or restarts. The run's private folder and any
MCP entries written to the project for Devin, Grok Build or Kiro remain until the daemon restarts.

The keeper usually replies within a few milliseconds, so a disconnect during that wait is rare. Versions 0.1.0 and 0.1.1
have the same problem. It does not affect starts requested from a terminal, an editor or another machine.

**Cause.** The task that handles the relay's call also starts the agent. When the connection closes, `serve()` in
`access/server/relay.rs` calls `abort_all()`. If `KeeperLink::send_start()` is still waiting for the keeper, the task is
canceled and no one handles the reply. `Runtime::launch()` cleans up the run's files when a start returns an error.
Cancellation skips that cleanup.

**Change.** Give the start its own task, as the daemon already does for requests from a terminal, an editor or another
machine. If the calling agent disconnects, the task continues. The daemon lists the new agent if the start succeeds and
removes the run's files if it fails.

**Files.** The paths are those of 0.1.2.

- `crates/daemon/src/`: `access/server/relay.rs`, `access/mcp/` and `control/start.rs`
- `tests/tests/mcp_runs.rs`

**Verification.** CI: Add two scenario tests. In both, delay the keeper's reply to the daemon's start request.
Disconnect the calling agent's relay, then let the keeper reply.

- If the start succeeds, check that the new agent appears in the list and can be stopped.
- If the start fails, check that the run folder and the project's MCP entry are gone.

Write both tests first and confirm that they fail before changing the daemon.

**Source.** On 2026-12-28, two reviewers of FW-427 found this by reading the code. No one has observed or reproduced
it.

**Visible.** Yes. The new agent appears in the list even if its creator disconnects during startup. No text changes.

**History.**

- 2026-12-28 Proposed. The TPM left the fix out of 0.1.2 because the disconnect must occur within a few milliseconds and
  0.1.1 has the same problem.

### FW-467 · Ignore an earlier CLI's exit when reporting a resumed agent's state

**Problem.** A resumed agent can appear to have ended while its CLI is still running. This can happen after a timeout.

1. A person resumes an agent. After 10 seconds without a reply from the keeper, the daemon reports a timeout. The keeper
   may still start the CLI.
2. The person immediately tries to resume the same agent again.
3. The daemon receives an exit notice for the first CLI while it waits for the keeper to answer the second request.

The daemon attributes that exit to the second run. This is rare because the keeper usually replies within a few
milliseconds and the exit notice must arrive during that wait. Versions 0.1.0 and 0.1.1 have the same problem.

**Cause.** The keeper's exit notice names the agent without identifying which process exited (KAPI-10). While a start is
pending, `RunRegistry::exit()` saves the first exit notice it receives for that agent, even if the notice belongs to an
earlier run. `register()` then copies the exit to the new run.

**Change.** Add one optional field to the keeper's exit notice with the process ID and birth token of the CLI that
exited. The daemon ignores notices for other processes. If a start is pending, the daemon holds the notice until the
keeper replies, then compares the process ID and birth token in the notice with those in the reply.

If an older keeper omits the field, the daemon behaves as it does today. The new field changes the keeper API and
requires the owner's approval (ENG-8).

**Files.** The paths are those of 0.1.2.

- `crates/base/src/protocol/` and `protocol/`: the exit notice
- `crates/keeper/src/`: the code that reports an exit on each platform
- `crates/kernel/src/runtime/runs/keeper_link/`: `client.rs`, `mod.rs` and `registry.rs`
- `docs/framework/spec/interfaces/keeper-api.md`: KAPI-10

**Verification.** CI: Add a unit test in `registry.rs` that reports an earlier process's exit while a start is pending.
Once the new run is registered, check that it is still marked as running. Add a second test for an exit notice without
the new field. Run the compatibility checks with the keepers and daemons from versions 0.1.0 and 0.1.1.

**Source.** On 2026-12-28, a reviewer of FW-427 found this by reading the code. No one has observed or reproduced it.

**Visible.** Yes. The resumed agent no longer appears to have ended when the earlier CLI exits. No text changes.

**History.**

- 2026-12-28 Proposed. The TPM left the fix out of 0.1.2 because this sequence of events is rare and 0.1.1 has the same
  problem.
