# Oh My Pi

Change Oh My Pi behavior in the driver (`framework/crates/drivers/src/omp/`).
See the [shared launch policy](README.md#how-facade-framework-starts-a-cli) for trust and unattended starts.

## Keep the relay local to one run

Oh My Pi's default approval mode asks for nothing. Preserve the order of personal overlays.
Apply the run's overlay last and allow Facade tools individually (START-33).

Disabling sharing gives this run its own relay. Disabling idle shutdown keeps it available
between turns. Preserve disabled extensions. The model reads the server instructions.
A server imported from Codex can still load
alongside ours without warning (START-18). A tokenless relay must be a direct child to act as
this agent (SEC-25).

Update the session and its file together on start, switch and branch in the interactive UI.
Let the CLI alone report state (START-33).

## Keep automatic delivery out of menus

Send long pastes straight to attachments to bypass the large-paste menu. Recognize dialog keys
in every symbol set. Hold messages in shell mode and while a shell command runs.

Hide the connection notice for the run's own server only on success. Leave failures visible.

## Known limits

- **Two sets of tools.** If you set up a `facade` server of your own, the model sees both sets, with the same names.
- **Oh My Pi's MCP cache lock.** Processes that share an Oh My Pi state folder use the same MCP cache even with
  `mcp.shared=false`. If another process holds the cache's write lock when Oh My Pi 19.2.1 loads the run's server, Oh My
  Pi may report `database is locked` and leave the run without Facade Framework's tools.
- **Oh My Pi's `/reload`.** In Oh My Pi 19.1.1, `/reload` stops the run's `facade-mcp`. Oh My Pi still lists the server
  as connected and idle. It restarts the server only when the model next calls a Facade Framework tool or the person
  runs `/mcp reconnect facade-managed:facade`. The CLI continues to respond and the agent still receives messages.

## Rules

| ID | Rule |
| --- | --- |
| START-33 | WHEN Oh My Pi starts, THE wiring MUST give a run plugin, a settings overlay that allows each Facade tool and sets `mcp.shared=false`, `mcp.idleStopMinutes=0` and `terminal.programStatus=true`, and an extension that reports the session. THE extension MUST NOT report the agent's state, which Oh My Pi reports to the terminal via OSC 7501. |
