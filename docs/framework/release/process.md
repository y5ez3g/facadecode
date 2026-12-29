# Release process

## Guide

This page defines the rules for each stage of a Facade Framework release. Each rule has an ID, REL-1 onwards, for
handbooks, review findings and status reports to cite. The [README](README.md) shows the flow.
[roles.md](roles.md) defines the roles.

The [engineering rules](../islands/engineering.md#rules) still apply to all work. Every commit builds (ENG-3). Tests
run in isolated Facade homes (ENG-21, ENG-23). The safety rules also apply (ENG-23 to ENG-28).

### Rules

#### Release branch

1. **REL-1** Each Facade Framework version in development has exactly one release branch, `release/framework-<version>`,
   started from `main`. The TPM opens it as soon as the previous version is merged into `main`. Its first commit sets
   the version wherever it is stated: `framework/Cargo.toml`, `framework/Cargo.lock`, `facadeFrameworkVersion` in
   `extension/vscode/package.json`, and the pages that state the version.
2. **REL-2** With the owner's approval, the TPM pushes the release branch. It immediately opens a draft pull request
   into `main` so that CI runs on every push. This is the release pull request.
3. **REL-3** The release branch is a straight line: no merge commits, no work-in-progress commits, no `fixup!` left.
   Every commit builds, and cargo leaves the committed `Cargo.lock` as it is (ENG-3). The version commit of REL-1
   changes `Cargo.lock` on purpose.
4. **REL-4** When `main` moves, the Release Manager rebases the release branch onto the new `main` before code
   freeze. It resolves conflicts in favor of rules and texts the owner approved. It renames rule IDs that `main`
   renamed, then runs the per-commit check and the docs check. It pushes with `--force-with-lease` only after the
   owner approves the push. The Release Manager keeps a local backup branch of the old head until the release is
   published.
5. **REL-5** A DRI works on `feature/<number>-<name>`, started from the release branch head, in its own worktree. The
   branch stays local. It is pushed only to run CI on a platform the DRI cannot run locally, and the remote branch is
   deleted once that run ends.

#### Scope

6. **REL-6** A version's file in the change register, `docs/framework/changes/<version>.md`, defines its scope. Every
   item has a record there before work starts. In addition to the register's required fields, the record gives the
   evidence for the problem: where and when it was seen, or that it was read from the code. It also states whether a
   person can see the change, and names the DRI and the model.
7. **REL-7** The owner's approval of the item list is the scope freeze. After it, an item is added only when the owner
   names it. If the owner rejects an item, mark it Rejected and record the decision and its date. No agent
   proposes that item again for that version.
8. **REL-8** Before code freeze, the version file records the owner's decision on every known issue listed in the
   Facade Framework documents: fix it in this version or leave it unfixed and explain why. Do not schedule it for a
   later version. Listing a problem as a known issue does not count as a decision.
9. **REL-9** Each item has exactly one DRI. A Senior Engineer takes items that change core behavior, have an unknown
   root cause or need real-device verification. An Engineer takes clear, small items such as texts, documents, tests
   and understood defects.

#### Building

10. **REL-10** Work on an item starts only after its record is Approved.
11. **REL-11** Text or behavior that a person sees lands on the release branch only after its exact text or behavior
    is approved: by the owner, or by the TPM where an earlier owner decision settles it
    ([decisions from precedent](handbooks/tpm.md#decisions-from-precedent)). A work branch may use placeholder text
    until then. [What the owner decides](#what-the-owner-decides) lists what needs approval. The record quotes what was
    approved, by whom and the date. Shipping text in an earlier version does not make it approved.
12. **REL-12** When an item can be fixed in more than one way, the DRI compares the options with measured data. The
    owner chooses when the options differ in behavior, interface, stored data or added complexity. The TPM approves
    a change that only makes something faster, with a measured gain and nothing else changed. It reports the change
    to the owner afterwards.
13. **REL-13** A delivery is one to three commits, rebased onto the current release branch head. Each commit builds and
    ends with a `Change: FW-<n>` trailer naming its record. The delivery report gives the head, the tests run with
    their results, real-device results and measured values with their method and environment. Without that evidence
    the item is not delivered.
14. **REL-14** The Release Manager decides when to integrate, and integrates the deliveries waiting at that time
    together. It rebases them onto the release head one after another. For each, it uses `git range-diff` to check
    that the rebase changed no patch. It then runs the merge gate once on the whole stack: the per-commit check, the
    Python CI tests and the Rust tests. A failing test runs again alone first (ENG-22). If it still fails, the
    Release Manager finds the delivery that broke it with `git bisect`, returns that one to its DRI and integrates
    the rest. It then fast-forwards the release branch and sets each record to Implemented, with its commits. It
    tells every DRI still working the new head.

#### Code freeze and review

15. **REL-15** Code freeze begins when every item in scope is integrated. After it, the release branch takes only fixes
    for verified review findings and for problems the owner finds in the Pre-release.
16. **REL-16** At code freeze, the Release Manager asks the TPM to get one owner approval covering the frozen head
    and the heads with fixes from that review. The Release Manager pushes the frozen head and starts four Reviewers
    on it while the release pull request's checks run. The Reviewers work in parallel across four areas:
    User-facing, Correctness and security, Compatibility, and Architecture and quality
    ([Release Manager handbook](handbooks/release-manager.md#review)). The review is read only. A finding reaches a
    DRI only after it has been verified. The DRI who wrote the code fixes it. The Release Manager pushes the fix
    head under the same approval. The same Reviewers review only the fixes in one round while CI runs on that head.
17. **REL-17** A record becomes Verified when its Verification passes on the release branch head. CI sets the status
    for records verified by CI alone. The owner sets it for records with manual steps. Count only runs of the real
    coding CLI as verification for behavior that goes through that CLI. Use test CLIs for development and automated
    regression tests. The TPM obtains the owner's approval for real CLI runs (ENG-24, REL-27).

#### Pre-release

18. **REL-18** The Release Manager makes the Pre-release after review ends. Every record in scope, meaning every
    record for that version except those marked Rejected, must be Verified. Every check of the release pull
    request must pass on the exact head, and the owner must approve the tag. The Release Manager tags
    `framework/<version>` at the release branch head and runs the release workflow's prepare. Prepare checks the tag's commit against GitHub's
    `release/framework-<version>` branch head before the build and again when preparing the candidate. It builds and
    signs the assets, then attaches them to a GitHub Pre-release.
19. **REL-19** Nothing is mirrored or published before the owner accepts the Pre-release.
20. **REL-20** When the owner rejects a Pre-release, and only on the owner's word, the Release Manager deletes the
    Pre-release and its tag. The fixes go through REL-13 and REL-14, and the fixed head is tagged again under
    REL-18. The version file records each attempt: the commit, the date, the SHA-256 of every asset and the reason
    it was rejected.
21. **REL-21** The Release Manager drafts the release notes from the version's records, as the
    [release notes rules](../../process/release.md) describe; the owner approves them on the Pre-release.

#### Acceptance and publish

22. **REL-22** The owner accepts the Pre-release after trying it.
23. **REL-23** The owner merges the release pull request into `main`. Publish checks that the tagged commit is
    reachable from GitHub's `main` before mirroring as part of publish and before promotion. It promotes the accepted
    Pre-release's assets unchanged. The mirror runs after the owner approves it.
24. **REL-24** After publish, the Release Manager sets every record to Released and writes the release line in the
    version file. It records every item's actual duration in the tracker. It deletes finished work branches and
    worktrees by their literal paths. The TPM then opens the next release branch (REL-1).

#### Throughout

25. **REL-25** An estimate names comparable work and cites its recorded duration. When nothing comparable is
    recorded, say so and give a range. Every finished item records its actual duration
    ([TPM handbook](handbooks/tpm.md#estimates)).
26. **REL-26** Quota is planned with the scope: the version file names the model and effort for each role and item.
    Before starting an agent, check the account's remaining quota. After an account is switched, restart every running
    session of that CLI, since a running session keeps the old login.
27. **REL-27** Only the owner approves the scope and additions to it, texts and behavior a person sees, real-CLI runs
    (ENG-24), pushes, tags and their deletion, the Pre-release's acceptance, merges into `main`, publish and mirror,
    repository settings, and changes to the repository-root `README.md`. Agents ask through the TPM. If an earlier owner
    decision settles a question about text, behavior or an interface, the TPM decides it as the
    [TPM handbook](handbooks/tpm.md#decisions-from-precedent) describes.
28. **REL-28** Committed text names no person's account, local path, machine address, signer or key location. A
    vulnerability that is not yet fixed is kept in a private security advisory, not in the change register, until the
    release that fixes it.

#### Stress tests

29. **REL-29** The owner decides which releases need additional testing, such as a stress test, and sets its
    scope and timing for each release. Give each requested test a record and a DRI. The DRI records the package,
    conditions, results and evidence and sends them to the TPM for the owner. For tests of CLI behavior, use real
    CLIs with the owner's approval (REL-17, REL-27). The TPM records findings for the owner to decide.

### Why it works this way

- **One release branch, opened at once.** A previous release left the version bump until release day. In another case,
  two release lines started from the same tag. That left a release branch 46 commits behind `main`, with conflicts.
- **Scope in the repository.** Agents can read and write the scope without network access. Reviewers can see scope
  changes in the pull request's diff. CI can check each commit's `Change:` trailer against the scope.
- **The owner decides little, and in batches.** Agents write faster than the owner can read. The owner decides the
  scope once and decides on visible texts in one or two batches, instead of making dozens of decisions a day.
- **No candidate tag.** A rejected Pre-release is deleted and tagged again. The record of each attempt's commit and
  asset digests distinguishes builds of the same version.

### Not done

- No candidate tags such as `-rc.1`: the release tool accepts only `framework/<major.minor.patch>`.
- No merge commits on the release branch, and no direct pushes to `main`.
- No work started on an item that has no Approved record.

## Reference

### Rules

| ID | Rule | Implementation | Check | Status |
| --- | --- | --- | --- | --- |
| REL-1 | WHEN a version is merged into `main`, THE TPM MUST open `release/framework-<next>` from `main` with the version set in its first commit. | process | CI fails a release pull request whose branch version differs from `framework/Cargo.toml` | check planned |
| REL-2 | WHEN a release branch is opened, THE TPM MUST open its draft pull request into `main`. | process | none | implemented |
| REL-3 | THE release branch MUST be linear, AND every commit MUST build without cargo changing the committed `Cargo.lock`. | `framework/scripts/check-each-commit.sh` | the `each-commit` job in `.github/workflows/framework-check.yml` | implemented |
| REL-4 | WHEN `main` moves before code freeze, THE Release Manager MUST rebase the release branch onto it AND MUST force-push only with the owner's approval. | process | none | implemented |
| REL-5 | THE DRI MUST work on a local branch from the release head AND MUST delete any remote copy after its CI run. | process | none | implemented |
| REL-6 | EVERY item MUST have a record in `changes/<version>.md` before work starts. | `docs/framework/changes/` | CI fails a commit whose `Change:` trailer names no record | check planned |
| REL-7 | AFTER scope freeze, THE scope MUST change only when the owner names an item. | review | none | implemented |
| REL-8 | BEFORE code freeze, EVERY listed known issue MUST have a recorded owner decision. | review | none | implemented |
| REL-9 | EVERY item MUST have exactly one DRI. | `changes/<version>.md` | none | implemented |
| REL-10 | WORK on an item MUST NOT start before its record is Approved. | `docs/framework/changes/README.md` | CI fails a commit whose record was not Approved before its branch's first commit | check planned |
| REL-11 | WHEN a change touches text or behavior a person sees, THE code MUST NOT land on the release branch before the exact text or behavior is approved by the owner or, from precedent, by the TPM. | [what the owner decides](#what-the-owner-decides) | CI fails a commit that changes a listed user-facing file under a record without an owner approval | check planned |
| REL-12 | WHEN fix options differ in behavior, interface, stored data or complexity, THE owner MUST choose; timing-only gains MAY be approved by the TPM. | process | none | implemented |
| REL-13 | EVERY delivered commit MUST build AND MUST end with a `Change: FW-<n>` trailer, AND the delivery MUST include its evidence. | `framework/scripts/check-each-commit.sh` | CI fails a commit without a known `Change:` trailer | check planned |
| REL-14 | THE Release Manager MUST rebase deliveries one at a time, check each with `git range-diff`, AND run the merge gate on the stack before a fast-forward. | process | none | implemented |
| REL-15 | AFTER code freeze, THE release branch MUST take only verified review fixes and acceptance fixes. | review | none | implemented |
| REL-16 | AFTER code freeze, THE four Reviewers MUST review the frozen head AND findings MUST be verified before they are fixed. | [the Release Manager handbook](handbooks/release-manager.md#review) | none | implemented |
| REL-17 | A record MUST become Verified only when its Verification passes on the release head. Verification of coding CLI behavior MUST use the real CLI with owner approval. | `docs/framework/changes/README.md` | The Framework change register check fails a Ready release pull request with a record in scope that is not Verified. Drafts can collect verification evidence. | implemented |
| REL-18 | THE Pre-release MUST be prepared only from the release branch head, after review ends, every record in scope is Verified, the pull request is green and the owner approved the tag. | `extension/vscode/scripts/release.mjs` | `release.test.mjs` checks prepare against `release/framework-<version>` | implemented |
| REL-19 | BEFORE the owner accepts, THE release MUST NOT be mirrored or published. | `.github/workflows/extension-release.yml` modes | none | implemented |
| REL-20 | WHEN a Pre-release is rejected, IT MUST be deleted and tagged again only on the owner's word, AND every attempt MUST be recorded. | process | none | implemented |
| REL-21 | THE release notes MUST be drafted from the version's records. | [release notes rules](../../process/release.md) | none | implemented |
| REL-22 | THE owner MUST accept the Pre-release before publish. | process | none | implemented |
| REL-23 | Publish MUST run only when the tagged commit is reachable from `main` AND MUST promote the accepted assets unchanged. | `extension/vscode/scripts/release.mjs` | `release.test.mjs` checks publish ancestry and unchanged assets | implemented |
| REL-24 | AFTER publish, THE Release Manager MUST close the records, record durations and remove finished branches and worktrees. | process | none | implemented |
| REL-25 | EVERY estimate MUST cite a recorded comparable duration or say that none exists. | [TPM handbook](handbooks/tpm.md#estimates) | none | implemented |
| REL-26 | THE scope MUST name each role's and item's model and effort, AND sessions MUST be restarted after an account switch. | `changes/<version>.md` | none | implemented |
| REL-27 | THE decisions REL-27 lists MUST be the owner's alone. | process | none | implemented |
| REL-28 | Committed text MUST NOT name accounts, local paths, machine addresses, signers or key locations, AND unfixed vulnerabilities MUST stay private. | review | none | implemented |
| REL-29 | THE owner MUST decide additional testing for each release. WHEN the owner specifies a test, ITS DRI MUST follow that scope and timing and deliver its evidence to the TPM. | [Engineer handbook](handbooks/engineer.md#stress-tests) | none | implemented |

### What the owner decides

- **Scope.** A version's item list, any item added after scope freeze, and every item that will not be done (REL-7).
- **Text a person sees.** Every new or changed word in:
  - Shell help, usage lines, command output, prompts and exit messages;
  - errors, warnings and notices, wherever they appear;
  - the message header and every text Facade Framework types into a CLI;
  - MCP tool names, descriptions, field descriptions, results and errors;
  - agent states, state reasons and every label a list or the editor shows;
  - setting names, defaults and their descriptions;
  - install, upgrade and machine-setup prompts and messages.
- **Behavior a person notices.** A new state or a state shown at a new time, a changed default, a changed timeout or
  wait that a person sees, a new step, a command or option added or removed.
- **Interfaces and stored data.** Published wire fields and behavior, stored formats, IDs and receipts, as ENG-8 already
  requires.
- **Added complexity.** A choice between options that differ by adding a mechanism, such as a queue, cache, retry,
  background task or extra record (REL-12). Use the [product principles](../islands/engineering.md#product-principles)
  to decide whether the problem justifies that mechanism.
- **Real-CLI runs.** The TPM asks the owner to approve the run (ENG-24).
- **Releases and repository.** Pushes, tags and their deletion, acceptance of the Pre-release, merges into `main`,
  publish, mirror, repository settings, and changes to the repository-root `README.md`.

The TPM decides, and reports afterwards: a change that only makes something faster, with a measured gain and no
change to features, interfaces or stored data (REL-12); and a question that an earlier owner decision settles
([decisions from precedent](handbooks/tpm.md#decisions-from-precedent)). The Release Manager decides test-only
changes and when and in what order to integrate (REL-14).

### User-facing files

A change to one of these paths must name a record that quotes an owner approval (REL-11). Text a person sees needs
approval wherever it lives. This list helps catch changes that need approval; it does not define the full set. When
review finds such text in an unlisted file, the Release Manager adds the file here. In a path, `<cli>` matches any
single folder name.

| Path | Holds |
| --- | --- |
| `framework/crates/base/src/texts/` | MCP tool texts and the instructions a CLI reads |
| `framework/crates/base/src/settings.jsonc` | Default settings and comments in a new `facade.json` |
| `framework/crates/drivers/src/<cli>/settings.jsonc` | Each CLI's section in a new `facade.json` |
| `framework/crates/base/src/model/agent.rs` | Agent state names and labels |
| `framework/crates/base/src/platform/paths/mod.rs` | Errors locating the Facade home |
| `framework/crates/base/src/platform/files/mod.rs` | Error if a path is not a folder the current user owns |
| `framework/crates/base/src/bootstrap/install/` | Installation, version, upgrade and launcher errors |
| `framework/crates/base/src/bootstrap/installer/` | Installation, version, upgrade and launcher errors |
| `framework/crates/base/src/bootstrap/start/mod.rs` | Startup stage names and errors for the keeper and daemon |
| `framework/crates/base/src/platform/system/mod.rs` | Errors locating the Windows system folder |
| `framework/crates/facade/src/help.rs` | Shell help |
| `framework/crates/facade/src/arguments.rs` | Shell arguments and usage |
| `framework/crates/facade/src/errors.rs` | Shell errors and repair commands |
| `framework/crates/facade/src/commands.rs` | Shell command output |
| `framework/crates/facade/src/output.rs` | Shell tables, agent addresses and exit information |
| `framework/crates/facade/src/machine/` | Machine setup and removal messages, the notice before Windows asks for administrator permission, and errors when editing SSH keys |
| `framework/crates/facade/src/upgrade.rs` | Upgrade messages |
| `framework/crates/facade/src/daemon_client.rs` | Startup and installation errors |
| `framework/crates/daemon/src/access/mod.rs` | Errors when the daemon refuses a request, including during shutdown |
| `framework/crates/daemon/src/access/calls.rs` | Errors the daemon gives a person, such as a removal's |
| `framework/crates/daemon/src/access/topics.rs` | Subscription and terminal viewer errors |
| `framework/crates/daemon/src/control/start.rs` | Agent startup errors and the launch note for a run without YOLO |
| `framework/crates/daemon/src/control/launch/mod.rs` | CLI, folder and terminal size errors when starting or resuming an agent |
| `framework/crates/daemon/src/network/machines.rs` | Machine errors |
| `framework/crates/daemon/src/network/directory.rs` | Agent lookup errors and errors from calls to other machines |
| `framework/crates/base/src/bootstrap/ssh/authorization.rs` | SSH key edit errors |
| `framework/crates/base/src/bootstrap/ssh/windows.rs` | SSH key edit errors on Windows |
| `framework/crates/daemon/src/bus/delivery/mod.rs` | Errors of a send, and how a message is shown to its reader |
| `framework/crates/daemon/src/bus/messages/format.rs` | Agent start results |
| `framework/crates/daemon/src/bus/notices.rs` | Notices when an agent is waiting, is in Error or has ended, or when message delivery fails |
| `framework/crates/kernel/src/runtime/agent/state.rs` | State reasons |
| `framework/crates/kernel/src/interface/launch.rs` | Launch notes in an agent's status |
| `framework/crates/kernel/src/runtime/runs/preparation/` | Launch notes when a run lacks tools or a session hook |
| `framework/crates/drivers/src/agy/launch.rs` | Launch notes for Antigravity |
| `framework/crates/drivers/src/copilot/launch.rs` | Launch notes for GitHub Copilot CLI |
| `framework/crates/drivers/src/devin/launch.rs` | Launch notes for Devin |
| `framework/crates/drivers/src/grok/launch.rs` | Launch notes for Grok Build |
| `framework/crates/drivers/src/muse/launch.rs` | Launch notes for Muse Code |
| `framework/crates/drivers/src/omp/` | Launch notes for Oh My Pi |
| `framework/crates/kernel/src/runtime/agent/typist/` | Text typed into a CLI, including the message header |
| `framework/crates/daemon/src/network/ssh.rs` | Connection and SSH errors |
| `framework/crates/daemon/src/network/session.rs` | Machine connection errors, including reasons for SSH failures |
| `extension/l10n/` | Editor texts, and the command and setting texts of the manifest |

### Checks to build

The **Framework change register** workflow runs `ci/check_changes.py` on every pull request using the event's base
and head commits. It checks Framework changes made after the commit that introduced the check (REL-6, REL-13).
A commit in scope requires a `Change: FW-<n>` trailer naming a version record. A release pull request uses its own
version's records for implementation. The check reads the parent of the record's first implementation commit for
its Approved status and dated approval (REL-10). Commits that only maintain the register cite an approved release
process record, such as FW-201. Updating another record in that commit does not count as implementing it.
Commits that touch a file on the user-facing files list need a named record that already quotes the owner or a TPM
decision from precedent on the specific text or behavior (REL-11). Review checks that the recorded approval
matches the change.

The owner approved keeping both original commits of pull request #163 (FW-510). Commit `b65d40d99`
proposes a change missing from its parent's register (REL-6). The next commit, `89d760275`, implements
the change before approval (REL-10). The check reports those two findings against FW-505 only if both
commit IDs and their parent IDs match exactly. The merge must keep the receiving branch's register intact.
The commit immediately after the merge must port the Windows parent lookup under FW-505. The check
compares both files in that commit with the reviewed versions. The receiving branch and the head must
both record the owner's approval to keep the two original commits under FW-505.

Draft release pull requests run these commit checks and can collect CI evidence while records are Implemented.
When the release pull request is marked Ready for review, the workflow also checks that its branch version
matches `framework/Cargo.toml` (REL-1) and every record in scope for that version is
Verified (REL-17). Pull request #131 is the 0.0.4 release pull request under its original branch name
`feature/210-framework-0.0.4`.

Review enforces the remaining rules marked "check planned" until their checks land.

The 0.0.4 branch predates REL-1. Before prepare, the Release Manager also pushes the release head as
`release/framework-0.0.4`, with the owner's approval.

### Change guide

- **A new rule.** Add it under [Rules](#rules) with the next free REL number, in both halves. Never reuse a number.
- **A new check.** Name it in its rule's Check column and in [testing](../quality/testing.md#scripts).
- **A new role.** Change [roles.md](roles.md) and add its handbook in the same commit.
