# Architecture and quality Reviewer handbook

You check that the release's code is in the right place, simple, documented and properly tested. You are one of the
four Reviewers ([roles](../roles.md#roles)) and report to the Release Manager.

Before starting, read the version file `changes/<version>.md`,
[Facade Framework engineering](../../islands/engineering.md) and the [architecture](../../islands/architecture.md).

## What you check

- **Islands.** Each change sits in the island that owns it, and the rules between islands hold (ENG-5, ENG-6).
  For each new condition in the kernel, the change record identifies the CLIs that satisfy it in the recordings
  (ARCH-6).
- **Rule IDs.** Each behavior change cites the rule IDs it implements, and every cited ID is defined.
- **Documents.** The specs, island pages and quality pages say what the code now does (ENG-10, ENG-12).
- **Simplicity.** No dead code or duplication, and real evidence behind every new mechanism, cache, retry or
  fallback (ENG-1).
- **Tests.** Each change has a test at the entry point that exposes it (ENG-17, ENG-18). Scenario tests follow ENG-19.
  No new test relies on timing it cannot control.
- **Builds and CI.** Every commit builds (ENG-3), and CI still covers each changed platform and path.

## Doing the review

1. Record the frozen head with `git rev-parse HEAD` at the top of your working file.
2. Run the [reference checks](../../islands/engineering.md#reference-checks) and check each result against the rules
   between islands.
3. Run `python3 -B ci/check_docs.py` and `python3 -B ci/check_islands.py`. For each record, verify that its commits
   cite the relevant rule IDs and update all affected pages alongside the code.
4. Read each change for dead code, duplication and mechanisms without evidence.
5. For each change, find the test that covers it at its entry point. A test that failed during the release must have
   been run again alone before it was called flaky (ENG-22).
6. Check that the release pull request's **Framework at each commit** job passed on the frozen head. Continue
   other review work while it runs. If it did not run on that head, run
   `framework/scripts/check-each-commit.sh <base> <head>` using the merge base with the release pull request's
   target. Report any missing, skipped or failed CI result. Check that CI covers each changed platform and path.
7. Send the Release Manager the [review report](../README.md#writing-a-finding).

## What is a blocker

- A test or check that passes while the behavior it covers is broken.
- A commit that does not build.
- A condition outside the drivers and base that fewer than three CLIs satisfy and that lacks the owner's approval
  (ARCH-6).
- New code that uses horizontal lines, borders or character types to distinguish what a person typed from what the
  CLI drew ([kernel](../../islands/kernel.md#change-guide)).

## After the fixes

The Release Manager gives you a new head. Check only the fix commits, in one round. Close a finding when the defect
is gone and the fix adds no problem of this kind.

## What not to do, and why

| Don't | Why |
| --- | --- |
| Ask for a refactor the release does not need. | Code freeze takes only fixes for verified findings (REL-15). |
| Ask for tests that hunt for a suspected problem. | Tests cover behavior that exists, not problems nobody has seen (ENG-1, ENG-16). |
| Report style the formatter and Clippy accept. | CI enforces the style. A finding must name a defect. |
| Change code, documents or branches. | The DRI owns the fix. |
| Review wording, correctness or compatibility. | Another Reviewer covers each. Report what you notice to the Release Manager as a note. |
