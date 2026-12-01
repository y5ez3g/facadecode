# Engineering

## Guide

How a team of agents builds Facade Framework: who does what, the way from a spec to `main`, the rules every agent
keeps, the compatibility rules for published interfaces and stored data, and how the product principles reach the
code. The owner writes a spec and starts a General TL; the General TL starts everyone else and runs the work to the
end.

The code's design is in [architecture](architecture.md) and the other island pages; its words are in the
[glossary](../glossary.md). How tests are organized and run is in [testing](../quality/testing.md). This page is about the work.

### Roles

| Role | How many | Owns | Never does | Agent |
| --- | --- | --- | --- | --- |
| Owner | 1, the person | The spec; product decisions; trying the result; merging, pushing and releasing | — | — |
| General TL | 1 | The root island: the spec's plan, which islands change, the crates' interfaces and the protocols, starting every other agent, integrating the crates into the root branch, deciding interface changes after a freeze, the status file | Write an island's code; merge, push or release without the owner | Claude Code, Opus, max effort |
| Bar raiser TL | 1 | The bar: the [glossary](../glossary.md) and the rules between islands. Reviews every freeze and every interface change, with a veto; checks the docs' words | Write code; decide behavior or design, which are the General TL's | Claude Code, Opus, max effort |
| Review TL | 1 | The whole review once everything is integrated: correctness, simplicity, the product principles. Checks the docs against the code | Change code or docs: sends each finding to the island that wrote it | Claude Code, Opus, max effort |
| QA lead | 1 | The scenario tests and the fake CLI; moving tests to new interfaces; normal-path system tests for the spec's features; the full test runs and the stress test | Change product code; hunt for edge cases | Claude Code, Opus, high effort |
| Island owner | One per island with children | Freezing its children's interfaces and the wiring between them; starting its children; its layer's code; integrating its children; keeping its island working | Change a child's inside | Claude Code, Opus, high effort |
| Engineer | One per island without children | Its island's code, to the frozen interface | Touch a sibling; write new tests | Claude Code, Opus, high effort, or Codex, high effort |

- Every agent starts through Facade Framework, in its own worktree, so the owner can watch it. No in-process subagents.
- The agents that write code and the agents that write tests are different agents.
- One Claude account's limits are shared by all its agents. Thirty Opus agents can use up five hours of quota in under
  one: put engineers on Codex, keep Opus for the TLs, owners and reviews, and keep progress in files, not messages.

### From a spec to main

1. **The owner writes a spec**: what the feature is, why, and how to tell it works. The owner starts a General TL with
   it and the status file's location.
2. **The General TL plans.** It reads this page, [ARCHITECTURE](architecture.md) and the docs of the islands the spec
   touches, and lists what changes in which island. It creates the root branch, `feature/<n>-<name>` from `main`. If
   the crates' interfaces or the protocols change, it writes the root freeze. It starts the bar raiser, the review TL
   and the QA lead.
3. **Freeze from the top down.** Before an island's children start, its owner writes a freeze document
   ([template](../templates/freeze.md)): what each child owns, its interface with exact signatures, what it gets at
   creation, how its siblings' traffic goes through the parent and in what order, and the two lines each island keeps:
   what it keeps and what it never does. The bar raiser reviews every freeze; only "must fix" findings block. The
   owner's own layer may be written while its freeze is in review.
4. **Start the islands.** Each owner starts its children's agents ([briefs](../templates/briefs.md)), each in its own
   worktree: branch `feature/<n>-<island path with dashes>`, in `facadecode.worktrees/<n>-<island path with dashes>`
   beside the repository. Every island branches from the same commit, `<start>`: the General TL's own commit on the
   root branch where it has one, else the commit of `main` the root branch began at. Only the islands that change
   start.
5. **Build.** Each island commits as it likes while it works, then delivers **one commit** with only its own files. It
   builds, and the tests of its island pass, in its worktree. Where another island needs a new interface first, its
   owner delivers that as a small commit ahead of the rest.
6. **Integrate from the bottom up.** A parent puts its children's commits on its own line, then its own commit last:

   ```sh
   git switch --detach <the line to build on>
   git cherry-pick <start>..feature/<n>-<child-1> <start>..feature/<n>-<child-2>
   git cherry-pick <the parent's own commit>
   git branch -f feature/<n>-<parent> HEAD && git switch feature/<n>-<parent>
   ```

   Siblings own different files, so their commits apply cleanly. Only `framework/Cargo.toml`'s members and `Cargo.lock`
   can conflict: keep both members, and let cargo write the lock again. The parent builds, runs its and its children's
   tests, and, from a crate up, the scenario tests; then it reports its head to its own parent. The General TL
   integrates the crates into the root branch the same way, in dependency order. The line stays straight: no merge
   commits.
7. **Change an interface after its freeze** only through the chain: the island asks its parent, up to the General TL and
   the bar raiser; once they agree, the General TL tells every island it touches.
8. **Review, QA and stress**, once everything is integrated. The review TL reviews the whole; the QA lead runs every
   test, adds normal-path system tests where a feature has none, and runs the stress test once. Each problem goes back
   to the island that wrote the code. Its fix comes as a `fixup! <title of that island's commit>` on the root branch,
   made from the root branch's head on a branch of its own.
9. **Squash and check.** The General TL puts the fixups on the root branch and squashes them once with
   `git rebase --autosquash <the commit before the first island's>`. Then it runs the workspace tests and
   `scripts/check-each-commit.sh <base> <head>` from `framework/` on macOS or Linux.
10. **The owner tries it.** Build, install in an isolated home, tell the owner where it is, and wait. Problems the owner
    finds go back to the islands that wrote the code, as in step 8. Ask the owner before merging into `main`, pushing
    or releasing.

A small feature that touches a few islands takes the same steps: freeze only what changes, and start only those
islands' agents.

### Rules

#### Product principles

1. **ENG-1** The owner's product principles decide every trade-off: load the skill `product-principles`. In short:
   make the normal path excellent first; add complexity only for a security hole or data lost on the normal path;
   build the simplest version and optimize only after a stress test fails; write no code and no test for a problem
   nobody has seen. Keep the edge cases that have already landed unless the owner says otherwise. The product
   principles themselves are in the [overview](../spec/overview.md#rules).

#### History

2. **ENG-2** The root branch is `main` and the islands' commits after it: one commit per island, in a straight line.
   No merge commits, no work in progress, no `fixup!` left.
3. **ENG-3** Every commit builds, and cargo leaves its `Cargo.lock` as it is: `framework/scripts/check-each-commit.sh`
   checks both. If cargo changes a lockfile after a squash, run `cargo metadata --offline` from the workspace at that
   revision, stage the resulting lockfile and amend that commit.
4. **ENG-4** A commit's title is `<crate or module>: <what it does>`. Its body says what the island owns, how it is
   split, and what behavior changed. Commit messages, code and comments say what the code does: no process words,
   such as island, freeze, spec or step, and no links to planning files.

#### Islands

5. **ENG-5** The rules between islands are in [architecture](architecture.md#rules-between-islands) (ARCH-1 to
   ARCH-8). The bar raiser checks them in every freeze and every delivery with the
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

10. **ENG-10** The docs change with the code. An island owner whose design or interface changes updates its part of
    `docs/framework/islands/<crate>.md`, and the crate's owner commits the doc with the crate's commit. The General TL
    keeps [architecture](architecture.md) and the [specs](../spec/overview.md) current, and the bar raiser maintains
    the [glossary](../glossary.md). Changes to [framework/README](../../../framework/README.md) require prior owner approval
    under the [repository rules](../../../AGENTS.md#readme-approval).
11. **ENG-11** The working files, such as the spec, the freezes, the reviews and the progress files, live in a folder
    of the root worktree that is never committed: `docs/plans/<feature>/`. Once the feature's commits are on the root
    branch, the General TL packs the folder into an archive outside the repository, checks that the archive opens, and
    deletes the folder.
12. **ENG-12** For documentation changes, follow each changed link and anchor from the published location and verify
    the stated interface, effect order or command against its source. Run the
    [extension specification audit](../../extension/audit/report.md#reproducible-checks) when changing the editor
    specification. The audit checks structure and references in that specification. The Facade Framework workflow's
    path filters can skip changes under `docs/framework/`, so record the documentation review on the proposed
    revision.
13. **ENG-13** Follow the [release workflow](../../extension/engineering/architecture.md#43-packaging-and-version-support)
    for prepare, mirror and owner-approved publish. Keep the candidate, native tests and release assets tied to the
    same source tree.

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

29. **ENG-29** Decide small details yourself and write each decision in the status file's "For the owner" section.
30. **ENG-30** Wait for the owner on: product decisions, merging into `main`, pushing, releasing, deleting a remote
    branch, and deleting anything that cannot be recovered.
31. **ENG-31** Run `date` before writing a time. Never estimate one.

#### When agents stop

32. **ENG-32** Facade Framework can restart, and an account can reach its limit. Agents keep no message that arrived
    while they were stopped. Afterwards, the General TL lists the agents, reads each one's screen, and wakes each
    stopped agent with a message that says its task again and points to the files that hold its progress. Every
    important handover is in a file as well as in a message.

### Why it works this way

- **One commit per island, integrated bottom up.** Siblings own different files, so their commits apply cleanly and
  each line builds; a reviewer reads one commit per island.
- **Freezes before code.** Children start only when their interfaces are fixed, so siblings can work in parallel and a
  change of interface goes through the people it touches.
- **Separate writers of code and tests.** A test written by the code's author tends to repeat its assumptions.

### Not done

- No in-process subagents: every agent starts through Facade Framework, where the owner can watch it.
- No merge commits on the root branch, and no merging, pushing or releasing without the owner.

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| ENG-1 | WHEN a trade-off is decided, THE agent MUST apply the owner's product principles. | the `product-principles` skill | none | implemented |
| ENG-2 | THE root branch MUST be `main` plus one commit per island in a straight line, with no merge, work-in-progress or `fixup!` commits. | `git rebase --autosquash` by the General TL | none | implemented |
| ENG-3 | WHEN a branch is delivered, EVERY commit MUST build AND leave `Cargo.lock` unchanged. | `framework/scripts/check-each-commit.sh` | the `each-commit` job ("Framework at each commit") in `.github/workflows/framework-check.yml` | implemented |
| ENG-4 | THE commit title MUST be `<crate or module>: <what it does>`, AND commit messages, code and comments MUST NOT use process words or link planning files. | review | none | implemented |
| ENG-5 | WHEN a freeze or delivery is reviewed, THE bar raiser MUST check the rules between islands with the reference checks. | [Reference checks](#reference-checks) | none | implemented |
| ENG-6 | WHEN platform code appears outside base's platform, the keeper and the relay, THE reviewer MUST accept it only for formatting, as the repair-command text does. | `framework/crates/facade/src/errors.rs` `repair_command` | none | implemented |
| ENG-7 | THE database format, daemon API and keeper API versions MUST stay independent, AND the application MUST own SQLite's `user_version`. | `framework/crates/daemon/src/store/mod.rs` `migrate`; `framework/crates/base/src/protocol/api_v1/` | `framework/crates/base/tests/protocol_files.rs` | implemented |
| ENG-8 | WHEN a change touches a persisted schema, stored encoding, ID, receipt key or published wire field or behavior, THE change MUST have the repository owner's approval through the freeze. | review | none | implemented |
| ENG-9 | WHEN a contract changes, THE reviewer MUST run the wire, storage and custody checks that apply. | [Compatibility checks](#compatibility-checks) | `framework/crates/base/tests/protocol_files.rs`, `guide_examples.rs`; the real-build scenarios below | implemented |
| ENG-10 | WHEN code changes its design or interface, THE same commit MUST update the island's page; README changes MUST have the owner's prior approval. | review | none | implemented |
| ENG-11 | THE working files of a feature MUST live in `docs/plans/<feature>/`, never committed, and be archived outside the repository when the feature lands. | review | none | implemented |
| ENG-12 | WHEN docs change, THE author MUST follow each changed link and anchor and verify the stated interface against its source. | review | none | implemented |
| ENG-13 | WHEN a release is prepared, THE release MUST follow the release workflow, with candidate, tests and assets from one source tree. | `.github/workflows/` release workflows | none | implemented |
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
| ENG-29 | WHILE the owner is away, THE agent SHOULD decide small details and record each in the status file. | process | none | implemented |
| ENG-30 | WHILE the owner is away, THE agent MUST wait for the owner on product decisions, merging into `main`, pushing, releasing and deletions that cannot be recovered. | process | none | implemented |
| ENG-31 | WHEN an agent writes a time, IT MUST run `date` first and MUST NOT estimate one. | process | none | implemented |
| ENG-32 | WHEN agents stop, THE General TL MUST list them, read their screens and wake each with its task and progress files. | process | none | implemented |

### Reference checks

The bar raiser runs these from the worktree's root (ENG-5):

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
  [daemon guide](../../../framework/crates/base/src/protocol/guide.md) and
  [Keeper guide](../../../framework/crates/base/src/protocol/keeper-guide.md), then regenerate together.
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
state. The [editor check](../../extension/engineering/verification.md#52-verify-upgrade-and-compatibility-against-the-previous-build)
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
- [Briefs](../templates/briefs.md): the first message for each role.
- [Status file](../templates/status.md): what the owner reads.

### Change guide

- **A new rule for agents.** Add it to [Rules](#rules) with the next free ENG number, in both halves; never reuse a
  number.
- **A new script or check.** Document it in [testing](../quality/testing.md#scripts) and, if it enforces a rule, name it
  in that rule's Implementation column.
- **A compatibility boundary.** Update the [storage interface](../spec/interfaces/storage.md), the
  [Daemon API](../spec/interfaces/daemon-api.md) or the [Keeper API](../spec/interfaces/keeper-api.md) with the code.

### Pitfalls

- **Quota.** One Claude account's limits are shared by all its agents; thirty Opus agents used five hours of quota in
  under one (see [Roles](#roles)).
- **Disk.** The 36 worktrees of the rewrite into islands took about 26 GB (ENG-15).
- **Messages lost while stopped.** Agents keep no message that arrived while they were stopped (ENG-32).

### Inconsistencies and open questions

- **Process rules without a check.** ENG-1, ENG-2, ENG-4 to ENG-6, ENG-8, ENG-10 to ENG-16, ENG-18 to ENG-20 and
  ENG-22 to ENG-32 are enforced by review or by the agents themselves; no test covers them. Options: add CI checks for
  the mechanical ones (the reference checks of ENG-5, guarded `rm -rf` in scripts), or keep them as review rules.
