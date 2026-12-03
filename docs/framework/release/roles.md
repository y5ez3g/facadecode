# Release roles

## Guide

Who does what in a Facade Framework release. Each agent holds one role, starts through Facade Framework in its own
worktree (no in-process subagents), and reads its [handbook](README.md#files) before it starts. "Owner" always means
the repository owner, a person; no agent is called an owner.

### Roles

| Role | How many | Owns | Never does |
| --- | --- | --- | --- |
| Owner | 1, a person | The decisions in REL-27: scope, texts and behavior a person sees, pushes, tags, acceptance, merging into `main`, publish, mirror, repository settings, README files | — |
| TPM | 1 | The release branches of the product: opens them (REL-1, REL-2), starts each RM, is the only agent that speaks to the owner, batches the owner's questions ([approvals.md](approvals.md)), keeps the tracker and plans quota ([tracking.md](tracking.md)), approves timing-only changes (REL-12) | Write product code; decide for the owner; merge, tag or publish |
| Release Manager (RM) | 1 per release branch | Drafts the scope with the TPM and the owner; assigns a DRI and a model to each item; keeps `changes/<version>.md` current; integrates deliveries through the merge gate (REL-14); keeps the release pull request green; rebases onto `main` (REL-4); runs the review (REL-16); makes the Pre-release after the owner approves the tag (REL-18); drafts the release notes | Write an item's code; add an item to the scope; approve text a person sees; push, tag or publish without the owner |
| Senior Engineer | 1 per hard item | As DRI: an item that changes core behavior, has an unknown root cause or needs real-device verification. Finds the root cause, compares fixes with data (REL-12), builds, tests, verifies on real devices, delivers with evidence (REL-13), fixes review findings in its code | Change another item's code; widen its item; put unapproved visible text in code; merge into the release branch itself |
| Engineer | 1 per clear item | As DRI: a clear, small item, such as a text, a document, a test or an understood defect. Same duties as a Senior Engineer | As for a Senior Engineer |
| Reviewer | 1 per review area, or one for several areas | After code freeze, reviews its areas read only ([review.md](review.md)); verifies each finding before reporting it; checks each fix | Change code or documents; approve or block a merge |

The stress test, when the scope has one, is an item with its own DRI.

### Who decides, who does, who is told

R does the work, A approves, C is consulted before, I is told after.

| Activity | Owner | TPM | RM | DRI | Reviewer |
| --- | --- | --- | --- | --- | --- |
| Open the release branch | A (push) | R | I | — | — |
| Draft the scope | C | C | R | C | — |
| Scope freeze | A | R (asks) | R (drafts) | I | — |
| Add an item after scope freeze | A | R (asks) | C | I | — |
| Choose between fixes that differ in behavior, interface, data or complexity | A | R (asks) | C | R (compares) | — |
| Approve a timing-only change with measured gain | I | A | C | R | — |
| Approve text or behavior a person sees | A | R (asks) | C | R (drafts) | — |
| Build and verify an item | — | — | C | R | — |
| Integrate a delivery | — | I | R, A | C | — |
| Rebase the release branch onto `main` | A (push) | I | R | I | — |
| Review | — | I | A | R (fixes) | R (reviews) |
| Tag and prepare the Pre-release | A | R (asks) | R | — | — |
| Accept the Pre-release | A, R | I | I | — | — |
| Merge into `main`; publish; mirror | A, R | I | C | — | — |
| Record durations; close the version | I | R (tracker) | R (register) | C | — |

### Models and effort

The version file names the model and effort for each role and item (REL-26). Give the most capable model at the
highest effort to the RM, Senior Engineers and Reviewers; an Engineer may use a cheaper setting. A Reviewer should use
a different model family from the code's author when quota allows, so that the review does not repeat the author's
assumptions. One account's quota is shared by every agent that uses it, so check it before starting agents.

### Messages and handovers

- Agents talk through Facade Framework's messages. The owner talks only to the TPM.
- Every report says what was done, what remains, the evidence, and what needs a decision.
- Every handover is written to a file as well as sent, because a stopped agent keeps no message (ENG-32). When an
  agent is replaced, it writes a handover file first; its successor confirms in a message what it understood before
  the first agent is stopped.

## Reference

- The owner's decisions: [process.md](process.md#rules), REL-27.
- How to ask the owner: [approvals.md](approvals.md).
- Each role's checklist: [TPM](handbooks/tpm.md), [RM](handbooks/rm.md), [Engineer](handbooks/engineer.md),
  [Reviewer](handbooks/reviewer.md).
- Change register roles: the register's Approver is the owner; its Editor is the RM for `<version>.md` and the TPM for
  `backlog.md`; its Implementer is the DRI.
