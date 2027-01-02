# Facade Framework change register

Open the target version and search for the FW number.

[0.0.1](0.0.1.md) · [0.0.2](0.0.2.md) · [0.0.3](0.0.3.md) · [0.0.4](0.0.4.md) · [0.0.5](0.0.5.md) · [0.1.0](0.1.0.md) · [0.1.1](0.1.1.md) · [0.1.2](0.1.2.md)

## Record a decision

The Release Manager keeps one file per version. Give each independent decision the next unused FW
number across all versions. Never fill a gap or reuse a number. Move the ID with the change if its
target changes. Group related commits. A rename or an extra test for an existing change needs no new
item. Maintainers handle the records for [external contributions](../drivers/README.md#for-maintainers-and-agents-on-the-framework-release-team).

Use one row with `ID`, `Change` and `Status`. Name the CLI or platform if relevant and say what the person
will see. For internal work, state the result. While a decision is active, add at most ten lines below
the table. Describe the problem and the visible effect. For each approval, record the date, the approver
and the decision in English. Do not quote the approver.

```markdown
### FW-<n> · <outcome>

**Problem.** <What goes wrong and for whom?>
**Visible.** Yes. <Exact text or behavior>
**History.**
- YYYY-MM-DD Approved by the owner: <decision in English>
```

Use `No.` for an internal change. Follow REL-11 for visible changes
and REL-27 for reserved decisions. If the TPM applies a precedent, use
`Approved by the TPM from precedent (<source>):` followed by the decision. Keep plans, test results,
commits and untested cases in the delivery report or PR.

If a commit changes both `framework/islands.json` and a listed user-facing file, record the two
approvals separately. For the user-facing change, repeat the wording or description from Visible
or refer to “the exact text above”. If the wording stays the same, write “No user-facing text changes.”

## Implement and close

- Start at Proposed. Wait for Approved before work (REL-6, REL-10). A material change to the problem,
  outcome or agreed checks returns the item to Proposed. Failed verification returns it to Approved.
- End each commit with one `Change: FW-<n>` per item. CI checks each cited body and dated approval
  in the first parent, even on a follow-up. A row alone cannot authorize work. For register-only
  commits, see [Checks in CI](../release/process.md#checks-in-ci).
- Mark the integrated change Implemented. Verify it on the release head under
  REL-17. All items a PR implements must be Verified
  before merge. Mark only shipped items Released after publication.
- When work ends, keep just the row. Before closing the last active item, record the approval
  for the next register edit so its first parent can authorize it. Move any current limit to its rule page.
- For Rejected and historical Deferred items, give the reason in the row. Never propose a rejected
  item again for that version. Deferred is closed to new decisions.
