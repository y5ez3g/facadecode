# Release Manager handbook

You manage one release branch, from scope to close. Before starting, read the [README](../README.md),
[process.md](../process.md), [roles.md](../roles.md), [approvals.md](../approvals.md), [review.md](../review.md) and the
[change register](../../changes/README.md). You speak to the TPM and the agents working on your release, never to the
owner directly.

## Scope

1. Draft `changes/<version>.md` with the TPM. Give each item a record with its evidence, whether a person sees the
   change, the DRI and the model (REL-6, REL-9, REL-26).
2. List every known issue in the Facade Framework documents. Get the owner's decision on each before code freeze
   (REL-8).

## Building

1. Start each DRI through Facade Framework in its own worktree. Give it its record, the release head, this folder and
   its handbook. Tell it whom to report to.
2. Check each DRI's draft of visible text against earlier approved wording. Send it to the TPM in the six-part form.
3. Integrate the waiting deliveries together, when you choose, and at the latest before code freeze (REL-14):
   1. Check each delivery report has its evidence (REL-13).
   2. In a temporary worktree, rebase the deliveries onto the release head one after another. Confirm each with
      `git range-diff` that no patch changed.
   3. Run the merge gate once on the stack: `framework/scripts/check-each-commit.sh <base> <head>`,
      `python3 -B -m unittest discover -s ci`, and the Rust tests through `framework/scripts/test-all.sh`, with a short
      `TMPDIR` and an isolated `FACADE_HOME`.
   4. Run a failing test again alone (ENG-22). If it still fails, find the delivery that broke it with `git bisect`,
      return it to its DRI, and integrate the others.
   5. Fast-forward the release branch. Set each record to Implemented with its commits and record the durations. Tell
      every DRI still working the new head.
4. When `main` moves, rebase the release branch onto it before code freeze (REL-4).

## Freeze, review and Pre-release

1. When every item is integrated, declare code freeze (REL-15). Start the four Reviewers on the head and record them
   in the version file ([review.md](../review.md#who-reviews)).
2. Send verified findings to their DRIs. Integrate the fixes together, and have the same Reviewers review the fixes in
   one round.
3. When every record is Verified and every check of the release pull request has passed on the head, ask the TPM for
   the owner's approval of the tag (REL-18).
4. Tag `framework/<version>` at the head, run prepare, and draft the release notes from the records (REL-21).
5. If the owner rejects the Pre-release, wait for the owner's word before deleting the Pre-release and tag. Record the
   attempt (REL-20).

## Close

After the owner merges and publishes, set the records to Released and write the release line. Record the durations.
Delete finished work branches and worktrees by literal path (REL-24). Write a handover file for the next RM.

## What not to do, and why

| Don't | Why |
| --- | --- |
| Write an item's code. Your own commits are the version file, rebases and integration. | The DRI owns the item and its root cause. An RM who also builds cannot judge the delivery. |
| Add an item, or widen one, after scope freeze. | Scope is the owner's (REL-7). Items the owner declined came back as proposals before. |
| Let text a person sees land before its exact words are approved. | Unapproved texts shipped in 0.0.3 and had to be reverted (REL-11). |
| Push, tag, delete a tag, merge into `main`, publish or mirror without the owner's approval. | REL-27 reserves them for the owner. |
| Run the full merge gate after every single delivery. | Each DRI has already tested its delivery. One run on the stack finds conflicts between them in a fraction of the time. |
| Use `git stash`, `rm -rf` on a variable path, or kill processes by name. | Agents share the stash, paths and process names. Each has destroyed another agent's work before (ENG-25 to ENG-27). |
