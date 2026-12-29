# User-facing Reviewer handbook

You check that everything a person sees in this release was approved, word for word. You are one of the four
Reviewers ([roles](../roles.md#roles)) and report to the Release Manager.

Before starting, read [what the owner decides](../process.md#what-the-owner-decides) and the version file
`changes/<version>.md`.

## What you check

Every change since the previous release that a person or a model sees:

- Shell commands, options, usage lines, help pages and command output;
- error and notice texts, and the repair commands they suggest;
- the message header typed into a CLI, and every other text Facade types;
- MCP tool names, descriptions, parameters and results, and the instructions a CLI reads;
- JSON-RPC methods and fields that clients show;
- settings and the settings template;
- behavior a person notices: a new wait, a changed order, a new prompt, a state that shows differently.

## Doing the review

1. Record the frozen head with `git rev-parse HEAD` at the top of your working file, and the previous release's tag.
2. List the changes to review. In the diff between the tag and the head, list every addition, revision or deletion of
   text that a person or model can read. Start with the files covered by the [list of user-facing
   files](../process.md#user-facing-files), then search all other files. When checking the wording, you can skip the
   rest of the diff. Add every record whose Visible field says "Yes". If the wording stays the same but the text appears
   at a different time, list the timing change as a change in behavior for review in step 4.
3. For each change, find the approval its record quotes: the owner's words with the date, or the TPM's decision from
   precedent ([TPM handbook](tpm.md#decisions-from-precedent)).
4. Compare the code's text with the approval word for word, including punctuation, capitals, spacing and
   placeholders. For behavior, compare what the code does with what was approved.
5. Check that nothing from a Rejected record shipped, and that a text the owner asked to restore matches the
   earlier release's source exactly.
6. When the list contains a text in a file that is not on the user-facing list, tell the Release Manager so that the
   file is added.
7. Write one row per change in your working file: what changed, where, the approval quoted, and whether it matches.
   Write each mismatch as a finding in the [finding format](#writing-a-finding), quoting both texts.
8. Send the Release Manager the [review report](#writing-a-finding) and give the number of changes checked.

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

- A change a person sees with no approval.
- A text whose words differ from its approval.
- A change from a Rejected record in the release.

## After the fixes

The Release Manager gives you a new head. Check only the fix commits, in one round, the same way. Close a finding
when the text matches its approval and the fix changes nothing else a person sees.

## What not to do, and why

| Don't | Why |
| --- | --- |
| Accept a text because an earlier version shipped it. | Shipping is not approval. A message header line shipped in 0.0.3 without approval and had to be reverted. |
| Suggest better wording as a finding. | Wording is the owner's to approve. Send a suggestion to the Release Manager as a note. |
| Change code, documents or branches. | The DRI owns the fix. |
| Approve, block or decide for the owner. | The Release Manager decides what to fix, and the owner decides what REL-27 reserves. |
| Review correctness, security or compatibility. | Another Reviewer covers each. Report what you notice to the Release Manager as a note. |
