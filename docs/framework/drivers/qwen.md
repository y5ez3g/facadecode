# Qwen Code

Change Qwen Code behavior in the driver (`framework/crates/drivers/src/qwen/`).
See the [shared launch policy](README.md#how-facade-framework-starts-a-cli) for trust and unattended starts.

## Preserve administrator policy

The YOLO sandbox override leaves the Linux tool sandbox in effect when enabled. Suppress trust,
welcome, editor nudges and updates only on unattended starts with YOLO on. Preserve explicit
administrator settings (START-74).

- **What can still stop the first message.** On an unattended start with YOLO on, Qwen Code may still wait for you to
  sign in. It can also ask two questions that no setting turns off. The `Built-in Provider Update` question asks whether
  to update the models for a built-in provider such as Token Plan. The other asks whether to convert custom commands
  from Qwen Code's old TOML format. If the administrator has enabled folder trust, Qwen Code also asks whether to trust
  a new folder. The first message waits until someone answers. If a question appears while Facade Framework is typing
  the first message, delivery fails and the sender gets a notice.

System settings outrank user and project settings. Merge the session hook into this run's
copy of the system settings, keeping the administrator's defaults separate. A server supplied
to the run takes precedence over the person's `facade` entry without warning (START-18).
Qwen Code's source indicates that the model receives the full server instructions.
We have not measured this.

Accept a new session after `/clear`. A nested Qwen inherits the same settings, so ignore hook
reports with nonempty `QWEN_CODE` (START-17). Exclude archived sessions from Resume.

## Wait for the cursor before delivery

Qwen Code can report idle before drawing the input box (MSG-28). Check the live screen. Hold
messages in `!` shell mode and on dialogs in any language.

When you switch to another window, Qwen Code hides its cursor. Before typing a message, Facade Framework tells
Qwen Code that its terminal has focus. Qwen Code then shows the cursor in the input box, so Facade Framework
can see where the message will go (MSG-33). If the cursor stays hidden until the delivery deadline, the
message expires before Facade Framework types any part of it. Inbox messages have a 29.5-second delivery
window. With `facade send -w` or `facade send -r`, the window depends on how much time the command has left
(MSG-18).

On Windows, Qwen Code ignores Enter for half a second after a paste. On every system, Facade Framework waits 700 ms
after the message settles in the input box before pressing Enter.

## Known limits

- **Tool approval.** With YOLO off, Qwen Code's Auto mode can still ask you to approve a Facade tool.
- **Long messages.** Qwen Code 0.35.1 folds a paste if it contains more than 1,000 characters or more than 10 lines.
  Facade Framework pastes each message into the input box. The first line identifies the sender and counts toward both
  limits. Qwen Code tells the model that folded text is reference material and carries no instructions of its own. The
  model may therefore ignore a request even when the message arrives. In our tests, the same 32-line message arrived
  every time, and the Qwen model we used acted on the request in 21 of 24 trials. Other models may respond differently.
  To leave room for the first line, keep the message body to at most 9 lines and about 900 characters.
- **An emoji before a folded paste.** Qwen Code shows a long paste as `[Pasted Content … chars]`. Before its first
  successful message delivery in a run, Facade Framework may type 📨 at the end of the text in the input box to check
  where it lands. If the text before the folded paste contains exactly one emoji, Qwen Code can delete the entire paste
  when Facade Framework presses Backspace to remove 📨. We saw this happen to an unsent message that Facade Framework had
  left in the input box. We inferred from Qwen Code's source code that the same can happen to your own draft.
- **System settings that cannot be read.** If Facade Framework cannot read the administrator's system settings or the
  `SessionStart` hooks in those settings are not a list, the run gets no settings file of its own. The run has no
  session hook. For unattended starts, Facade Framework leaves automatic updates and startup questions unchanged. Read
  from the code, not seen in use.
- **Hooks that are off.** If `disableAllHooks` is `true` in the user, project or system settings, Facade Framework
  leaves it unchanged. Its own hook does not run either. A launch note says that Facade Framework could not add session
  reporting. If you resume the agent after `/clear`, it returns to the earlier session. The options `--bare` and
  `--safe-mode` also turn off hooks without a launch note.
- **Variables from a file.** Qwen Code also reads `QWEN_RUNTIME_DIR`, `QWEN_HOME` and any variables used in
  `advanced.runtimeOutputDir` from a `.env` file in `~/.qwen` or your home folder. Facade Framework reads these
  variables only from the environment, so the resume list omits sessions whose folder is set through `.env`. Read from
  the code, not seen in use.
- **An untrusted folder.** For an unattended start with YOLO on, Facade Framework turns off folder trust for that run
  unless the administrator has already set `security.folderTrust.enabled`. With folder trust enabled, Qwen Code does not
  connect to any MCP servers in an untrusted folder. Facade Framework's tools are unavailable there. Qwen Code also
  ignores the project's settings in that folder. Facade Framework still checks the project settings for
  `disableAllHooks` and `advanced.runtimeOutputDir`. As a result, the launch note about session reporting can be wrong
  and the resume list can omit sessions. Read from Qwen Code's documentation and source, not seen in use.
- **History search.** If a message arrives while history search (`Ctrl+R`) is open, delivery can fail even if you close
  the search before the message expires. In our tests with Qwen Code 0.35.1 on macOS, Facade Framework briefly typed 📨
  and removed it without pressing Enter. The sender received a notice that a draft blocked delivery or that Facade
  Framework could not tell whether the message box was empty. Later messages arrived normally.
- **A draft that ends with an empty line.** Before the first successful message delivery in a run, Facade Framework
  can mistake the empty last line of your draft for an empty input box. It then types the message below your draft
  and presses Enter, sending both. This can also happen with other CLIs.
- **Very narrow windows.** In a window 20 columns wide, the hint in Qwen Code's empty input box wraps to three lines. On
  macOS and Windows, if you type a line and press Enter before Facade Framework has delivered a message in that run, the
  agent card does not show the line. On macOS, the card shows lines you enter after the first successful delivery.
- **Effort.** Qwen Code has no command-line option for reasoning effort.
- **Systems.** We tried Qwen Code on macOS and Windows. The Linux paths come from Qwen Code's source.

## Rules

| ID | Rule |
| --- | --- |
| START-74 | WHEN Qwen Code starts, THE wiring MUST use `--mcp-config` to supply an MCP configuration that marks the server as trusted and MUST set `QWEN_CODE_SYSTEM_SETTINGS_PATH` to the path of a file for this run containing the administrator's system settings and a `SessionStart` hook. THE wiring MUST keep `QWEN_CODE_SYSTEM_DEFAULTS_PATH` pointing to the administrator's defaults. IF the administrator's settings cannot be read or their `SessionStart` hooks are not a list, THEN THE wiring MUST leave both variables as they are. IF Qwen Code's settings turn all hooks off, THEN THE wiring MUST leave them off and MUST NOT count on a session report. |
