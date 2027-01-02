# Grok Build

Change Grok Build behavior in the driver (`framework/crates/drivers/src/grok/`).
See the [shared launch policy](README.md#how-facade-framework-starts-a-cli) for trust and unattended starts.

## Keep the original sandbox on resume

Grok Build refuses a different sandbox on resume. With YOLO on, an empty `--sandbox=` overrides
a nonempty `GROK_SANDBOX` without selecting another profile. Keep an explicit choice. On unattended
starts with YOLO on, use the per-run trust setting. `--trust` saves the folder as trusted (START-61).

## Separate shared files from run identity

The shared project entry outranks imports from Claude Code and Cursor. A conflicting project
entry prevents installation (START-18). Pass the token through the run environment. On last use
restore the original bytes or remove the file the run created, subject to the shared cleanup rules.

The shared session hook can name a Facade home but must carry no run ID, session path or token.
The environment only selects a candidate. Require the run's actual Grok Build process directly
below the keeper. A nested process can have the same name and executable. Reject implicit session
selection such as `--continue` because Grok Build never reports which session it opened.

Require Grok Build to start a tokenless relay directly (SEC-25). Keep cleanup for shared entries
from 0.1.0 and 0.1.1 while those runs can resume.

## Keep suggestions out of messages

Disable suggestions even in foreground runs. They can be sent as the person's own text. Hold
messages in shell mode. On Windows, allow for input transfer in UTF-16 units and use Alt+Enter
for a line break (MSG-34).

## Known limits

- **Early Idle after folder trust.** After you trust a folder, Grok Build can report Idle while the
  `Starting session…` timer is still visible, so the card can show Idle a few seconds early.
  We have not verified whether Grok Build accepts messages that arrive during that time.
- **A sandbox stays with its session.** With YOLO turned on later, a resumed session keeps the sandbox it started with,
  and commands can fail in it (SEC-2).
- **A Grok Build that you start inside the run's terminal** is a session of its own, and its reports are ignored.
- **Shared project entries.** If an entry survives the last run or vanishes while still in use,
  check the [startup limits](../spec/lifecycle.md#startup-limits) before changing cleanup (START-39).
- **Folders trusted by 0.1.0 and 0.1.1.** Those versions passed `--trust`, and Grok Build saved such folders as trusted.
  Facade Framework does not take them back out (START-61).

## Rules

| ID | Rule |
| --- | --- |
| START-61 | IF a Grok Build launch request specifies a reasoning effort, THEN Facade Framework MUST reject the request. WHEN Grok Build starts, Facade Framework MUST set `GROK_PROMPT_SUGGESTIONS=0`. WHEN the run uses the shared entry, Facade Framework MUST set `FACADE_RUN_TOKEN`. WHILE YOLO is off, Facade Framework MUST add `--allow MCPTool(facade__*)`. WHILE YOLO is on, Facade Framework MUST add `--always-approve`, MUST set `GROK_SANDBOX=off` for a new session and MUST set `GROK_FOLDER_TRUST=0` for an unattended launch. IF a launch with YOLO on opens a saved session, the launch environment sets `GROK_SANDBOX` and the person passes no `--sandbox`, THEN Facade Framework MUST add `--sandbox=`. WHILE the launch is unattended with YOLO on, Facade Framework MUST add `--no-auto-update`. |
