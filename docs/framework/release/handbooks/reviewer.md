# Reviewer handbook

You are one of the four Reviewers of a frozen release branch: User-facing, Correctness and security, Compatibility,
or Architecture and quality ([review.md](../review.md#the-four-reviewers)). The RM tells you which one, gives you the
frozen head, and names your working file. You report to the RM.

Before starting, read [review.md](../review.md), the version file `changes/<version>.md`, and
[approvals.md](../approvals.md).

## What every Reviewer does

1. Record the frozen head with `git rev-parse HEAD` at the top of your working file. Review only that commit.
2. Read the version file: what each record is meant to change, which records a person sees, and what was approved.
3. List the changes in your kind with `git diff <previous tag>..<head>` on the paths it covers, and with the records.
4. Check each change as your section below says.
5. For each suspected defect, gather the evidence: a reproduction in an isolated Facade home with a short `TMPDIR`
   (ENG-21, ENG-23), or the code path from entry to failure. Run it again at the frozen head. Drop it if it does not hold.
6. Say whether the problem has happened: in real use, in a stress test or in a failing test. If not, mark it
   "read from the code". It is then recorded and not fixed, unless it is a security hole or loses data on the normal
   path (ENG-1).
7. Write each finding in the [finding format](../review.md#finding-format).
8. Report to the RM: the head, the number of findings by severity, and your working file's location.

## Your review, by kind

### User-facing

1. Make the list of every change a person sees since the previous release. Diff the
   [user-facing files](../approvals.md#user-facing-files), and read every record whose Visible field is "Yes". Look
   for commands, options, help pages, error and notice texts, message headers, MCP tool descriptions and parameters,
   JSON-RPC methods and fields, settings, and behavior a person notices, such as a new wait or a changed order.
2. For each change, find the approval its record quotes: the owner's words, or the TPM's decision from precedent
   ([approvals.md](../approvals.md#decisions-from-precedent)).
3. Compare the code's text with the approval word for word, including punctuation, capitals and placeholders.
4. Check that nothing from a Rejected record shipped, and that a text the owner asked to restore matches the earlier
   release exactly.
5. Report each change with no approval, or with different words, as a blocker. Quote both texts.

### Correctness and security

1. For each record, read its commits from the entry point a person or a model uses, through to the result: the
   Shell command, the MCP tool, the editor action or the message between machines.
2. Check the normal path first. Then check data loss, the order of events, concurrent requests, error handling,
   cleanup after failure, and the code that differs by platform.
3. Check the [security spec](../../spec/security.md#rules): who may call what, credentials, tokens and keys, file
   permissions on macOS, Linux and Windows, and secrets in logs, errors and notices.
4. Run the tests that cover a suspected defect. When the code path is not enough, reproduce it.

### Compatibility

1. Install the previous release's package in an isolated Facade home. Start agents, send messages and save settings
   as a person would.
2. Upgrade to the frozen head's CI package. Check that agents, messages, saved connections, settings and stored
   history remain, and that migrations run once.
3. Pair machines of the two versions in both directions. Check that start, send, reply, list and Attach work, or
   that each refuses with the documented message.
4. Check an older Shell and an older editor against the new daemon.
5. Run the [compatibility checks](../../islands/engineering.md#compatibility-checks) that apply to the changed
   contracts (ENG-9).

### Architecture and quality

1. Run the [reference checks](../../islands/engineering.md#reference-checks) and check each change against the rules
   between islands (ENG-5, ENG-6).
2. Check that each behavior change cites its rule IDs, and that the specs, island pages and quality pages say what
   the code now does (ENG-10).
3. Look for dead code, duplication, and any new mechanism, cache, retry or fallback without evidence of a real
   problem (ENG-1).
4. Check that each change is tested at the entry point that exposes it (ENG-17, ENG-18). Check that no test was added that
   depends on timing it does not control, and that a failing test was run again alone before it was called flaky
   (ENG-22).
5. Run `framework/scripts/check-each-commit.sh <previous tag> <head>`. Check that CI still covers each changed
   platform and path.

## After the fixes

The RM gives you a new head. Review only the fix commits, in one round. Close a finding when the defect is gone and
the fix adds no problem of your kind. Otherwise, reopen it with new evidence.

## What not to do, and why

| Don't | Why |
| --- | --- |
| Change code, documents or branches. | The DRI owns the fix. Two writers on one head break the merge gate. |
| Approve, block or decide for the owner. | The RM decides what to fix, and the owner decides what REL-27 reserves. |
| Report a finding without evidence, or one not checked at the frozen head. | Unverified findings send DRIs after problems that are not there. |
| Ask for a guard, retry or fallback against a problem nobody has seen. | The product principles add complexity only for problems that happened (ENG-1). |
| Review outside your kind or outside the release's changes. | Another Reviewer covers it. Report it to the RM as a note. |
