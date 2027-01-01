# Release process

Use REL to decide whether a release can advance and when the owner must approve.
See [roles and checklists](README.md) for responsibilities and [engineering](../engineering.md) for checks.

## Rules

Cite rule IDs in role instructions, review findings and status reports.

### Release branch

| ID | Rule |
| --- | --- |
| REL-1 | WHEN a version is merged into `main`, THE TPM MUST open `release/framework-<next>` from `main` with the version set in its first commit. |
| REL-2 | WHEN a release branch is opened, THE TPM MUST open its draft pull request into `main`. |
| REL-3 | Retired. See ENG-2 and ENG-3. |
| REL-4 | WHEN `main` moves before code freeze, THE Release Manager MUST rebase the release branch onto it AND MUST force-push only with the owner's approval. |
| REL-5 | THE DRI MUST work on a local branch from the release head AND MUST delete any remote copy after its CI run. |

- (REL-1) Each version in development has one release branch. Creating it immediately keeps work on one branch close
  to `main`. The first commit sets the version in `framework/Cargo.toml`, `framework/Cargo.lock`,
  `facadeFrameworkVersion` in `extension/vscode/package.json` and each page that states it.
- (REL-2) With the owner's approval, the TPM pushes the branch. The TPM opens the release pull request as a draft so
  CI runs on every push.
- (REL-4) Resolve conflicts in favor of the rules and wording the owner approved. Use the new IDs for any rules
  renamed on `main`. Run the per-commit check and the docs check before pushing with `--force-with-lease`. Keep a local
  backup branch of the old head until the release is published.
- (REL-5) The branch is named `feature/<number>-<name>` and has its own worktree. Push it only to run CI on a platform
  you cannot run locally. After the run, wait for the owner's approval before you delete the remote branch (ENG-30).

### Scope

| ID | Rule |
| --- | --- |
| REL-6 | EVERY item MUST have a record in `changes/<version>.md` before work starts. |
| REL-7 | AFTER scope freeze, THE scope MUST change only when the owner names an item. THE agents MUST NOT propose a rejected item again for the same version. |
| REL-8 | BEFORE code freeze, EVERY listed known issue MUST have a recorded owner decision. THE decision MUST be to fix the issue in this version or to leave it unfixed with a reason. |
| REL-9 | EVERY item MUST have exactly one DRI. |

- (REL-6) The [version register](../changes/README.md#record-a-decision) defines the scope.
  In the delivery report distinguish an observed failure from a risk inferred from the code.
- (REL-7) The owner's approval of the item list is the scope freeze. If the owner rejects an item, mark it Rejected
  and give the reason in its row.
- (REL-8) Keep the decision in the active record or the release report and the limit on its
  rule page. Listing a limit alone does not record a decision. Do not schedule it for a later version.
- (REL-9) An item that changes interfaces across islands still has one DRI. If the owner splits the work,
  each item gets its own record and DRI.

### Building

| ID | Rule |
| --- | --- |
| REL-10 | WORK on an item MUST NOT start before its record is Approved. |
| REL-11 | WHEN a change touches text or behavior a person sees, THE code MUST NOT land on the release branch before the exact text or behavior is approved by the owner or, from precedent, by the TPM. |
| REL-12 | WHEN fix options differ in behavior, interface, stored data or complexity, THE owner MUST choose; timing-only gains MAY be approved by the TPM. |
| REL-13 | A delivery MUST consist of one to three commits rebased onto the release branch head. EVERY delivered commit MUST end with a `Change: FW-<n>` trailer. THE delivery MUST include its evidence. |
| REL-14 | THE Release Manager MUST rebase deliveries one at a time, check each with `git range-diff`, AND run the merge gate on the stack before a fast-forward. |

- (REL-11) [What the owner decides](#what-the-owner-decides) lists the decisions that need approval. The
  [TPM checklist](README.md#decisions-from-precedent) covers approval by precedent. A work branch may use
  placeholder text until then. The record quotes what was approved, by whom and the date. Shipping text in an earlier
  version does not make it approved.
- (REL-12) The DRI compares the options with measured data. A timing-only gain is measured and changes nothing else.
  The TPM reports it to the owner afterwards.
- (REL-13) The delivery report contains the evidence. Without that evidence, the delivery is incomplete.
- (REL-14) The Release Manager decides when to integrate. [Building](README.md#building) in its
  checklist gives the steps and the checks of the merge gate.

### Code freeze and review

| ID | Rule |
| --- | --- |
| REL-15 | AFTER code freeze, THE release branch MUST take only verified review fixes and acceptance fixes. |
| REL-16 | AFTER code freeze, THE four Reviewers MUST review the frozen head AND findings MUST be verified before they are fixed. |
| REL-17 | A record MUST become Verified only when the agreed checks pass on the release head. Verification of coding CLI behavior MUST use the real CLI with owner approval. |

- (REL-15) Code freeze begins when every item in scope is integrated. Acceptance fixes are for problems the owner
  finds in the Pre-release.
- (REL-16) One approval from the owner covers pushing the frozen head and later heads with fixes from that review. The
  review is read only. The DRI who wrote the code fixes each verified finding. The same Reviewers check only the fixes
  in one round.
- (REL-17) Report the agreed checks and results with the delivery. CI sets the status for CI-only
  verification. The owner sets it for manual checks. Use test CLIs for development and automated regressions.

### Pre-release

| ID | Rule |
| --- | --- |
| REL-18 | THE Pre-release MUST come from the head of the release branch. Before preparation, review MUST be complete, every record in scope MUST be Verified, every check on the release pull request MUST have passed on that head and the owner MUST have approved the tag. THE native tests MUST run on the source tree used for the Pre-release. THE release assets MUST be built from that same tree. |
| REL-19 | BEFORE the owner accepts, THE release MUST NOT be mirrored or published. |
| REL-20 | WHEN a Pre-release is rejected, IT MUST be deleted and tagged again only on the owner's word, AND every attempt MUST be recorded. |
| REL-21 | THE release notes MUST be drafted from the version's records. |

- (REL-18) All records for the version are in scope except those marked Rejected. For older releases, records marked
  Deferred are also out of scope. The Release Manager tags the head as `framework/<version>` and runs the release
  workflow in `prepare` mode. The workflow checks that the tag points to the head of `release/framework-<version>` on
  GitHub before the build and again when preparing the candidate. It builds and signs the assets, then attaches them to
  a GitHub Pre-release. The pull request's native tests run on the proposed merge of the release branch into `main`.
  That merge may include changes absent from the release branch head. If `main` has advanced since the last rebase, also
  run the `Framework checks` workflow on the release branch itself.
- (REL-19) The owner tries the Pre-release before accepting it.
- (REL-20) Apply REL-13 and REL-14 to fixes and REL-18 to the new tag. Keep each attempt's
  commit, date, asset digests (SHA-256) and reason for rejection in the release report to distinguish
  builds of the same version.
- (REL-21) The owner approves the notes on the Pre-release.

### Acceptance and publish

| ID | Rule |
| --- | --- |
| REL-22 | Retired. See REL-19. |
| REL-23 | Publish MUST run only when the tagged commit is reachable from `main` AND MUST promote the accepted assets unchanged. |
| REL-24 | AFTER publish, THE Release Manager MUST close the records, record durations and remove finished branches and worktrees. |

- (REL-23) The owner merges the release pull request into `main`. Publish checks that the tagged commit is reachable
  from GitHub's `main` before mirroring as part of publish and before promotion. The mirror runs after the owner
  approves it.
- (REL-24) [Close](README.md#close) in the Release Manager checklist gives the steps. The TPM then
  opens the next release branch (REL-1).

### Throughout

| ID | Rule |
| --- | --- |
| REL-25 | EVERY estimate MUST cite a recorded comparable duration or say that none exists. |
| REL-26 | THE scope MUST name each role's and item's model and effort, AND sessions MUST be restarted after an account switch. |
| REL-27 | THE decisions REL-27 lists MUST be the owner's alone. |
| REL-28 | Committed text MUST NOT name accounts, local paths, machine addresses, signers or key locations, AND unfixed vulnerabilities MUST stay private. |

- (REL-25) If no comparable duration is on record, give a range. Record the actual duration of each completed item.
- (REL-26) The [Quota section of the TPM checklist](README.md#quota) explains how to plan and monitor usage. A
  running session keeps the login it started with.

<a id="rel-27"></a>

- (REL-27) Only the owner approves the scope and additions to it, texts and behavior a person sees, real-CLI runs
  (ENG-24), pushes, tags and their deletion, the Pre-release's acceptance, merges into `main`, publish and mirror,
  and repository settings. Agents ask through the TPM. If an earlier owner decision settles a question about text,
  behavior or an interface, the TPM applies that decision (REL-11).
  Only the owner can approve changes to the repository-root `README.md` or to `framework/islands.json`,
  even when a precedent applies. For `framework/islands.json`, the first sentence of the owner's decision must
  name the file as `framework/islands.json`. A record cited by the commit must contain that dated approval in
  its History in the commit's first parent. If the commit also changes another listed file, record a separate
  decision for the user-facing change (REL-11).
- (REL-28) Until the fix ships, keep the vulnerability in a private security advisory and out of the change register.

### Stress tests

| ID | Rule |
| --- | --- |
| REL-29 | THE owner MUST decide additional testing for each release. WHEN the owner specifies a test, ITS DRI MUST follow that scope and timing and deliver its evidence to the TPM. |

- (REL-29) A stress test is one example of additional testing. Each test the owner requests has a record and a DRI.
  For tests of CLI behavior, use real CLIs with the owner's approval (REL-17, REL-27). The TPM records findings for the
  owner to decide.

## Examples

| Rule | Passes | Fails | Ask the owner |
| --- | --- | --- | --- |
| For **REL-7** | The owner names an item after scope freeze, and the Release Manager adds its record to `changes/<version>.md`. | A DRI also repairs a second defect in the file it changes. No item covers that defect. | A defect found after scope freeze that needs an item of its own. |
| For **REL-11** | A new startup error. Its record quotes the exact words as approved. | A reworded startup error under a record whose Visible field says `No`. | A new question that `facade upgrade` asks a person. |
| For **REL-12** | Two implementations of `agent.list` differ only in response time. The DRI measures both, and the TPM approves the faster one. | The DRI adds a cache for `agent.list` without comparing it with a solution that needs no cache. | One fix speeds up startup but drops a warning. The other keeps the warning and saves less time. |
| For **REL-15** | A verified fix for incorrect path quoting in a repair command. | The fix also splits the error module into two files. | Whether to reopen the scope. After code freeze, naming an item under REL-7 does not by itself add it to the release. |
| For **REL-17** | The change affects how Facade Framework finds Codex's input box. With the owner's approval, the DRI tests the change in the real Codex CLI and records the result. | The same change is verified only with `facade-fakecli`. | Every run of a real CLI (ENG-24). |
| For **REL-28** | A recording in `framework/crates/drivers/src/claude/cases/` with the home folder `/home/tester`. | A recording that shows a person's email address or the name of their home folder. | How to handle an unfixed vulnerability in private. No approval permits disclosure before the fix ships. |

## What the owner decides

Use REL-27 for the approval boundary. Include text in CLI input and MCP
descriptions, a visible change in a wait or default (REL-11), compatibility changes
(ENG-8) and choices that add a mechanism such as a queue or retry (REL-12).
Apply ENG-1 before proposing a change.

The TPM can approve a measured speedup that changes no feature, interface or stored data (REL-12).
The TPM can also apply an earlier owner decision. In both cases, the TPM reports the decision to the owner afterwards.
The Release Manager decides test-only changes and when and in what order to integrate (REL-14).

### User-facing files

If a Framework commit changes a listed user-facing file or any file under a listed folder, it must cite a record that
already quotes approval from the owner or from the TPM acting on precedent (REL-11). If no user-facing text changes,
the approval must say so. Changes to text people see require approval even in files this list does not cover.

For `framework/islands.json`, which contains no user-facing text, see REL-27.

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
| `framework/crates/daemon/src/bus/` | Errors when sending or reading messages, message headers and notices |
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

The **Framework change register** workflow runs `ci/check_changes.py` on every pull request.
- **Commits.** CI checks each commit affecting Facade Framework. A commit confined to
  Extension translations is outside its scope.
  Commits that change only Facade Extension's own files, such as those in `extension/l10n/`, are out of scope.
- **Parent.** CI reads the records and the table above from each commit's first parent. Approval first recorded in
  the commit itself comes too late.
- **The islands.** When the table in the first parent lists `framework/islands.json`, CI checks each change to
  that file against REL-27. If you quote the entire first sentence of the owner's decision, follow
  it only with an optional attribution such as `(translated)`. Put any further explanation in a separate History entry.

  If the commit also changes a listed user-facing file, add a separate dated approval entry for that change
  (REL-11). Repeat the description or quoted text from Visible, or refer to it as “the exact text above”.
  If the wording stays the same, say “No user-facing text changes.”
- **Register.** Each cited item needs a body and dated approval in History in the first parent.
  A summary row preserves the outcome for the release check but cannot authorize a commit.
  Use Approved, Implemented or Verified. A register-only commit can also cite a Released record
  with its approval and can use any version. Updating an item here does not count as implementing it.
- **Drafts.** Only the commit checks run on a draft release pull request. This lets the team collect CI evidence while
  records are marked Implemented. Once the pull request is marked Ready for review, CI also checks the branch version
  against `framework/Cargo.toml` (REL-1) and requires every record in scope to be Verified (REL-17).

Reviewers check whether the approval covers the change.

## Not done

- No candidate tags such as `-rc.1`: the release tool accepts only `framework/<major.minor.patch>`.

## Change guide

- **A new rule.** Add it to its group under [Rules](#rules) with the next free REL number.
- **A new check.** Cite the rule in the check. Change [testing](../quality/testing.md) if the procedure changes.
- **A new role.** Update [responsibilities and instructions](README.md#who-decides-and-who-checks) in the same commit.
