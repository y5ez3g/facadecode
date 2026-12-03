# Approvals

## Guide

What only the owner decides, how the TPM asks, and how a decision is recorded so that anyone can later show where it
came from. The rules are REL-7, REL-11, REL-12 and REL-27 in [process.md](process.md).

### What the owner decides

- **Scope.** The item list of a version, any item added after scope freeze, and every item not done (REL-7).
- **Text a person sees.** Every new or changed word of:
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
- **Added complexity.** A new mechanism, such as a queue, cache, retry, background task or extra record, when the
  options differ in it (REL-12). The [product principles](../islands/engineering.md#product-principles) decide whether
  a problem deserves one.
- **Releases and repository.** Pushes, tags and their deletion, acceptance of the Pre-release, merges into `main`,
  publish, mirror, repository settings, and any change to a README file.

The TPM may approve a change that only makes something faster, with a measured gain and no change to features,
interfaces or stored data, and reports it to the owner afterwards. The RM may decide test-only changes and the order of
integration.

### How to ask

The TPM collects questions and asks them in batches: once for the scope, and once or twice for visible texts. Each
question stands on its own and has six parts:

1. **What.** The item, in plain words, without internal shorthand.
2. **Why.** The problem a person meets today, and its evidence: seen (where, when, how often) or read from the code.
3. **The exact text or behavior.** Quoted in full, with every placeholder explained and where a person will see it.
4. **The options.** Each with its measured data and cost.
5. **The recommendation**, and the reason for it.
6. **If not approved.** What happens, and what the agents do meanwhile.

The DRI drafts the text, the RM checks it against earlier approved wording, and the TPM asks. Work may continue with
placeholder text, but no unapproved text lands on the release branch.

### How a decision is recorded

- The record's History gets a line with the date, the decision and, for text, the exact approved wording, such as
  `2026-12-02 Approved by the owner: "Waiting for other agents on this machine to start."`
- An approval names one text or behavior. It does not extend to a later change of it, nor to a similar text elsewhere.
- "It shipped in an earlier version" and "a reviewer accepted it" are not approvals. Anyone who says a text was
  approved must be able to point to the owner's decision.
- A rejection or deferral is recorded the same way, with the owner's reason.

### User-facing files

A change to one of these paths must name a record that quotes an owner approval (REL-11). The list is a safety net,
not the definition: text a person sees needs approval wherever it lives. When review finds such text in a file that is
not listed, the RM adds the file here.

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
