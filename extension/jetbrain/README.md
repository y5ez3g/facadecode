# Facade Code for JetBrains

## Guide

### Install and open

Use IntelliJ IDEA 2025.2 or later on macOS or Linux, with the Terminal plugin enabled. Other JetBrains IDEs
based on build 252 or later may work with the Terminal plugin enabled but have not been tested. The released ZIP
includes Facade Framework for macOS and Linux on arm64 and x64. An IDE on Windows refuses to install it.

1. Get `facade-code-<version>.zip` from the plugin's newest [release](https://github.com/y5ez3g/facadecode/releases),
   or [build it](#build-and-check). In **Settings → Plugins**, open the gear menu and select **Install Plugin from
   Disk…**. Choose the ZIP directly. Restart the IDE if prompted.
2. In a trusted project open **View → Tool Windows → Facade Code**. Select **New Agent** in the header.
   Choose a location and a name if needed, then select an available CLI. A CLI must already be installed on
   the selected machine. Open **Facade Code Settings** to edit the current configuration.
3. Select a row to open its interactive terminal in an editor tab. Its **⋮** menu offers details, pinning,
   renaming and stopping. **Pin Agent** and the IDE's **Pin Tab** control the same Pin. Pinning keeps your current
   editor and focus. Closing a tab leaves the agent running and keeps its Pin. Pinned agents reopen
   with the project. **Stop Agent** stops the agent and clears its Pin.
4. To give an agent files, hold Shift and drop them on its terminal. The plugin types their paths, quoted where
   needed, and leaves Enter to you. The files stay where they are.

### The panel

The JetBrains panel always uses compact, single-line rows grouped by folder. IntelliJ's global Compact Mode
is independent. Click a heading to fold it or use the arrow keys. Each project remembers its folded groups.
Pinned agents appear once at the top.
A folder's **⋮** menu starts or resumes an agent there. **Move Group Up** and **Move Group Down**
reorder the panel without moving files. **Stop Agents** immediately stops the agents in the group,
even when folded. It skips Pins, filtered-out agents and agents that joined after the menu opened.
The **⋮** menu on **Pinned** offers only **Stop and Unpin Agents**. It targets runs that were in Pinned
when the menu opened and are still there when you choose the command. A failed stop leaves the agent pinned.

Use Enter to open an agent, F2 to rename it, and Shift+F10 to show its menu. The name field opens in the
middle of the IDE. Clear the name to see **Random name**. Choose **Rename** to confirm.
With the mouse, menus open only from **⋮**. Click the same button again to dismiss the menu.
A right click does nothing.

The task stays beside the agent's name when the light turns yellow or red. A screen reader announces the
reason with the agent's name. Open the terminal to answer a question, grant permission or sign in.
The panel and tab share the CLI icon and status dot.
Green pulses in sync while the agent starts or works. With reduced motion it stays steady.
Steady yellow means input is needed and steady red means an error. The dot clears when work
finishes or the agent disconnects. A disconnected row dims until it reconnects.
Widen the panel to read more of the text. **Show Agent Details** lists the agent's session, address, start time
and folder. Hover over a shortened value to read it in full. Folded headings have no dots.

While the panel is open, its toolbar button stays highlighted as you use a menu, open a picker
or type in an agent tab. Switching to a file or another tool window restores the IDE's usual highlight.
With the panel open or closed, a dot at the top right of the Facade Code icon indicates that an agent
needs input (yellow) or has an error (red). Red takes priority. Hover over the button for the number
of agents needing attention under the current filter. Folded groups still count and each Pin counts once.

The title bar keeps **Filter Agents**, **Resume Agent** and **New Agent** visible when the pointer leaves
the tool window. In a narrow window the additional actions move into the Options menu alongside **Manage Machines**
and **Facade Code Settings**. If the shell cannot find `facade`, Options offers to add its directory in your Facade
home to PATH after showing the affected files for confirmation. That folder stays valid when you update the plugin
or the IDE.

Under **Settings → Tools → Facade Code**, choose a Facade home or leave it blank to use
`FACADE_HOME`, falling back to `~/.facade`. The folder holds settings and agent data. A new choice
applies when a project reopens. It does not move data. **Edit facade.json** opens the active file. If you have
unsaved changes, **Apply and Open** saves them first. The editor completes and checks it in IDEs with JSON support.

### Find and start agents

**Filter Agents**, **Resume Agent**, **New Agent** and **Manage Machines** open in the middle of the IDE.
Use the arrow keys to navigate, Enter to choose and Escape to dismiss. Search recent sessions by agent,
task or folder. Resume shows local agents, then other machines and saved CLI sessions. The newest
entries come first within each group. Hover over a result to see its location icon and exact path near the pointer.
A search with no results shows **No matches**. Clear it to see the full list again.
Group names appear on the right of the dividing lines, even when you only use this machine.
Auto includes project content roots and linked worktrees. Filter lists checked and in-use locations.
Both location pickers follow the panel order within a machine.
**New Agent** starts in the current project or your home folder if the project has no available
directory. A folder menu supplies its own location. The first available CLI is selected. Type to narrow the list by CLI name or key. Change
**Location** or edit **Name** in place if needed, then click a CLI or press Enter on it to launch.
Find Action lists the commands under Facade Code. Assign shortcuts in **Settings → Keymap**. **Show Agent Details**,
**Pin Agent**, **Unpin Agent**, **Rename Agent** and **Stop Agent** act on the agent in the current editor tab, or
else on the selected row.

Auto shows the project's local agents, including subfolders and linked worktrees, plus its Pins. If the project is a
folder inside a Git repository, Auto covers the whole repository, as in VS Code. All includes
other projects and machines. Click locations or press Space to check several in one visit. Search by machine
or folder without losing checks. Confirm with Enter or the Apply button. Escape or clicking outside discards the changes.
Clearing the last check restores the default scope.

Filter shows nonzero agent counts as of opening. All counts every agent and Auto includes project Pins.
The number beside a location counts just its agents, including linked worktrees. Search keeps those counts.
Filter lists each repository once per machine. Checking it includes the main checkout and all its
known linked worktrees, even when only a worktree has a running agent. Searching for the worktree
also finds its repository. Other folders remain independent. Hover over a clipped folder or repository
to read its full path.

New Agent lists CLIs first. Below the list, choose a folder, repository or worktree from the
Location dropdown and optionally edit Name. Each location shows its parent path or its repository,
with the machine name for a remote target. When the dropdown opens, each directory with running
agents shows its count on that machine. A worktree has its own count, separate from the main checkout.
The panel filter does not change these counts. Hover over a clipped location or a worktree to read the
full working path. For a proposed worktree the hint shows the source directory until the new checkout exists.
Choose **New Location…** to browse locally or type a remote path. With several machines, choose one
in the list over New Agent. The draft stays visible while you choose a machine or folder.
Hovering a repository reveals **+** in place of its count. Hover over **+** to see the repository path.
Use **+** or press Right on its highlighted row to name a new worktree branch. Confirm with **Use Branch**.
For a remote folder, enter its absolute path and choose **Use Folder**. Escape returns to the same machine.
Escape from the machine list returns to **New Location…** in the dropdown. Choosing a CLI starts the agent.

In **Manage Machines**, the local machine appears first. Each remote row shows its saved SSH destination
when available and the connection state. Hover or use the arrow keys to reveal **⋮** over the end
of the state. Moving the pointer onto **⋮** highlights the button. Select the row or its **⋮** to see
the actions for that machine. In both **Manage Machines** and **New Location**, hover over a shortened
machine name to see the icon and full name.
To add a machine, enter an SSH destination such as `user@host` and choose **Continue in Terminal**.
Splitting that terminal tab runs the command again.
To let that machine connect back, enter `user@host --bidirectional`.
Escape dismisses the current menu or input. Renaming a machine keeps it selected in the updated list.
**Remove…** asks before it removes a connection. **Remove Connection** deletes the saved connection and tries to
remove this machine's SSH key from the other machine. **Remove Both Connections** also tries to remove the reverse
connection and to revoke the other machine's SSH access here. A warning names any access that may remain. Agents keep
running on both.

Moving the pointer highlights a choice without changing the current selection. Group captions and
dividers ignore the pointer. Search and incoming batches leave picker controls in place.
Scroll bars appear only when the content overflows. On macOS, the scroll bar floats over the list,
appears when you scroll or move the pointer to the right edge, and fades when you stop scrolling and
move away. If you set **Show scroll bars** to **Always**, it stays visible beside the list. On Linux,
lists follow the IDE's scroll bar style.

### Closing and reopening a project

By default, closing a project or quitting the IDE stops the agents you started, resumed or pinned in that project and
all their descendants. **When a project closes** under **Settings → Tools → Facade Code** can also stop only the
project's own agents, stop the agents that the Auto filter shows or keep all of them running. Restarting the IDE
never stops an agent. If the IDE crashes, or is not connected to Facade Framework as it closes, its agents keep
running. So do agents on a machine that has not connected since the project opened.

The plugin connects as soon as a trusted project opens, even if you do not open the panel. Each Pin then comes
back in its tab without taking the focus. It returns to the running agent, resumes the saved session or, if the
agent never had a session, starts a new one with the same CLI, folder and name. A Pin is cleared if its agent was
removed or its saved session is gone. After any other failure the Pin stays, and a notice says why and offers
**Unpin**. To continue an agent that was not pinned, use **Resume Agent**.

### If something goes wrong

If an agent of this project crashes, a notice gives the exit code or signal when known. **View Output** opens the last
lines of its terminal. **Resume** continues its session if one was saved. When an action fails,
the title names the action and its target. The message gives the reason and any specific remedy.

Until the plugin has connected, the panel shows the progress or the reason for a failure. If the connection drops
later, the rows and tabs stay and follow their agents again once it is back. While another machine is away, a tab asks
for its agent less and less often, at most 32 seconds apart, and pauses while that machine needs a sign-in. What you
type into a terminal in the meantime is not sent. An action waits up to 30 seconds for the connection, then fails with
a notice. A stop request names the agent, not its run. If another client resumes the agent before the request arrives,
the new run can be stopped. A picker waits just as long as an action, with its name in the panel. Choosing another one
replaces it and hiding the panel cancels it.

When an agent is open in several views, such as a split editor, VS Code or `facade attach`, all of them use the
narrowest width and the fewest rows among them.

For more detail, open the IDE's log from the **Help** menu and search for `facadecode`.

### Scope

The plugin connects on the IDE host using a Unix domain socket. It shares the local Framework service with
other clients using the same absolute `FACADE_HOME` or the default `~/.facade`. If an older Framework is running there,
the plugin offers its own build once. The agents keep running during the upgrade. If the service declines, the plugin
connects to it as it is. A newer Framework is never replaced. IDE preferences for Pins, ordering, filters and folded
groups are separate per project and home. VS Code keeps its own.

Agents on this machine start with the environment of the IDE. Variables under **Settings → Tools → Terminal** do not
reach them. Set `env` in `facade.json` instead.

The plugin does not run on Windows and has not been verified with Remote Development, live SSH connections or real
provider logins.

### Build and check

With a JDK 21 and Node 24 on PATH, run these commands in `extension/jetbrain/` on macOS or Linux.

| Task | Command |
| --- | --- |
| Run the unit tests, then build the ZIP and inspect it | `./gradlew test checkPackage` |
| Use that ZIP in a real IDE, with Facade Framework and a fake CLI | `./gradlew ideTest` |
| Check it with JetBrains' Plugin Verifier, before a release | `./gradlew verifyPlugin` |

The ZIP is in `build/distributions/`. It holds the programs for your own OS and CPU only. Gradle downloads IntelliJ IDEA
Community 2025.2.4 and builds against it. The build stages the pinned Framework release with the
[shared staging tools](../scripts/framework.mjs). To build Framework from this checkout instead, set
`FACADE_FRAMEWORK_PROGRAMS=source`. That needs its Rust toolchain. The [fake CLI](../test/fakeCli.ts) runs directly
under Node. No VS Code build is required.

Before a release, leave `IDEA_HOME` unset and set `VERIFY_IDEA` to the newest installed IntelliJ IDEA, for example
`"/Applications/IntelliJ IDEA.app/Contents"`. The last two commands then use both versions. `ideTest` never uses your
IDE's profile, projects or Facade home. On macOS its IDEs cannot reach the network, and on Linux it needs `xvfb-run`.
What each check proves and its other inputs are in [testing](../../docs/extension/quality/testing.md#jetbrains).

See the [editor design](../../docs/extension/spec/design.md), [plugin rules](../../docs/extension/spec/jetbrains/rules.md)
and [review guide](DESIGN.md).
