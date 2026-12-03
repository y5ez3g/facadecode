# Tracking

## Guide

How a release's progress is tracked, how time is estimated, and how quota is planned. The tracker is a working file
(ENG-11): it lives outside the repository, and only its format is fixed here. The TPM owns it; the RM updates the rows
of its release.

### The tracker

One row per item, plus rows for the release's own steps: rebase onto `main`, code freeze, review, Pre-release,
acceptance and publish.

| Column | Content |
| --- | --- |
| Item | The record ID and title |
| DRI | The agent's name and address |
| Model | Model and effort |
| Status | The record's status, and in a few words what is happening now |
| Waiting for | A person, a machine, a CI run or nothing |
| Started | Time from `date` when the DRI began |
| Estimate | A range, and the recorded duration it is based on |
| Done | Time from `date` when the item was integrated |
| Took | Done minus Started |

Write every time from `date`, never from memory. Update a row when its status changes, not on a schedule.

### Estimates

An estimate cites a recorded duration of comparable work and names it (REL-25), such as "45 minutes: the 0.0.4 rebase
onto `main` took 45 minutes on 2026-12-02". When nothing comparable is recorded, say so and give a wide range. When an
item finishes, its Took column is the record the next estimate uses.

Durations recorded so far:

| Work | Took | Recorded |
| --- | --- | --- |
| Pull request CI, Linux jobs | about 35 minutes | 2026-12 |
| Pull request CI, macOS jobs | about 85 minutes | 2026-12 |
| Release workflow prepare, packaging | about 20 minutes | 2026-12 |
| Release workflow publish | about 3 minutes | 2026-12 |
| A small fix with its tests, one DRI | 29 to 51 minutes | 0.0.4, 2026-12-02 |
| Rebase a 52-commit release branch onto `main`, with checks | 45 minutes | 0.0.4, 2026-12-02 |
| Reconstruct four versions of change records from history, 3,118 lines | 1 hour 27 minutes | 2026-12-02 |

### Quota

- With the scope, the version file names the model and effort for every role and item (REL-26). Use the cheaper
  settings for clear items, and keep the most capable for the RM, Senior Engineers and Reviewers.
- One account's quota is shared by all its agents. Thirty agents of the most capable model once used five hours of
  quota in under one. Check the remaining quota before starting agents and at each milestone.
- When quota runs low, tell the owner before it runs out, with the remaining share and the hourly rate measured from
  two readings.
- After an account is switched, restart every running session of that CLI: a running session keeps the old login and
  fails when it next refreshes it.

### Machines

Real-device work books machine time in the working machine schedule before it starts, and frees it when it ends.
Builds that use every core on a shared machine skew another agent's timing runs; check for them first.

## Reference

- Rules: REL-25 and REL-26 in [process.md](process.md#reference).
- The working-file rule: ENG-11 in [engineering](../islands/engineering.md#docs-and-working-files).
