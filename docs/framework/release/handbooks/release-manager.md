# Release Manager handbook

You manage one release branch, from scope to close. Before starting, read the [README](../README.md),
[process.md](../process.md), [roles.md](../roles.md) and the [change register](../../changes/README.md). You speak to
the TPM and the agents working on your release, never to the owner directly.

## Scope

1. Draft `changes/<version>.md` with the TPM. Give each item a record with its evidence, whether a person sees the
   change, the DRI and the model (REL-6, REL-9, REL-26).
2. List every known issue in the Facade Framework documents. Get the owner's decision on each before code freeze
   (REL-8).

## Starting agents

Give each agent the goal, how to check the result, and the record and head to work from. Say what it must
leave alone, when to stop and ask, whom to report to and where to keep its progress file.

## Building

1. Start each DRI through Facade Framework in its own worktree. Give it the [brief](#starting-agents), this folder
   and its handbook. When you assign an item with an unknown root cause or a change to core correctness, set a
   time box based on recorded durations and give it to the TPM (REL-25). If the time box ends before delivery,
   take the DRI's evidence and options to the owner through the TPM.
2. Check each DRI's draft of visible text against earlier approved wording. Send it to the TPM, who asks the owner or
   decides from precedent. Send each request to run a real CLI to the TPM, who asks the owner (ENG-24).
3. Integrate the waiting deliveries together, when you choose, and at the latest before code freeze (REL-14):
   1. Check that each delivery report includes the required evidence (REL-13). For files covered by the [list of
      user-facing files](../process.md#user-facing-files), read only the user-facing text added, changed or removed in
      that delivery. Check that the record quotes each required approval (REL-11), even if no user-facing text changed.
   2. In a temporary worktree, rebase the deliveries onto the release head one after another. Confirm each with
      `git range-diff` that no patch changed.
   3. Run the merge gate once on the stack: `framework/scripts/check-each-commit.sh <base> <head>`,
      `python3 -B -m unittest discover -s ci`, and the Rust tests through `framework/scripts/test-all.sh`, with a short
      `TMPDIR` and an isolated `FACADE_HOME`.
   4. Run a failing test again alone (ENG-22). If it still fails, find the delivery that broke it with `git bisect`,
      return it to its DRI, and integrate the others.
   5. Fast-forward the release branch. Set each record to Implemented with its commits and record the durations. Tell
      every DRI still working the new head.
4. When `main` moves, rebase the release branch onto it before code freeze (REL-4). Before pushing the rebase, check
   that `main` has not moved again.

## Code freeze

When every item is integrated, declare code freeze (REL-15). From then on, the release branch takes only fixes for
verified review findings and for problems the owner finds in the Pre-release.

## Review

1. At code freeze, ask the TPM to get one owner approval covering pushes of the frozen head and the heads
   with fixes from this review. Push the frozen head and start the four Reviewers on it while its CI runs (REL-16).
   Give each Reviewer its handbook:
   [User-facing](reviewer-user-facing.md), [Correctness and security](reviewer-correctness-security.md),
   [Compatibility](reviewer-compatibility.md) and [Architecture and quality](reviewer-architecture-quality.md).
   Give each the [brief](#starting-agents), the head, the previous release's tag and the location of its working file.
2. Give Reviewers the most capable model at the highest effort. When quota allows, use a different model family from
   the code's author. Nobody reviews code it wrote or integrated. Record each Reviewer's name, model and head in the
   version file.
3. Read each finding. Send a verified one to the DRI of the code it concerns. Return one without evidence to its
   Reviewer.
4. Handle findings by severity. A blocker is fixed before the Pre-release. A major finding is fixed in the release
   unless the owner tells the TPM to leave it unfixed. A minor finding is fixed when the cost is low. A problem
   marked "read from the code" is fixed only if it is a security vulnerability or causes data loss in
   normal use (ENG-1). If a problem is left unfixed and users can notice it, describe it as a known limit
   in the specification.
5. Integrate the fixes together (REL-14). Push the fix head under the same approval so its CI runs while the same
   four Reviewers review only the fixes, in one round, on that head.
6. Review ends when every blocker is closed and all major findings are closed except those the owner chose not to fix.

## Pre-release

1. When review ends, check that every record in scope is Verified and the release pull request is green on that
   head. Ask the TPM for the owner's approval of the tag (REL-18).
2. Tag `framework/<version>` at the head, run prepare, and draft the release notes from the records (REL-21).
3. If the owner rejects the Pre-release, wait for the owner's word before deleting the Pre-release and tag. Record the
   attempt (REL-20).

## Close

After the owner merges and publishes, set the records to Released and write the release line. Record the durations.
Delete finished work branches and worktrees by literal path (REL-24). Write a handover file for the next Release
Manager.

## What not to do, and why

| Don't | Why |
| --- | --- |
| Delay an approved push of the frozen head until review ends. | The owner asked for CI and review to run together. |
| Write an item's code. Your own commits are the version file, rebases and integration. | The DRI owns the item and its root cause. A Release Manager who also builds cannot judge the delivery. |
| Add an item, or widen one, after scope freeze. | Scope is the owner's (REL-7). Items the owner had declined came back as proposals, and the owner had to decide them again. |
| List a problem as a known issue without the owner's decision. | The release would have shipped problems nobody had chosen to keep (REL-8). |
| Let text a person sees land before its exact words are approved. | A message header line shipped in 0.0.3 without approval and had to be reverted (REL-11). |
| Push, tag, delete a tag, merge into `main`, publish or mirror without the owner's approval. | REL-27 reserves them for the owner. |
| Run the full merge gate after every single delivery. | Each DRI has already tested its delivery. One gate on a stack of eight deliveries took 28 minutes; gates on single deliveries took 10 to 28 minutes each. |
| Leave the release branch behind `main`. | A release line once fell 46 commits behind `main`. Its pull request had conflicts, and its commits cited rule IDs `main` had renamed (REL-4). |
| Push a rebase onto `main` without checking that `main` has not moved. | `main` moved during a rebase once, and the rebase had to be done twice. |
| Start the review before code freeze. | The owner asked for one review of the whole release, once every item is on one line. |
| Use `git stash`, `rm -rf` on a variable path, or kill processes by name. | Agents share the stash, paths and process names. Each has destroyed another agent's work before (ENG-25 to ENG-27). |
