# Facade Framework and Facade Extension

Facade Framework runs CLI processes and keeps their terminals. Shell, the editors and MCP
clients can reach the same agents. The CLI controls its model and saved conversations.
Use the [task index](README.md#who-reads-what) to find the rule for a particular change.

## Before you start

[Install Facade Framework](../README.md#facade-framework) or
[install Facade Extension](../extension/vscode/GUIDE.md#install-for-your-workspace-host),
which includes Facade Framework. Install and sign in to each coding CLI on the machine
where it will run.

A **Facade home** holds your settings and agent records. The default is `~/.facade`.
Each home counts as a separate machine. To share agents, use the same home in Shell
and your editor. In a VS Code Remote - SSH window, the extension runs on the remote machine.

**YOLO is on by default.** For Codex, this bypasses
approvals and the sandbox. To turn it off, set `"yolo": false` in
`facade.json` before starting the agent.

## Shell

`facade send -w` waits for the CLI to accept the message. The model may still be working
when the command returns. `facade attach` opens an existing terminal. Press **Ctrl+]** to
detach and leave the agent running.

If two agents share a name, run `facade list`. Use the agent reference, such as
`a3@devbox`, in place of the name.

## VS Code

Use **Go to Agent...** to open an existing agent's terminal. **New Agent...** starts another agent.

Closing a terminal **tab** leaves the agent running. By default, closing or
reloading the **window** stops agents you started, resumed or pinned in that
workspace. It also stops their descendants on every machine. Switching workspaces
or restarting extensions has the same effect. To keep the agents running, set
**Stop Agents On Window Close** to **Keep all agents running**.

If a VS Code terminal cannot find `facade`, choose **Install 'facade' Command in PATH...**
from the panel's menu.

## JetBrains

Install the JetBrains plugin on macOS
or Linux. In a trusted project, open **View → Tool Windows → Facade Code**. Select
an agent to open its terminal in an editor tab. Closing the tab leaves the agent running.
By default, closing the project stops the agents you started, resumed or pinned there and
their descendants. Change this in **Settings → Tools → Facade Code**.

## Let agents work together

An agent can start a helper with `start_agent` and inspect progress with `read_screen`.
To link a reply to a question, pass the original message number as `reply_to` in `send_message`.

An external app can run `facade-mcp` as an MCP server to join as a **Guest**.
A Guest takes messages with `read_messages`. With YOLO off, it can reach only
itself and the agents started under it.

## Work on another machine

`facade machine add` can install or upgrade Framework on the SSH destination. Use the machine
name from `facade machine list` with `facade start --machine`. Resolve `--workdir` on that
machine. Adding `--worktree feat-x` creates a new branch named `feat-x` from the project's
current commit.

You can also save a connection with **Manage Machines...** in VS Code.
If your laptop is connected to both `devbox` and a build server, agents on
`devbox` can reach the build server through your laptop.

## Continue later

Stopping an agent ends the run. Resume can continue the conversation only if the CLI saved
the session. To reopen the terminal on returning to a workspace, use
Pin Agent.
