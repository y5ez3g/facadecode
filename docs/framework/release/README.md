# Facade Framework releases

This folder defines how to plan, build, review and release a Facade Framework version, and what each role does. These
pages take precedence over other repository documents on release work.

Read this page before you start release work. Then read your [handbook](#files). The
[engineering rules](../islands/engineering.md) for builds, tests, safety and compatibility apply to all work. The
[change register](../changes/README.md) records each version's changes. Facade Extension and Facade IDE keep their own
release pages until they adopt this process.

## Stages

| Stage | Who | Starts when | Done when | Rules |
| --- | --- | --- | --- | --- |
| Open | TPM | The previous version is merged into `main` | `release/framework-<version>` exists, its first commit sets the version, its draft pull request runs CI | REL-1, REL-2 |
| Scope | Release Manager, TPM, owner | The branch is open | `changes/<version>.md` lists every item with its record, DRI and model, and the owner approves it | REL-6 to REL-9 |
| Build | DRIs, Release Manager | Scope freeze | Every item is integrated on the release branch with its evidence | REL-10 to REL-14 |
| Code freeze | Release Manager | Every item is integrated | Only review and acceptance fixes enter from here | REL-15 |
| Review | Reviewers, DRIs | Code freeze, while the release pull request's checks run | Every blocker is closed and all major findings are closed except those the owner chose not to fix | REL-16, REL-17 |
| Additional testing, when requested | DRI | At the stage the owner specifies for this release | Evidence delivered to the TPM for the owner | REL-17, REL-29 |
| Pre-release | Release Manager | Review has ended, every record in scope is Verified, the release pull request is green on its head and the owner approves the tag | A signed GitHub Pre-release exists for the head | REL-18 to REL-21 |
| Acceptance | Owner | The Pre-release exists | The owner accepts or rejects the Pre-release. Rejection returns the work to Build | REL-22 |
| Publish | Owner, Release Manager | The owner accepts | The owner has merged the release pull request; the same assets are published | REL-23 |
| Close | Release Manager, TPM | Publish | Records are Released, durations recorded, branches removed, the next branch open | REL-24 |

## Files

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

## Words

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

## Writing a finding

Report the head you reviewed, what you checked and how, and any checks you could not make and why. Give the
findings by severity. Report your coverage even if you found no defects.

Write each finding in your working file in this form:

```markdown
### <reviewer>-<n>: <one-line statement of the defect>

- **Severity:** blocker | major | minor
- **Where:** <file> `<symbol>`, at commit <short hash>
- **What goes wrong:** <inputs or state> → <wrong result, crash or exposure>
- **Evidence:** <reproduction steps and result, or the code path>
- **Seen:** <where and when it happened> | read from the code
- **Rule:** <rule IDs or the approval it breaks, if any>
- **Suggested fix:** <optional, one or two sentences>
```

A blocker is fixed before the Pre-release. A major finding is fixed in the release unless the owner decides against
a fix. A minor finding is fixed when the cost is low. A problem that no one has observed is fixed only if it is a
security vulnerability or causes data loss in normal use (ENG-1). If a problem is left unfixed and users
can notice it, describe it as a known limit in the specification.

## Related pages

- Release notes: [release notes and changelogs](../../process/release.md).
- The release workflow's prepare, mirror and publish: [CI](../../process/ci.md) and
  `.github/workflows/extension-release.yml`.
