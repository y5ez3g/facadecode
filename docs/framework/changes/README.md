# Facade Framework Change Register

This register tracks every Facade Framework change from proposal to release. Enter and approve each change here
before work starts. Its record defines what to build and how to verify it.

**Scope.** Every change to Facade Framework since 0.0.1: features, fixes, performance work, refactoring, tests,
documentation and CI. It also covers changes elsewhere in the repository that ship in a Facade Framework release.

**Conventions.** The key words MUST, MUST NOT, SHOULD and MAY are to be interpreted as described in
[RFC 2119](https://www.rfc-editor.org/rfc/rfc2119) and [RFC 8174](https://www.rfc-editor.org/rfc/rfc8174) when, and
only when, they appear in capitals. Dates follow ISO 8601 (`YYYY-MM-DD`). Paths are relative to `framework/`, except
paths in `.github/`, `ci/`, `docs/` and `extension/`, which are relative to the repository root.

## 1. Files

| File | Contains |
| --- | --- |
| `README.md` | This process. |
| `<version>.md` | The records of one release: the changes it shipped, or the changes that target it. |

| Release | File | Status |
| --- | --- | --- |
| 0.0.1 | [0.0.1.md](0.0.1.md) | Released 2026-11-29 |
| 0.0.2 | [0.0.2.md](0.0.2.md) | Released 2026-12-01 |
| 0.0.3 | [0.0.3.md](0.0.3.md) | Released 2026-12-02 |
| 0.0.4 | [0.0.4.md](0.0.4.md) | Released 2026-12-04 |
| 0.0.5 | [0.0.5.md](0.0.5.md) | In development |
| 0.1.0 | [0.1.0.md](0.1.0.md) | In development |
| 0.1.1 | [0.1.1.md](0.1.1.md) | In development |
| 0.1.2 | [0.1.2.md](0.1.2.md) | In development |

The records for versions 0.0.1 through 0.0.3 and for FW-163 through FW-192 were reconstructed from Git
history on 2026-12-02. No records existed before the work began, and none were approved or verified at
the time. Verification lists only tests added with the change. History lists only later decisions.

Accept or decline each proposal as soon as it is made. Record accepted proposals in the file for the
version in development. If a proposal is declined and users can notice the problem, describe it as a
known limit in the specification. Otherwise, take no further action on a declined proposal.

Some IDs do not appear in any release file. They belong to proposals that were declined or to work on
branches that were never released.

### 1.1 Adding a release file

The Editor creates `<version>.md` when the first record targets that version. The Editor adds the file to the table
above and uses this template:

```markdown
# Facade Framework <version>

In development.

## Index

| ID | Type | Component | Title | Status |
| --- | --- | --- | --- | --- |

## Records
```

When the release is published, the Editor replaces "In development." with the release line, such as
`Released 2026-12-02. Tag framework/0.0.3. Pull requests #126, #127 and #130.`. The Editor sets every record to Released.

When a record's target release changes, the Editor moves its index row and section to the new file. Its ID does not
change.

## 2. Roles

| Role | Held by | Responsibilities |
| --- | --- | --- |
| Approver | The owner | Approves or rejects records. Performs manual verification. |
| Editor | The Release Manager | The only writer of `<version>.md`. Writes records, enters the Approver's decisions with their dates and keeps each status current. |
| Implementer | The item's DRI | Implements an Approved record on a work branch and names it in every commit. |

These roles follow the [release process](../release/roles.md), which defines how to scope, approve, integrate and
release changes.

## 3. Lifecycle

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Proposed
    Proposed --> Approved
    Proposed --> Rejected
    Approved --> Implemented
    Implemented --> Verified
    Implemented --> Approved: verification failed
    Verified --> Released
```

| Status | Meaning | Set by | Entry criteria |
| --- | --- | --- | --- |
| Proposed | Awaiting a decision. | Editor | Every field required for the type is complete. |
| Approved | Work may start. | Approver | — |
| Implemented | Code, tests and documentation are on a branch. | Editor | Every commit names the record. The delivery checks pass. |
| Verified | Accepted. The branch may merge. | Approver, or CI when Verification names only CI tests | Verification passes on the branch head. |
| Released | Shipped. | Editor | The release that contains the change is published (REL-24). |
| Rejected | Will not be done. | Approver | History gives the reason. |

Some records in `0.0.5.md` still show Deferred, a status no longer used for new decisions.

1. Work on a change MUST NOT start before its record is Approved.
2. A pull request MUST NOT merge before every record it implements is Verified.
3. When Problem, Change or Verification changes in substance after approval, the Editor MUST return the record to
   Proposed.
4. When verification fails, the record returns to Approved. History records the failure.

When behavior goes through a coding CLI, verify it using the real CLI after the TPM obtains the owner's approval
(REL-17, REL-27). Use test CLIs in development and automated regression tests. The owner sets Verified for the
manual real-CLI evidence.

## 4. Record format

Each change has one index row and one record section in its file.

### 4.1 Index fields

| Field | Format | Rule |
| --- | --- | --- |
| ID | `FW-<n>` | Assigned in order of entry across all files. IDs are never reused. Once a record appears in a release file, it stays in the register. |
| Type | A type from 4.3 | Classified by the rule below the type table. |
| Component | CLI, platform or part of Facade Framework | Where a person sees the change, such as Copilot, macOS, Attach, MCP or Shell. |
| Title | Imperative sentence, at most 12 words | States the result for the person. Release notes print `**Component:** Title`. |
| Status | A status from section 3 | The current status only. History keeps the dates. |

### 4.2 Record fields

| Field | Required for | Content |
| --- | --- | --- |
| Problem | All types | For a defect, the observed behavior and its impact on the person. For a feature, the person's need. For other types, the reason for the change. |
| Cause | `bugfix`, `security`, `performance` | The root cause, in Facade Framework or in the CLI's behavior. |
| Change | All types | The behavior after the change and how the code achieves it. The spec rules it adds or changes. What stays the same, where that matters. |
| Files | All types | The files to change, grouped by folder. |
| Verification | All types | `CI:` and the automated checks, or `Manual:` and numbered steps with the expected result, or both. For coding CLI behavior, the verification names the real CLI and the expected result. |
| Source | `bugfix`, `security` | Where and when the problem was found: a QA run and finding ID, an issue or a person's report. State if it was read from the code and not seen in use. |
| Visible | All but reconstructed records | `No`, or `Yes` and what a person sees: every text quoted as the owner approved it, or marked as awaiting approval ([REL-11](../release/process.md#building)). |
| DRI | Approved and later | The agent that owns the item, and its role ([REL-9](../release/process.md#scope)). |
| Commits | Implemented and later | Commit hashes and the pull request. |
| History | All records but reconstructed ones | Dated entries, oldest first, such as `2026-12-03 Approved`. For a rejection, include the owner's reason. |

### 4.3 Types

| Type | Definition | Release-notes section |
| --- | --- | --- |
| `feature` | Adds or changes behavior a person sees: a command, option, default, message or supported CLI. | Added, Changed or Removed |
| `bugfix` | Restores intended behavior. | Fixed |
| `security` | Closes a vulnerability. | Security |
| `performance` | Keeps behavior the same and reduces time, memory, threads or round trips. | Changed |
| `refactor` | Changes code structure only. | Not listed |
| `test` | Adds or changes tests, fixtures or measurement tools that serve no other record. | Not listed |
| `docs` | Changes documentation only. | Not listed |
| `ci` | Changes CI, build, packaging or release scripts. | Not listed |

A change to intended behavior that a person sees is a `feature`, however small. A change that restores intended
behavior is a `bugfix`. Release-notes sections follow [Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/).

### 4.4 Writing rules

1. A record covers one logical change. Include the tests, messages and diagnostics made for that change in its record.
   Changes that need separate decisions get separate records.
2. Problem starts with the impact on the person. Use the present tense to describe what was observed before the change.
3. Cause names the root cause. When the change works around the cause instead of removing it, Change says so.
4. A performance record gives the measurements before and after the change. Include the method, environment and cost
   of the change.
5. Change is specific enough to implement without further questions.
6. Records use the product's terms (agent, CLI, run, input box, Attach, Guest) and no internal shorthand. Finding IDs
   go in Source.
7. A title describes the result, not the code: "Restore the terminal's colors when Attach ends", not "facade: save
   palette replies".

## 5. Commits

Every commit that implements a record MUST end with one [Git trailer](https://git-scm.com/docs/git-interpret-trailers)
per record:

```text
Change: FW-12
```

A commit SHOULD implement one record. Its title starts with the full name of the island with primary responsibility,
as listed in `framework/islands.json`, or the folder name if no island changes (ENG-4). Readers can use the commit
titles to trace a record to the islands involved.

## 6. Enforcement

The rules above are REL-6, REL-10, REL-13 and REL-17 of the [release process](../release/process.md). Review enforces
them until the checks listed under [Checks to build](../release/process.md#checks-to-build) land. A CI check will fail
a pull request when:

- a commit other than a merge commit has no `Change:` trailer, or names an ID that is in no file of this folder;
- a named record was not Approved before the branch's first commit;
- a commit changes a user-facing file under a record that quotes no owner approval;
- a release pull request contains a record for that release that is not Verified.
