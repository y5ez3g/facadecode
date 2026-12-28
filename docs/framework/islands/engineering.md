# Engineering

## Guide

How Facade Framework is built: the rules every agent keeps, the compatibility rules for published interfaces and stored
data, and how the product principles reach the code. Who does what in a release, and the way from a scope to `main`,
are in [releases](../release/README.md); this page holds the engineering rules those steps rely on.

The code's design is in [architecture](architecture.md) and the other island pages; its words are in the
[glossary](../glossary.md). How tests are organized and run is in [testing](../quality/testing.md). This page is about the work.

### Agents

- Every agent starts through Facade Framework, in its own worktree, so the owner can watch it. No in-process subagents.
- The roles, their models and who decides what are in [release roles](../release/roles.md).
- One account's limits are shared by all its agents ([quota](../release/handbooks/tpm.md#quota)).

### Large changes

Most items change one or two islands. An item that changes the interfaces between several islands is still one item with
one DRI. The DRI changes the interfaces and the islands in one to three commits, each of which builds (ENG-3), and
updates the [architecture](architecture.md) with them (ENG-10). The release's Architecture and quality Reviewer checks
the result ([its handbook](../release/handbooks/reviewer-architecture-quality.md)). When the owner splits a large piece
of work into several items, each has its own record and DRI, and the Release Manager integrates them together (REL-14).

### Rules

#### Product principles

1. **ENG-1** The owner's product principles decide every trade-off. Load the skill `product-principles`.
   Make the normal path excellent first. For a problem nobody has seen, add no code, test or mechanism
   (product principles, 2026-11-14). For a problem that has happened on a
   real device, in a stress run or in a failing test, find the root cause. Compare fixes using data on correctness,
   scale and performance. Check for related occurrences of the same problem. Address the full root cause with a
   scalable fix that best serves the long-term architecture and maintenance (owner decisions, 2026-12-02 and
   2026-12-03).
   Add complexity for a rare case only for a security hole or data lost on the normal path. Keep the edge cases
   that have already landed unless the owner says otherwise. See the [overview](../spec/overview.md#rules).

#### History

2. **ENG-2** A branch is its base and then its commits, in a straight line. Each commit holds one logical change and
   stays within one island where it can. No merge commits, no work in progress, no `fixup!` left. A release branch is
   `main`, its version commit and its items' commits ([REL-3](../release/process.md#release-branch)).
3. **ENG-3** Every commit builds, and cargo leaves its `Cargo.lock` as it is: `framework/scripts/check-each-commit.sh`
   checks both. If cargo changes a lockfile after a squash, run `cargo metadata --offline` from the workspace at that
   revision, stage the resulting lockfile and amend that commit.
4. **ENG-4** Use `<island>: <what it does>` for the commit title. Use the full name of the island in
   [`framework/islands.json`](../../../framework/islands.json), such as `kernel` for a crate or `kernel/runtime` for
   an island inside a crate. If a change spans several islands, choose the one with primary responsibility. If it
   affects no island, use the folder name, such as `tests`, `ci` or `docs/framework`. In the body, explain what the
   affected part owns, how it is organized and what behavior changed. Commit messages, code and comments describe
   what the code does. Do not use process terms such as freeze, spec or step. Do not link to planning files. The
   only exception is the `Change: FW-<n>` trailer, which identifies the commit's record in the
   [change register](../changes/README.md) (REL-13).

#### Islands

5. **ENG-5** The rules between islands are in [architecture](architecture.md#rules-between-islands) (ARCH-1 to
   ARCH-8). The Architecture and quality Reviewer checks them at review with the
   [reference checks](#reference-checks).
6. **ENG-6** For the platform check, identify tests separately. The existing Shell platform branch selects the text of
   a [repair command](../../../framework/crates/facade/src/errors.rs) (`repair_command`). Its responsibility ends at formatting.
   Process, terminal and transport behavior follows the
   [island ownership rules](architecture.md#rules-between-islands). Review each new cross-island reference against
   the named owner and approved dependency.

#### Compatibility contracts

[Daemon storage](daemon.md#storage-format-and-migrations),
[Daemon API](../spec/interfaces/daemon-api.md) and [Keeper API](../spec/interfaces/keeper-api.md) define
current compatibility boundaries.

7. **ENG-7** Keep the database format, daemon API and keeper API versions independent. The application owns SQLite's
   `user_version`.
8. **ENG-8** A change to a persisted schema, stored encoding, ID, receipt key, or published wire field or behavior
   needs the owner's approval ([approvals](../release/process.md#what-the-owner-decides)). Put the proposed
   boundary, supported builds, migration or refusal behavior, and verification plan in the item's change record
   before approval. Record actual evidence at review, including the old and new artifact revisions and the isolated
   home. Internal refactoring that preserves the contract follows the ordinary island review.
9. **ENG-9** Check each kind of contract as [Compatibility checks](#compatibility-checks) says: wire, storage and
   custody.

#### Docs and working files

10. **ENG-10** The docs change with the code. The DRI whose change alters an island's design or interface updates its
    part of `docs/framework/islands/<crate>.md`, and the [specs](../spec/overview.md) and
    [architecture](architecture.md) it affects, in the same commit. The Architecture and quality Reviewer checks the
    [glossary](../glossary.md). Changes to the [repository-root README.md](../../../README.md) require prior owner approval
    under the [repository rules](../../../AGENTS.md#readme-approval).
11. **ENG-11** The working files, such as the freezes, the reviews, the tracker and the progress files, live in a
    folder that is never committed: `docs/plans/<feature>/`, or a folder outside the repository. Once the work is on
    the release branch, the Release Manager packs the folder into an archive outside the repository, checks that the
    archive opens, and deletes the folder. The [change register](../changes/README.md) is not a working file: it is
    committed.
12. **ENG-12** For documentation changes, follow each changed link and anchor from the published location and verify
    the stated interface, effect order or command against its source. Run the
    [docs check](../../extension/islands/engineering.md#rules) (DEV-23) when changing the editor
    specification. It checks the rule IDs and links of that specification. The Facade Framework workflow's
    path filters can skip changes under `docs/framework/`, so record the documentation review on the proposed
    revision.
13. **ENG-13** Release through the [release workflow](../../extension/islands/engineering.md#packaging-and-release):
    prepare from the release branch head, then mirror and publish only after the owner accepts the Pre-release and
    merges it ([REL-18 to REL-23](../release/process.md#pre-release)). Keep the Pre-release, native tests and release
    assets tied to the same source tree.

#### Builds and disk

14. **ENG-14** With many islands building at once, build with `CARGO_INCREMENTAL=0` and `CARGO_BUILD_JOBS=2`.
15. **ENG-15** Check the free disk space before a long build. An island's worktree with its build takes hundreds of
    megabytes to gigabytes: the 36 worktrees of framework's rewrite into islands took about 26 GB. Delete each
    worktree once its island is integrated and its agent has ended.

#### Tests

16. **ENG-16** While code is being written, nobody writes new tests or optimizes in advance.
17. **ENG-17** Unit tests change with the code. Normal-path and security tests must pass.
18. **ENG-18** Keep boundary cases for behavior the interface still promises. When the implementation changes, move
    affected cases to the protocol or public entry point that exposes the behavior. Delete a boundary case only when
    the interface drops the behavior it covers.
19. **ENG-19** Scenario tests use only the protocol and the programs.
20. **ENG-20** On Unix, a separate process writes each generated executable fixture and exits before the fixture is
    launched. This keeps executable write descriptors out of the test runner, where a concurrent fork could inherit
    them and leave the executable busy.
21. **ENG-21** Every test run uses an empty `TMPDIR` of its own, and every Facade home a test makes is inside it. No
    test writes to the person's home folder. Run the tests through `framework/scripts/test-all.sh` or its PowerShell
    equivalent. They set `HOME` and `FACADE_HOME` inside a new temporary folder and report writes outside the
    scenarios' own homes. Test fixtures check that an inherited `FACADE_HOME` resolves within the temporary directory
    before creating test files.
22. **ENG-22** A test that fails is run again alone before anyone draws a conclusion.

#### Safety

23. **ENG-23** Tests and trials run in isolated Facade homes. Nobody touches the owner's `~/.facade`, editor windows
    or agents.
24. **ENG-24** Real CLIs run only in isolated state and only after the owner approves the run. In Facade Framework
    release work, the DRI or Reviewer asks the Release Manager, who gets the owner's approval through the TPM.
    Automated tests use the fake CLI. No real Qwen probes.
25. **ENG-25** Nobody kills processes by name. End only the processes your run started: those with your own Facade
    home, as `framework/scripts/leftovers.sh` finds them.
26. **ENG-26** Write every `rm -rf` with guarded variables: `rm -rf "${W:?}/${S:?}"`.
27. **ENG-27** No `git stash`: every worktree shares its stack.
28. **ENG-28** An agent never deletes the worktree it runs in: Facade Framework closes the agent with it. Its parent
    deletes it after the agent ends, once `git cherry` shows the branch's commits are on the parent's line.

#### While the owner is away

29. **ENG-29** Decide small details yourself and write each decision in your progress file, for the TPM to report.
30. **ENG-30** Wait for the owner on: product decisions, every decision [REL-27](../release/process.md#throughout)
    lists, deleting a remote branch, and deleting anything that cannot be recovered.
31. **ENG-31** Run `date` before writing a time. An estimate cites a recorded duration of comparable work, or says that
    none exists ([REL-25](../release/process.md#throughout)).

#### When agents stop

32. **ENG-32** Facade Framework can restart, and an account can reach its limit. Agents keep no message that arrived
    while they were stopped. Afterwards, the TPM or the Release Manager lists the agents, reads each one's screen,
    and wakes each stopped agent with a message that says its task again and points to the files that hold its
    progress. Every important handover is in a file as well as in a message.

### Why it works this way

- **Small commits in a straight line.** Each commit builds and holds one change, so a reviewer reads the release one
  commit at a time and a bad commit can be found and reverted alone.
- **Freezes before code, for large changes.** Children start only when their interfaces are fixed, so siblings can work
  in parallel and a change of interface goes through the people it touches.

### Not done

- No in-process subagents: every agent starts through Facade Framework, where the owner can watch it.
- No merge commits on a release or work branch, and no merging, pushing or releasing without the owner.

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| ENG-1 | WHEN a trade-off is decided, THE agent MUST apply the owner's product principles. WHEN fixing an observed problem, THE agent MUST look for related occurrences and choose a scalable fix for long-term architecture and maintenance using evidence. | the `product-principles` skill | none | implemented |
| ENG-2 | A branch MUST be its base plus its commits in a straight line, one logical change per commit, with no merge, work-in-progress or `fixup!` commits. | `git rebase --autosquash` by the DRI; integration by the Release Manager | none | implemented |
| ENG-3 | WHEN a branch is delivered, EVERY commit MUST build AND leave `Cargo.lock` unchanged. | `framework/scripts/check-each-commit.sh` | the `each-commit` job ("Framework at each commit") in `.github/workflows/framework-check.yml` | implemented |
| ENG-4 | THE commit title MUST use the format `<island>: <what it does>`. THE prefix MUST be the full name of the island with primary responsibility, as listed in `framework/islands.json`, or the folder name if the change affects no island. Except for the `Change:` trailer, commit messages, code and comments MUST NOT use process terms or link to planning files. | review | none | implemented |
| ENG-5 | WHEN a release is reviewed, THE Architecture and quality Reviewer MUST check the rules between islands with the reference checks. | [Reference checks](#reference-checks) | none | implemented |
| ENG-6 | WHEN platform code appears outside base's platform, the keeper and the relay, THE reviewer MUST accept it only for formatting, as the repair-command text does. | `framework/crates/facade/src/errors.rs` `repair_command` | none | implemented |
| ENG-7 | THE database format, daemon API and keeper API versions MUST stay independent, AND the application MUST own SQLite's `user_version`. | `framework/crates/daemon/src/records/store/mod.rs` `migrate`; `framework/crates/base/src/protocol/api_v1/` | `framework/crates/base/tests/protocol_files.rs` | implemented |
| ENG-8 | WHEN a change touches a persisted schema, stored encoding, ID, receipt key or published wire field or behavior, THE change MUST have the owner's approval, recorded in its change record. | review | none | implemented |
| ENG-9 | WHEN a contract changes, THE Compatibility Reviewer MUST run the wire, storage and custody checks that apply. | [Compatibility checks](#compatibility-checks) | `framework/crates/base/tests/protocol_files.rs`, `guide_examples.rs`; the real-build scenarios below | implemented |
| ENG-10 | WHEN code changes its design or interface, THE same commit MUST update the island's page and the specs it affects; changes to the repository-root `README.md` MUST have the owner's prior approval. | review | none | implemented |
| ENG-11 | THE working files MUST NOT be committed AND MUST be archived outside the repository when the work lands; the change register MUST be committed. | review | none | implemented |
| ENG-12 | WHEN docs change, THE author MUST follow each changed link and anchor and verify the stated interface against its source. | review | none | implemented |
| ENG-13 | WHEN a release is prepared, THE release MUST follow the release workflow and REL-18 to REL-23, with the Pre-release, tests and assets from one source tree. | `.github/workflows/` release workflows | none | implemented |
| ENG-14 | WHILE many islands build at once, THE builds SHOULD use `CARGO_INCREMENTAL=0` and `CARGO_BUILD_JOBS=2`. | environment | none | implemented |
| ENG-15 | WHEN an island is integrated and its agent has ended, THE parent MUST delete its worktree; free disk MUST be checked before a long build. | review | none | implemented |
| ENG-16 | WHILE code is being written, THE agents MUST NOT write new tests or optimize in advance. | review | none | implemented |
| ENG-17 | WHEN code changes, ITS unit tests MUST change with it, AND normal-path and security tests MUST pass. | `framework/scripts/test-all.sh` | the workspace suite | implemented |
| ENG-18 | WHEN an implementation changes, THE boundary cases for promised behavior MUST move to the entry point that exposes the behavior, and MAY be deleted only when the interface drops it. | review | none | implemented |
| ENG-19 | THE scenario tests MUST use only the protocol and the programs. | `framework/tests/` | none | implemented |
| ENG-20 | WHERE a test generates an executable on Unix, A separate process MUST write it and exit before it is launched. | `framework/tests/src/` fixtures | none | implemented |
| ENG-21 | EVERY test run MUST use its own empty `TMPDIR` with every Facade home inside it, AND MUST NOT write to the person's home folder. | `framework/scripts/test-all.sh`, `test-all.ps1` | the wrappers' write report | implemented |
| ENG-22 | WHEN a test fails, THE agent MUST run it again alone before drawing a conclusion. | process | none | implemented |
| ENG-23 | THE tests and trials MUST run in isolated Facade homes AND MUST NOT touch the owner's `~/.facade`, editor windows or agents. | `framework/scripts/test-all.sh` | the wrappers' write report | implemented |
| ENG-24 | THE real CLIs MUST run only in isolated state AND only after the owner approves the run. Automated tests MUST use the fake CLI. Real Qwen probes MUST NOT run. | `framework/tests/` `facade-fakecli` | none | implemented |
| ENG-25 | THE agent MUST NOT kill processes by name AND MUST end only the processes its run started. | `framework/scripts/leftovers.sh`, `leftovers.ps1` | none | implemented |
| ENG-26 | EVERY `rm -rf` MUST use guarded variables. | process | none | implemented |
| ENG-27 | THE agents MUST NOT use `git stash`. | process | none | implemented |
| ENG-28 | AN agent MUST NOT delete the worktree it runs in. | process | none | implemented |
| ENG-29 | WHILE the owner is away, THE agent SHOULD decide small details and record each in its progress file. | process | none | implemented |
| ENG-30 | WHILE the owner is away, THE agent MUST wait for the owner on product decisions, the decisions of REL-27 and deletions that cannot be recovered. | process | none | implemented |
| ENG-31 | WHEN an agent writes a time, IT MUST run `date` first, AND an estimate MUST cite a recorded comparable duration. | process | none | implemented |
| ENG-32 | WHEN agents stop, THE TPM or the Release Manager MUST list them, read their screens and wake each with its task and progress files. | process | none | implemented |

### Reference checks

The Architecture and quality Reviewer runs these from the worktree's root (ENG-5):

```sh
# References that leave an island: run for each child's folder or file. Each line must be a shared value,
# a handle the parent gave, or a dependency the parent drew.
git grep -nE 'super::|crate::' -- <child folder or file>
# impl Daemon: only in the daemon's layer.
git grep -nE 'impl.*[ :]Daemon \{' -- framework/crates/daemon/src
# CLI names outside drivers: none outside tests and the texts a model reads.
git grep -niE '"(agy|claude|codex|muse|opencode|pi)"' -- framework/crates ':!framework/crates/drivers' ':!*.md'
# Look for platform-specific implementation outside the platform, Keeper and Relay owners.
git grep -nE 'cfg!?\(.*(target_os|target_family|unix|windows)' -- 'framework/crates/*.rs' ':!framework/crates/base/src/platform' ':!framework/crates/keeper' ':!framework/crates/relay'
```

### Compatibility checks

- **Wire.** Compare the proposed schema and behavior with the frozen released endpoint contract.
  Update the owning [Rust definitions](../../../framework/crates/base/src/protocol/api_v1/mod.rs) or
  [daemon API](../spec/interfaces/daemon-api.md) and
  [keeper API](../spec/interfaces/keeper-api.md), then regenerate together.
  Check normal calls, permissions, errors and replay as well as JSON shapes. A generation match
  verifies parity. Real old/new calls verify interoperability within the published support window.
- **Storage.** Reopen an isolated store written by a supported prior build. Check machine and agent
  IDs, saved launches and routes, sessions, message receipts, and the editor's separate workspace
  membership and Pin files. Keep old inputs independent of the proposed migration. For a format
  change, define the unsupported-version behavior before writes, the atomic migration commit,
  and any supported rollback and restore path.
- **Custody.** For a daemon takeover, verify the same keeper and CLI, restored Attach and a single
  replayed receipt. For a keeper replacement, verify the same daemon and CLI and the original
  watch. Use the [native Keeper replacement scenario](../../../framework/tests/tests/keeper.rs) (`a_dead_keeper_is_replaced_and_the_daemon_keeps_every_terminal`) and
  [takeover scenarios](../../../framework/tests/tests/takeover.rs) (`a_higher_v1_build_keeps_the_process_session_and_receipt_through_takeover`).

The daemon and Keeper use separate formal v1 offers. A hello that omits `api_versions`, including an
older range-form hello, is invalid. A valid offer with no common version gets `protocol_incompatible`.
The [refusal scenario](../../../framework/tests/tests/protocol.rs) (`invalid_offers_and_external_mcp_are_refused_before_admission`) checks that an old hello leaves the
keeper and live CLI alone. The [disjoint takeover scenario](../../../framework/tests/tests/takeover.rs) (`dapi_42_net_38_v1_takeover_refuses_disjoint_daemon_and_keeper_sets_before_installing`)
checks that refusal leaves the installed build and services alone. When there is no compatible live
path, follow the [planned restart](../spec/lifecycle.md) and keep the homes and workspace
state. The [editor check](../../extension/quality/acceptance.md#the-previous-build)
exercises a saved workspace across that boundary.

Run the wire checks from `framework/`.

```sh
cargo test --locked -p facade-base --test protocol_files --test guide_examples
```

The files and examples must match the registries, and the two generated TypeScript copies must
match byte for byte. Set `FACADE_REGENERATE=1` for the `protocol_files` test only to regenerate
approved changes. Then rerun both tests with it unset and compare the changes to the published contract.

The Facade Framework real-build scenarios below are opt-in. Run in an isolated home from `framework/` with the named
absolute artifact path and
`cargo test --locked -p facade-scenarios --test <target> <case> -- --ignored --exact`.
Use the artifacts from the accepted QA handoff, including their native companions. Record their
source revisions, SHA-256 hashes and the version negotiated by each endpoint in the review evidence.
The normal workspace suite skips these cases.

| Case | Artifact input | Expected result |
| --- | --- | --- |
| [`machines_versions` · `two_framework_builds_cold_dial_each_other`](../../../framework/tests/tests/machines_versions.rs) | `FACADE_TEST_FRAMEWORK_PEER` names a separately compiled Facade Framework CLI with its native companions, the same version and commit time, and a distinct build ID. | Each build negotiates v1, cold dials the other over SSH, and forwards input to its agent. |
| [`machines_messages` · `net_47_a_v1_peer_without_notice_support_keeps_the_link`](../../../framework/tests/tests/machines_messages.rs) | `FACADE_TEST_FRAMEWORK_PEER_WITHOUT_NOTICE` names a Facade Framework CLI built with `internal.deliver_notice` omitted from its daemon operation registry. | Observe its refusal of the notice and successful message delivery on the same authenticated link. |
| [`takeover` · `a_higher_v1_build_keeps_the_process_session_and_receipt_through_takeover`](../../../framework/tests/tests/takeover.rs) | `FACADE_TEST_API_V1_NEXT` from a separate compatible build with a higher numeric version. See the [Linux x64 QA replay](../../process/ci.md#native-facade-framework-hot-takeover-qa). | Replace the Daemon while the Keeper, CLI, session and existing receipt survive. Deliver one fresh message to the same CLI. |

### Templates

- Each role's first reading: the [release handbooks](../release/README.md#files).
- The progress tracker: [TPM handbook](../release/handbooks/tpm.md#tracking).

### Change guide

- **A new rule for agents.** Add it to [Rules](#rules) with the next free ENG number, in both halves; never reuse a
  number.
- **A new script or check.** Document it in [testing](../quality/testing.md#scripts) and, if it enforces a rule, name it
  in that rule's Implementation column.
- **A compatibility boundary.** Update the [storage interface](../spec/interfaces/storage.md), the
  [Daemon API](../spec/interfaces/daemon-api.md) or the [Keeper API](../spec/interfaces/keeper-api.md) with the code.

### Pitfalls

- **Quota.** One Claude account's limits are shared by all its agents; thirty Opus agents used five hours of quota in
  under one (see [quota](../release/handbooks/tpm.md#quota)).
- **Disk.** The 36 worktrees of the rewrite into islands took about 26 GB (ENG-15).
- **Messages lost while stopped.** Agents keep no message that arrived while they were stopped (ENG-32).

### Inconsistencies and open questions

- **Process rules without a check.** ENG-1, ENG-2, ENG-4 to ENG-6, ENG-8, ENG-10 to ENG-16, ENG-18 to ENG-20 and
  ENG-22 to ENG-32 are enforced by review or by the agents themselves; no test covers them. Options: add CI checks for
  the mechanical ones (the reference checks of ENG-5, guarded `rm -rf` in scripts), or keep them as review rules.
