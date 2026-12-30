# Release process

This page defines the rules for each stage of a Facade Framework release. It also lists decisions reserved for the
owner, files with user-facing text and CI checks.

Read this page before you start release work. The [overview](README.md) describes the stages and defines the terms.
[Roles](roles.md) lists each role's responsibilities. The [engineering rules](../islands/engineering.md#rules) apply to
all work.

## Rules

Each group starts with the rules. The notes below add details. Cite a rule by its ID in handbooks, review findings and
status reports.

### Release branch

| ID | Rule | Implementation | Check | Status |
| --- | --- | --- | --- | --- |
| REL-1 | WHEN a version is merged into `main`, THE TPM MUST open `release/framework-<next>` from `main` with the version set in its first commit. | process | `ci/check_changes.py` rejects a release pull request marked Ready for review if the branch version differs from the version in `framework/Cargo.toml` | implemented |
| REL-2 | WHEN a release branch is opened, THE TPM MUST open its draft pull request into `main`. | process | none | implemented |
| REL-3 | Retired. See ENG-2 and ENG-3. | | | retired |
| REL-4 | WHEN `main` moves before code freeze, THE Release Manager MUST rebase the release branch onto it AND MUST force-push only with the owner's approval. | process | none | implemented |
| REL-5 | THE DRI MUST work on a local branch from the release head AND MUST delete any remote copy after its CI run. | process | none | implemented |

- **REL-1** Each version in development has one release branch. Creating it immediately keeps work on one branch close
  to `main`. The first commit sets the version in `framework/Cargo.toml`, `framework/Cargo.lock`,
  `facadeFrameworkVersion` in `extension/vscode/package.json` and each page that states it.
- **REL-2** With the owner's approval, the TPM pushes the branch. The TPM opens the release pull request as a draft so
  CI runs on every push.
- **REL-4** Resolve conflicts in favor of the rules and wording the owner approved. Use the new IDs for any rules
  renamed on `main`. Run the per-commit check and the docs check before pushing with `--force-with-lease`. Keep a local
  backup branch of the old head until the release is published.
- **REL-5** The branch is named `feature/<number>-<name>` and has its own worktree. Push it only to run CI on a platform
  you cannot run locally. After the run, wait for the owner's approval before you delete the remote branch (ENG-30).

### Scope

| ID | Rule | Implementation | Check | Status |
| --- | --- | --- | --- | --- |
| REL-6 | EVERY item MUST have a record in `changes/<version>.md` before work starts. | `docs/framework/changes/` | `ci/check_changes.py` rejects a commit if any `Change:` trailer names a record missing from the first parent. In a release pull request, each cited record must also belong to that release unless the commit changes only the register | implemented |
| REL-7 | AFTER scope freeze, THE scope MUST change only when the owner names an item. THE agents MUST NOT propose a rejected item again for the same version. | review | none | implemented |
| REL-8 | BEFORE code freeze, EVERY listed known issue MUST have a recorded owner decision. THE decision MUST be to fix the issue in this version or to leave it unfixed with a reason. | review | none | implemented |
| REL-9 | EVERY item MUST have exactly one DRI. | `changes/<version>.md` | none | implemented |

- **REL-6** The version's file defines its scope. Besides the [required fields](../changes/README.md#42-record-fields),
  each record says where and when someone observed the problem or that someone found it by reading the code. Agents can
  read the scope offline. Reviewers see changes in the diff. CI can compare commits with the scope.
- **REL-7** The owner's approval of the item list is the scope freeze. If the owner rejects an item, mark it Rejected
  and record the decision and its date.
- **REL-8** The version file records the decision. Do not schedule the issue for a later version. Listing a problem as a
  known issue does not count as a decision.
- **REL-9** [Roles](roles.md#roles) explains which items go to a Senior Engineer and which to an Engineer. An item that
  changes interfaces across islands still has one DRI. If the owner splits the work, each item gets its own record and
  DRI.

### Building

| ID | Rule | Implementation | Check | Status |
| --- | --- | --- | --- | --- |
| REL-10 | WORK on an item MUST NOT start before its record is Approved. | `docs/framework/changes/README.md` | `ci/check_changes.py` rejects the first commit that implements an item unless the record in the first parent has a dated approval in History and a status of Approved, Implemented or Verified | implemented |
| REL-11 | WHEN a change touches text or behavior a person sees, THE code MUST NOT land on the release branch before the exact text or behavior is approved by the owner or, from precedent, by the TPM. | [what the owner decides](#what-the-owner-decides) | `ci/check_changes.py` rejects a commit that changes a [user-facing file](#user-facing-files) unless a record cited by the commit already quotes approval from the owner or the TPM acting on precedent | implemented |
| REL-12 | WHEN fix options differ in behavior, interface, stored data or complexity, THE owner MUST choose; timing-only gains MAY be approved by the TPM. | process | none | implemented |
| REL-13 | A delivery MUST consist of one to three commits rebased onto the release branch head. EVERY delivered commit MUST end with a `Change: FW-<n>` trailer. THE delivery MUST include its evidence. | [Delivering](handbooks/engineer.md#delivering) | `ci/check_changes.py` rejects a commit without a valid `Change:` trailer | implemented |
| REL-14 | THE Release Manager MUST rebase deliveries one at a time, check each with `git range-diff`, AND run the merge gate on the stack before a fast-forward. | process | none | implemented |

- **REL-11** [What the owner decides](#what-the-owner-decides) lists the decisions that need approval. The
  [TPM handbook](handbooks/tpm.md#decisions-from-precedent) covers approval by precedent. A work branch may use
  placeholder text until then. The record quotes what was approved, by whom and the date. Shipping text in an earlier
  version does not make it approved.
- **REL-12** The DRI compares the options with measured data. A timing-only gain is measured and changes nothing else.
  The TPM reports it to the owner afterwards.
- **REL-13** The delivery report contains the evidence. Without that evidence, the delivery is incomplete.
- **REL-14** The Release Manager decides when to integrate. [Building](handbooks/release-manager.md#building) in its
  handbook gives the steps and the checks of the merge gate.

### Code freeze and review

| ID | Rule | Implementation | Check | Status |
| --- | --- | --- | --- | --- |
| REL-15 | AFTER code freeze, THE release branch MUST take only verified review fixes and acceptance fixes. | review | none | implemented |
| REL-16 | AFTER code freeze, THE four Reviewers MUST review the frozen head AND findings MUST be verified before they are fixed. | [the Release Manager handbook](handbooks/release-manager.md#review) | none | implemented |
| REL-17 | A record MUST become Verified only when its Verification passes on the release head. Verification of coding CLI behavior MUST use the real CLI with owner approval. | `docs/framework/changes/README.md` | The Framework change register check fails a Ready release pull request with a record in scope that is not Verified. Drafts can collect verification evidence. | implemented |

- **REL-15** Code freeze begins when every item in scope is integrated. Acceptance fixes are for problems the owner
  finds in the Pre-release.
- **REL-16** One approval from the owner covers pushing the frozen head and later heads with fixes from that review. The
  review is read only. The DRI who wrote the code fixes each verified finding. The same Reviewers check only the fixes
  in one round.
- **REL-17** CI sets the status for records verified by CI alone. The owner sets it for records with manual steps. Test
  CLIs are for development and automated regression tests.

### Pre-release

| ID | Rule | Implementation | Check | Status |
| --- | --- | --- | --- | --- |
| REL-18 | THE Pre-release MUST come from the head of the release branch. Before preparation, review MUST be complete, every record in scope MUST be Verified, every check on the release pull request MUST have passed on that head and the owner MUST have approved the tag. THE native tests MUST run on the source tree used for the Pre-release. THE release assets MUST be built from that same tree. | `extension/vscode/scripts/release.mjs` | `release.test.mjs` checks prepare against `release/framework-<version>` | implemented |
| REL-19 | BEFORE the owner accepts, THE release MUST NOT be mirrored or published. | `.github/workflows/extension-release.yml` modes | none | implemented |
| REL-20 | WHEN a Pre-release is rejected, IT MUST be deleted and tagged again only on the owner's word, AND every attempt MUST be recorded. | process | none | implemented |
| REL-21 | THE release notes MUST be drafted from the version's records. | [release notes rules](../../process/release.md) | none | implemented |

- **REL-18** All records for the version are in scope except those marked Rejected. For older releases, records marked
  Deferred are also out of scope. The Release Manager tags the head as `framework/<version>` and runs the release
  workflow in `prepare` mode. The workflow checks that the tag points to the head of `release/framework-<version>` on
  GitHub before the build and again when preparing the candidate. It builds and signs the assets, then attaches them to
  a GitHub Pre-release. The pull request's native tests run on the proposed merge of the release branch into `main`.
  That merge may include changes absent from the release branch head. If `main` has advanced since the last rebase, also
  run the `Framework checks` workflow on the release branch itself.
- **REL-19** The owner tries the Pre-release before accepting it.
- **REL-20** The fixes go through REL-13 and REL-14, and the fixed head is tagged again under REL-18. The version file
  records each attempt: the commit, the date, the SHA-256 of every asset and the reason it was rejected. This tells
  builds of the same version apart.
- **REL-21** The owner approves the notes on the Pre-release.

### Acceptance and publish

| ID | Rule | Implementation | Check | Status |
| --- | --- | --- | --- | --- |
| REL-22 | Retired. See REL-19. | | | retired |
| REL-23 | Publish MUST run only when the tagged commit is reachable from `main` AND MUST promote the accepted assets unchanged. | `extension/vscode/scripts/release.mjs` | `release.test.mjs` checks publish ancestry and unchanged assets | implemented |
| REL-24 | AFTER publish, THE Release Manager MUST close the records, record durations and remove finished branches and worktrees. | process | none | implemented |

- **REL-23** The owner merges the release pull request into `main`. Publish checks that the tagged commit is reachable
  from GitHub's `main` before mirroring as part of publish and before promotion. The mirror runs after the owner
  approves it.
- **REL-24** [Close](handbooks/release-manager.md#close) in the Release Manager handbook gives the steps. The TPM then
  opens the next release branch (REL-1).

### Throughout

| ID | Rule | Implementation | Check | Status |
| --- | --- | --- | --- | --- |
| REL-25 | EVERY estimate MUST cite a recorded comparable duration or say that none exists. | [TPM handbook](handbooks/tpm.md#estimates) | none | implemented |
| REL-26 | THE scope MUST name each role's and item's model and effort, AND sessions MUST be restarted after an account switch. | `changes/<version>.md` | none | implemented |
| REL-27 | THE decisions REL-27 lists MUST be the owner's alone. | process and `ci/check_changes.py` for `framework/islands.json` | `ci/test_changes.py` `test_islands_json_requires_prior_owner_approval_that_names_the_file` | implemented |
| REL-28 | Committed text MUST NOT name accounts, local paths, machine addresses, signers or key locations, AND unfixed vulnerabilities MUST stay private. | review | none | implemented |

- **REL-25** If no comparable duration is on record, give a range. Record the actual duration of each completed item.
- **REL-26** The [Quota section of the TPM handbook](handbooks/tpm.md#quota) explains how to plan and monitor usage. A
  running session keeps the login it started with.
- **REL-27** Only the owner approves the scope and additions to it, texts and behavior a person sees, real-CLI runs
  (ENG-24), pushes, tags and their deletion, the Pre-release's acceptance, merges into `main`, publish and mirror,
  and repository settings. Agents ask through the TPM. If an earlier owner decision settles a question about text,
  behavior or an interface, the TPM decides it as the [TPM handbook](handbooks/tpm.md#decisions-from-precedent)
  describes. Only the owner can approve changes to the repository-root `README.md` or to `framework/islands.json`,
  even when a precedent applies.
- **REL-28** Until the fix ships, keep the vulnerability in a private security advisory and out of the change register.

### Stress tests

| ID | Rule | Implementation | Check | Status |
| --- | --- | --- | --- | --- |
| REL-29 | THE owner MUST decide additional testing for each release. WHEN the owner specifies a test, ITS DRI MUST follow that scope and timing and deliver its evidence to the TPM. | [Engineer handbook](handbooks/engineer.md#stress-tests) | none | implemented |

- **REL-29** A stress test is one example of additional testing. Each test the owner requests has a record and a DRI.
  For tests of CLI behavior, use real CLIs with the owner's approval (REL-17, REL-27). The TPM records findings for the
  owner to decide.

## Examples

| Rule | Passes | Fails | Ask the owner |
| --- | --- | --- | --- |
| **REL-7** | The owner names an item after scope freeze, and the Release Manager adds its record to `changes/<version>.md`. | A DRI also repairs a second defect in the file it changes. No item covers that defect. | A defect found after scope freeze that needs an item of its own. |
| **REL-11** | A new error from `start_failed()` in `framework/crates/facade/src/errors.rs`. Its record quotes the exact words as approved. | A reworded error from `start_failed()` under a record whose Visible field says `No`. | A new question that `facade upgrade` asks a person. |
| **REL-12** | Two implementations of `agent.list` differ only in response time. The DRI measures both, and the TPM approves the faster one. | The DRI adds a cache for `agent.list` without comparing it with a solution that needs no cache. | One fix speeds up startup but drops a warning. The other keeps the warning and saves less time. |
| **REL-15** | A fix for a verified finding that `repair_command()` in `framework/crates/facade/src/errors.rs` quotes a path wrongly. | The fix also splits `errors.rs` into two files. | Whether to reopen the scope. After code freeze, naming an item under REL-7 does not by itself add it to the release. |
| **REL-17** | The change affects how Facade Framework finds Codex's input box. With the owner's approval, the DRI tests the change in the real Codex CLI and records the result. | The same change is verified only with `facade-fakecli`. | Every run of a real CLI (ENG-24). |
| **REL-28** | A recording in `framework/crates/drivers/src/claude/cases/` with the home folder `/home/tester`. | A recording that shows a person's email address or the name of their home folder. | How to handle an unfixed vulnerability in private. No approval permits disclosure before the fix ships. |

## What the owner decides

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
- **The islands.** Every change to `framework/islands.json`, which defines each island's responsibilities, its permitted
  dependencies and the names it makes available (ARCH-21).
- **Real-CLI runs.** The TPM asks the owner to approve the run (ENG-24).
- **Releases and repository.** Pushes, tags and their deletion, acceptance of the Pre-release, merges into `main`,
  publish, mirror, repository settings, and changes to the repository-root `README.md`.

The TPM decides, and reports afterwards: a change that only makes something faster, with a measured gain and no
change to features, interfaces or stored data (REL-12); and a question that an earlier owner decision settles
([decisions from precedent](handbooks/tpm.md#decisions-from-precedent)). The Release Manager decides test-only
changes and when and in what order to integrate (REL-14).

### User-facing files

If a Framework commit changes a listed user-facing file or any file under a listed folder, it must cite a record that
already quotes approval from the owner or from the TPM acting on precedent (REL-11). If no user-facing text changes,
the approval must say so. Changes to text people see require approval even in files this list does not cover.

The table also lists `framework/islands.json`. It contains no user-facing text. Only the owner can approve changes
to this file, and the approval must explicitly name `framework/islands.json` (REL-27).

List a file if it contains text that a person or model can read in the Shell, an editor, an agent's terminal or a tool
result. If several files in the same folder contain such text, list the folder. If a reviewer finds such text in a file
the list does not cover, the Release Manager adds the file to the list.

In a path, each `<cli>` independently matches any name without a slash. List user-facing files individually in each
CLI's folder. A commit that changes only recordings in `cases/` needs no approval under REL-11.

| Path | Holds |
| --- | --- |
| `framework/crates/facade/src/` | Shell help, arguments, output and errors, messages about machine setup and upgrades, and the notice before Windows asks for administrator permission |
| `framework/crates/relay/src/` | Errors that the MCP relay reports to a CLI |
| `framework/crates/daemon/src/lib.rs` | Startup stage names |
| `framework/crates/daemon/src/request.rs` | The error returned when a request ID has the wrong length |
| `framework/crates/daemon/src/access/` | Errors when the daemon refuses a request, a relay or a terminal viewer, and MCP tool results and errors |
| `framework/crates/daemon/src/bus/` | Errors when sending or reading messages, message headers, agent start results and notices |
| `framework/crates/daemon/src/control/` | Errors when starting, resuming or stopping an agent, worktree errors, and the launch note for a run without YOLO |
| `framework/crates/daemon/src/network/` | Errors involving machines, connections, SSH and agent lookups |
| `framework/crates/daemon/src/records/` | Database, upgrade, takeover and daemon log errors, and the error for a disconnected Guest |
| `framework/crates/drivers/src/<cli>/<cli>.json` | Each CLI's name |
| `framework/crates/drivers/src/<cli>/launch.rs` | Launch notes, launch errors and instructions for the model |
| `framework/crates/drivers/src/<cli>/mod.rs` | Status glyphs and error messages for invalid built-in rule files or unsupported OpenCode versions |
| `framework/crates/drivers/src/<cli>/settings.jsonc` | The CLI's section of a new `facade.json` |
| `framework/crates/drivers/src/<cli>/tools.rs` | Errors when reading or writing configuration files shared by the CLI and Facade Framework, and replies that hooks send to the model |
| `framework/crates/keeper/src/` | Errors when a CLI or its terminal cannot start, and startup stage names |
| `framework/crates/kernel/src/interface/` | Errors in a CLI's settings, errors when its program is not found or its saved sessions cannot be read, and launch notes |
| `framework/crates/kernel/src/runtime/` | Reasons for an agent's state, launch notes and the explanation after "Message input" in the agent's status. Errors when stopping an agent, sending it input or contacting its run or the keeper. |
| `framework/crates/base/src/bootstrap/` | Installation, upgrade, startup and SSH errors, and startup stage names |
| `framework/crates/base/src/model/` | Agent state names and labels, message text limits, reasons for delivery failures, and errors when text contains a control character, when an agent is unavailable or a deadline has passed |
| `framework/crates/base/src/platform/` | Errors involving the Facade home, other folders, programs that Windows cannot start and Windows pipes. The name of the file a login shell reads for `PATH`. |
| `framework/crates/base/src/protocol/` | Errors in addresses and key names, and errors when the daemon does not answer |
| `framework/crates/base/src/texts/` | MCP tool texts and the instructions a CLI reads |
| `framework/crates/base/src/settings.jsonc` | Default settings and comments in a new `facade.json` |
| `framework/crates/base/src/settings.rs` | Errors in `facade.json` |
| `framework/install.sh` | The installer's messages, errors and next steps on macOS and Linux |
| `framework/install.ps1` | The installer's messages, errors and next steps on Windows |
| `extension/l10n/` | Text shown in the editor and text from the manifest for commands and settings |
| `framework/islands.json` | The definition of the islands |

## Checks in CI

The **Framework change register** workflow runs `ci/check_changes.py` on every pull request. The Check cells of REL-1,
REL-6, REL-10, REL-11, REL-13, REL-17 and REL-27 say what it rejects.

- **Commits.** The workflow checks each commit that `framework_change()` identifies as affecting Facade Framework.
  Commits that change only Facade Extension's own files, such as those in `extension/l10n/`, are out of scope.
- **Parent.** CI reads the records and the table above from each commit's first parent. Approval first recorded in
  the commit itself comes too late.
- **The islands.** If the table in the first parent lists `framework/islands.json`, CI checks each commit that
  changes that file. At least one record cited by the commit must already contain a dated approval from the owner
  in its History. The first sentence of the owner's decision must name `framework/islands.json` (REL-27).
  CI accepts a quoted sentence. It ignores later explanations and decisions by the TPM from precedent.
  If the commit also changes other listed files, record a separate decision for the user-facing change (REL-11).
  Repeat the description or the quoted text from Visible, or refer to it with words such as “the exact text above”.
  If the wording stays the same, say “No user-facing text changes.”
- **Register.** A commit that changes only the register cites a record for the release process, such as FW-201. For a
  commit that changes only the register, CI accepts a record of any type from any version. The record must be marked
  Approved, Implemented, Verified or Released and have a dated approval in History. Updating another record in that
  commit does not count as implementing it.
- **Drafts.** Only the commit checks run on a draft release pull request. This lets the team collect CI evidence while
  records are marked Implemented. Once the pull request is marked Ready for review, CI also checks the branch version
  against `framework/Cargo.toml` (REL-1) and requires every record in scope to be Verified (REL-17).

The owner approved keeping both original commits of pull request #163 (FW-510). Commit `b65d40d99`
proposes a change missing from its parent's register (REL-6). The next commit, `89d760275`, implements
the change before approval (REL-10). The check reports those two findings against FW-505 only if both
commit IDs and their parent IDs match exactly. The merge must keep the receiving branch's register intact.
The commit immediately after the merge must port the Windows parent lookup under FW-505. The check
compares both files in that commit with the reviewed versions. The receiving branch and the head must
both record the owner's approval to keep the two original commits under FW-505.

Reviewers check whether the approval covers the change.

## Not done

- No candidate tags such as `-rc.1`: the release tool accepts only `framework/<major.minor.patch>`.

## Change guide

- **A new rule.** Add it to its group under [Rules](#rules) with the next free REL number.
- **A new check.** Name it in its rule's Check cell and describe it in [testing](../quality/testing.md#scripts).
- **A new role.** Change [roles](roles.md) and add its handbook in the same commit.
