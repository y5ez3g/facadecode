# Kimi Code

When tools are missing, check which project the driver (`framework/crates/drivers/src/kimi/`)
configured and when the session connected. Use the [launch policy](README.md#how-facade-framework-starts-a-cli)
for shared rules on trust and unattended starts.

## Which project does Kimi Code trust?

A linked worktree has its own checkout root for MCP. The trust question can still name the
main repository. Verify the path before granting trust. With YOLO on, unattended trust covers
every project server (SEC-3). Sign-in and plan review can still block the run. With YOLO off,
the person's, project's and organization's permissions still apply to Facade tools (START-20).

## Which copy of `.kimi-code/mcp.json` matters?

Kimi Code normally reads the checkout root. It reads the working folder if there is no
checkout, if the checkout contains the person's home or if the working folder has sessions
from before 2.9.0. Resuming in a different folder can therefore leave a session without tools.

An edit takes effect immediately in open conversations. Protect both paths during cleanup
(START-39, START-69). Facade adds `facade_managed` in the working folder first, then at a
distinct checkout root unless the checkout contains the person's home. A conflict at the
root leaves that file untouched and the first entry in place. The run starts without tools.
Keep tracking the entry in the working folder until the last run that might read it ends.
Check the launch notes for duplicate keys, repeated server names or a symbolic link on the
path before assuming the server failed to start (START-18).

## When can a test check the tools and session?

- Send the first message before checking `/mcp`. Only then does Kimi Code connect, with an
  eight-second startup wait. Put instructions the model needs in the tool descriptions.
  It cannot see the MCP server instructions.
- A new session ID also needs the first message. Accept only a signed OSC 7577 report for
  this run. Never execute the reported command (START-16).
- Use full-screen mode for the recorded screen patterns, disable prompt prediction and
  hold messages in shell mode. For direct typing with Enter, allow at least 300 ms after
  the paste reaches the terminal.

## Known limits

- After `/new` an old ID can remain until the first report. A failed ID save leaves the old
  ID until a later report succeeds. Failure to save the sender PID or timestamp stops reports
  for that run. On Windows a missing trusted Kimi Code executable prevents the report.
  Choose the saved session from the resume list if the card is wrong.
- Kimi Code can load both a personal `facade` server and the managed one without warning
  (START-18). A personal relay without a credential connects as a Guest. A manually started
  CLI without a token may show `MCP server "facade_managed" failed` (SEC-43).
- Local servers inherit `FACADE_RUN_TOKEN` when set. HTTP and SSE servers can receive it
  through `bearerTokenEnvVar`.
- The daemon remembers the two paths in memory. If `.git` disappears before takeover, the
  new daemon can miss the original root and leave the entry there. Wait for every managed
  Kimi Code run in that checkout to end. At the original root, remove only
  `mcpServers.facade_managed` and only if you recognize it and its `env.FACADE_HOME`
  matches the home used for the run. Leave uncertain entries alone.
- For concurrent edits, multiple homes or an entry left after the last run, check the
  [startup limits for shared project entries](../spec/lifecycle.md#startup-limits) (START-39).
