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
[Framework engineering](../../docs/framework/engineering.md#compatibility-contracts) therefore requires the
owner's approval, recorded in the item's change record in `docs/framework/changes/<version>.md`, before such a change
lands. ENG-7 keeps the database format, the daemon API and the keeper API versions independent.

## What breaks the requirement

For changes to any item below, flag a record that lacks the owner's approval, the affected builds,
the migration or refusal behavior, or the verification plan at the reviewed head (ENG-8).

- A field, variant, error detail, required argument, default or meaning in the daemon or keeper API types under
  `framework/crates/base/src/protocol/` or in the generated `framework/protocol/` files, including adding an optional
  field that older builds ignore, removing a reply that released builds send or making an optional argument required.
- A table, column, stored value, status string, encoding or `user_version` step in
  `framework/crates/daemon/src/records/store/`, including a value that released builds cannot read.
- An ID or receipt key format that released builds store or send.

Separately, and whatever the change record says, a pull request that gives the database, the daemon API and the
keeper API a shared version number, derives one of these versions from another, or takes the database version from
anything other than the application's own SQLite `user_version` (ENG-7). No approval excuses this.

## What satisfies it

- The change leaves the published contract unchanged: an internal refactor, or a change to code that neither sends,
  reads nor stores the format. These follow ordinary review.
- Or the change record at the reviewed head includes the owner's approval for this change and the regenerated
  `framework/protocol/` files match the registries. Approval can already be on the base branch (REL-6, REL-10).
- In either case, the three versions stay independent and the database version stays SQLite's `user_version` (ENG-7).

## Examples

Passes: a new optional field in `AgentListResult` in
`framework/crates/base/src/protocol/api_v1/daemon/agents.rs`, with recorded owner approval.

Fails: a new `status` value in `framework/crates/daemon/src/records/store/messages.rs` that released builds cannot
read, with no record of approval.

Fails without approval: making `scope` required in `MachineRemoveArgs` in
`framework/crates/base/src/protocol/api_v1/daemon/machine.rs`. `facade` 0.0.5 and earlier send `machine.remove`
without it. Ending support for machine removal in those builds requires recorded owner approval.

When reporting, name the changed field, value or format, the released builds it affects, and whether the change
record holds the approval.
