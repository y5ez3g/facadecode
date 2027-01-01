# OpenCode

Change OpenCode behavior in the driver (`framework/crates/drivers/src/opencode/`).
See the [shared launch policy](README.md#how-facade-framework-starts-a-cli) for trust and unattended starts.

## Restore the parent's configuration before starting a child

Configure the model and effort in OpenCode. A Facade entry cannot set either. Auto approval
only covers permissions. OpenCode has no startup folder question to answer.

Serve this run independently. The model receives the server instructions.
The inline server replaces a person's server of the same name.
Restore the original inline configuration for child launches (START-57). If the input is not
a readable JSON object, leave it alone and start without the tools (START-18).

Keep the existing plugins from inline settings, `cli.json` or its fallback `tui.json`. Remove
the inherited session plugin by its full path before appending the new one. Turn off existing
tab mode for this run. Refuse resume without a recorded ID (LIFE-24).

The installer can leave `~/.opencode/bin` off the search path. A tokenless relay acting for
this agent must come from a second process of OpenCode's executable and name the session on
every call (SEC-25).

## Recognize a failed turn

Hold messages in shell mode and in the integrations panel. On Windows, a message ending in a
line break loses trailing spaces and line breaks.

- **A failed turn reads as an error.** OpenCode reports a turn whose model call failed as a turn that ended. When the
  error it draws over the input box, ending at that turn's summary line, is found, the agent reads as Error with the
  error's words, instead of idle. Without this, the card would show a failed turn as finished work.

## Known limits

- **An error drawn another way.** The words of a failed turn are read from the layout that OpenCode draws. Drawn another
  way, the turn reads as ended, not as failed.
- **OpenCode 1.x is not supported.** Facade Framework needs OpenCode 2.x and does not check the version. OpenCode 1.x
  starts, but Facade Framework was never tested with it, so its state and message delivery can be wrong.
- **After an upgrade from 0.1.0 or 0.1.1.** If you leave an OpenCode agent running during the upgrade, it does not pass
  your `OPENCODE_CONFIG_CONTENT` value to any OpenCode agent it starts afterward. The new agent does not inherit the MCP
  servers or permission rules you set in that variable. To avoid this, stop the old agent and resume it from a terminal
  where the variable is set, or start the new agent from there.

## Rules

| ID | Rule |
| --- | --- |
| START-31 | WHEN OpenCode starts, THE wiring MUST put the server and a `facade_*` allow rule after the person's rules into `OPENCODE_CONFIG_CONTENT` and its session plugin into `OPENCODE_CLI_CONFIG_CONTENT`, and THE daemon MUST record the replaced value for launches that inherit the run's environment. |
