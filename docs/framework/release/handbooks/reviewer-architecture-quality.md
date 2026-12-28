# Architecture and quality Reviewer handbook

You check that the release's code is in the right place, simple, documented and properly tested. You are one of the
four Reviewers ([roles](../roles.md#roles)) and report to the Release Manager.

Before starting, read the version file `changes/<version>.md`,
[Facade Framework engineering](../../islands/engineering.md) and the [architecture](../../islands/architecture.md).

## What you check

- **Islands.** Each change sits in the island that owns it, and the rules between islands hold (ENG-5, ENG-6).
- **Rule IDs.** Each behavior change cites the rule IDs it implements, and every cited ID is defined.
- **Documents.** The specs, island pages and quality pages say what the code now does (ENG-10, ENG-12).
- **Simplicity.** No dead code or duplication, and real evidence behind every new mechanism, cache, retry or
  fallback (ENG-1).
- **Tests.** Each change is tested at the entry point that exposes it (ENG-17, ENG-18), scenario tests use only the
  protocol and the programs (ENG-19), and no new test depends on timing it does not control.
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
7. Send the Release Manager the [review report](#writing-a-finding).

## Writing a finding

Report the head you reviewed, what you checked and how, and any checks you could not make and why. Give the
findings by severity. Report your coverage even if you found no defects.

Write each finding in your working file in this form:

```markdown
### <reviewer>-<n>: <one-line statement of the defect>

- **Severity:** blocker | major | minor
- **Where:** <file> `<symbol>`, at commit <short hash>
- **What goes wrong:** <inputs or state> → <wrong result, crash or exposure>
- **Evidence:** <reproduction steps and result, or the code path>
- **Seen:** <where and when it happened> | read from the code
- **Rule:** <rule IDs or the approval it breaks, if any>
- **Suggested fix:** <optional, one or two sentences>
```

A blocker is fixed before the Pre-release. A major finding is fixed in the release unless the owner decides against
a fix. A minor finding is fixed when the cost is low. A problem that no one has observed is fixed only if it is a
security vulnerability or causes data loss in normal use (ENG-1). If a problem is left unfixed and users
can notice it, describe it as a known limit in the specification.

## What is a blocker

- A test or check that passes while the behavior it covers is broken.
- A commit that does not build.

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
