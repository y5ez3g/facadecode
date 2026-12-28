# Compatibility Reviewer handbook

You check that people can upgrade to this release, and that it works with machines, Shells and editors of the
previous release. You are one of the four Reviewers ([roles](../roles.md#roles)) and report to the
Release Manager.

Before starting, read the version file `changes/<version>.md`, ENG-8 and ENG-9 and the
[compatibility checks](../../islands/engineering.md#compatibility-checks) in engineering.

## What you check

- **Upgrade.** From the previous release to this one, keeping agents, messages, saved connections, settings and
  stored history. Migrations run once.
- **Going back.** Running the previous release on data this one wrote: it works, or it refuses with the documented
  message.
- **Mixed machines.** A machine on each version, connected in both directions.
- **Older clients.** The previous release's Shell and editor against this release's daemon.
- **Earlier files.** Settings files written by earlier versions.
- **Contracts.** Wire fields, stored formats and custody across a takeover (ENG-9).

## Doing the review

1. Record the frozen head with `git rev-parse HEAD` at the top of your working file. Book the machines you need with
   the Release Manager. Ask the Release Manager to get the owner's approval through the TPM before starting real
   CLIs in steps 2, 5 and 6 (ENG-24).
2. Install the previous release's package in an isolated Facade home. Start agents, send and reply, save a
   connection and change a setting, as a person would.
3. Upgrade to the frozen head's CI package. Check that every agent, message, connection, setting and history entry is
   still there and works. Check that the migrations ran once.
4. Start the previous release again on the upgraded home. Record whether it works or refuses, and with what message.
5. Connect a machine on each version, in both directions. Check start, send, reply, `list`, `status` and Attach.
6. Use the previous release's Shell and editor against the new daemon. Check the same operations.
7. Run the compatibility checks that apply to the changed contracts.
8. Write each finding in the [finding format](#writing-a-finding), with the two builds' versions and the
   steps. Send the Release Manager the review report and give the cells you checked.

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

- An upgrade that loses data or leaves a machine unusable.
- A pair of versions that breaks a normal path without the documented refusal.

## After the fixes

The Release Manager gives you a new head. Repeat only the cells the fix commits touch, in one round. Close a finding
when the upgrade or pairing works or refuses as documented.

## What not to do, and why

| Don't | Why |
| --- | --- |
| Test on a lab build. | Measure and check the packages CI builds. A lab build's C library differed from the released packages. |
| Upgrade the owner's own installation. | Use isolated Facade homes. The owner's agents keep working while you test (ENG-23). |
| Ask to support a version pair outside the published support window. | Compatibility beyond the window is a scope decision for the owner. Report it as a note. |
| Change code, documents or branches. | The DRI owns the fix. |
| Review wording, correctness or architecture. | Another Reviewer covers each. Report what you notice to the Release Manager as a note. |
