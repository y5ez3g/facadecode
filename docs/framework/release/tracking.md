# Tracking

## Guide

This page explains how to track release progress, estimate time and plan quota. The tracker is a working file
(ENG-11) and lives outside the repository. This page defines only its format. The TPM maintains it. The RM updates
the rows for its release.

### The tracker

Give each item a row. Add rows for the release's own steps: rebase onto `main`, code freeze, review, Pre-release,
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

An estimate names comparable work and cites its recorded duration (REL-25), such as "45 minutes: the 0.0.4 rebase
onto `main` took 45 minutes on 2026-12-02". When nothing comparable is recorded, say so and give a wide range. A finished
item's Took column supplies the duration for the next estimate.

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

- Plan quota with the scope. The version file names the model and effort for every role and item (REL-26). Use
  cheaper settings for clear items. Keep the most capable settings for the RM, Senior Engineers and Reviewers.
- All agents on an account share its quota. Thirty agents using the most capable model once used five hours of quota
  in under one. Check the remaining quota before starting agents and at each milestone.
- When quota runs low, tell the owner before it runs out. Give the remaining share and the hourly rate measured from
  two readings.
- After switching an account, restart every running session of that CLI. A running session keeps the old login and
  fails when it next refreshes it.

### Machines

Before starting real-device work, book machine time in the working machine schedule. Free that time when the work
ends. Builds that use every core on a shared machine skew another agent's timing runs. Check for them first.

## Reference

- Rules: REL-25 and REL-26 in [process.md](process.md#reference).
- The working-file rule: ENG-11 in [engineering](../islands/engineering.md#docs-and-working-files).
