# Facade Framework releases

## Guide

This folder is the single description of how a Facade Framework version is planned, built, reviewed and released, and
of what each role does. Every agent that works on a release reads this page, then its handbook, before it does
anything else. Where another page of the repository disagrees with this folder about release work, this folder wins.

The engineering rules that apply to all work, such as builds, tests, safety and compatibility, stay in
[Framework engineering](../islands/engineering.md); this folder cites them and does not repeat them. The records of
each version's changes are in the [change register](../changes/README.md).

### The flow

```mermaid
flowchart LR
    open[Open the release branch] --> scope[Draft the scope]
    scope --> sfreeze{{Scope freeze: owner approves}}
    sfreeze --> build[Build the items]
    build --> cfreeze{{Code freeze}}
    cfreeze --> review[Review by area]
    review --> green[Release PR green]
    green --> pre[Pre-release]
    pre --> accept{{Owner accepts}}
    accept -- rejected --> build
    accept --> merge[Owner merges into main]
    merge --> publish[Publish the same assets]
    publish --> close[Close and open the next branch]
```

### Stages

| Stage | Who | Starts when | Done when | Rules |
| --- | --- | --- | --- | --- |
| Open | TPM | The previous version is merged into `main` | `release/framework-<version>` exists, its first commit sets the version, its draft pull request runs CI | REL-1, REL-2 |
| Scope | RM, TPM, owner | The branch is open | `changes/<version>.md` lists every item with its record, DRI and model, and the owner approves it | REL-6 to REL-9 |
| Build | DRIs, RM | Scope freeze | Every item is integrated on the release branch with its evidence | REL-10 to REL-14 |
| Code freeze | RM | Every item is integrated | Only review and acceptance fixes enter from here | REL-15 |
| Review | Reviewers, DRIs | Code freeze | Every verified finding is fixed or decided by the owner; every record is Verified | REL-16, REL-17 |
| Pre-release | RM | The release pull request is green on its head and the owner approves the tag | A signed GitHub Pre-release exists for the head | REL-18 to REL-21 |
| Acceptance | Owner | The Pre-release exists | The owner accepts it, or rejects it and the work returns to Build | REL-22 |
| Publish | Owner, RM | The owner accepts | The owner has merged the release pull request; the same assets are published | REL-23 |
| Close | RM, TPM | Publish | Records are Released, durations recorded, branches removed, the next branch open | REL-24 |

### Files

| File | Read it for |
| --- | --- |
| [process.md](process.md) | Every rule, REL-1 onwards, by stage, with how each is checked |
| [roles.md](roles.md) | Who does what, who decides and who is told |
| [approvals.md](approvals.md) | What only the owner decides, how to ask, how a decision is recorded |
| [review.md](review.md) | The seven review areas, their checklists and the finding format |
| [tracking.md](tracking.md) | The progress tracker, estimates from recorded durations, quota planning |
| [pitfalls.md](pitfalls.md) | What went wrong in earlier releases and the rule that now prevents it |
| [handbooks/tpm.md](handbooks/tpm.md) | The TPM's checklist |
| [handbooks/rm.md](handbooks/rm.md) | The Release Manager's checklist |
| [handbooks/engineer.md](handbooks/engineer.md) | The checklist of a Senior Engineer or Engineer who owns an item |
| [handbooks/reviewer.md](handbooks/reviewer.md) | A Reviewer's checklist |

### Words

| Word | Meaning |
| --- | --- |
| Owner | The repository owner, a person. No agent is called an owner. |
| Release branch | `release/framework-<version>`: the one branch where a version is assembled. |
| Release pull request | The draft pull request from the release branch into `main`. |
| Item | One change in a version's scope, with one record in the change register and one DRI. |
| DRI | Directly responsible individual: the one agent that owns an item from start to delivery. |
| Scope freeze | The owner's approval of the version's item list. Nothing is added afterwards unless the owner names it. |
| Merge gate | The checks a delivery passes before the RM fast-forwards the release branch to it. |
| Code freeze | The point after which the release branch takes only review and acceptance fixes. |
| Pre-release | The GitHub Pre-release of tag `framework/<version>`, with signed assets, built from the release branch head. There is no separate candidate tag. |
| Acceptance | The owner's statement that the Pre-release may be published. |
| Publish | Promoting the accepted Pre-release's assets, unchanged, to the stable release. |

### Scope of this process

This process covers Facade Framework. Facade Extension and Facade IDE keep their own release pages until they adopt
it.

Version 0.0.4 began before this process. Its release branch is `feature/210-framework-0.0.4` with pull request #131,
and its records in the change register were reconstructed from the history. It follows these rules from the commit
that adds them; the checks that enforce them apply to the commits after the commit that adds each check.

## Reference

- Rules and their checks: [process.md](process.md#reference).
- Record format and statuses: [change register](../changes/README.md).
- Release notes: [release notes and changelogs](../../process/release.md).
- The release workflow's prepare, mirror and publish: [CI](../../process/ci.md) and
  `.github/workflows/extension-release.yml`.
