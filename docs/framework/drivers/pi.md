# Pi

Change Pi behavior in the driver (`framework/crates/drivers/src/pi/`).
See the [shared launch policy](README.md#how-facade-framework-starts-a-cli) for trust and unattended starts.

## Distinguish trust from tool approval

Pi has no sandbox or approval switch for Facade to pass (START-20). Workspace approval applies
to this run. YOLO still controls which agents its Facade tools can reach.

Pi loads tools on demand. Keep the reply rule on the first line, the only line of server
instructions the model sees. Pi's own MCP files take priority and a second extension cannot
register the same name. A person's `facade` entry can silently replace ours (START-18). Only a
directly launched `facade-mcp` can then act as this agent (SEC-25). Other programs leave it
without Facade tools.

Pi reports session starts on resume, fork and new conversations. Wait for a named session with
a message before recording its ID and file together.

## Wait for downloads to finish

Pi can report idle and display the input box while downloading tools. Enter then puts the
line back in the box. Keep the agent at startup until downloads finish (MSG-28). Hold messages
in shell mode.

On Windows find the program behind `pi.cmd`. The kernel starts a program directly (START-21).

## Known limits

- **`--model=x` in Pi.** Pi takes a value only after a space. For `--model=x` or `--thinking=high` in a launch's words,
  Facade Framework leaves out the entry's `model` or `effort`, and Pi then uses its own default.

## Rules

| ID | Rule |
| --- | --- |
| START-32 | WHEN Pi starts, THE wiring MUST give a run extension that registers the server with deferred exposure, and one that reports the session. |
