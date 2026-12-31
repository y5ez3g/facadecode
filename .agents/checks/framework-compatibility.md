---
files:
  - "framework/crates/base/src/protocol/**"
  - "framework/crates/daemon/src/records/store/**"
  - "framework/protocol/**"
---

# Published wire and stored formats change only with the owner's approval

Released builds of Facade Framework talk to the current one and reopen stores it writes: machines dial each other
across versions, a newer daemon takes over a running keeper, and each release reopens stores written by the others.
A change to a published wire field or behavior, a persisted schema, a stored encoding, an ID or a receipt key can
break those builds silently, and no test catches every case. ENG-8 in
[Framework engineering](../../docs/framework/islands/engineering.md#compatibility-contracts) therefore requires the
owner's approval, recorded in the item's change record in `docs/framework/changes/<version>.md`, before such a change
lands. ENG-7 keeps the database format, the daemon API and the keeper API versions independent.

## What breaks the requirement

A pull request that changes any of the following without an entry in its change record that quotes the owner's
approval (ENG-8) and states the affected builds, migration or refusal behavior, and verification plan:

- A field, variant, error detail, required argument, default or meaning in the daemon or keeper API types under
  `framework/crates/base/src/protocol/` or in the generated `framework/protocol/` files, including removing a reply
  that released builds send or making an optional argument required.
- A table, column, stored value, status string, encoding or `user_version` step in
  `framework/crates/daemon/src/records/store/`, including a value that released builds cannot read.
- An ID or receipt key format that released builds store or send.
- A shared version number for the database, the daemon API and the keeper API, or a database version taken from
  anything other than the application's own `user_version` (ENG-7).

## What satisfies it

- The change keeps the contract: an internal refactor, a new optional field that older builds ignore, or a change
  to code that neither sends, reads nor stores the format. These follow ordinary review.
- Or the change record of the item in the same pull request holds a dated entry quoting the owner's approval for
  this exact change, and the regenerated `framework/protocol/` files match the registries.

## Examples

Passes: a new optional field in `AgentListResult` in
`framework/crates/base/src/protocol/api_v1/daemon/agents.rs`, with its record quoting the owner's approval.

Fails: a new `status` value in `framework/crates/daemon/src/records/store/messages.rs` that released builds cannot
read, with no record quoting an approval.

Fails without approval: making `scope` required in `MachineRemoveArgs` in
`framework/crates/base/src/protocol/api_v1/daemon/machine.rs`. `facade` 0.0.5 and earlier send `machine.remove`
without it, so the record must quote the owner agreeing that those builds can no longer remove a machine.

When reporting, name the changed field, value or format, the released builds it affects, and whether the change
record holds the approval.
