# Facade Framework releases

## Guide

This folder defines how to plan, build, review and release a Facade Framework version. It also defines each role's
responsibilities. Before doing anything else on a release, every agent reads this page and then its handbook. These
pages take precedence when other repository documents describe release work differently.

The Technical Program Manager (TPM) coordinates the release. Each item has one directly responsible individual (DRI).

The rules for builds, tests, safety and compatibility apply to all work. They remain in
[Framework engineering](../islands/engineering.md), and this folder cites them without repeating them. The
[change register](../changes/README.md) records each version's changes.

### The flow

```mermaid
flowchart LR
    open[Open the release branch] --> scope[Draft the scope]
    scope --> sfreeze{{Scope freeze: owner approves}}
    sfreeze --> build[Build the items]
    build --> cfreeze{{Code freeze}}
    cfreeze --> review[Review by area]
    cfreeze --> ci[Release PR checks]
    review --> ready{{Review complete and release PR green}}
    ci --> ready
    ready --> rehearsal[Stress rehearsal if in scope]
    rehearsal --> pre[Pre-release]
    pre --> accept{{Owner accepts}}
    accept -- rejected --> build
    accept --> merge[Owner merges into main]
    merge --> publish[Publish the same assets]
    publish --> close[Close and open the next branch]
    publish --> stress[Formal stress test if in scope]
```

### Stages

| Stage | Who | Starts when | Done when | Rules |
| --- | --- | --- | --- | --- |
| Open | TPM | The previous version is merged into `main` | `release/framework-<version>` exists, its first commit sets the version, its draft pull request runs CI | REL-1, REL-2 |
| Scope | Release Manager, TPM, owner | The branch is open | `changes/<version>.md` lists every item with its record, DRI and model, and the owner approves it | REL-6 to REL-9 |
| Build | DRIs, Release Manager | Scope freeze | Every item is integrated on the release branch with its evidence | REL-10 to REL-14 |
| Code freeze | Release Manager | Every item is integrated | Only review and acceptance fixes enter from here | REL-15 |
| Review | Reviewers, DRIs | Code freeze, while the release pull request's checks run | Every blocker is closed and every major finding is closed or deferred by the owner. Every in-scope record except the stress-test item is Verified. Verify the stress-test item at its rehearsal after review. | REL-16, REL-17 |
| Stress rehearsal, if in scope | DRI | Review ends and the release pull request is green on its head | The test works and the stress-test record is Verified | REL-17, REL-29 |
| Pre-release | Release Manager | Review has ended, every record in scope is Verified, the release pull request is green on its head and the owner approves the tag | A signed GitHub Pre-release exists for the head | REL-18 to REL-21 |
| Acceptance | Owner | The Pre-release exists | The owner accepts it, or rejects it and the work returns to Build | REL-22 |
| Publish | Owner, Release Manager | The owner accepts | The owner has merged the release pull request; the same assets are published | REL-23 |
| Formal stress, if in scope | DRI | The package has been published | Formal results sent to the TPM | REL-29 |
| Close | Release Manager, TPM | Publish | Records are Released, durations recorded, branches removed, the next branch open | REL-24 |

### Files

| File | Read it for |
| --- | --- |
| [process.md](process.md) | Every rule, REL-1 onwards, by stage, with how each is checked; what only the owner decides; the user-facing files |
| [roles.md](roles.md) | Who does what, who decides and who is told |
| handbooks/ | What each role does, step by step, then what it must not do and why, from what went wrong before |
| [handbooks/tpm.md](handbooks/tpm.md) | The TPM's checklist |
| [handbooks/release-manager.md](handbooks/release-manager.md) | The Release Manager's checklist |
| [handbooks/engineer.md](handbooks/engineer.md) | The checklist of a Senior Engineer or Engineer who owns an item |
| [handbooks/reviewer-user-facing.md](handbooks/reviewer-user-facing.md) | The User-facing Reviewer's steps |
| [handbooks/reviewer-correctness-security.md](handbooks/reviewer-correctness-security.md) | The Correctness and security Reviewer's steps |
| [handbooks/reviewer-compatibility.md](handbooks/reviewer-compatibility.md) | The Compatibility Reviewer's steps |
| [handbooks/reviewer-architecture-quality.md](handbooks/reviewer-architecture-quality.md) | The Architecture and quality Reviewer's steps |

### Words

| Word | Meaning |
| --- | --- |
| Owner | The repository owner, a person. No agent is called an owner. |
| TPM | Technical Program Manager. Handles the release schedule, owner questions and quota. |
| Release branch | `release/framework-<version>`: the one branch where a version is assembled. |
| Release pull request | The draft pull request from the release branch into `main`. |
| Item | One change in a version's scope, with one record in the change register and one DRI. |
| DRI | Directly responsible individual: the one agent that owns an item from start to delivery. |
| Scope freeze | The owner's approval of the version's item list. Nothing is added afterwards unless the owner names it. |
| Merge gate | The checks the stacked deliveries pass, once, before the Release Manager fast-forwards the release branch to them. |
| Code freeze | The point after which the release branch takes only review and acceptance fixes. |
| Pre-release | The GitHub Pre-release of tag `framework/<version>`, with signed assets, built from the release branch head. There is no separate candidate tag. |
| Acceptance | The owner's statement that the Pre-release may be published. |
| Publish | Promoting the accepted Pre-release's assets, unchanged, to the stable release. |

### Scope of this process

This process covers Facade Framework. Facade Extension and Facade IDE keep their own release pages until they adopt
this process.

Version 0.0.4 began before this process. Its release branch is `feature/210-framework-0.0.4`, with pull request #131.
Its change records were reconstructed from the history. The rules apply from the commit that adds them. Each check
applies to commits after the commit that adds that check.

## Reference

- Rules and their checks: [process.md](process.md#reference).
- Record format and statuses: [change register](../changes/README.md).
- Release notes: [release notes and changelogs](../../process/release.md).
- The release workflow's prepare, mirror and publish: [CI](../../process/ci.md) and
  `.github/workflows/extension-release.yml`.
