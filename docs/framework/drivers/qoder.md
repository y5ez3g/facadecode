# Qoder

Change Qoder behavior in the driver (`framework/crates/drivers/src/qoder/`).
See the [shared launch policy](README.md#how-facade-framework-starts-a-cli) for trust and unattended starts.

## Trust only this run

Use per-run folder settings for trust on unattended starts with YOLO on. Never press a key for
that question. Bypassing approvals supplies no separate sandbox switch.

Qoder resolves same-name servers without a Facade warning. Leave unreadable settings or a
non-list of startup hooks intact and launch without tools (START-18). We have not measured
how much of the server's instructions the model reads. Require direct launch by Qoder for a
tokenless relay acting as this agent (SEC-25).

## Recover only the intended session

An untrusted folder blocks the startup hook. Trusting it later never replays that event. With
an implicit session choice such as `--continue` the run can lose its only way to learn the ID
and may be unable to resume (START-37).

Keep answering existing `UserPromptSubmit` hooks while 0.1.0 and 0.1.1 runs can resume. Ignore
subagent prompts carrying `agent_id`. Never install a new prompt hook.

Check Chinese as well as English dialogs. Hold messages in shell mode.

## Known limits

- **Settings that cannot be merged.** If your `--settings` cannot be read, or its `SessionStart` hooks are not a list,
  the run starts with your settings alone: no session hook, no trust for the folder, and updates as you set them. Read
  from the code, not seen in use.
- **Qoder's fallback to `auto`.** If `--model` names an unlisted model, Qoder 1.1.106 starts the session on `auto`,
  which uses the account's Qoder quota. Qoder reports the fallback once on screen and in its own log. The status line
  shows `Auto`. Qoder lists a custom provider's models only if the provider appears in a file Qoder reads directly, such
  as the project's `.qoder/settings.json`. A provider supplied only through `--settings` does not count. Facade
  Framework passes the model name through without checking it.

## Rules

| ID | Rule |
| --- | --- |
| START-37 | WHEN Qoder starts, THE wiring MUST use `--mcp-config` to supply an MCP configuration that marks the server as trusted and MUST use `--settings` to supply the person's settings with a `SessionStart` hook. THE wiring MUST NOT add a hook that runs on every prompt. |
