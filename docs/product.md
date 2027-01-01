# Facade Framework and Facade Extension

Facade Framework runs coding CLIs such as Codex and Claude Code as agents.
You can ask one agent to review a change while another runs the tests.
Open either terminal to see the work or answer a question.

Use Shell to run agents from a terminal or script. Use Facade Extension to work with
the same agents in VS Code or a JetBrains IDE. Agents and external apps can also work together through
the Model Context Protocol (MCP).

![Shell and VS Code open agent terminals on two machines connected over SSH. An external app joins as a Guest over MCP.](assets/0-facade.svg)

## Before you start

[Install Facade Framework](../README.md#facade-framework) or
[install Facade Extension](../extension/vscode/GUIDE.md#install-for-your-workspace-host),
which includes Facade Framework. Install and sign in to each coding CLI on the machine
where it will run.

A **Facade home** holds your settings and agent records. The default is `~/.facade`.
Each home counts as a separate machine. To share agents, use the same home in Shell
and your editor. In a VS Code Remote - SSH window, the extension runs on the remote machine.

**[YOLO](framework/spec/security.md) is on by default.** For Codex, this bypasses
approvals and the sandbox. To turn it off, set `"yolo": false` in
[`facade.json`](framework/spec/interfaces/settings.md) before starting the agent.

## Shell

In a project folder, start Codex in the background as Ada. Ask Ada how to run
the tests, then open Ada's terminal to see the answer.

```sh
facade start -d --name Ada codex
facade send -w Ada "How do I run the tests in this project?"
facade attach Ada
```

The `-w` option waits for Codex to accept the message. Ada may still be working
when the command returns. Press **Ctrl+]** to detach and leave Ada running.

If two agents share a name, run `facade list`. Use the agent reference, such as
`a3@devbox`, in place of the name.

## VS Code

Choose **Go to Agent...** and select Ada. You can also use **New Agent...** to
start an agent here. Click an agent's card in the Facade Code panel to open its
terminal. Use **Filter Agents...** to choose which agents appear.

Closing a terminal **tab** leaves the agent running. By default, closing or
reloading the **window** stops agents you started, resumed or pinned in that
workspace. It also stops their descendants on every machine. Switching workspaces
or restarting extensions has the same effect. To keep the agents running, set
**Stop Agents On Window Close** to **Keep all agents running**.

If a VS Code terminal cannot find `facade`, choose **Install 'facade' Command in PATH...**
from the panel's menu.

## JetBrains

Install the [JetBrains plugin](../extension/jetbrain/README.md#install-and-open) on macOS
or Linux. In a trusted project, open **View → Tool Windows → Facade Code**. Select
an agent to open its terminal in an editor tab. Closing the tab leaves the agent running.
By default, closing the project stops the agents you started, resumed or pinned there and
their descendants. Change this in **Settings → Tools → Facade Code**.

## Let agents work together

Ask Ada to start a helper to run the tests. Ada can give the helper its task
with `start_agent` and check its progress with `read_screen`. If Ada sends a
question with `send_message`, the helper can link its reply to the question
by putting the original message number in `reply_to`.

An external app can run `facade-mcp` as an MCP server to join as a **Guest**.
A Guest takes messages with `read_messages`. With YOLO off, it can reach only
itself and the agents started under it.

## Work on another machine

Suppose you can sign in to `devbox` over SSH. Save the connection and check the
machine name. The first command can install or upgrade Facade Framework on `devbox`.

```sh
facade machine add devbox
facade machine list
```

Start Claude Code with the name from the list and the project's folder on that machine.

```sh
facade start --machine devbox --workdir /work/app claude
```

To work in a separate Git worktree, add `--worktree feat-x` before `claude`.
This creates a new branch named `feat-x` from the project's current commit.

You can also save a connection with **Manage Machines...** in VS Code.
If your laptop is connected to both `devbox` and a build server, agents on
`devbox` can reach the build server through your laptop.

## Continue later

Use **Stop Agent** or `facade stop Ada` to end Ada's run. If Codex saved the session,
continue it with **Resume Agent...** or `facade resume Ada`. To reopen an agent's
terminal when you return to the workspace, use [Pin Agent](../extension/vscode/GUIDE.md#resume-and-pin).

## Where to go next

- Find a [Shell command](framework/spec/interfaces/shell.md) or an [MCP tool](framework/spec/interfaces/mcp.md).
- Learn how to [filter the agent panel](../extension/vscode/GUIDE.md#one-panel-for-every-agent).
- Follow [a message from Shell to an agent](framework/README.md#how-a-message-reaches-an-agent).
