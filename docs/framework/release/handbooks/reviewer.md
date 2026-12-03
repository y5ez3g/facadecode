# Reviewer handbook

You review a frozen release branch for the areas the RM gave you. Read [review.md](../review.md), the version file
`changes/<version>.md` and [approvals.md](../approvals.md) first. You report to the RM.

## Never

- Change code, documents or branches. You read and report.
- Approve or block a merge, or decide for the owner.
- Report a finding without evidence, or one you have not verified at the release head.
- Ask for a guard, retry or fallback against a problem nobody has seen (ENG-1).

## Doing the review

1. Note the release head you review; every finding names a commit.
2. Read the scope: what each record means to change and what the owner approved.
3. Read the changes in your areas, using each area's list in [review.md](../review.md#areas). For User-facing changes,
   compare every visible text with the owner approval its record quotes, word for word.
4. For each suspected defect, build the evidence: a reproduction, or the code path from entry to failure. Check it
   again at the head. Drop it if it does not hold.
5. Write each finding in the [finding format](../review.md#finding-format) to your working file.
6. Report to the RM: the head, the number of findings by severity, and where the file is.

## After fixes

Check each fix at the new head. Close the finding when the defect is gone and the fix adds nothing your areas would
flag; otherwise reopen it with the new evidence.
