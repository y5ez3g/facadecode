# Review

## Guide

Review starts once, after code freeze, when every item is on the release branch (REL-15). Four Reviewers then read
the frozen head in parallel, each of a different kind. Each looks for a different class of defect, and together they
cover the whole release. A Reviewer reads and reports. It changes nothing, and it does not approve or block. The RM
sends verified findings to the DRIs, and the owner makes the decisions REL-27 reserves.

Each Reviewer has its own handbook with its steps, its blockers and what it must not do. The table links them.

### The four Reviewers

| Reviewer | Checks | A blocker |
| --- | --- | --- |
| [User-facing](handbooks/reviewer-user-facing.md) | Every change a person sees since the previous release: commands, options, help, error and notice texts, message headers, MCP tool descriptions and parameters, JSON-RPC, settings, and behavior a person notices. Each must match an approval word for word ([approvals.md](approvals.md)). | A visible change with no approval, or one whose words differ from the approval |
| [Correctness and security](handbooks/reviewer-correctness-security.md) | The normal path end to end, data loss, ordering, concurrency, error handling, cleanup and each platform's code path. The [security spec](../spec/security.md)'s rules: credentials, tokens and keys, file permissions on every platform, and secrets kept out of logs, errors and notices. | A broken normal path, data lost on the normal path, or a security hole |
| [Compatibility](handbooks/reviewer-compatibility.md) | Upgrading from the previous release and going back to it. Stored-data migration, wire fields between machines of different versions, settings files written by earlier versions, and an older Shell or editor with the new daemon (ENG-8, ENG-9). | An upgrade that loses data or leaves a machine unusable, or a mixed-version pair that breaks a normal path |
| [Architecture and quality](handbooks/reviewer-architecture-quality.md) | Each change sits in the island that owns it, and the rules between islands hold (ENG-5, ENG-6). Behavior changes cite rule IDs, and those IDs are defined. The specs, island pages and quality pages match the code. There is no dead code or duplication, and real evidence supports every new mechanism, cache, retry or fallback. Each change is tested at the entry point that exposes it, no flaky test is added, every commit builds, and CI covers what changed. | A test or check that passes while the behavior it covers is broken |

Performance has no Reviewer. The stress test and the measurements of the items that change it assess it.

### Who reviews

- The RM starts the four Reviewers on the frozen head and records each one's name, model and the head in the version
  file.
- Reviewers use the most capable model at the highest effort. When quota allows, use a different model family from the
  code's author, so that the Reviewer does not repeat the author's assumptions. For 0.0.4, the owner chose Codex
  gpt-6.2-sol at max effort for all four.
- A Reviewer that wrote or integrated code in the release does not review it.

### Rules for Reviewers

1. **Read the scope first.** The version file says what each change is meant to do and what was approved.
2. **Every finding has evidence.** Give a reproduction with its steps, or the exact code path from entry to failure.
   A suspicion without either is not a finding.
3. **Verify before reporting.** Check each finding against the code at the frozen head. Drop it if it does not hold.
4. **Stay in your kind** and on the release's changes. Report a problem outside them to the RM as a note, not a
   finding.
5. **Change nothing.** The DRI who wrote the code fixes it. The Reviewer then checks the fix.
6. **Say whether it has happened.** A problem that nobody has seen, in real use, in a stress test or in a failing
   test, is recorded and not fixed, unless it is a security hole or loses data on the normal path (ENG-1). A guard,
   retry or fallback against such a problem is not a finding.

### Finding format

```markdown
### <reviewer>-<n>: <one-line statement of the defect>

- **Severity:** blocker | major | minor
- **Where:** <file> `<symbol>`, at commit <short hash>
- **What goes wrong:** <inputs or state> → <wrong result, crash or exposure>
- **Evidence:** <reproduction steps and result, or the code path>
- **Seen:** <where and when it happened> | read from the code
- **Rule:** <rule IDs or the owner approval it breaks, if any>
- **Suggested fix:** <optional, one or two sentences>
```

A blocker must be fixed before the Pre-release. A major finding is fixed in the release unless the owner defers it.
A minor finding is fixed when the cost is low, or recorded in the backlog.

### Flow

1. The RM starts the four Reviewers on the frozen head.
2. Each Reviewer writes its findings to a working file and reports the count by severity to the RM.
3. The RM sends each verified finding to the DRI of the code it concerns.
4. The DRI fixes it in a new commit under the same record and delivers the fix (REL-13). The RM integrates the fixes
   together (REL-14).
5. The same four Reviewers review only the fixes, in one round, at the new head, and close each finding the fix
   removes.
6. Review ends when every blocker is closed and every major finding is closed or deferred by the owner. The RM then
   asks, through the TPM, to push the head for the release pull request's checks (REL-18, REL-27).

## Reference

- Rules: REL-15 to REL-17 in [process.md](process.md#reference).
- Each Reviewer's steps: the four handbooks linked in [the four Reviewers](#the-four-reviewers).
- Engineering rules the Reviewers apply: [engineering](../islands/engineering.md#rules).
