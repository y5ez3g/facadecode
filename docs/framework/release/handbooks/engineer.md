# Engineer handbook

For a Senior Engineer or an Engineer who is the DRI of one item. Read your record in `changes/<version>.md`,
[process.md](../process.md), [approvals.md](../approvals.md), [Framework engineering](../../islands/engineering.md) and
the pages of the islands you change first. You report to the RM.

## Never

- Start before your record is Approved (REL-10), or change anything outside your item.
- Put new or changed text a person sees into code before the owner approves the exact words; use a placeholder and ask
  through the RM (REL-11).
- Choose between fixes that differ in behavior, interface, stored data or added complexity; compare them and ask
  (REL-12).
- Add complexity for a problem nobody has seen (ENG-1), or write a test that hunts for a suspected problem.
- Merge into the release branch, push to `main`, tag or publish.
- Use the owner's own Facade home, editor windows or agents; run tests outside an isolated home (ENG-23).

## Doing the item

1. Branch `feature/<number>-<name>` from the release head, in your own worktree (REL-5). Keep the branch local.
2. Find the root cause and write it down with its evidence before you change code.
3. When there is more than one way to fix it, measure each and send the RM the options with their data and your
   recommendation.
4. Build it the simplest way that fixes the problem. Change the documents with the code (ENG-10).
5. Test it: unit tests with the code (ENG-17), at the entry point that exposes the behavior, through
   `framework/scripts/test-all.sh`. Run a failing test again alone before concluding anything (ENG-22).
6. Verify it on real devices when the record asks for it, booking the machine first. Measure performance on the
   packages CI builds.
7. Keep a progress file, so that you or a successor can resume after a stop (ENG-32).

## Delivering

1. Squash to one to three commits, each building, each titled `<crate or module>: <what it does>` (ENG-4) and ending
   with `Change: FW-<n>` (REL-13).
2. Rebase onto the current release head and run `framework/scripts/check-each-commit.sh <base> <head>` and the Python
   CI tests.
3. Report to the RM: the head, the commits, what changed, the tests and their results, real-device results, measured
   values with method and environment, the actual duration, and anything still open.
4. After integration, delete your build directory and, once the RM confirms, your worktree, by literal path (ENG-15).

## After code freeze

Fix the verified findings in your code as new commits under the same record, and deliver them the same way.
