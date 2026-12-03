# Review

## Guide

After code freeze, Reviewers examine the whole release branch in parallel, each covering its assigned areas. The
review is read only (REL-16). AI review reports findings; it does not approve or block. The RM decides what to fix.
The owner makes the decisions reserved by REL-27.

### Areas

Every release is reviewed in all seven areas. The RM records each area's Reviewer in the version file. One Reviewer
may cover several areas.

| Area | Looks for |
| --- | --- |
| Architecture | Each change sits in the island that owns it; the rules between islands hold (ENG-5, ENG-6); rule IDs are cited and defined; the specs and island pages match the code |
| Code quality | Code is readable, with no duplication or dead code. Evidence of a problem that happened supports every new mechanism, cache, retry or fallback ([product principles](../islands/engineering.md#product-principles)) |
| Correctness | The normal path, data loss, concurrency, ordering, error handling, cleanup and each platform's code paths |
| Tests and CI | Each change is tested at the entry point that exposes it; no flaky test added; every commit builds; CI configuration still covers what changed |
| User-facing changes | Every text and behavior a person sees matches an owner approval word for word ([approvals.md](approvals.md)); nothing visible changed without one |
| Security | The [security spec](../spec/security.md)'s rules; credentials, tokens and keys; file permissions on every platform; secrets kept out of logs, errors and notices |
| Compatibility and upgrade | Upgrade and downgrade between released versions; stored-data migration; wire fields; machines of different versions talking to each other (ENG-8, ENG-9) |

Performance has no Reviewer. Assess it through measurements from the stress test and the items that change it.

### Rules for Reviewers

1. **Read the scope first.** The version file says what each change is meant to do and what the owner approved.
2. **Every finding has evidence.** Give a reproduction with its steps or the exact code path from entry to failure.
   A suspicion without either is not a finding.
3. **Verify before reporting.** Check each finding against the code at the release head. Drop it if it does not hold.
4. **Stay in your areas** and on the release's changes. A problem outside them goes to the RM as a note, not a finding.
5. **Change nothing.** The DRI who wrote the code fixes it. The Reviewer then checks the fix and closes the finding.
6. **Do not ask for complexity without evidence.** A guard, retry or fallback for a problem nobody has seen is not a
   finding (ENG-1).

### Finding format

```markdown
### <area>-<n>: <one-line statement of the defect>

- **Severity:** blocker | major | minor
- **Where:** <file> `<symbol>`, at commit <short hash>
- **What goes wrong:** <inputs or state> → <wrong result, crash or exposure>
- **Evidence:** <reproduction steps and result, or the code path>
- **Seen:** <where and when it happened> | read from the code
- **Rule:** <rule IDs it breaks, if any>
- **Suggested fix:** <optional, one or two sentences>
```

A blocker is data loss, a security hole, a broken normal path or unapproved visible text. It must be fixed before the
Pre-release. A major finding is fixed in the release unless the owner defers it. A minor finding is fixed when the
cost is low, or recorded in the backlog.

### Flow

1. The RM starts the Reviewers on the release head after code freeze and gives each its areas.
2. Each Reviewer writes its findings to a working file and reports the count by severity.
3. The RM sends each verified finding to the DRI of the code it concerns.
4. The DRI fixes it in a new commit under the same record and delivers the fix (REL-13). The RM integrates it (REL-14).
5. The Reviewer checks the fix at the new head and closes the finding.
6. Review ends when every blocker is closed and every major finding is closed or deferred by the owner.

## Reference

- Rules: REL-15 to REL-17 in [process.md](process.md#reference).
- A Reviewer's checklist: [handbooks/reviewer.md](handbooks/reviewer.md).
- Engineering rules the areas apply: [engineering](../islands/engineering.md#rules).
