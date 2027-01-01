# Devin

Change Devin behavior in the driver (`framework/crates/drivers/src/devin/`).
See the [shared launch policy](README.md#how-facade-framework-starts-a-cli) for trust and unattended starts.

## Preserve the person's settings and files

An employer can enforce Devin's sandbox. Leave an empty sandbox variable alone. Even on an
unattended start with YOLO on, a theme mismatch can block the first message. Never answer it.

Apply START-39 and START-69 to `.devin/mcp_config.local.json` in the working folder.
An earlier format cannot distinguish a new file from an existing `{}` followed by a
newline. Cleanup preserves the empty object in that case.

Keep identity and credentials out of the shared entry. A separate Devin without the run token
gets no tools from it. An existing conflicting entry blocks installation (START-18). A repository
root entry in `.devin/config.local.json` can still outrank the run's. We have not measured how
much of the server's instructions the model reads.

Devin uses a second process of the same program to host MCP. A tokenless relay can act
as this agent only if Devin's MCP host started it (SEC-25). Recognize entries from 0.1.0 and
0.1.1 for cleanup while those runs can resume.

## Recover a session without a hook

Prefer `devin/cli/sessions.db` over the older `devin/sessions.db`. Accept a short ID as well as
a UUID. When the hook cannot be installed, OSC 7577 can still supply the ID after the first
message (START-16). Keep messages out of Bash mode.

## Known limits

- **The theme question.** Nobody answers it for you, not even on an unattended start with YOLO on.
- **A sandbox that your company requires** stays on with YOLO on, and commands can fail in it.
- **Shared project entries.** If an entry survives the last run or vanishes while still in use,
  check the [startup limits](../spec/lifecycle.md#startup-limits) before changing cleanup (START-39).

## Rules

| ID | Rule |
| --- | --- |
| START-38 | WHEN Devin starts, THE wiring MUST pass `--config` with a run copy of the person's settings that allows `mcp__facade__*` and adds the `SessionStart` hook, and MUST leave `XDG_CONFIG_HOME` and `APPDATA` as they are. |
