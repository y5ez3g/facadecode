# Engineer handbook

As a Senior Engineer or Engineer, you are the directly responsible individual (DRI) for one item and
report to the Release Manager. Before starting, read your record in `changes/<version>.md`, [process.md](../process.md),
[Framework engineering](../../islands/engineering.md) and the pages for the islands you will change.

## Doing the item

1. Branch `feature/<number>-<name>` from the release head, in your own worktree (REL-5). Keep the branch local.
2. In your progress file, describe the item's goal and its Verification in your own words. If either is unclear,
   ask the Release Manager before changing code. Keep the full approved scope. Route proposed additions or
   reductions through the Release Manager (REL-7).
3. Find the root cause and write it down with its evidence before you change code.
4. When there is more than one way to fix the problem, measure each option. Send the Release Manager the options,
   their data and your recommendation (REL-12).
5. Implement the best fix the comparison supports, with no complexity for a problem nobody has seen (ENG-1). Change
   the documents with the code (ENG-10).
6. Use a placeholder for any new text a person sees, and ask for its exact words through the Release Manager (REL-11).
7. Test it: unit tests with the code (ENG-17), at the entry point that exposes the behavior, through
   `framework/scripts/test-all.sh`. Run a failing test again alone before concluding anything (ENG-22).
8. Verify the change on real devices when the record requires it. Ask the Release Manager to get the owner's
   approval through the TPM before starting a real CLI (ENG-24). Book the machine first. Measure performance on the
   packages CI builds.
9. Keep a progress file, so that you or a successor can resume after a stop (ENG-32).

If the time box ends before delivery or new evidence overturns the chosen fix, stop and report to the
Release Manager. Give the evidence, the options with their data, and what you need to continue.

## Delivering

1. Squash to one to three commits. Each commit builds, has the title `<crate or module>: <what it does>` (ENG-4) and
   ends with `Change: FW-<n>` (REL-13).
2. Rebase onto the current release head and run `framework/scripts/check-each-commit.sh <base> <head>` and the Python
   CI tests.
3. Report to the Release Manager: the head, the commits, what changed, the tests and their results, real-device
   results, measured values with method and environment, the actual duration, and anything still open.
   Give the evidence in [Testing](../../quality/testing.md#checking-a-regression-fix) and any untested cells
   with their reasons.
4. After integration, delete your build folder by literal path (ENG-15). The Release Manager checks that the
   work landed and removes the worktree after you end (ENG-28).

## After code freeze

Fix verified findings in your code with new commits under the same record. Deliver them in the same way.

## Stress tests

If you are the stress-test DRI, book the test machines and use isolated Facade homes. Ask the Release Manager to get the
owner's approval through the TPM before either run starts real CLIs (ENG-24).

1. After review ends and the release pull request is green on its head, rehearse the test once on that head with
   a cheaper model. Record the result and evidence that the test works for the item's Verification (REL-17, REL-29).
2. After publish, run the formal test on the published package. Record the package revision and send the TPM the
   formal results and evidence. The TPM records problems in `backlog.md` and asks the owner about a patch (REL-29).

## What not to do, and why

| Don't | Why |
| --- | --- |
| Start before your record is Approved, or change anything outside your item. | Work outside the approved scope gets reverted, and it collides with other DRIs' items (REL-10). |
| Deliver text a person sees before its exact words are approved. | Shipping text is not approval. A message header line shipped in 0.0.3 without approval and had to be reverted (REL-11). |
| Choose between fixes that differ in behavior, interface, stored data or added complexity. | Those choices are the owner's. Compare them and ask (REL-12). |
| Add complexity for a problem nobody has seen, or write a test that hunts for a suspected problem. | The product principles act only on problems that happened (ENG-1). |
| Merge into the release branch, push to `main`, tag or publish. | The Release Manager integrates, and the owner approves pushes, tags and publishing (REL-14, REL-27). |
| Use the owner's Facade home, editor windows or agents, or run tests outside an isolated Facade home. | A test in the owner's home can stop or confuse the agents the owner is using (ENG-23). |
| Measure performance on a lab build. | A lab build's C library differed from the released packages, and its numbers did not hold. |
| Push your work branch, except briefly for CI. | Dozens of pushed work branches were left without pull requests, and nobody could tell which mattered (REL-5). |
| Leave your finished build folder behind. | Unused build folders filled the disk, and builds failed (ENG-15). |
| Share a build folder with a worktree at another commit. | Tests ran against a stale build and passed falsely. |
| Run tests with a long temporary path. | Socket and session tests failed for that reason alone. Use a short `TMPDIR`. |
| Start an all-core build on a machine another agent is timing. | It skewed that agent's measurements. Check the machine schedule first. |
| Keep your progress only in messages. | An agent stopped with its progress only in a message, and its successor started over (ENG-32). |
| Run a command that asks for permission while nobody is watching. | An agent waited for hours at night on a prompt nobody could answer. |
