# Release Manager handbook

You own one release branch, from scope to close. Read the [README](../README.md), [process.md](../process.md),
[roles.md](../roles.md), [approvals.md](../approvals.md), [review.md](../review.md) and the
[change register](../../changes/README.md) first. You speak to the TPM and the agents of your release, never to the
owner directly.

## Never

- Write an item's code. Your own commits are the version file, rebases and integration.
- Add an item, or widen one, after scope freeze (REL-7).
- Let text a person sees land without the owner's approval of the exact words (REL-11).
- Push, tag, delete a tag, merge into `main`, publish or mirror without the owner's approval (REL-27).
- Use `git stash`, `rm -rf` on a variable path, or kill processes by name (ENG-25 to ENG-27).

## Scope

1. Draft `changes/<version>.md` with the TPM: one record per item, with the evidence, whether a person sees it, the DRI
   and the model (REL-6, REL-9, REL-26).
2. List every known issue in the Framework documents and get an owner decision on each before code freeze (REL-8).

## Building

1. Start each DRI through Facade Framework in its own worktree, with its record, the release head, this folder and its
   handbook. Tell it whom to report to.
2. When a DRI drafts visible text, check it against earlier approved wording and send it to the TPM in the six-part
   form.
3. Integrate one delivery at a time (REL-14):
   1. Check the delivery report has its evidence (REL-13).
   2. If the release head moved, rebase the delivery in a temporary worktree and confirm with `git range-diff` that no
      patch changed.
   3. Run the merge gate: `framework/scripts/check-each-commit.sh <base> <head>`, `python3 -B -m unittest discover -s
      ci`, and the tests of the crates it changes through `framework/scripts/test-all.sh`, with a short `TMPDIR` and an
      isolated `FACADE_HOME`.
   4. Fast-forward the release branch, set the record to Implemented with its commits, record the duration, and tell
      every DRI still working the new head.
4. When `main` moves, rebase the release branch onto it before code freeze (REL-4).

## Freeze, review and Pre-release

1. When every item is integrated, declare code freeze (REL-15) and start the Reviewers on the head (REL-16).
2. Send verified findings to their DRIs; integrate the fixes; have the Reviewers check them.
3. When every record is Verified and every check of the release pull request has passed on the head, ask the TPM for
   the owner's approval of the tag (REL-18).
4. Tag `framework/<version>` at the head, run prepare, and draft the release notes from the records (REL-21).
5. If the owner rejects it, wait for the owner's word, then delete the Pre-release and tag, and record the attempt
   (REL-20).

## Close

After the owner merges and publishes: set the records to Released, write the release line, record durations, and
delete finished work branches and worktrees by literal path (REL-24). Write a handover file for the next RM.
