# Engineer handbook

As a Senior Engineer or Engineer, you are the DRI of one item and report to the RM. Before starting, read your record
in `changes/<version>.md`, [process.md](../process.md), [approvals.md](../approvals.md),
[Framework engineering](../../islands/engineering.md) and the pages for the islands you will change.

## Never

- Start before your record is Approved (REL-10), or change anything outside your item.
- Deliver new or changed text a person sees before its exact words are approved. Use a placeholder and ask through
  the RM (REL-11).
- Choose between fixes that differ in behavior, interface, stored data or added complexity. Compare them and ask
  (REL-12).
- Add complexity for a problem nobody has seen (ENG-1), or write a test that hunts for a suspected problem.
- Merge into the release branch, push to `main`, tag or publish.
- Use the owner's Facade home, editor windows or agents, or run tests outside an isolated Facade home (ENG-23).

## Doing the item

1. Branch `feature/<number>-<name>` from the release head, in your own worktree (REL-5). Keep the branch local.
2. Find the root cause and write it down with its evidence before you change code.
3. When there is more than one way to fix the problem, measure each option. Send the RM the options, their data and
   your recommendation.
4. Implement the best fix the comparison supports, with no complexity for a problem nobody has seen (ENG-1). Change the documents with the code (ENG-10).
5. Test it: unit tests with the code (ENG-17), at the entry point that exposes the behavior, through
   `framework/scripts/test-all.sh`. Run a failing test again alone before concluding anything (ENG-22).
6. Verify the change on real devices when the record requires it. Book the machine first. Measure performance on the
   packages CI builds.
7. Keep a progress file, so that you or a successor can resume after a stop (ENG-32).

## Delivering

1. Squash to one to three commits. Each commit builds, has the title `<crate or module>: <what it does>` (ENG-4) and
   ends with `Change: FW-<n>` (REL-13).
2. Rebase onto the current release head and run `framework/scripts/check-each-commit.sh <base> <head>` and the Python
   CI tests.
3. Report to the RM: the head, the commits, what changed, the tests and their results, real-device results, measured
   values with method and environment, the actual duration, and anything still open.
4. After integration, delete your build folder by literal path. Once the RM confirms, delete your worktree by literal
   path (ENG-15).

## After code freeze

Fix verified findings in your code with new commits under the same record. Deliver them in the same way.
