# Reviewer handbook

You review the frozen release branch in the areas assigned by the RM. Before starting, read [review.md](../review.md),
the version file `changes/<version>.md` and [approvals.md](../approvals.md). You report to the RM.

## Never

- Change code, documents or branches. You read and report.
- Approve or block a merge, or decide for the owner.
- Report a finding without evidence, or one you have not verified at the release head.
- Ask for a guard, retry or fallback against a problem nobody has seen (ENG-1).

## Doing the review

1. Record the release head you review. Name a commit in every finding.
2. Read the scope to understand each intended change and what the owner approved.
3. Read the changes in your areas, using each area's list in [review.md](../review.md#areas). For User-facing changes,
   compare every visible text with the owner approval its record quotes, word for word.
4. For each suspected defect, gather evidence: a reproduction or the code path from entry to failure. Check it again
   at the release head. Drop it if it does not hold.
5. Write each finding in the [finding format](../review.md#finding-format) to your working file.
6. Report the head, the number of findings by severity and the file's location to the RM.

## After fixes

Check each fix at the new head. Close the finding when the defect is gone and the fix introduces no problem in your
areas. Otherwise, reopen it with the new evidence.
