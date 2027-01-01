# Claude Code

Change Claude Code behavior in the driver (`framework/crates/drivers/src/claude/`).
See the [shared launch policy](README.md#how-facade-framework-starts-a-cli) for trust and unattended starts.

## Answer only the folder question

Only answer folder trust once on an unattended start with YOLO on (SEC-4). Claude Code 2.1.339
called it a quick safety check. Version 2.1.358 asks “Trust this folder?” Leave external imports
and Chrome to the person even when project MCP servers are enabled (START-25).

Disable the project's duplicate `facade` server for this run only. Otherwise Claude Code can pause
to ask about it even though the run supplies its own server last. The model receives the server's instructions.
A person's relay without a token
can act as this agent only when Claude Code started it directly (SEC-25).

## Keep a job from replacing the session

Claude Code runs hooks in a POSIX shell even on Windows. Merge the session hook with the person's
hooks. Ignore reports with a nonempty `CLAUDE_JOB_DIR` or a background job can replace the session.

## Read the live prompt and turn

Hold messages in shell mode. Match sign-in notices next to the input box when one is present.
Do not treat the same text in a draft or conversation as a sign-in prompt (MSG-59).

Claude Code omits the status glyph from the title when the terminal accepts its reports. Restore
the alternating working glyphs and the idle glyph so the title still shows state.

Treat a working report that names only background tasks left after a turn as idle. Those tasks can
outlive the answer.

## Known limits

- On `/exit`, Claude Code's card can briefly show Unknown before Ended if the client has already
  seen Working or Facade typed into the terminal. The display hold protects Idle and Just finished
  (MSG-48, FW-322).
- **Settings that cannot be merged.** If your `--settings` value is not a JSON object, or you gave several, Claude Code
  gets no YOLO settings and reports no session changes (START-25). A launch note warns that session reporting is
  unavailable. Claude Code may then ask about a `facade` server in the project's `.mcp.json`.
- **Restored text.** With YOLO on, `facade resume -d` can mistake a restored conversation for a startup
  question and press Enter (SEC-4). Resume in the foreground to avoid this risk.
- **Claude Code's other startup questions.** With YOLO on, Claude Code can still pause during unattended startup to ask
  whether to read files that `CLAUDE.md` imports from outside the project folder or whether to use the Chrome extension.
  Facade Framework does not answer either.

## Rules

| ID | Rule |
| --- | --- |
| START-25 | WHEN Claude Code starts, THE wiring MUST add the run's `--mcp-config` after the person's, `--allowedTools mcp__facade` and one inline `--settings`; IF the person's `--settings` is not a JSON object, THEN it MUST add no `--settings`. For an unattended launch with YOLO on, THE `--settings` MUST also set `skipDangerousModePermissionPrompt=true` and `enableAllProjectMcpServers=true`. |
