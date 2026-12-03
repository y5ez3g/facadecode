# Release process

## Guide

The rules a Facade Framework release follows, stage by stage. Each rule has an ID, REL-1 onwards, so that a
handbook, a review finding or a status report can cite it. The [README](README.md) gives the flow; the roles are in
[roles.md](roles.md).

The [engineering rules](../islands/engineering.md#rules) still apply to all work: every commit builds (ENG-3), tests
run in isolated homes (ENG-21, ENG-23), and the safety rules hold (ENG-23 to ENG-28).

### Rules

#### Release branch

1. **REL-1** Each Framework version in development has exactly one release branch, `release/framework-<version>`,
   started from `main`. The TPM opens it as soon as the previous version is merged into `main`. Its first commit sets
   the version wherever it is stated: `framework/Cargo.toml`, `framework/Cargo.lock`, `facadeFrameworkVersion` in
   `extension/package.json`, and the pages that state the version.
2. **REL-2** The TPM pushes the release branch with the owner's approval and opens a draft pull request into `main`
   at once, so that CI runs on every push. This is the release pull request.
3. **REL-3** The release branch is a straight line: no merge commits, no work-in-progress commits, no `fixup!` left.
   Every commit builds and leaves `Cargo.lock` unchanged (ENG-3).
4. **REL-4** When `main` moves, the RM rebases the release branch onto the new `main` before code freeze. It resolves
   conflicts in favor of rules and texts the owner approved, renames rule IDs that `main` renamed, runs the per-commit
   check and the docs check, and pushes with `--force-with-lease` only after the owner approves the push. The RM keeps
   a local backup branch of the old head until the release is published.
5. **REL-5** A DRI works on `feature/<number>-<name>`, started from the release branch head, in its own worktree. The
   branch stays local. It is pushed only to run CI on a platform the DRI cannot run locally, and the remote branch is
   deleted once that run ends.

#### Scope

6. **REL-6** A version's scope is its file in the change register, `docs/framework/changes/<version>.md`. Every item
   has a record there before work starts. Besides the fields the register requires, the record states the evidence for
   the problem (seen, with where and when, or read from the code), whether a person can see the change, the DRI and
   the model.
7. **REL-7** The owner's approval of the item list is the scope freeze. After it, an item is added only when the owner
   names it. An item the owner decides not to do is recorded as Rejected or Deferred with the owner's decision and its
   date, and no agent proposes it again for that version.
8. **REL-8** Before code freeze, every known issue that the Framework documents list has an owner decision recorded in
   the version file: fixed in this version, kept as it is with the reason, or deferred to a named version. Writing a
   problem down as a known issue is not a decision.
9. **REL-9** Each item has exactly one DRI. Items that change core behavior, have an unknown root cause or need
   real-device verification go to a Senior Engineer; clear, small items such as texts, documents, tests and understood
   defects go to an Engineer.

#### Building

10. **REL-10** Work on an item starts only after its record is Approved.
11. **REL-11** Text or behavior that a person sees, as [approvals.md](approvals.md#what-the-owner-decides) lists it,
    enters code only after the owner approves the exact text or behavior. The record quotes what the owner approved and
    the date. A text that shipped in an earlier version is not thereby approved.
12. **REL-12** When an item can be fixed in more than one way, the DRI compares the ways with measured data. The owner
    chooses when the ways differ in behavior, interface, stored data or added complexity. A change that only makes
    something faster, with a measured gain and nothing else changed, the TPM approves and reports to the owner
    afterwards.
13. **REL-13** A delivery is one to three commits, rebased onto the current release branch head. Each commit builds and
    ends with a `Change: FW-<n>` trailer naming its record. The delivery report gives the head, the tests run with
    their results, real-device results and measured values with their method and environment. Without that evidence
    the item is not delivered.
14. **REL-14** The RM integrates one delivery at a time. It checks with `git range-diff` that a rebase changed no
    patch, runs the merge gate (the per-commit check, the Python CI tests and the tests of the crates the delivery
    changes), fast-forwards the release branch, sets the record to Implemented with its commits, and tells every DRI
    still working the new head.

#### Code freeze and review

15. **REL-15** Code freeze begins when every item in scope is integrated. After it, the release branch takes only fixes
    for verified review findings and for problems the owner finds in the Pre-release.
16. **REL-16** After code freeze, Reviewers cover the seven areas of [review.md](review.md), read only and in
    parallel. A finding reaches a DRI only after it has been verified. The DRI who wrote the code fixes it, and the
    Reviewer checks the fix.
17. **REL-17** A record becomes Verified when its Verification passes on the release branch head: CI sets it for
    records verified by CI alone, and the owner for records with manual steps.

#### Pre-release

18. **REL-18** The RM makes the Pre-release only when every record in scope is Verified, every check of the release pull
    request has passed on the exact head, and the owner has approved the tag. It tags `framework/<version>` at the
    release branch head and runs the release workflow's prepare, which builds and signs the assets and attaches them to
    a GitHub Pre-release.
19. **REL-19** Nothing is mirrored or published before the owner accepts the Pre-release.
20. **REL-20** When the owner rejects a Pre-release, and only on the owner's word, the RM deletes the Pre-release and its
    tag. The fixes go through REL-13 and REL-14, and the fixed head is tagged again under REL-18. The version file
    records each attempt: the commit, the date, the SHA-256 of every asset and the reason it was rejected.
21. **REL-21** The RM drafts the release notes from the version's records, as the
    [release notes rules](../../process/release.md) describe; the owner approves them on the Pre-release.

#### Acceptance and publish

22. **REL-22** The owner accepts the Pre-release after trying it and, when the scope includes a stress test, reading its
    results.
23. **REL-23** The owner merges the release pull request into `main`. Publish runs only when the tagged commit is
    reachable from `main`, and it promotes the accepted Pre-release's assets unchanged; nothing is rebuilt. The mirror
    runs after the owner approves it.
24. **REL-24** After publish, the RM sets every record to Released and writes the release line in the version file,
    records the actual duration of every item in the tracker, and deletes the finished work branches and worktrees by
    their literal paths. The TPM then opens the next release branch (REL-1).

#### Throughout

25. **REL-25** An estimate cites a duration recorded for comparable work, and names it. When nothing comparable is
    recorded, say so and give a range. Every finished item records its actual duration ([tracking.md](tracking.md)).
26. **REL-26** Quota is planned with the scope: the version file names the model and effort for each role and item.
    Before starting an agent, check the account's remaining quota. After an account is switched, restart every running
    session of that CLI, since a running session keeps the old login.
27. **REL-27** Only the owner approves the scope and additions to it, texts and behavior a person sees, pushes, tags and
    their deletion, the Pre-release's acceptance, merges into `main`, publish and mirror, repository settings, and
    changes to any README file. Agents ask through the TPM.
28. **REL-28** Committed text names no person's account, local path, machine address, signer or key location. A
    vulnerability that is not yet fixed is kept in a private security advisory, not in the change register, until the
    release that fixes it.

### Why it works this way

- **One release branch, opened at once.** A version bump made on release day, and two release lines started from the
  same tag, both happened before; the second left a release branch 46 commits behind `main` with conflicts.
- **Scope in the repository.** Agents read and write files without network access; the scope changes in the pull
  request's diff, where it is reviewed; and CI can check each commit's `Change:` trailer against it.
- **The owner decides little, and in batches.** Agents write fast and the owner reads slowly. The owner decides the
  scope once and the visible texts in one or two batches, not dozens of times a day.
- **No candidate tag.** A rejected Pre-release is deleted and tagged again, and every attempt's commit and asset
  digests are recorded, so nobody confuses two builds of one version.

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
| REL-3 | THE release branch MUST be linear, AND every commit MUST build with `Cargo.lock` unchanged. | `framework/scripts/check-each-commit.sh` | the `each-commit` job in `.github/workflows/framework-check.yml` | implemented |
| REL-4 | WHEN `main` moves before code freeze, THE RM MUST rebase the release branch onto it AND MUST force-push only with the owner's approval. | process | none | implemented |
| REL-5 | THE DRI MUST work on a local branch from the release head AND MUST delete any remote copy after its CI run. | process | none | implemented |
| REL-6 | EVERY item MUST have a record in `changes/<version>.md` before work starts. | `docs/framework/changes/` | CI fails a commit whose `Change:` trailer names no record | check planned |
| REL-7 | AFTER scope freeze, THE scope MUST change only when the owner names an item. | review | none | implemented |
| REL-8 | BEFORE code freeze, EVERY listed known issue MUST have a recorded owner decision. | review | none | implemented |
| REL-9 | EVERY item MUST have exactly one DRI. | `changes/<version>.md` | none | implemented |
| REL-10 | WORK on an item MUST NOT start before its record is Approved. | `docs/framework/changes/README.md` | CI fails a commit whose record was not Approved before its branch's first commit | check planned |
| REL-11 | WHEN a change touches text or behavior a person sees, THE code MUST NOT land before the owner approves the exact text or behavior. | [approvals.md](approvals.md) | CI fails a commit that changes a listed user-facing file under a record without an owner approval | check planned |
| REL-12 | WHEN fix options differ in behavior, interface, stored data or complexity, THE owner MUST choose; timing-only gains MAY be approved by the TPM. | process | none | implemented |
| REL-13 | EVERY delivered commit MUST build AND MUST end with a `Change: FW-<n>` trailer, AND the delivery MUST include its evidence. | `framework/scripts/check-each-commit.sh` | CI fails a commit without a known `Change:` trailer | check planned |
| REL-14 | THE RM MUST integrate one delivery at a time through the merge gate, by fast-forward. | process | none | implemented |
| REL-15 | AFTER code freeze, THE release branch MUST take only verified review fixes and acceptance fixes. | review | none | implemented |
| REL-16 | AFTER code freeze, THE seven review areas MUST be covered AND findings MUST be verified before they are fixed. | [review.md](review.md) | none | implemented |
| REL-17 | A record MUST become Verified only when its Verification passes on the release head. | `docs/framework/changes/README.md` | CI fails a release pull request with a record that is not Verified | check planned |
| REL-18 | THE Pre-release MUST be prepared only from the release branch head, after every record is Verified, the pull request is green and the owner approved the tag. | `extension/scripts/release.mjs` | prepare refuses a tag that is not the head of `release/framework-<version>` | check planned |
| REL-19 | BEFORE the owner accepts, THE release MUST NOT be mirrored or published. | `.github/workflows/extension-release.yml` modes | none | implemented |
| REL-20 | WHEN a Pre-release is rejected, IT MUST be deleted and tagged again only on the owner's word, AND every attempt MUST be recorded. | process | none | implemented |
| REL-21 | THE release notes MUST be drafted from the version's records. | [release notes rules](../../process/release.md) | none | implemented |
| REL-22 | THE owner MUST accept the Pre-release before publish. | process | none | implemented |
| REL-23 | Publish MUST run only when the tagged commit is reachable from `main` AND MUST promote the accepted assets unchanged. | `extension/scripts/release.mjs` | publish refuses a tag whose commit is not reachable from `main` | check planned |
| REL-24 | AFTER publish, THE RM MUST close the records, record durations and remove finished branches and worktrees. | process | none | implemented |
| REL-25 | EVERY estimate MUST cite a recorded comparable duration or say that none exists. | [tracking.md](tracking.md) | none | implemented |
| REL-26 | THE scope MUST name each role's and item's model and effort, AND sessions MUST be restarted after an account switch. | `changes/<version>.md` | none | implemented |
| REL-27 | THE decisions REL-27 lists MUST be the owner's alone. | process | none | implemented |
| REL-28 | Committed text MUST NOT name accounts, local paths, machine addresses, signers or key locations, AND unfixed vulnerabilities MUST stay private. | review | none | implemented |

### Checks to build

The rules marked "check planned" are enforced by review until their checks land. The checks are:

- **`ci/` change check**, run on every pull request: each commit after the check's own commit carries a
  `Change: FW-<n>` trailer naming a record (REL-6, REL-13); the record was Approved before the branch's first commit
  (REL-10); a commit that changes a file on the user-facing list in [approvals.md](approvals.md#user-facing-files)
  names a record that quotes an owner approval (REL-11); a release pull request has every record of its version
  Verified (REL-17), and its branch version equals `framework/Cargo.toml` (REL-1).
- **Release tool checks** in `extension/scripts/release.mjs`: prepare accepts a Framework tag only at the head of
  `release/framework-<version>` (REL-18); publish accepts it only when the tagged commit is reachable from `main`
  (REL-23).

For 0.0.4, whose branch predates REL-1, the RM pushes the release head also as `release/framework-0.0.4`, with the
owner's approval, before prepare.

### Change guide

- **A new rule.** Add it under [Rules](#rules) with the next free REL number, in both halves. Never reuse a number.
- **A new check.** Name it in its rule's Check column and in [testing](../quality/testing.md#scripts).
- **A new role or area.** Change [roles.md](roles.md) or [review.md](review.md) and the handbook it affects in the
  same commit.
