# Release pitfalls

## Guide

What went wrong in Facade Framework 0.0.1 to 0.0.4, what it cost, and the rule that now prevents it. Read this before
your first release; add to it when something new goes wrong.

### Scope and approvals

| What happened | Effect | Rule now |
| --- | --- | --- |
| Visible texts, a command's output and a message header line, reached a release without the owner approving the words. | The texts had to be reverted in the next version. | REL-11; the User-facing changes review area |
| An agent called a text approved because an earlier version had shipped it. | Unapproved wording was defended instead of being asked about. | [approvals.md](approvals.md#how-a-decision-is-recorded): shipping is not approval |
| Problems were written up as known issues instead of being decided. | The release would have shipped problems nobody had chosen to keep. | REL-8 |
| Items the owner had decided against came back as proposals. | The owner's time was spent deciding them again. | REL-7 |

### Branches and history

| What happened | Effect | Rule now |
| --- | --- | --- |
| Two release lines, Framework and Extension, started from the same tag; the later one fell 46 commits behind `main`. | Its pull request conflicted, and `main` had renamed rule IDs that its commits cited. | REL-1, REL-4 |
| The version was raised in a separate pull request on release day. | An extra pull request and CI run on the critical path. | REL-1 |
| Dozens of work branches were pushed and left without pull requests. | Nobody could tell which branches mattered. | REL-5 |
| `main` moved while a rebase onto it was in progress. | The rebase had to be done twice. | REL-4: rebase, check, then confirm `main` has not moved before pushing |

### Estimates and quota

| What happened | Effect | Rule now |
| --- | --- | --- |
| Estimates such as "13 to 21 hours" were given with no record behind them. | Plans could not be trusted. | REL-25 |
| One account's quota ran out at night with every agent on it. | All work stopped until the quota reset. | REL-26; [tracking.md](tracking.md#quota) |
| After an account switch, running sessions kept the old login. | They failed with an authentication error when they next refreshed it, one by one. | REL-26: restart every running session after a switch |
| After a restart, a CLI took about two minutes to start, and messages sent meanwhile were withdrawn. | Tasks had to be resent. | Wait for the restarted agent to show its prompt before sending |

### Builds and measurements

| What happened | Effect | Rule now |
| --- | --- | --- |
| Worktrees with build directories filled the disk. | Builds failed. | ENG-15; delete finished worktrees by literal path |
| Worktrees at different commits shared one build directory. | Tests ran against stale builds and passed falsely. | Share a build directory only between worktrees at the same commit |
| Performance was measured on a lab build with a different C library from the released packages. | Numbers that did not hold for the released packages. | Measure the packages CI builds |
| Long temporary paths made socket and session tests fail. | False test failures. | Run tests with a short `TMPDIR` |
| Several all-core builds ran on one machine during a timing run. | Skewed timings. | [tracking.md](tracking.md#machines) |

### Working unattended

| What happened | Effect | Rule now |
| --- | --- | --- |
| A command at night raised a permission prompt that nobody could answer. | The agent waited for hours. | Unattended agents use no command that asks for permission, and never approve a prompt for someone else |
| An agent stopped while holding the only copy of its progress in a message. | Its successor started over. | ENG-32; every handover in a file |

## Reference

- Rules: [process.md](process.md#reference).
- Engineering pitfalls that are not about releases: [engineering](../islands/engineering.md#pitfalls).
