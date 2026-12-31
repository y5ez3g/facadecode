# Engineering

This page defines the rules every agent follows when it changes, builds or tests Facade Framework. It also describes the
checks that reviewers run by hand.

Read this page before you change code or documents, build, run tests or commit. The
[release process](../release/process.md) describes how a release item reaches `main`. [Architecture](architecture.md)
defines the islands. [Testing](../quality/testing.md) covers tests and scripts.

## Rules

Each group starts with the rules. The notes below add details.

### Product principles

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| ENG-1 | WHEN a trade-off is decided, THE agent MUST apply the owner's product principles. WHEN fixing an observed problem, THE agent MUST look for related occurrences and choose a scalable fix for long-term architecture and maintenance using evidence. | review | none | implemented |

- **ENG-1** The owner's product principles decide every trade-off. Build the simplest version first. Optimize only after
  a stress test fails. Make the normal path excellent first. For a problem nobody has seen, add no code, test or
  mechanism (product principles, 2026-11-14). For a problem that has happened on a real device, in a stress run or in a
  failing test, find the root cause. Compare fixes using data on correctness, scale and performance. Check for related
  occurrences of the same problem. Address the full root cause with a scalable fix that best serves the long-term
  architecture and maintenance (owner decisions, 2026-12-02 and 2026-12-03). Add complexity for a rare case only for a
  security hole or data lost on the normal path. Keep the edge cases that have already landed unless the owner says
  otherwise. See the [overview](../spec/overview.md#rules).

### History

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| ENG-2 | A branch MUST be its base plus its commits in a straight line, one logical change per commit, with no merge, work-in-progress or `fixup!` commits. | `git rebase --autosquash` by the DRI; integration by the Release Manager | none | implemented |
| ENG-3 | EVERY commit on a delivered branch or a release branch MUST build. The build MUST NOT change the committed `Cargo.lock`. | `framework/scripts/check-each-commit.sh` | the `each-commit` job ("Framework at each commit") in `.github/workflows/framework-check.yml` | implemented |
| ENG-4 | THE commit title MUST use the format `<island>: <what it does>`. THE prefix MUST be the full name of the island with primary responsibility, as listed in `framework/islands.json`, or the folder name if the change affects no island. Except for the `Change:` trailer, commit messages, code and comments MUST NOT use process terms or link to planning files. | review | none | implemented |

- **ENG-2** Keep a commit within one island when possible. A release branch starts from `main`. The version commit comes
  first, then each item's commits. A linear history lets reviewers examine and revert individual commits.
- **ENG-3** If cargo changes a lockfile after a squash, run `cargo metadata --offline` from the workspace at that
  revision, stage the resulting lockfile and amend that commit.
- **ENG-4** `kernel` is a crate. `kernel/runtime` is an island within it. Folder names include `tests`, `ci` and
  `docs/framework`. Commit messages, code and comments describe what the code does, without process terms such as
  freeze, spec or step. The commit body explains what the affected part owns, how it is organized and what behavior
  changed. The `Change:` trailer names the commit's record in the [change register](../changes/README.md) (REL-13).

### Islands

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| ENG-5 | WHEN a release is reviewed, THE Architecture and quality Reviewer MUST check the rules between islands with the reference checks. | [Reference checks](#reference-checks) | `ci/check_islands.py`; `framework/crates/drivers/tests/boundary.rs` | implemented |
| ENG-6 | WHEN production code outside base's platform and bootstrap modules, the keeper and the relay branches on the platform, THE reviewer MUST accept it only if the branch itself calls no operating system interface. THE branch MAY call a function that base provides for that platform. | review with the [reference checks](#reference-checks) | none | implemented |

- **ENG-5** The rules between islands are ARCH-1 to ARCH-8 in the [architecture](architecture.md#rules-between-islands).
- **ENG-6** Such a branch can select wording, a file name, a key or a file format. The rule does not cover test code.

### Compatibility contracts

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| ENG-7 | THE database format, daemon API and keeper API versions MUST stay independent, AND the application MUST own SQLite's `user_version`. | `framework/crates/daemon/src/records/store/mod.rs` `migrate`; `framework/crates/base/src/protocol/api_v1/` | `framework/crates/base/tests/protocol_files.rs` | implemented |
| ENG-8 | WHEN a change touches a persisted schema, stored encoding, ID, receipt key or published wire field or behavior, THE change MUST have the owner's approval, recorded in its change record. | review | none | implemented |
| ENG-9 | WHEN a contract changes, THE Compatibility Reviewer MUST run the wire, storage and custody checks that apply. | [Compatibility checks](#compatibility-checks) | `framework/crates/base/tests/protocol_files.rs`, `guide_examples.rs`; the real-build scenarios below | implemented |

[Daemon storage](daemon.md#storage-format-and-migrations), the [Daemon API](../spec/interfaces/daemon-api.md) and the
[Keeper API](../spec/interfaces/keeper-api.md) define the current contracts.

- **ENG-8** [What the owner decides](../release/process.md#what-the-owner-decides) lists the other decisions that need
  approval. Put the proposed boundary, supported builds, migration or refusal behavior, and verification plan in the
  item's change record before approval. Record actual evidence at review, including the old and new artifact revisions
  and the isolated home. Internal refactoring that preserves the contract follows the ordinary island review.

### Docs and working files

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| ENG-10 | WHEN a commit changes an island's design or interface, THE same commit MUST update the island's page and each affected specification. | review | none | implemented |
| ENG-11 | THE working files MUST NOT be committed AND MUST be archived outside the repository when the work lands; the change register MUST be committed. | review | none | implemented |
| ENG-12 | WHEN docs change, THE author MUST follow each changed link and anchor and verify the stated interface against its source. | review | `ci/check_docs.py` checks rule IDs and relative links | implemented |
| ENG-13 | Retired. See REL-18 and REL-23. | | | retired |

- **ENG-10** The DRI whose change alters the design or interface updates the pages, including the
  [architecture](architecture.md). The Architecture and quality Reviewer checks the [glossary](../glossary.md).
- **ENG-11** Working files are, for example, plans, freezes, reviews, the tracker and progress files. They live in
  `docs/plans/<feature>/` or in a folder outside the repository. Once the work is on the release branch, the Release
  Manager packs the folder into an archive outside the repository, checks that the archive opens and deletes the folder.
- **ENG-12** Follow each changed link and anchor from the published page. Check the interfaces, commands and order of
  effects against the source. The docs check skips anchors.

### Builds and disk

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| ENG-14 | WHILE several agents build on one machine, EVERY build MUST set `CARGO_INCREMENTAL=0` and MUST keep `CARGO_BUILD_JOBS` at or below the limit the TPM sets for that machine. | `framework/scripts/test-all.sh`, `test-all.ps1`; environment | none | implemented |
| ENG-15 | WHEN an agent's work is integrated and the agent has ended, THE agent's creator MUST delete that agent's worktree. BEFORE a long build, THE agent MUST check available disk space. | review | none | implemented |

- **ENG-14** `test-all.sh` and `test-all.ps1` both set `CARGO_BUILD_JOBS=2`. This stays within any limit of two or more
  jobs.
- **ENG-15** The work is integrated when `git cherry` shows that the creator's branch includes every change from the
  agent's branch. A worktree and its build can take hundreds of megabytes or several gigabytes.

### Tests

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| ENG-16 | WHILE writing code, THE agent MUST NOT add tests for problems nobody has observed (ENG-1). THE agent MUST NOT optimize until a stress test or measurement shows a need. | review | none | implemented |
| ENG-17 | WHEN code changes, ITS unit tests MUST change with it, AND normal-path and security tests MUST pass. | `framework/scripts/test-all.sh` | the workspace suite | implemented |
| ENG-18 | WHEN an implementation changes, THE boundary cases for promised behavior MUST move to the entry point that exposes the behavior, and MAY be deleted only when the interface drops it. | review | none | implemented |
| ENG-19 | THE scenario tests MUST use only the protocol and the programs, with one exception. A scenario MAY open the store only to check what no client can observe or to set up a state the scenario cannot reach through the protocol and programs alone. | `framework/tests/` | none | implemented |
| ENG-20 | WHERE a test generates an executable on Unix, A separate process MUST write it and exit before it is launched. | `framework/tests/src/system.rs` `write_executable` | none | implemented |
| ENG-21 | EVERY test run MUST use its own empty `TMPDIR` with every Facade home inside it, AND MUST NOT write to the person's home folder. | `framework/scripts/test-all.sh`, `test-all.ps1` | the wrappers' write report | implemented |
| ENG-22 | WHEN a test fails, THE agent MUST run it again alone before drawing a conclusion. | process | none | implemented |

- **ENG-19** Examples include data left by another build, a damaged record, a timestamp that makes a message appear an
  hour old and a trigger that forces SQLite to write uncommitted pages to the WAL.
- **ENG-20** On Unix, a child forked while a test runner is writing an executable can inherit the file descriptor and
  keep the executable busy.
- **ENG-21** The [test scripts](../quality/testing.md#scripts) set up the folders and report what a run leaves behind. A
  test refuses to run if the inherited `FACADE_HOME` is outside its temporary folder
  (`framework/crates/base/src/test_support.rs`).

### Safety

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| ENG-23 | THE tests and trials MUST run in isolated Facade homes AND MUST NOT touch the owner's `~/.facade`, editor windows or agents. | `framework/scripts/test-all.sh` | the wrappers' write report | implemented |
| ENG-24 | THE real CLIs MUST run only in isolated state AND only after the owner approves the run. Automated tests MUST use the fake CLI. Real Qwen probes MUST NOT run. | `framework/tests/` `facade-fakecli` | none | implemented |
| ENG-25 | THE agent MUST NOT kill processes by name AND MUST end only the processes its run started. | `framework/scripts/leftovers.sh`, `leftovers.ps1` | none | implemented |
| ENG-26 | EVERY `rm -rf` MUST use guarded variables. | process | none | implemented |
| ENG-27 | THE agents MUST NOT use `git stash`. | process | none | implemented |
| ENG-28 | AN agent MUST NOT delete the worktree it runs in. | process | none | implemented |

- **ENG-24** In Facade Framework release work, the DRI or Reviewer asks the Release Manager, who gets the owner's
  approval through the TPM.
- **ENG-25** `framework/scripts/leftovers.sh <TMPDIR>` lists processes whose working folder is in the run's `TMPDIR` or
  whose environment points to a home, scratch or portable folder there.
- **ENG-26** In `rm -rf "${W:?}/${S:?}"`, the shell stops before running `rm` if either variable is unset or empty.
- **ENG-27** All worktrees share one stash.
- **ENG-28** An agent whose folder is gone cannot be resumed (LIFE-24).

### While the owner is away

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| ENG-29 | WHILE the owner is away, THE agent MUST decide small details itself and record each decision in its progress file. | process | none | implemented |
| ENG-30 | WHILE the owner is away, THE agent MUST wait for the owner on product decisions, the decisions of REL-27 and deletions that cannot be recovered. | process | none | implemented |
| ENG-31 | WHEN an agent writes a time, IT MUST run `date` first. | process | none | implemented |

- **ENG-29** The TPM reports the decisions to the owner.
- **ENG-30** Deleting a remote branch also waits for the owner.

### When agents stop

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| ENG-32 | WHEN agents stop, THE TPM or the Release Manager MUST list them, read their screens and wake each with its task and progress files. | process | none | implemented |

- **ENG-32** Agents can stop when Facade Framework restarts or an account reaches its limit. An agent keeps no messages
  that arrive while it is stopped. Save every important handover in a file and send it in a message.

## Examples

Paths starting with a crate name are relative to `framework/crates/`. Other paths start at the repository root.

| Rule | Passes | Fails | Ask the owner |
| --- | --- | --- | --- |
| **ENG-1** | `inotify_hint()` in `kernel/src/runtime/agent/startup.rs` explains startup failures caused by the account's `inotify` instance limit. | A retry in `exhausted_inotify_limit()` in `base/src/platform/system/limits/inotify.rs` for an error that no run, report or test has shown. | Removing support for a rare case if a person could notice the change. |
| **ENG-2** | One commit renames a function in `base` and updates its callers in the daemon and the Shell. | One commit changes the keys that `cursor_key()` in `facade/src/attach/mouse.rs` accepts and rewords an error in `facade/src/errors.rs`. | Not needed. |
| **ENG-4** | `kernel/runtime/agent/typist: locate a symbol typed during a redraw` | `typist: step 2 of the input freeze`. The island's name is incomplete, and the rest names a stage of the work. | Not needed. |
| **ENG-6** | `cursor_key()` in `facade/src/attach/mouse.rs` accepts another encoding of the arrow keys on Windows. `inotify_hint()` in `kernel/src/runtime/agent/startup.rs` calls base's `exhausted_inotify_limit()` on Linux. | A call to `libc::killpg()` in `daemon/src/control/stop.rs`. The keeper owns the CLI processes. | Not needed. Put this call in the keeper. |
| **ENG-8** | A new optional field in `AgentListResult` in `base/src/protocol/api_v1/daemon/agents.rs`. Its record quotes the owner's approval. | A new `status` value in `daemon/src/records/store/messages.rs` that released builds cannot read. No record quotes an approval. | Making `scope` required in `MachineRemoveArgs` in `base/src/protocol/api_v1/daemon/machine.rs`. `remove_exactly()` of 0.1.1 leaves it out. |
| **ENG-10** | One commit changes `PING_TIMEOUT` in `keeper/src/supervisor.rs` and updates every page that gives the 15 seconds, including `keeper.md`, KAPI-11 and LIFE-41. | A later commit brings `keeper.md` up to date. | Any change to the repository-root `README.md` (REL-27). |
| **ENG-16** | `devin_on_macos_says_a_line_entered_before_it_drew_it` in `drivers/src/devin/tests/enter.rs` covers a line that Devin accepted but the agent's card did not show. | A test sets a counter to a value the daemon never produces. A developer adds a cache to speed up `agent.list` without measuring it first. | A stress test for a release (REL-29). |
| **ENG-18** | A new parser replaces the one in `facade/src/arguments.rs`. The cases for refused options move to tests of the commands that refuse them. | Those cases are deleted because the new parser has no function for them. | Accepting an option that the command refuses today (REL-11). |
| **ENG-19** | `kept()` in `framework/tests/tests/prompts.rs` reads the stored status of a message that nobody has read yet. | A scenario writes the Error state into the store instead of starting a CLI that fails. | Not needed. |
| **ENG-29** | An agent chooses the name of a test helper and notes it in its progress file. | An agent stops for the night to ask which of two equal helpers to keep. | Starting a real CLI or pushing a branch (ENG-24, ENG-30). |

## Reference checks

`ci/check_islands.py` compares the references between islands with `framework/islands.json` (ARCH-21). The
[testing page](../quality/testing.md#scripts) lists three cases that the script leaves to reviewers.
`framework/crates/drivers/tests/boundary.rs` keeps the names and options of CLIs out of the kernel and the daemon
(ARCH-6). The Architecture and quality Reviewer runs the other checks from the repository root (ENG-5):

```sh
# CLI names in the crates that test does not cover. Only tests, examples and texts may hold one.
git grep -niE "\"($(git ls-tree -d --name-only HEAD:framework/crates/drivers/src | paste -sd '|' -))\"" -- \
  framework/crates/base framework/crates/facade framework/crates/keeper framework/crates/relay framework/crates/screen
# Platform-specific code outside base's platform and bootstrap modules, the keeper and the relay (ENG-6).
git grep -nE 'cfg!?\(.*(target_os|target_family|unix|windows)' -- 'framework/crates/*.rs' \
  ':!framework/crates/base/src/platform' ':!framework/crates/base/src/bootstrap' ':!framework/crates/keeper' \
  ':!framework/crates/relay'
```

## Compatibility checks

The Compatibility Reviewer runs the checks that apply to the changed contract (ENG-9).

- **Wire.** Compare the proposed schema and behavior with the frozen released endpoint contract. Check normal calls,
  permissions, errors and replay as well as JSON shapes. Matching generated files show that the files agree with their
  definitions. To check interoperability within the support window, have the old and new builds call each other
  (DAPI-41). An offer with no common version must leave the installed build, the keeper and its CLIs unchanged
  (`framework/tests/tests/protocol.rs` `invalid_offers_and_external_mcp_are_refused_before_admission`;
  `framework/tests/tests/takeover.rs` `dapi_42_v1_takeover_refuses_disjoint_daemon_and_keeper_sets_before_installing`).
  The [editor check](../../extension/quality/acceptance.md#the-previous-build) covers a window and its workspace.
- **Storage.** Reopen an isolated store written by a supported prior build. Check machine and agent IDs, saved launches
  and routes, sessions, message receipts, and the editor's separate workspace membership and Pin files. Keep old inputs
  independent of the proposed migration. For a format change, define the unsupported-version behavior before writes, the
  atomic migration commit, and any supported rollback and restore path.
- **Custody.** For a daemon takeover, verify the same keeper and CLI, restored Attach and a single replayed receipt.
  After the keeper is replaced, check that the same daemon and CLI processes keep running. Verify that the original
  `attach` watch still receives output and reports the CLI's exit (`framework/tests/tests/keeper.rs`
  `a_dead_keeper_is_replaced_and_the_daemon_keeps_every_terminal`).

For wire changes, run the protocol check in [AGENTS.md](../../../AGENTS.md#facade-framework-in-framework). The files and
examples must match the registries, and the two generated TypeScript copies must match byte for byte. After approval,
regenerate the protocol files as the [base change guide](base.md#change-guide) describes. Compare them with the
published contract.

The normal suite skips the following scenarios because they need another real build. `test-all.sh` clears the variables
they need. Use the artifacts from the accepted QA handoff. Set the variables listed for each scenario. Give the absolute
path to each `facade` executable, with its companion programs in the same folder. From `framework/`, run
`cargo test --locked -p facade-scenarios --test <target> <case> -- --ignored --exact` in an isolated home (ENG-21).
Record each artifact's source revision and SHA-256 hash in the review evidence. Include the version each endpoint
negotiated.

| Target | Case | What it checks | Programs it needs |
| --- | --- | --- | --- |
| `machines_versions` | `two_framework_builds_cold_dial_each_other` | Each build opens a connection to the other and forwards input. | `FACADE_TEST_FRAMEWORK_PEER`: the same version and commit time, compiled separately, with a different build ID |
| `machines_versions` | `msg_13_shell_command_reply_addresses_work_between_old_and_new_daemons` | In each direction, a Shell command that waits for a reply receives it from the other build. | `FACADE_TEST_FRAMEWORK_PEER`: an earlier build, which shows command-line reply addresses as `#c1` |
| `machines_versions` | `released_builds_keep_saved_cold_dials_compatible` | For each pair of builds, the newer build opens a saved connection to the older one. The older build can reuse that connection but cannot open it. The current build and each release can reopen each other's stores. | `FACADE_TEST_RELEASE_010` and `FACADE_TEST_RELEASE_011`: the released 0.1.0 and 0.1.1, on macOS or Linux |
| `machines_versions` | `first_messages_and_notices_between_released_builds_arrive_once` | An agent on one build starts agents on the other, in each direction. Each first message is typed once, or its sender gets one notice. The creator gets one notice each of a wait, an error and an end. | `FACADE_TEST_RELEASE_010` and `FACADE_TEST_RELEASE_011`: the released 0.1.0 and 0.1.1, on macOS or Linux |
| `machines_messages` | `net_47_a_v1_peer_without_notice_support_keeps_the_link` | The older build refuses a notice. The same connection then delivers a regular message. | `FACADE_TEST_FRAMEWORK_PEER_WITHOUT_NOTICE`: an older build that offers `internal.deliver_wait_notice` but lacks `internal.deliver_notice`. It needs debug assertions to enable the `fake` CLI |
| `takeover` | `a_higher_v1_build_keeps_the_process_session_and_receipt_through_takeover` | The keeper, the CLI process, its session and a saved receipt survive the takeover. A new message then arrives. | `FACADE_TEST_API_V1_NEXT`: a build that can take over from the current one. `takes_over()` in `framework/crates/base/src/platform/build.rs` checks both builds' versions and commit times. The [Linux x64 QA replay](../../process/ci.md#native-facade-framework-hot-takeover-qa) shows how to make such a build |
| `takeover` | `an_agent_started_by_0_1_1_keeps_its_process_relay_and_session_through_an_upgrade` | The agent keeps its CLI process, terminal and relay. After a stop, it resumes the same session. | `FACADE_TEST_RELEASE_011`: the released 0.1.1, on macOS or Linux |
| `takeover` | `first_messages_kept_by_a_release_are_delivered_or_reported_once_after_an_upgrade` | The current build takes over from each release while first messages are still queued. It types each one once, or its sender gets one notice. | `FACADE_TEST_RELEASE_010` and `FACADE_TEST_RELEASE_011`: the released 0.1.0 and 0.1.1, on macOS or Linux |
| `notices` | `msg_41_a_takeover_from_the_current_writer_needs_no_digest` | A notice pasted by the current build remains in the terminal after the takeover. It remains unsubmitted. The daemon records the failure as `submission_unconfirmed`. | `FACADE_TEST_API_V1_NEXT` |
| `notices` | `msg_41_a_live_takeover_leaves_the_notice_in_the_terminal` | A notice pasted by the earlier build remains in the terminal after the takeover. It remains unsubmitted. The daemon records the failure as `submission_unconfirmed`. | `FACADE_TEST_PASTE_SOURCE`: an earlier build with debug assertions enabled for the `hold-message-enter` test point. It stores a 32-byte digest in `paste_draft`. `FACADE_TEST_PASTE_HEADER`: the earlier build's paste format number (1 or 2). `FACADE_TEST_API_V1_NEXT`: a build that can take over from the earlier build |

## Change guide

- **A new rule for agents.** Add it to its group under [Rules](#rules) with the next free ENG number.
- **A new script or check.** Describe it in [testing](../quality/testing.md#scripts). If it enforces a rule, name it in
  that rule's Implementation or Test cell.
- **A compatibility boundary.** Update the [storage interface](../spec/interfaces/storage.md), the
  [Daemon API](../spec/interfaces/daemon-api.md) or the [Keeper API](../spec/interfaces/keeper-api.md) with the code.
