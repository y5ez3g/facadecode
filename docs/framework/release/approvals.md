# Approvals

## Guide

This page lists the decisions only the owner can make. It explains how the TPM asks for approval and how to record
the decision so that others can trace it. The rules are REL-7, REL-11, REL-12 and REL-27 in [process.md](process.md).

### What the owner decides

- **Scope.** A version's item list, any item added after scope freeze, and every item that will not be done (REL-7).
- **Text a person sees.** Every new or changed word in:
  - Shell help, usage lines, command output, prompts and exit messages;
  - errors, warnings and notices, wherever they appear;
  - the message header and every text Facade Framework types into a CLI;
  - MCP tool names, descriptions, field descriptions, results and errors;
  - agent states, state reasons and every label a list or the editor shows;
  - setting names, defaults and their descriptions;
  - install, upgrade and machine-setup prompts and messages.
- **Behavior a person notices.** A new state or a state shown at a new time, a changed default, a changed timeout or
  wait that a person sees, a new step, a command or option added or removed.
- **Interfaces and stored data.** Published wire fields and behavior, stored formats, IDs and receipts, as ENG-8 already
  requires.
- **Added complexity.** A choice between options that differ by adding a mechanism, such as a queue, cache, retry,
  background task or extra record (REL-12). Use the [product principles](../islands/engineering.md#product-principles)
  to decide whether the problem justifies that mechanism.
- **Releases and repository.** Pushes, tags and their deletion, acceptance of the Pre-release, merges into `main`,
  publish, mirror, repository settings, and any change to a README file.

The TPM may approve a change that only makes something faster, with a measured gain and no change to features,
interfaces or stored data. The TPM reports it to the owner afterwards. The RM may decide test-only changes and the
order of integration.

### How to ask

The TPM collects questions and asks them in batches: once for the scope, and once or twice for visible texts. Each
question stands on its own and has six parts:

1. **What.** The item, in plain words, without internal shorthand.
2. **Why.** The problem a person faces today, with evidence: where, when and how often it was seen, or that it was read
   from the code.
3. **The exact text or behavior.** Quote it in full. Explain every placeholder and say where a person will see it.
4. **The options.** Each with its measured data and cost.
5. **The recommendation**, and the reason for it.
6. **If not approved.** What happens, and what the agents do meanwhile.

The DRI drafts the text. The RM checks it against earlier approved wording. The TPM asks for approval. Work may
continue with placeholder text, but no unapproved text lands on the release branch.

### How a decision is recorded

- Add a line to the record's History with the date, the decision and, for text, the exact approved wording, such as
  `2026-12-02 Approved by the owner: "Waiting for other agents on this machine to start."`
- An approval covers one text or behavior. It does not cover later changes or similar text elsewhere.
- "It shipped in an earlier version" and "a reviewer accepted it" are not approvals. Anyone who says a text was
  approved must be able to point to the owner's decision.
- Record a rejection or deferral the same way, with the owner's reason.

### Decisions from precedent

On 2026-12-02 the owner asked the TPM to stop asking about questions that the owner's earlier decisions already
settle. For those, the TPM decides and reports afterwards.

- The TPM decides when an earlier owner decision clearly settles the question. Examples: keep what a person sees
  unchanged; leave a rare problem nobody has seen to the product principles; word a text in the style of the existing
  texts; add an interface field that older versions tolerate when an approved behavior needs it.
- The record's History names the decision, the precedent and the exact text, such as
  `2026-12-02 Approved by the TPM from precedent (keep visible addresses unchanged): option 1.`
- The TPM reports each such decision to the owner with its exact text. The owner may reverse it.
- The TPM still asks the owner about scope, new features or visible behavior with no precedent, pushes, tags,
  acceptance, merges, publish and mirror, repository settings, the top-level README, and security questions with no
  precedent.

### User-facing files

A change to one of these paths must name a record that quotes an owner approval (REL-11). Text a person sees needs
approval wherever it lives. This list helps catch changes that need approval; it does not define the full set. When
review finds such text in an unlisted file, the RM adds the file here.

| Path | Holds |
| --- | --- |
| `framework/crates/base/src/texts/` | MCP tool texts and the instructions a CLI reads |
| `framework/crates/base/src/model/agent.rs` | Agent state names and labels |
| `framework/crates/facade/src/help.rs` | Shell help |
| `framework/crates/facade/src/cli.rs` | Shell arguments and usage |
| `framework/crates/facade/src/errors.rs` | Shell errors and repair commands |
| `framework/crates/facade/src/commands.rs` | Shell command output |
| `framework/crates/facade/src/machine/` | Machine setup and removal messages |
| `framework/crates/facade/src/upgrade.rs` | Upgrade messages |
| `framework/crates/daemon/src/delivery.rs` | Delivery notices |
| `framework/crates/daemon/src/agent/state.rs` | State reasons |
| `framework/crates/daemon/src/agent/typist/` | Text typed into a CLI, including the message header |
| `framework/crates/daemon/src/network/ssh.rs` | Connection and SSH errors |
| `extension/l10n/` | Editor texts, and the command and setting texts of the manifest |

## Reference

- Rules: REL-7, REL-11, REL-12, REL-27 in [process.md](process.md#reference).
- Record History format: [change register](../changes/README.md#42-record-fields).
- Interface and stored-data approvals: ENG-8 in [engineering](../islands/engineering.md#compatibility-contracts).
