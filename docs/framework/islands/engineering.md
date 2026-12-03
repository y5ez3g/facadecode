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
- One account's limits are shared by all its agents ([quota](../release/tracking.md#quota)).

### Large changes

Most items change one or two islands, and their DRI builds them alone
([engineer handbook](../release/handbooks/engineer.md)). When an item changes the interfaces between several islands,
its DRI splits it by island and builds it from the top down:

1. **Freeze from the top down.** Before an island's children start, the parent writes a freeze document
   ([template](../templates/freeze.md)): what each child owns, its interface with exact signatures, what it gets at
   creation, how its siblings' traffic goes through the parent and in what order, and the two lines each island keeps:
   what it keeps and what it never does. The Architecture Reviewer reviews every freeze; only blocker findings stop
   the children. The parent's own layer may be written while its freeze is in review.
2. **Start the children.** Each child is an Engineer in its own worktree: branch
   `feature/<n>-<island path with dashes>`, in `facadecode.worktrees/<n>-<island path with dashes>` beside the
   repository. Every child branches from the same commit, `<start>`. Only the islands that change start.
3. **Build.** Each child commits as it likes while it works, then delivers **one commit** with only its own files. It
   builds, and the tests of its island pass, in its worktree. Where another island needs a new interface first, its
   parent delivers that as a small commit ahead of the rest.
4. **Integrate from the bottom up.** A parent puts its children's commits on its own line, then its own commit last:

   ```sh
   git switch --detach <the line to build on>
   git cherry-pick <start>..feature/<n>-<child-1> <start>..feature/<n>-<child-2>
   git cherry-pick <the parent's own commit>
   git branch -f feature/<n>-<parent> HEAD && git switch feature/<n>-<parent>
   ```

   Siblings own different files, so their commits apply cleanly. Only `framework/Cargo.toml`'s members and `Cargo.lock`
   can conflict: keep both members, and let cargo write the lock again. The parent builds, runs its and its children's
   tests, and, from a crate up, the scenario tests. The line stays straight: no merge commits.
5. **Change an interface after its freeze** only through the parent, up to the item's DRI and the Architecture
   Reviewer; once they agree, the DRI tells every island it touches.

The DRI then delivers the item to the RM like any other (REL-13).

### Rules

#### Product principles

1. **ENG-1** The owner's product principles decide every trade-off: load the skill `product-principles`. In short:
   make the normal path excellent first; add complexity only for a security hole or data lost on the normal path;
   build the simplest version and optimize only after a stress test fails; write no code and no test for a problem
   nobody has seen. Keep the edge cases that have already landed unless the owner says otherwise. The product
   principles themselves are in the [overview](../spec/overview.md#rules).

#### History

2. **ENG-2** A branch is its base and then its commits, in a straight line. Each commit holds one logical change and
   stays within one island where it can. No merge commits, no work in progress, no `fixup!` left. A release branch is
   `main`, its version commit and its items' commits ([REL-3](../release/process.md#release-branch)).
3. **ENG-3** Every commit builds, and cargo leaves its `Cargo.lock` as it is: `framework/scripts/check-each-commit.sh`
   checks both. If cargo changes a lockfile after a squash, run `cargo metadata --offline` from the workspace at that
   revision, stage the resulting lockfile and amend that commit.
4. **ENG-4** A commit's title is `<crate or module>: <what it does>`. Its body says what the island owns, how it is
   split, and what behavior changed. Commit messages, code and comments say what the code does: no process words,
   such as island, freeze, spec or step, and no links to planning files. The one exception is the trailer
   `Change: FW-<n>`, which names the commit's record in the [change register](../changes/README.md) (REL-13).

#### Islands

5. **ENG-5** The rules between islands are in [architecture](architecture.md#rules-between-islands) (ARCH-1 to
   ARCH-8). The Architecture Reviewer checks them in every freeze and at review with the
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
   needs the repository owner's approval through the [interface freeze and change procedure](#from-a-spec-to-main).
   Put the proposed boundary, supported builds, migration or refusal behavior, and verification plan in the freeze
   before approval. Record actual evidence at review, including the old and new artifact revisions and the isolated
   home. Internal refactoring that preserves the contract follows the ordinary island review.
9. **ENG-9** Check each kind of contract as [Compatibility checks](#compatibility-checks) says: wire, storage and
   custody.

#### Docs and working files

10. **ENG-10** The docs change with the code. The DRI whose change alters an island's design or interface updates its
    part of `docs/framework/islands/<crate>.md`, and the [specs](../spec/overview.md) and
    [architecture](architecture.md) it affects, in the same commit. The Architecture Reviewer checks the
    [glossary](../glossary.md). Changes to [framework/README](../../../framework/README.md) require prior owner approval
    under the [repository rules](../../../AGENTS.md#readme-approval).
11. **ENG-11** The working files, such as the freezes, the reviews, the tracker and the progress files, live in a
    folder that is never committed: `docs/plans/<feature>/`, or a folder outside the repository. Once the work is on
    the release branch, the RM packs the folder into an archive outside the repository, checks that the archive opens,
    and deletes the folder. The [change register](../changes/README.md) is not a working file: it is committed.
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
24. **ENG-24** Real CLIs run only in isolated state, and only the owner tries them; tests use the fake CLI. No real
    Qwen probes.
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
    while they were stopped. Afterwards, the TPM or the RM lists the agents, reads each one's screen, and wakes each
    stopped agent with a message that says its task again and points to the files that hold its progress. Every
    important handover is in a file as well as in a message.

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
| ENG-1 | WHEN a trade-off is decided, THE agent MUST apply the owner's product principles. | the `product-principles` skill | none | implemented |
| ENG-2 | A branch MUST be its base plus its commits in a straight line, one logical change per commit, with no merge, work-in-progress or `fixup!` commits. | `git rebase --autosquash` by the DRI; integration by the RM | none | implemented |
| ENG-3 | WHEN a branch is delivered, EVERY commit MUST build AND leave `Cargo.lock` unchanged. | `framework/scripts/check-each-commit.sh` | the `each-commit` job ("Framework at each commit") in `.github/workflows/framework-check.yml` | implemented |
| ENG-4 | THE commit title MUST be `<crate or module>: <what it does>`, AND commit messages, code and comments MUST NOT use process words or link planning files, apart from the `Change:` trailer. | review | none | implemented |
| ENG-5 | WHEN a freeze or a release is reviewed, THE Architecture Reviewer MUST check the rules between islands with the reference checks. | [Reference checks](#reference-checks) | none | implemented |
| ENG-6 | WHEN platform code appears outside base's platform, the keeper and the relay, THE reviewer MUST accept it only for formatting, as the repair-command text does. | `framework/crates/facade/src/errors.rs` `repair_command` | none | implemented |
| ENG-7 | THE database format, daemon API and keeper API versions MUST stay independent, AND the application MUST own SQLite's `user_version`. | `framework/crates/daemon/src/store/mod.rs` `migrate`; `framework/crates/base/src/protocol/api_v1/` | `framework/crates/base/tests/protocol_files.rs` | implemented |
| ENG-8 | WHEN a change touches a persisted schema, stored encoding, ID, receipt key or published wire field or behavior, THE change MUST have the repository owner's approval through the freeze. | review | none | implemented |
| ENG-9 | WHEN a contract changes, THE reviewer MUST run the wire, storage and custody checks that apply. | [Compatibility checks](#compatibility-checks) | `framework/crates/base/tests/protocol_files.rs`, `guide_examples.rs`; the real-build scenarios below | implemented |
| ENG-10 | WHEN code changes its design or interface, THE same commit MUST update the island's page and the specs it affects; README changes MUST have the owner's prior approval. | review | none | implemented |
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
| ENG-24 | THE real CLIs MUST run only in isolated state; automated tests MUST use the fake CLI; real Qwen probes MUST NOT run. | `framework/tests/` `facade-fakecli` | none | implemented |
| ENG-25 | THE agent MUST NOT kill processes by name AND MUST end only the processes its run started. | `framework/scripts/leftovers.sh`, `leftovers.ps1` | none | implemented |
| ENG-26 | EVERY `rm -rf` MUST use guarded variables. | process | none | implemented |
| ENG-27 | THE agents MUST NOT use `git stash`. | process | none | implemented |
| ENG-28 | AN agent MUST NOT delete the worktree it runs in. | process | none | implemented |
| ENG-29 | WHILE the owner is away, THE agent SHOULD decide small details and record each in its progress file. | process | none | implemented |
| ENG-30 | WHILE the owner is away, THE agent MUST wait for the owner on product decisions, the decisions of REL-27 and deletions that cannot be recovered. | process | none | implemented |
| ENG-31 | WHEN an agent writes a time, IT MUST run `date` first, AND an estimate MUST cite a recorded comparable duration. | process | none | implemented |
| ENG-32 | WHEN agents stop, THE TPM or the RM MUST list them, read their screens and wake each with its task and progress files. | process | none | implemented |

### Reference checks

The Architecture Reviewer runs these from the worktree's root (ENG-5):

```sh
# References that leave an island: run for each child's folder or file. Each line must be a shared value,
# a handle the parent gave, or a dependency the parent drew.
git grep -nE 'super::|crate::' -- <child folder or file>
# impl Daemon: only in the daemon's layer.
git grep -nE 'impl.*[ :]Daemon \{' -- framework/crates/daemon/src
# CLI names outside rules: none outside tests and the texts a model reads.
git grep -niE '"(agy|claude|codex|muse|opencode|pi)"' -- framework/crates ':!framework/crates/rules' ':!*.md'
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
  [takeover scenarios](../../../framework/tests/tests/upgrade.rs) (`a_higher_v1_build_keeps_the_process_session_and_receipt_through_takeover`).

The daemon and Keeper use separate formal v1 offers. A hello that omits `api_versions`, including an
older range-form hello, is invalid. A valid offer with no common version gets `protocol_incompatible`.
The [refusal scenario](../../../framework/tests/tests/protocol.rs) (`invalid_offers_and_external_mcp_are_refused_before_admission`) checks that an old hello leaves the
keeper and live CLI alone. The [disjoint takeover scenario](../../../framework/tests/tests/upgrade.rs) (`v1_takeover_refuses_disjoint_daemon_and_keeper_sets_before_installing`)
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
| [`machines` · `two_framework_builds_cold_dial_each_other`](../../../framework/tests/tests/machines.rs) | `FACADE_TEST_FRAMEWORK_PEER` names a separately compiled Facade Framework CLI with its native companions, the same version and commit time, and a distinct build ID. | Each build negotiates v1, cold dials the other over SSH, and forwards input to its agent. |
| [`machines` · `a_v1_peer_without_notice_support_keeps_the_link`](../../../framework/tests/tests/machines.rs) | `FACADE_TEST_FRAMEWORK_PEER_WITHOUT_NOTICE` names a Facade Framework CLI built with `internal.deliver_notice` omitted from its daemon operation registry. | Observe its refusal of the notice and successful message delivery on the same authenticated link. |
| [`upgrade` · `a_higher_v1_build_keeps_the_process_session_and_receipt_through_takeover`](../../../framework/tests/tests/upgrade.rs) | `FACADE_TEST_API_V1_NEXT` from a separate compatible build with a higher numeric version. See the [Linux x64 QA replay](../../process/ci.md#native-facade-framework-hot-takeover-qa). | Replace the Daemon while the Keeper, CLI, session and existing receipt survive. Deliver one fresh message to the same CLI. |

### Templates

- [Freeze document](../templates/freeze.md): what a parent writes before its children start.
- Each role's first reading: the [release handbooks](../release/README.md#files).
- The progress tracker: [tracking](../release/tracking.md).

### Change guide

- **A new rule for agents.** Add it to [Rules](#rules) with the next free ENG number, in both halves; never reuse a
  number.
- **A new script or check.** Document it in [testing](../quality/testing.md#scripts) and, if it enforces a rule, name it
  in that rule's Implementation column.
- **A compatibility boundary.** Update the [storage interface](../spec/interfaces/storage.md), the
  [Daemon API](../spec/interfaces/daemon-api.md) or the [Keeper API](../spec/interfaces/keeper-api.md) with the code.

### Pitfalls

- **Quota.** One Claude account's limits are shared by all its agents; thirty Opus agents used five hours of quota in
  under one (see [quota](../release/tracking.md#quota)).
- **Disk.** The 36 worktrees of the rewrite into islands took about 26 GB (ENG-15).
- **Messages lost while stopped.** Agents keep no message that arrived while they were stopped (ENG-32).

### Inconsistencies and open questions

- **Process rules without a check.** ENG-1, ENG-2, ENG-4 to ENG-6, ENG-8, ENG-10 to ENG-16, ENG-18 to ENG-20 and
  ENG-22 to ENG-32 are enforced by review or by the agents themselves; no test covers them. Options: add CI checks for
  the mechanical ones (the reference checks of ENG-5, guarded `rm -rf` in scripts), or keep them as review rules.
