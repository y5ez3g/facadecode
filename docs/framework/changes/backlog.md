# Facade Framework backlog

Work on branches whose changes are not in any release branch, as of 2026-12-02 18:20 PST.

The records in this file were reconstructed from the Git history. See [Files](README.md#1-files).

## Index

| ID | Type | Component | Title | Status |
| --- | --- | --- | --- | --- |
| FW-179 | `test` | Windows | Measure the stages of a CLI start on Windows | Implemented |
| FW-181 | `feature` | Shell | Show the supported form of `facade type --enter` in help | Implemented |
| FW-182 | `test` | Messages | Check that new pastes keep the header version 0.0.3 reads | Implemented |
| FW-183 | `bugfix` | Grok Build | Deliver long Grok Build drafts on Windows through its prompt editor | Implemented |
| FW-185 | `feature` | MCP | Tell a CLI how to reopen a relay that lost its binding | Implemented |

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

### FW-181 · Show the supported form of `facade type --enter` in help

**Problem.** The help and specs do not show the single-text form of `facade type --enter`. They also do not
explain which text may contain tabs and line breaks.

**Change.** Shell help shows the single-text form with an example and says which text may contain tabs and
line breaks. The help snapshot and the specs match (TERM-13, TERM-16, SHELL-16).
[FW-186](0.0.4.md#fw-186--remove-the-option-that-presses-enter-after-typed-text), on a later branch, prepares the
removal of this option.

**Files.** `crates/facade/src/help.rs`; `docs/framework/spec/`: `interfaces/shell.md`, `terminals.md`.

**Verification.** CI: `tests/golden/help/type.txt`.

**Commits.** `d5ec2c2a7` on branch `feature/226-c-terminal-resume`.

### FW-182 · Check that new pastes keep the header version 0.0.3 reads

**Problem.** No test checked that new pastes keep the header version understood by Facade Framework 0.0.3. The
spec did not explain what happens when 0.0.2 opens a Facade home with a newer paste in flight.

**Change.** A test asserts that new pastes use the header version 0.0.3 understands. The storage spec explains
the compatible recovery paths for version 3. It also describes the unconfirmed receipt when 0.0.2 opens a
Facade home with a version 3 paste still in flight (MSG-11, MSG-41).
[FW-188](0.0.4.md#fw-188--write-new-message-headers-in-the-002-format-again), on a later branch, writes the 0.0.2
header for new drafts instead.

**Files.** `crates/daemon/src/store/messages.rs`; `docs/framework/spec/interfaces/storage.md`;
`docs/framework/quality/performance.md`.

**Verification.** CI: `a_new_paste_uses_the_framework_0_0_3_header_version`.

**Commits.** `1d4c0a00f` on branch `feature/214-paste-header-version`.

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
