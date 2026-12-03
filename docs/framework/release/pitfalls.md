# Release pitfalls

## Guide

This page records mistakes from Facade Framework 0.0.1 to 0.0.4, their cost and the rules that prevent them. Read it
before your first release. Add an entry when a new problem occurs.

### Scope and approvals

| What happened | Effect | Rule now |
| --- | --- | --- |
| A message header line shipped in 0.0.3 without the owner's approval of its words, and a new command was built without approval. | The header returns to its 0.0.2 form in 0.0.4, and the command was dropped. | REL-11; the User-facing changes review area |
| An agent called a text approved because an earlier version had shipped it. | Unapproved wording was defended instead of submitted for approval. | [approvals.md](approvals.md#how-a-decision-is-recorded): shipping is not approval |
| Problems appeared as known issues without a decision. | The release would have shipped problems nobody had chosen to keep. | REL-8 |
| Items the owner had decided against came back as proposals. | The owner had to spend time deciding them again. | REL-7 |

### Branches and history

| What happened | Effect | Rule now |
| --- | --- | --- |
| The Facade Framework and Facade Extension release lines started from the same tag. The later one fell 46 commits behind `main`. | Its pull request had conflicts. Its commits cited rule IDs that `main` had renamed. | REL-1, REL-4 |
| The version number increased in a separate pull request on release day. | The release had to wait for an extra pull request and CI run. | REL-1 |
| Dozens of work branches were pushed and left without pull requests. | Nobody could tell which branches mattered. | REL-5 |
| `main` moved while a rebase onto it was in progress. | The rebase had to be done twice. | REL-4: rebase, check, then confirm `main` has not moved before pushing |

### Estimates and quota

| What happened | Effect | Rule now |
| --- | --- | --- |
| Estimates such as "13 to 21 hours" had no recorded durations to support them. | Plans could not be trusted. | REL-25 |
| One account's quota ran out at night with every agent on it. | All work stopped until the quota reset. | REL-26; [tracking.md](tracking.md#quota) |
| After an account switch, running sessions kept the old login. | Each session failed with an authentication error when it next refreshed the login. | REL-26: restart every running session after a switch |
| A CLI took about two minutes to start after a restart. Messages sent during that time were withdrawn. | Tasks had to be resent. | Wait for the restarted agent to show its prompt before sending |

### Builds and measurements

| What happened | Effect | Rule now |
| --- | --- | --- |
| Worktrees and their build folders filled the disk. | Builds failed. | ENG-15; delete finished worktrees by literal path |
| Worktrees at different commits shared one build folder. | Tests ran against stale builds and passed falsely. | Share a build folder only between worktrees at the same commit |
| Performance measurements used a lab build whose C library differed from the released packages. | The measurements did not represent the released packages. | Measure the packages CI builds |
| Long temporary paths made socket and session tests fail. | False test failures. | Run tests with a short `TMPDIR` |
| Several builds used every core on one machine during a timing run. | Skewed timings. | [tracking.md](tracking.md#machines) |

### Working unattended

| What happened | Effect | Rule now |
| --- | --- | --- |
| A command at night raised a permission prompt that nobody could answer. | The agent waited for hours. | Unattended agents use no command that asks for permission, and never approve a prompt for someone else |
| An agent stopped with the only copy of its progress stored in a message. | Its successor started over. | ENG-32; every handover in a file |

## Reference

- Rules: [process.md](process.md#reference).
- Engineering pitfalls that are not about releases: [engineering](../islands/engineering.md#pitfalls).
