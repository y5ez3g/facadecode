# Muse Code

Change Muse Code behavior in the driver (`framework/crates/drivers/src/muse/`).
See the [shared launch policy](README.md#how-facade-framework-starts-a-cli) for trust and unattended starts.

## Separate permission to use a tool from caller identity

Muse Code aborts the session if a required server fails, so keep the managed server optional
(START-29). An unreadable project `.mcp.json` can still prevent startup. Before 1.4.28 the
model read none of the server's instructions. From that version on it reads all of them.

The person's server can load alongside the managed one without warning (START-18).
A tokenless relay needs both direct launch by Muse Code and a matching `MUSE_SESSION_ID` (SEC-25).

Muse hooks lack the run environment. Pass the agent identity to the session hook.
Accept only the run's own session. Filter old Guest hooks in memory or they can claim the
session. Leave the person's settings intact. Keep answering `facade hook approve` for runs
started by 0.1.0, 0.1.1 or the original 0.1.2 pre-release.

On Windows the installer batch file cannot pass run settings. Launch its program directly
(START-21). Allow for UTF-16 input transfer before Enter and use Shift+Enter for line breaks.
Keep messages out of shell mode.

## Distinguish a choice from a finished answer

- **An answer that ends with a question.** Muse Code sends the same report for a question you need to answer and a
  question at the end of a reply. Facade Framework holds messages as soon as that report arrives. Facade
  Framework recognizes that the turn has ended only when Muse Code redraws the prompt and both borders of its
  idle input box in a single frame that began after the report. Messages still wait while a choice box is
  open (MSG-30, MSG-48). The footer can appear later.

## Known limits

- **Tool approval.** With YOLO off, Muse Code can ask you to approve a Facade tool. You decide whether to
  allow it. In `on-request` mode, tools marked read-only can run without a prompt. With YOLO on, Facade
  Framework passes `--disable-approval` to suppress tool approval prompts.
- **The effort you choose** for an agent becomes Muse Code's default for your own later sessions. Muse Code saves what
  `--effort` names, and Facade Framework does not undo it.
- **A reply that ends with a question.** If Muse Code leaves the old input box on screen or redraws only part
  of it, messages can remain queued until Muse Code redraws the prompt and both borders together in a single
  frame or withdraws the reported question.

## Rules

| ID | Rule |
| --- | --- |
| START-29 | WHEN Muse Code starts, THE wiring MUST give an optional server by `-c` under the name `facade_managed` and MUST add only a `SessionStart` hook after the person's own hooks in one `-c hooks=`. THE wiring MUST NOT install a `PermissionRequest` hook. |
