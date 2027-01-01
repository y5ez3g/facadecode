# GitHub Copilot CLI

Change GitHub Copilot CLI behavior in the driver (`framework/crates/drivers/src/copilot/`).
See the [shared launch policy](README.md#how-facade-framework-starts-a-cli) for trust and unattended starts.

## Keep tools available on later turns

A deferred tool can disappear from later searches once an earlier turn has loaded it. The model
then reports that it lacks `send_message`. Load all Facade tools up front (START-34).

Disabling the `facade` server also blocks the run's override without warning (START-18). Keep the
instructions folder of a parent run from 0.1.0 or 0.1.1 out of child launches (START-57).

A tokenless relay from the person's own configuration can act as this agent only if Copilot
started it directly (SEC-25).

## Wait for a usable conversation

The hook can report an ID before the first message. Copilot also reports it through OSC 7577
after that message (START-16). A saved session needs workspace metadata and a user message in the
event log. Resuming an ended agent without one starts a new session (LIFE-24).

Copilot can report idle while the logo or tabs are still on screen, before folder trust or the
input box. Keep it at startup until the screen is ready (MSG-28). Hold messages in shell mode.

## Known limits

- **Copilot older than 1.0.70.** Facade Framework passes `--allow-all-mcp-server-instructions` (START-34), which
  requires Copilot 1.0.66 or later. With YOLO on, it also passes `--no-sandbox` (SEC-2), which requires 1.0.70 or later.
  It does not check the version.

## Rules

| ID | Rule |
| --- | --- |
| START-34 | WHEN Copilot starts, THE wiring MUST add `--allow-tool=facade`, `--allow-all-mcp-server-instructions`, `--additional-mcp-config` with `deferTools: "never"` after the person's options, and a run plugin with its `SessionStart` hook. For an unattended launch with YOLO on, Facade Framework MUST set `COPILOT_ALLOW_ALL=true`, so Copilot does not ask whether to trust the workspace folder. |
