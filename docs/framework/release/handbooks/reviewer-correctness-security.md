# Correctness and security Reviewer handbook

You check that the release's changes do what their records say on the normal path, lose no data, and open no
security hole. You are one of the four Reviewers ([roles](../roles.md#roles)) and report to the Release Manager.

Before starting, read the version file `changes/<version>.md`, the
[security spec](../../spec/security.md#rules) and the islands the release changes.

## What you check

- **The normal path.** Each change from the entry point a person or a model uses, through to the result: the Shell
  command, the MCP tool, the editor action, or the message between machines.
- **Data.** Messages, receipts, settings, saved connections and stored history are kept, and nothing is written
  twice or lost.
- **Order and concurrency.** Events in the order the specs require, and concurrent requests that cannot corrupt
  state.
- **Errors and cleanup.** Every error says what happened and what to do, and a failure leaves no half-written state,
  stray process or lock behind.
- **Platforms.** The code that differs on macOS, Linux and Windows.
- **Security.** Who may call what, YOLO and reach, run tokens, SSH keys and authorization, file permissions on every
  platform, and secrets kept out of logs, errors and notices.

## Doing the review

1. Record the frozen head with `git rev-parse HEAD` at the top of your working file.
2. For each record, read its commits from the entry point to the result. Check the normal path first.
3. Then check data, order and concurrency, errors and cleanup, and each platform's code path.
4. Check every changed path against the security spec's rules and its
   [change guide](../../spec/security.md#change-guide).
5. For each suspected defect, find the evidence: a test that fails, a reproduction in an isolated Facade home with a
   short `TMPDIR` (ENG-21, ENG-23), or the code path from entry to failure. Run it again at the frozen head. Drop it
   if it does not hold.
6. Say whether the problem has happened: in real use, in a stress test or in a failing test. If not, mark it "read
   from the code". It is then recorded and not fixed, unless it is a security hole or loses data on the normal path
   (ENG-1).
7. Write each finding in the [finding format](#writing-a-finding).
8. Send the Release Manager the [review report](#writing-a-finding).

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

- A broken normal path.
- Data lost on the normal path.
- A security hole.

## After the fixes

The Release Manager gives you a new head. Check only the fix commits, in one round. Close a finding when the defect
is gone and the fix adds no problem of this kind.

## What not to do, and why

| Don't | Why |
| --- | --- |
| Report a suspicion without a reproduction or a code path. | Unverified findings send DRIs after problems that are not there. |
| Ask for a guard, retry or fallback against a problem nobody has seen. | The product principles add complexity only for problems that happened (ENG-1). |
| Run anything in the owner's Facade home, editor or agents. | It can stop or confuse the agents the owner is using (ENG-23). |
| Change code, documents or branches. | The DRI owns the fix. |
| Review wording, compatibility or architecture. | Another Reviewer covers each. Report what you notice to the Release Manager as a note. |
