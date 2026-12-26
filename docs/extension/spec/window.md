# Window

## Guide

This document covers the life of a VS Code window with Facade Extension, from the moment the extension activates until
the window reloads or closes. It says which Facade home a window uses, how the extension starts the Facade Framework
it carries and keeps one connection to it, what a window says when Facade Framework cannot start, how the person hears
of their own failures and of lost agent updates, which agents a window stops when it closes or reloads, how a
window upgrades its workspace from 0.1.5, what the Window Component does and what the `Facade Code` log holds.

A window is a view of the agents, never their owner. The agents run in Facade Framework, whose records and terminals
outlive every window ([LIFE-22](../../framework/spec/lifecycle.md)). So a window can start or lose its connection
without ending an agent; as it closes or reloads, it applies the window setting (WIN-21).

The agents a workspace remembers, its Pins and Pin restoration are in [agents](workspace-agents.md); agent tabs in
[terminals](terminals.md); the panel in [panel](panel.md); commands and the setting `facade.home` in
[commands](interfaces/commands.md); the files of the extension folder in [storage](interfaces/storage.md). The calls
named here are those of the [Facade Framework interface](interfaces/framework.md), and the words those of the
[glossary](../glossary.md) and Facade Framework's [glossary](../../framework/glossary.md).

A window activates in this order:

```mermaid
sequenceDiagram
    participant W as Window (workspace extension host)
    participant C as Window Component
    participant F as Facade Framework
    participant L as 0.1.5 supervisor
    break the window still holds an earlier version's settings (WIN-38)
        W->>W: reload the window, start nothing
    end
    W->>W: the Facade home - facade.home, else FACADE_HOME, else ~/.facade
    W->>C: facade.window.identity
    C-->>W: the window's identity, where the component runs
    W->>F: facade daemon --takeover, with the bundled program
    W->>F: connect, with facade daemon --detach where nothing listens
    W->>F: hello, kind ide
    F-->>W: API version, machine, operations and topics
    opt this workspace ran agents in 0.1.5
        W->>L: stop this workspace's legacy agents, confirm each exit
    end
    W->>F: watch agents, watch machines
    Note over W: the roster, the terminals, the panel
    Note over W: Pin restoration, then the 0.1.5 sessions resumed
    W->>C: retire the earlier extension host's stale tabs
```

Its connection lives like this:

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Connecting: activation
    Connecting --> Connected: hello checked
    Connecting --> Failed: no start, no hello, or a refusal
    Connected --> Reconnecting: the connection closed
    Connected --> Reconnecting: closing - a newer build takes over
    Reconnecting --> Connected: hello checked, every watch asked again
    Reconnecting --> GivenUp: Facade Framework did not start again in time
    Failed --> [*]: the panel and a notification say why
```

### Rules

**Activation and the bundled Facade Framework**

1. **WIN-1** Facade Extension activates in each window's workspace extension host once the editor has started: on this
   machine, or in a remote window on the remote machine ([EXT-6](overview.md)). Unless it reloads the window for an
   update (WIN-38), it decides the window's Facade home first, then finds the 0.1.5 workspace the window may continue,
   starts and connects Facade Framework, upgrades the workspace from 0.1.5 where it ran agents there, and then opens
   the workspace's roster, the terminals and the panel. Only then does the Command Palette offer every command
   ([CMD-6](interfaces/commands.md)).
2. **WIN-2** The extension's package carries Facade Framework's `facade` program for its platform from the release
   declared by the workspace manifest's `facadeFrameworkVersion` ([DEV-9](../islands/engineering.md)).
   At activation the window runs that program's `facade daemon --takeover` for its Facade home; what that installs and
   takes over is Facade Framework's ([NET-36](../../framework/spec/network.md),
   [NET-44](../../framework/spec/network.md), [LIFE-43](../../framework/spec/lifecycle.md)). Nothing is downloaded or
   built.
3. **WIN-3** From then on the window uses the home's launcher, which Facade Framework keeps in the home
   ([STORE-1](../../framework/spec/interfaces/storage.md)). Where no daemon listens, it runs the launcher's
   `facade daemon --detach`, follows that startup with the bundled program's `facade daemon --await-startup`, and takes
   only the daemon the startup reports, within the startup's deadline
   ([DAPI-4](../../framework/spec/interfaces/daemon-api.md)).

**The window's Facade home**

4. **WIN-4** A window's Facade home is the folder `facade.home` names, where the person set it in their user
   settings, or in a remote window in the remote machine's; else the folder `FACADE_HOME` names; else `.facade` in
   the user's home folder. A blank or `null` `facade.home` counts as unset, whatever its box shows, and a workspace
   cannot set it. The window decides its home once, as it activates.
5. **WIN-5** A `facade.home` is usable when it is absolute, or starts with `~/` or `~\` for a folder in the user's home
   folder. On Windows an absolute folder names a drive (`C:\`) or a share (`\\server\share`); `\folder` is refused as
   a relative path is. A value of another JSON type, such as `42`, is set and unusable.
6. **WIN-6** An unusable `facade.home` stops the window before anything starts, with its own words and Open Settings,
   which opens Settings at `facade.home` ([CMD-10](interfaces/commands.md)). A `FACADE_HOME` that is not absolute,
   `\folder` on Windows included, stops it with its own words and no action. An empty `FACADE_HOME` counts as unset, as
   for Facade Framework ([LIFE-44](../../framework/spec/lifecycle.md)).
7. **WIN-7** Where `facade.home` is set and usable, the window sets its extension host's `FACADE_HOME` to that folder,
   so that Facade Framework and every agent started from the window use it, and gives it to the window's terminals
   ([TAB-39](terminals.md)). Where it is unset, the window leaves `FACADE_HOME` as it found it and adds none to its
   terminals.
8. **WIN-8** A change of `facade.home` while the window runs offers `The new Facade home applies only after the
   window reloads.` with Reload Window; the window keeps its home until it reloads. A change that leaves the folder in
   use offers nothing: the same folder written another way, through a link, or in other letter case on Windows and
   macOS; or, where none was set, the folder `FACADE_HOME` or `~/.facade` already gives. Fixing an unusable value
   offers the reload too.
9. **WIN-9** A local window's Window Component writes the folder of a usable `facade.home` to `home.json` in its own
   storage on this computer, and keeps it current as the setting changes; it removes the file where none is set and
   leaves it for an unusable value. A remote window's Window Component reads that file, else `FACADE_HOME`, else
   `~/.facade`, watches it, and offers the reload of WIN-8 when the file names another folder.

**One connection per extension host**

10. **WIN-10** Each window's extension host keeps one connection to the daemon of its own Facade home, on its own
    machine: a Remote-SSH window's goes to the remote machine's Facade Framework ([EXT-6](overview.md)). Every call and
    watch of the window goes through it ([CALL-1](interfaces/framework.md) to [CALL-14](interfaces/framework.md)).
11. **WIN-11** As it activates, the window tries to connect for up to 10 seconds, every half second. Where nothing
    listens, it starts Facade Framework (WIN-3) and waits as long as that startup's deadline allows. Where it cannot
    connect, the start fails (WIN-15).
12. **WIN-12** When the connection closes, the window writes it to the log, its cards show `Reconnecting…`
    ([VIEW-9](panel.md)), its open agent tabs say the connection is lost ([TAB-20](terminals.md)), and it connects
    again: every half second for as long as something holds the socket, starting Facade Framework once where nothing
    does. Once connected, it asks for every watch again, so its cards and tabs start from new snapshots
    ([CALL-6](interfaces/framework.md)).
13. **WIN-13** Where Facade Framework cannot be started again, or does not answer within that startup's deadline,
    the window stops trying. The log says `Facade Framework cannot be reached again: {0}`, every later call fails with
    that reason, and the cards keep `Reconnecting…`. A reload of the window starts over.

**A newer Facade Framework takes over**

14. **WIN-14** When a newer build takes over the window's Facade Framework
    ([LIFE-43](../../framework/spec/lifecycle.md)), the window acknowledges its `closing`
    ([CALL-10](interfaces/framework.md)), writes `A newer Facade Framework is taking over.` to the log, and connects to
    the new build as WIN-12 says; the agents' cards and tabs stay. A call refused as `upgrading` is sent again once the
    window is connected to the new build ([CALL-11](interfaces/framework.md)).

**When Facade Framework cannot start**

15. **WIN-15** When the window cannot start Facade Framework, connect to it or set itself up, the panel shows one
    sentence in place of its progress and cards, and an error notification says the same:
    `Facade Code could not start: {0}. Select Show Log for details.` where Facade Framework's program itself could not be run, else
    `Facade Code could not start: {0}. Select Show Log for details.`, `{0}` the innermost reason alone, without the step that failed. The
    notification offers Show Log, and Reload Window where a reload can help: where Facade Framework did not answer in
    time or the connection closed. The log keeps the whole chain (WIN-36).
16. **WIN-16** A failure that [When Facade Framework cannot start](#when-facade-framework-cannot-start) names has its
    own words, which replace that sentence, with only the action its row gives.
17. **WIN-17** On Windows, a start of the Facade Framework program that returns native error 225 or 226 uses the
    message `Windows Security blocked Facade Code from starting. Select Learn More for troubleshooting steps.` in the panel and
    the notification.
    Learn More opens facadecode.com's [Windows Security page](https://facadecode.com/docs/extension/windows-security/),
    in the language of the extension's words (EXT-21).
    A missing program or an ordinary access-denied error uses its own startup diagnosis (WIN-15, WIN-16).
18. **WIN-18** After a failed start, each of the extension's commands shows the same notification again, never that the
    editor has no such command, and the Command Palette offers Open Settings alone
    ([CMD-6](interfaces/commands.md)).

**The person's failures and lost agent updates**

19. **WIN-19** A failure of something the person did in a window - a start, a resume, a stop, a rename, a Pin, opening
    an agent - is told in that window alone, as one error notification in the words of [EXT-13](overview.md). It offers
    Edit in facade.json only where this machine's settings file caused it. A failure of an agent's own operation is
    Facade Framework's to tell that agent ([MCP-6](../../framework/spec/interfaces/mcp.md),
    [MSG-23](../../framework/spec/messaging.md), [OVR-2](../../framework/spec/overview.md)); the window tells the person
    nothing of it.
20. **WIN-20** When Facade Framework ends or refuses the window's agents watch, an error notification says `Facade
    Code stopped receiving agent updates: {0}.`, `{0}` the reason, with no action, and the log keeps the reason in
    English. The cards stop changing, and nothing asks for the watch again until the window reloads.

**Closing or reloading a window**

21. **WIN-21** When the workspace extension deactivates, it applies `facade.stopAgentsOnWindowClose` to the current workspace. The default, `workspaceanddescendants`, stops the workspace roster's agents and their descendants on any machine. `workspace` selects only the roster, `auto` selects the panel's Auto scope (PICK-11), and `none` lets all agents run. The setting also applies to a reload, switching workspaces in the window and restarting extensions. The window preserves Pins for restoration. Pin recovery and stopping share the editor host’s shutdown time. If recovery finishes with time remaining and there are targets, the window sends one stop request. It waits on that connection for the whole selection’s admission result, final response or refusal. If recovery uses the remaining time, the window ends deactivation without sending the request. If the host or connection ends before a receipt arrives, the outcome is unconfirmed. A lost connection or a daemon takeover does not initiate a stop.

**The upgrade from 0.1.5**

22. **WIN-22** A window upgrades its workspace from 0.1.5 by itself, without asking, as it activates 0.1.6 or later, where
    agents of that workspace still run in the legacy implementation. It handles its own workspace alone: other
    workspaces' legacy agents run on until a window of theirs activates 0.1.6 or later.
23. **WIN-23** The window continues the 0.1.5 workspace that its window identity was handed over from, or that the URI
    ledger binds to its workspace ([DATA-3](interfaces/storage.md)). A window without a folder takes the workspace whose
    window record matches its window identity, else the workspace key VS Code's storage kept for the window:
    `facade.workspaceKey`, else `facade.orchestratorEmptyWorkspaceKey`.
24. **WIN-24** Once Facade Framework is connected, and before the workspace reads its Pins, the window finds this
    Facade home's legacy supervisors - those their registry lists, those at the socket names 0.1.5 builds use for the
    home, and the released 0.1.5 listeners it finds by name without a registry entry - and asks each for its agents.
    When the workspace has no running legacy agents, the window continues to Pin restoration and the upgrade announcement.
25. **WIN-25** Before it stops anything, the window copies the workspace's 0.1.5 Pins, `facade.pins` in
    `workspaces/<key>/workspace-state.json` in the extension folder, into `legacy-cutover.json`, keeping entries it
    cannot read as they are, so that a 0.1.5 window of the workspace still open cannot drop a Pin as its agent ends.
    A Pin saved before its CLI named the conversation takes the session of the one agent it holds, so that the
    conversation comes back.
26. **WIN-26** It then stops this workspace's legacy agents, and no other workspace's, wherever they show: at each
    supervisor of 0.1.5's protocol whose listener it has verified, it claims the workspace, as a newer window of the
    workspace does, and asks it to end each agent, which hangs up and is killed 2 seconds later. It stops nothing at a
    supervisor of an earlier protocol, and says so in the log.
27. **WIN-27** A legacy agent's exit counts only on evidence: its supervisor lists it as exited, or its process is gone
    or another process now holds its ID. The log names an unconfirmed stop, and its Pin waits (WIN-30).
28. **WIN-28** Once Pin restoration has run ([AGENT-23](workspace-agents.md)), the upgrade tries to resume the
    exact saved session of each stopped agent in the workspace, including unpinned agents. Pin restoration handles
    the agents that carried Pins hold, once per Pin. Each other resume starts a Facade Framework agent in
    the saved session on this machine ([LIFE-27](../../framework/spec/lifecycle.md)). A stopped agent without a
    saved session, or whose session Facade Framework answers is gone, starts again on this machine with its CLI, in its
    folder, with the name it had in 0.1.5. A resumed session also gets its saved name back; if that fails, the log
    records the failure.
29. **WIN-29** The first window upgrading from the legacy engine announces the Rust engine once per Facade home,
    even with no running legacy agents. Learn More opens facadecode.com's
    [upgrade guide](https://facadecode.com/docs/extension/upgrade/), in the language of the extension's words (EXT-21).
    Compatible updates keep existing sessions running and skip this announcement. The log records each stop, resume,
    start and failure, and no notification sums them up. A carried Pin that fails is reported as
    [AGENT-33](workspace-agents.md) says; any other agent the upgrade could not recover is in the log, and once it has
    stopped, any session it saved is in Resume Agent.
30. **WIN-30** Pin restoration resumes a Pin carried from 0.1.5, or starts it again, only once every legacy agent that
    may hold it or its session has a confirmed exit and every supervisor could be read; until then the Pin waits, and
    is tried again every 4 seconds. The Pins of one legacy session share one recovery, kept in `legacy-cutover.json`,
    whichever window or Pin finishes it.

**The Window Component**

31. **WIN-31** The Window Component, `facade.facadecode-window`, is installed with Facade Extension: each names the
    other in its extension pack. It runs in the window's UI extension host on this computer, in a remote window too,
    activates once the editor has started, and contributes no command, view or setting. Its four commands answer only
    a caller of the current editor session.
32. **WIN-32** The window's identity is a random token kept in `handover.json`, in the component's log folder for that
    window, made the first time it is asked for; the window keeps it through reloads. A record that holds no identity
    is reported as damaged, and one that cannot be read as unreadable; the component never makes another identity in
    their place. The identity also names the component's own version and, in a remote window, its remote authority,
    such as `ssh-remote+devbox`, which only the component sees.
33. **WIN-33** Facade Extension works without the Window Component. Without it the window has no identity: it finds
    its 0.1.5 workspace from the URI ledger and VS Code's stored keys alone (WIN-23), and it closes no stale tab.
    Nothing waits for the component, and nothing says it is missing.
34. **WIN-34** When the workspace's extension host restarts while the window and its component stay, as when a remote
    window reconnects or the extension restarts, the earlier host's agent tabs stay open with nothing behind them. Once
    the new host has reopened its agents' tabs ([TAB-36](terminals.md)), the component closes those stale tabs, title by
    title, only where every agent of that title came back, each such tab has no process of its own and their number
    matches exactly. The earlier tab of an agent that came back hidden is closed too. A person's own terminal is never
    closed.
35. **WIN-35** For that, the workspace host registers each agent tab it opens with the component, by the tab's own
    terminal object, under a numbered claim that each activation of the window renews, so that an earlier host can
    never take back its successor's tabs. When the component's own host stops, it writes the titles of the tabs
    registered with it to `terminals.json` in its log folder, and its next start reads them once.

**The log**

36. **WIN-36** The `Facade Code` log is a log channel of the Output panel, made first as the extension activates,
    so that it outlives a failed start. It records the program the window uses, each connection, its loss and a
    takeover, watches Facade Framework refused, the upgrade's stops and resumes, and the whole chain of a failed
    start. It is in English, except the error notifications about agents that it copies and some reasons it takes
    from words meant for the person, such as a lost connection or an unusable home, which are in the editor's
    language. Only a failed start's Show Log opens it; no command does.
37. **WIN-37** The extension writes into the log no prompt or message text, nothing typed into or shown in an
    agent's terminal, no CLI's arguments and nothing of the environment it sends Facade Framework
    ([TAB-39](terminals.md)), and it redacts nothing. Its own lines name such things as programs, folders, files,
    agents, sessions and the Facade home, and give an error's reason. Facade Framework's errors and what
    `facade daemon` prints go in as Facade Framework wrote them, and a line about what could not be read quotes up
    to 200 characters of it, whatever it holds: a line from Facade Framework that is not JSON, or a message that
    the panel or its webview refused.

**An update the window has not loaded**

38. **WIN-38** When the editor applies an update of Facade Extension by restarting extensions, as VS Code's Restart
    Extensions does, the window runs the new version but keeps the icons, views and settings it registered for the
    earlier one until it reloads: an icon that the new version added or renamed shows blank. Once the log is made, the
    extension compares the default of each setting its manifest declares with the default the window holds; where
    one differs or is missing, it reloads the window at once, with no notice, before it decides the Facade home or
    starts anything else. As nothing has started, the reload stops no agent (WIN-21), and the upgrade from 0.1.5 runs
    once, in the reloaded window, with its own notices (WIN-22 to WIN-30). A workspace reloads so once per version;
    where the defaults still differ after that reload, the window starts as it is. A window that loaded this version
    starts at once.

### Activation

Each step of activation names itself in the log when it fails; the person sees only the innermost reason (WIN-15).

| Step | What it does | Its failure in the log |
| --- | --- | --- |
| The update | Compares the window's defaults for the extension's settings with the manifest's; where they differ, reloads the window and starts nothing (WIN-38) | None: nothing it does can fail the start |
| The Facade home | `facade.home`, else `FACADE_HOME`, else `~/.facade` (WIN-4) | The home's own words (WIN-16) |
| The 0.1.5 workspace | Asks the Window Component for the window's identity, then the URI ledger (WIN-23) | None: a missing component leaves the ledger |
| Facade Framework | Checks `facadeFrameworkVersion`, runs `facade daemon --takeover`, connects (WIN-2, WIN-3, WIN-11) | `Could not connect to Facade Framework.` |
| The upgrade from 0.1.5 | Stops this workspace's legacy agents (WIN-24 to WIN-27) | Logged; the window starts all the same |
| The workspace | Opens the roster and the Pin restoration record ([AGENT-1](workspace-agents.md), [DATA-5](interfaces/storage.md), [DATA-4](interfaces/storage.md)) | `Could not open the workspace state.` |
| The terminals | Asks the Window Component for its terminal registry (WIN-35); opens no tab yet | `Could not set up the terminals.` |
| The panel | Watches the machines and agents, registers the panel and commands | `Could not set up the Panel.` |
| Afterwards | Pin restoration ([AGENT-23](workspace-agents.md)), the 0.1.5 sessions (WIN-28), stale tabs (WIN-34) | Notifications of their own |

### The Facade home

| `facade.home` | `FACADE_HOME` | The window's home |
| --- | --- | --- |
| Unset, blank or `null` | Unset or empty | `~/.facade` |
| Unset, blank or `null` | `/data/facade` | `/data/facade` |
| Unset, blank or `null` | `facade` (relative) | None: `FACADE_HOME must be an absolute path: facade.` |
| `~/work/facade` | Anything | `~/work/facade` in the user's home folder; `FACADE_HOME` becomes it |
| `/srv/facade` | Anything | `/srv/facade`; `FACADE_HOME` becomes it |
| `facade`, `\facade` on Windows, or `42` | Anything | None: `Home path "42" must start with ~/ or be absolute. No agents can start until it is resolved.` |

The home is the window's for its life. A remote window's home is the remote machine's, from that machine's
`facade.home` or environment, so a local window and a remote one each reach the agents of their own machine's home.
The home is shared with Facade Framework, whose files there are its own
([STORE-1](../../framework/spec/interfaces/storage.md)); the extension keeps its own in `extension/`
([DATA-1](interfaces/storage.md)).

### The connection

| What | How long |
| --- | --- |
| One attempt to open the socket | Up to 2 seconds |
| A `hello` answer | Up to 10 seconds, or what is left of a startup's deadline |
| The first connection, when something holds the socket | Up to 10 seconds, an attempt every half second |
| A startup the window ran | The deadline the startup reports, as Facade Framework gives it |
| Reconnecting while something holds the socket | No limit, an attempt every half second |
| A call made while the connection is away | Up to 30 seconds for it to come back ([CALL-12](interfaces/framework.md)) |

### When Facade Framework cannot start

| Failure | Words | Action |
| --- | --- | --- |
| The hello selects a version the window did not offer, or is refused as a different version ([CALL-3](interfaces/framework.md)) | `Facade Code cannot connect to this version of its background service. Update the Facade Code extension, then reload the window.` | None |
| A Facade Framework program cannot be found | `Facade Code is missing a required program. Reinstall the Facade Code extension.` | None |
| `FACADE_HOME` is not absolute (WIN-6) | `FACADE_HOME is set to a relative path: "{0}". Set it to an absolute path.` | None |
| On macOS and Linux, the socket's folder is not this user's own ([CALL-1](interfaces/framework.md)) | `Facade Code cannot start because the temporary folder "{0}" belongs to another account. Ask your administrator to verify the folder’s ownership for your VS Code account, then reload the window.`, `{0}` that folder | None |
| The socket path is occupied by a file or symbolic link ([CALL-1](interfaces/framework.md)) | Identify the item and ask the person to move the item or the link and reload the window. | None |
| The installed version information is invalid | `Facade Code could not start because its version information is invalid. Reinstall the Facade Code extension.` | None |
| `facade.home` is not usable (WIN-5) | `The "facade.home" setting has an invalid path: "{0}". Open Settings and enter an absolute path or a path starting with ~/.`, `{0}` the value as typed, or its JSON | Open Settings |
| The workspace's roster cannot be read ([DATA-4](interfaces/storage.md)) | `Facade Code could not read workspace agent records from "{0}": {1}. Fix the reported problem, then reload the window.` The fields name the file and the underlying problem. | None |
| The workspace's Pin restoration record cannot be read ([DATA-5](interfaces/storage.md)) | `Facade Code could not read pinned agent records from "{0}": {1}. Fix the reported problem, then reload the window.` The fields name the file and the underlying problem. | None |
| On Windows, the program's startup returns native error 225 or 226 (WIN-17) | `Windows Security blocked Facade Code from starting. Select Learn More for troubleshooting steps.` | Learn More |
| Facade Framework's program could not be run otherwise | `Facade Code could not start: {0}. Select Show Log for details.`, the innermost reason | Show Log |
| Anything else: the terminals, a connection that closed or did not answer in time, Facade Framework exiting with an error or refusing | `Facade Code could not start: {0}. Select Show Log for details.`, the innermost reason | Show Log; Reload Window where Facade Framework did not answer in time or the connection closed |

225 and 226 are Windows' codes for blocking or removing a file flagged by security software. Windows or Node
errors without either code use the other rows in the table. The panel shows the same words and offers Learn More
where the notification has it.

### The upgrade from 0.1.5

0.1.5 ran every agent in a background supervisor of the legacy implementation, one per Facade home, which marked each
agent with its workspace and outlived window reloads. From 0.1.6 on, agents run in Facade Framework alone. A window
moves its own workspace's legacy agents there on the first upgrade from 0.1.5.

1. It finds the 0.1.5 workspace it continues (WIN-23).
2. It asks this home's supervisors which agents of that workspace still run (WIN-24).
3. It copies the workspace's Pins into `legacy-cutover.json` (WIN-25), then stops those agents and confirms each exit
   (WIN-26, WIN-27).
4. Pin restoration runs for the workspace, the carried Pins included
   ([AGENT-23](workspace-agents.md), [AGENT-31](workspace-agents.md), WIN-30).
5. It resumes each other stopped agent's saved session, or starts the agent again where it has none (WIN-28), and
   logs what became of each (WIN-29).

Recovering both pinned and unpinned sessions lets people return to the conversations that were open before the
upgrade. When two windows share a workspace, the migration applies to that workspace once. The first window of a home migrating from 0.1.5 introduces the Rust engine, even with no running agents.

| Outcome | Words |
| --- | --- |
| Introduction | `Facade Code now uses Facade Framework, an engine written in Rust. Select Learn More to read the upgrade guide.` |

The log names each agent the upgrade could not recover and why: an unconfirmed exit, a Pin that could not be restored,
or a refused resume or restart.

### The Window Component

The Window Component is the small UI-side extension `facade.facadecode-window`, titled Facade Code Window Component.
VS Code runs a workspace extension where the workspace is, which for a remote window is the remote machine; only a UI
extension runs where the window is and sees what belongs to the window itself: its log folder, its terminal objects
across a restart of the workspace's host, and its remote authority.

| Command | Asked by | Answers |
| --- | --- | --- |
| `facade.window.identity` | The upgrade, as the window activates (WIN-23) | The window's identity, its remote authority and the component's version; or that its record is damaged or unreadable |
| `facade.window.terminalOwner` | The terminals, as the window activates (WIN-35) | The window's identity, to make the window's claim |
| `facade.window.terminals` | The terminals: `activate`, then `begin`, `finish` or `cancel` for each tab, then `retire` (WIN-34, WIN-35) | Whether it took the request; a ticket for `begin` |
| `facade.window.legacyInstance` | Pin restoration of a window without a folder ([DATA-9](interfaces/storage.md)) | The 0.1.5 window instance its identity record names |

Each command answers only a caller that sends the current editor session (`vscode.env.sessionId`): a late caller of an
earlier session gets nothing. The first `facade.window.identity` of a window also starts the component's work on the
home: a local window's writes `home.json`, a remote window's reads it (WIN-9).

### The log

The log is the `Facade Code` channel of the Output panel, with each line's time and level. Its lines are English
whatever the editor's language, but for the copies of notifications and the reasons WIN-36 names. Among its lines:

| Line | When |
| --- | --- |
| `Using Facade Framework program {0}.` | The window has selected the home's launcher (WIN-3) |
| What `facade daemon` printed, as it printed it | Each `facade daemon` the window runs (WIN-2, WIN-3); for one that failed, inside the failed start's chain or WIN-13's line |
| `Connected to Facade Framework {0}.`, the build | Each connection |
| `The connection to Facade Framework closed.` | The connection closed (WIN-12) |
| `A newer Facade Framework is taking over.` | `closing` (WIN-14) |
| `Facade Framework cannot be reached again: {0}` | The window stopped trying (WIN-13) |
| `Facade Framework refused to watch {0}: {1}` | A watch was refused ([CALL-4](interfaces/framework.md)) |
| `Facade Code stopped receiving agent updates: {0}` | WIN-20 |
| `Stopped {0} legacy agents of workspace {1}: {2}.`, the resumes and the starts | The upgrade from 0.1.5 (WIN-26, WIN-28) |
| `Facade Extension could not start: {0}` | A failed start, the chain outermost first, joined by ` <- ` (WIN-15) |
| An error notification about an agent, as shown, in the editor's language | A crash, or an agent the window could not open, pin, unpin or resume |
| `Facade Framework sent a line that is not JSON: {0}`, with the line's first 200 characters | A line from Facade Framework could not be read (WIN-37) |
| `The panel refused a message from its webview: {0}` and `The panel's webview failed: The panel refused a message: {0}`, with the message's first 200 characters | The panel or its webview refused a message (WIN-37) |

A failed start's whole chain reads, for example,
`Facade Extension could not start: Could not set up the terminals. <- The terminals did not start.`, while the person
sees `Could not start Facade Code: The terminals did not start.`

### Scenarios

- You open a folder in VS Code. The panel shows its progress, then the workspace's agents, and the Command Palette
  offers every command.
- You set `facade.home` to `~/work/facade` in Settings. You see `The new Facade home applies only after the window
  reloads.`; Reload Window opens the window on that home, and `facade` typed in a new terminal reaches the same agents.
- You type `facade` as `facade.home`. The panel and a notification say `Home path "facade" must start with ~/ or be
  absolute. No agents can start until it is resolved.`; Open Settings takes you to the setting, and fixing it offers
  the reload.
- A Windows startup error with code `225` gives the message
  `Windows Security blocked Facade Code from starting. Select Learn More for troubleshooting steps.` in the panel and notification.
  Learn More opens the Windows Security page of facadecode.com, in Chinese where VS Code shows Chinese.
- Facade Framework's daemon crashes while a tab shows an agent. The card says `Reconnecting…` and the tab says it lost
  the connection; once Facade Framework is back ([LIFE-41](../../framework/spec/lifecycle.md)), the window connects
  again and the tab redraws.
- You install a newer Facade Framework from the Shell while the window is open. The log says `A newer Facade Framework
  is taking over.`; the cards stay, and the window carries on with the new build.
- With Keep all agents running selected, you reload a window with three agents running. The panel shows the same
  three agents, and their pinned tabs open again in their groups.
- You update to 0.1.6 and reload a window whose workspace ran three agents in 0.1.5: two with a session, one of them
  pinned, and one without. Both sessions come back in Facade Framework, the Pin kept, the third starts again in its
  folder with its name, and you see the Rust engine introduction; a 0.1.5 window of another
  workspace keeps its agents until it reloads.
- A remote window's extension host restarts. Its agent tabs come back, and the Window Component closes the dead tabs
  the earlier host left.
- You update Facade Code from 0.1.5 to 0.1.6 while VS Code is open, and select Restart Extensions. The window reloads
  by itself once; then the upgrade stops the workspace's 0.1.5 agents, you see the Rust engine introduction, the
  agents resume in Facade Framework, and every icon of 0.1.6 shows.

### Why it works this way

- The home is decided once: a window that switched homes while running would show one home's agents through another's
  connection. A reload is the one clean point to switch, so a change offers it.
- `facade.home` beats `FACADE_HOME` because the person set it for this machine on purpose, and `FACADE_HOME` is often
  set by a tool or a test for something else.
- An unusable home stops the window rather than falling back to `~/.facade`: a fallback would start agents in a home
  the person did not mean, with other settings and other agents.
- The extension carries Facade Framework so that a window works without a separate install, and runs it through the
  home's launcher so that every window, Shell and agent of that home use one build.
- A window ends an agent only through the person's Stop Agent ([AGENT-12](workspace-agents.md)) and the setting it
  applies as it closes or reloads (WIN-21): no editor signal tells a close from a reload, so one setting covers both.
- Windows Security has its own words: a quarantined program fails as a missing file, which a reload cannot fix and a
  reinstall only repeats; the person has to allow it in their security settings.
- The upgrade stops a legacy agent before resuming its session, and resumes only after the exit is confirmed, so that
  a conversation never runs twice. It resumes every agent, not only the pinned ones, because 0.1.5 never lost one on a
  reload; for the same reason an agent without a saved session starts again in its folder rather than being lost
  (owner, 2026-12-02).
- The upgrade shows no counts of the agents it could not recover. Such a notification sent the person to Output and a
  log's name, with no button to get there, and said less than the log; an agent that did not come back is in the log,
  and once it has stopped, any session it saved is in Resume Agent (owner, 2026-12-09).
- Stale tab cleanup closes a tab only when its whole title group came back and its tab has no process: a tab it cannot
  prove dead stays, as a dead tab costs a click and a closed live one costs work.
- An update by Restart Extensions reloads the window because nothing else shows the new version's icons. VS Code takes
  the new version for the extension it already registered, as both have one ID, so it registers neither the new
  version's icons, views and settings nor removes the earlier one's; a reload registers them anew. No icon name
  avoids that: a name the earlier version did not have is never registered. The settings' defaults are the one part
  of that registration the extension can read, so they tell a window that has not loaded this version.
- That reload comes before anything starts, and without a question: a reload after the start would stop the agents
  the upgrade from 0.1.5 just resumed (WIN-21), and one during the upgrade would leave its stopped agents unresumed.
  The person chose Restart Extensions to apply the update; the reload finishes it (owner, 2026-12-09).

### Not done

- No reload offered for lost agent updates (WIN-20); see the open questions.
- No download or build of Facade Framework at activation, and no Facade Framework other than the home's build.
- No upgrade of a workspace until a window activates 0.1.6 or later, and no stop at a supervisor of an earlier protocol.
- No `agents.log`, `events.jsonl`, diagnostics report or diagnostics command: the Output log is the one log.
- No redaction: the log hides or masks nothing (WIN-37).
- No wait for a missing Window Component and no notice of it (WIN-33).
- No support for untrusted or virtual workspaces ([EXT-16](overview.md)).
- No notice of WIN-38's reload, and no second reload for one version in a workspace.

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| WIN-1 | WHEN the editor has started a window, THE extension MUST activate in its workspace extension host and, unless WIN-38 reloads the window, MUST decide the Facade home, find the 0.1.5 workspace, start and connect Facade Framework, stop the workspace's legacy agents, then open the roster, the terminals and the panel, in that order; only after that MAY the Command Palette offer every command. | `extension/vscode/package.json` `activationEvents`, `extensionKind`; `extension/vscode/src/extension.ts` `activate`; `extension/vscode/src/host/service.ts` `activateFacade`; `extension/vscode/src/host/framework/index.ts` `activateFramework` | `extension/vscode/src/test/host.activation.test.ts` `Facade Extension: Home that the person set is this window's Facade home before anything reads it…` | implemented |
| WIN-2 | WHEN the window activates, THE extension MUST check that `facadeFrameworkVersion` is a version, MUST run its bundled program's `facade daemon --takeover` with `FACADE_HOME` set to the window's home, and MUST NOT download or build Facade Framework; IF the manifest has no valid version, THEN the start MUST fail. | `extension/vscode/src/host/framework/index.ts` `activateFramework`; `extension/vscode/src/host/framework/rpc.ts` `startDaemon`; `extension/vscode/src/host/framework/daemonTypes.ts` `FACADE_PROGRAM` | `extension/vscode/src/test/frameworkConnection.test.ts` `carries typed startup refusal and planned restart details through the editor adapter` | implemented |
| WIN-3 | WHEN the window connects and no daemon listens, THE extension MUST run the home's launcher `facade daemon --detach`, follow the startup with the bundled program's `facade daemon --await-startup`, and accept only a hello whose `pid` is the daemon the startup reported, before the startup's deadline. | `extension/vscode/src/host/framework/connection.ts` `Link.reach`; `extension/vscode/src/host/framework/rpc.ts` `startDaemon`, `waitForStartup` | `extension/vscode/src/test/frameworkConnection.test.ts` `picks up the native startup window after detach returns at the lock…`, `uses the bundled observer when the installed launcher cannot return a ticket`, `reports the failed accepted startup from the native observer` | implemented |
| WIN-4 | WHEN the window activates, THE extension MUST take as its Facade home the usable `facade.home` of the user's or the remote machine's settings, ELSE `FACADE_HOME`, ELSE `.facade` in the user's home folder; it MUST read a blank or `null` value as unset, MUST NOT read a workspace's value, and MUST keep the home until the window reloads. | `extension/vscode/src/host/home.ts` `useFacadeHome`, `homeSetting`; `extension/vscode/src/record/paths.ts` `facadeRoot` | `extension/vscode/src/test/host.activation.test.ts` `Facade Extension: Home that the person set is this window's Facade home before anything reads it…` | implemented |
| WIN-5 | WHEN `facade.home` is read, THE extension MUST take it as usable only where it is absolute, on Windows on a drive or a share, or starts with `~/` or `~\`, which it MUST resolve in the user's home folder; a value of another JSON type MUST be unusable. | `extension/vscode/src/host/home.ts` `homePathOf`, `homeSetting`; `extension/vscode/src/record/paths.ts` `isFullyQualified` | `extension/vscode/src/test/host.activation.test.ts` `a Windows Facade home names its drive or share…`, `a Facade Extension: Home that is no path starts nothing in this window…` | implemented |
| WIN-6 | IF `facade.home` is set and unusable, THEN THE extension MUST start nothing and say `The "facade.home" setting has an invalid path: "{0}". Open Settings and enter an absolute path or a path starting with ~/.` with Open Settings at `@id:facade.home`; IF `FACADE_HOME` is set and not absolute, THEN it MUST start nothing and say `FACADE_HOME is set to a relative path: "{0}". Set it to an absolute path.`; an empty `FACADE_HOME` MUST count as unset. | `extension/vscode/src/host/service.ts` `activateFacade`, `wordsOf`; `extension/vscode/src/host/home.ts` `UnusableHome`, `unusableHomeText`; `extension/vscode/src/record/paths.ts` `RelativeFacadeHome` | `extension/vscode/src/test/host.activation.test.ts` `a Facade Extension: Home that is no path starts nothing in this window…`, `a Windows Facade home names its drive or share…`, `in a remote window, Open Settings opens the Remote tab…` | implemented |
| WIN-7 | WHERE `facade.home` is set and usable, THE extension MUST set its extension host's `FACADE_HOME` to that folder and add it to the window's terminals' environment; WHERE it is unset, it MUST leave `FACADE_HOME` unchanged and add none. | `extension/vscode/src/host/home.ts` `useFacadeHome` | `extension/vscode/src/test/host.activation.test.ts` `Facade Extension: Home that the person set is this window's Facade home before anything reads it…` | implemented |
| WIN-8 | WHEN `facade.home` changes while the window runs, also after an unusable value stopped it, THE extension MUST offer `The "facade.home" setting changed. Select Reload Window to apply the change.` with Reload Window, unless the new value names the folder in use, written another way, through a link or in other letter case on Windows and macOS, or, where none was set, the folder `FACADE_HOME` or `~/.facade` gives. | `extension/vscode/src/host/home.ts` `useFacadeHome`, `reloadOffer`, `homeReloadText`; `extension/vscode/src/base/files.ts` `isSameFolder` | `extension/vscode/src/test/host.activation.test.ts` `fixing an unusable Facade Extension: Home offers the reload that uses it…`, `a change of Facade Extension: Home that leaves the folder the window uses…` | implemented |
| WIN-9 | WHEN a local window's component is first asked for the window's identity, and WHEN `facade.home` changes after that, THE component MUST write a usable value's folder to `home.json` in its global storage, remove the file where none is set and leave it for an unusable value; WHEN a remote window's component is first asked, it MUST read that file, else `FACADE_HOME`, else `~/.facade`, MUST watch it, and MUST offer WIN-8's reload when it names another folder. | `extension/vscode/src/host/window.ts` `useWindowHome`; `extension/vscode/src/host/home.ts` `rememberHome`, `rememberedHome`, `useRememberedHome`, `homeRecordOf` | `extension/vscode/src/test/host.activation.test.ts` `native identity starts the local writer of the remembered Facade home…`, `native remote identity reads the remembered local home and sees writes during watch registration…` | implemented |
| WIN-10 | THE extension MUST keep one connection per extension host to the daemon of that host's Facade home, and MUST send every call and watch of the window through it. | `extension/vscode/src/host/framework/index.ts` `activateFramework`; `extension/vscode/src/host/framework/connection.ts` `connectFramework`, `Link` | `extension/vscode/src/test/frameworkConnection.test.ts` `uses the exact daemon socket name` | implemented |
| WIN-11 | WHEN the window activates, THE extension MUST try to connect every 0.5 s for up to 10 s and, IF nothing listens, THEN start Facade Framework and wait until that startup's deadline; IF it cannot connect, THEN the start MUST fail. | `extension/vscode/src/host/framework/connection.ts` `Link.open`, `Link.reach`, `START_WAIT_MS`, `RETRY_MS` | `extension/vscode/src/test/frameworkConnection.test.ts` `uses the same monotonic deadline for editor hello across wall-clock changes` | implemented |
| WIN-12 | WHEN the connection closes, THE extension MUST log it, MUST tell every watch it is disconnected, and MUST connect again every 0.5 s, starting Facade Framework once where nothing listens; WHEN connected again, it MUST ask for every watch again. | `extension/vscode/src/host/framework/connection.ts` `Link.closed`, `Link.lose`, `Link.reconnect`, `Link.install` | `extension/vscode/src/test/frameworkConnection.test.ts` `reconnects Attach when the new daemon reuses a watch ID`; `extension/vscode/src/test/integration/frameworkWindowDriver.ts` `activate` (the `lifetime` journey) | implemented |
| WIN-13 | IF Facade Framework cannot be started again or does not answer within that startup's deadline, THEN THE extension MUST stop reconnecting, log `Facade Framework cannot be reached again: {0}` and fail every later call with that reason. | `extension/vscode/src/host/framework/connection.ts` `Link.reconnect`, `Link.until` | none | implemented |
| WIN-14 | WHEN Facade Framework sends `closing`, THE extension MUST acknowledge it as CALL-10 says, log `A newer Facade Framework is taking over.` and reconnect as WIN-12 says, keeping its cards and tabs; a call refused as `upgrading` MUST be sent again on the new connection. | `extension/vscode/src/host/framework/connection.ts` `Link.closing`, `Link.call` | `extension/vscode/src/test/frameworkConnection.test.ts` `reconnects Attach when the new daemon reuses a watch ID`; `extension/vscode/src/test/integration/frameworkMultiWindow.ts` `sharedAttachJourney` (`shared-attach`) | implemented |
| WIN-15 | IF the window cannot start, connect or set itself up, THEN THE extension MUST show in the panel and in an error notification `Facade Code could not start: {0}. Select Show Log for details.` WHERE Facade Framework's program itself could not be run, ELSE `Facade Code could not start: {0}. Select Show Log for details.`, with the innermost reason alone, MUST offer Show Log, and MUST offer Reload Window only where the innermost failure is a connection that closed or did not answer in time. | `extension/vscode/src/host/service.ts` `sayActivationFailed`, `wordsOf`, `failurePage`; `extension/vscode/src/host/framework/rpc.ts` `startupFailureOf` | `extension/vscode/src/test/host.activation.test.ts` `a window whose Facade Extension could not start: each of its commands says why…`; `extension/vscode/src/test/integration/frameworkMultiWindow.ts` `activationFailure` (`activation-failure`) | implemented |
| WIN-16 | IF the start fails as a row of the failure table says, THEN THE extension MUST say that row's words instead, with that row's action alone. | `extension/vscode/src/host/service.ts` `wordsOf`; `extension/vscode/src/host/framework/rpc.ts` `startupFailureOf`; `extension/vscode/src/host/framework/connection.ts` `verifyHello`; `extension/vscode/src/host/framework/workspace.ts` `readRoster`, `readRound` | `extension/vscode/src/test/frameworkConnection.test.ts` `carries typed startup refusal and planned restart details through the editor adapter`; `extension/vscode/src/test/windowsSecurity.test.ts` `off Windows, a missing program is the missing program…`; `extension/vscode/src/test/integration/frameworkMultiWindow.ts` `incompatibleActivation` (`incompatible-activation`) | implemented |
| WIN-17 | WHERE the window runs on Windows, IF starting Facade Framework returns native error 225 or 226, THEN THE extension MUST say `Windows Security blocked Facade Code from starting. Select Learn More for troubleshooting steps.` with Learn More as its sole action, opening facadecode.com's Windows Security page in the language of the extension's words. Otherwise it MUST use the applicable startup failure row. | `extension/vscode/src/host/framework/rpc.ts` `startupFailureOf`; `extension/vscode/src/host/service.ts` `wordsOf`, `WINDOWS_SECURITY_PAGE`; `extension/vscode/src/host/notify.ts` `sitePage` | `extension/vscode/src/test/windowsSecurity.test.ts`; `extension/vscode/src/test/host.activation.test.ts` `a Windows block points Learn More to facadecode.com's Windows Security page…`; `extension/vscode/src/test/integration/frameworkMultiWindow.ts` `activationFailure` | implemented |
| WIN-18 | WHILE the start has failed, each of THE extension's commands MUST show the failure's notification again. | `extension/vscode/src/host/service.ts` `sayActivationFailed`; `extension/vscode/package.json` `menus.commandPalette` | `extension/vscode/src/test/host.activation.test.ts` `a window whose Facade Extension could not start: each of its commands says why…` | implemented |
| WIN-19 | WHEN an operation the person started in a window fails, THE extension MUST tell it in that window alone as one error notification, offering Edit in facade.json only where this machine's settings file caused it (`configuration_invalid`), and MUST NOT notify the person of an agent's own failures. | `extension/vscode/src/host/framework/index.ts` `activateFramework` (`withSettingsError`, `notifyError`); `extension/vscode/src/host/human.ts` `WindowHuman.error` | `extension/vscode/src/test/host.human.test.ts` `…an error is one line with no Show, and Edit in facade.json only where the settings file caused it` | implemented |
| WIN-20 | WHEN Facade Framework ends or refuses the agents watch, THE extension MUST show `Facade Code stopped receiving agent updates: {0}. Open Output and select Facade Code for details.` with no action, log the reason in English, and MUST NOT ask for the watch again before the window reloads. | `extension/vscode/src/host/framework/index.ts` `activateFramework` (`updatesLost`); `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents` (`ended`); `extension/vscode/src/host/framework/connection.ts` `Link.watchRefused`, `Link.watchEnded` | `extension/vscode/src/test/host.frameworkStart.test.ts` `…losing the agents watch before its first snapshot reports the failure once` | implemented |
| WIN-21 | WHEN the workspace extension deactivates, IT MUST preserve Pins. IF Pin recovery finishes with time left before the shared deactivation deadline and `facade.stopAgentsOnWindowClose` selects targets, IT MUST send one request and wait within that deadline for a complete admission, final result or refusal on the same connection and request ID. IF Pin recovery consumes the remaining time, IT MUST end deactivation without sending the stop. The default MUST select the roster and all descendants. A connection loss or takeover MUST NOT initiate the stop. | `extension/vscode/src/extension.ts` `deactivate`; `extension/vscode/src/host/framework/index.ts` `activateFramework` (the returned stop) | `extension/vscode/src/test/integration/frameworkWindowDriver.ts` `activate` (the `lifetime` journey) | implemented |
| WIN-22 | WHEN a window activates and agents of its 0.1.5 workspace still run in the legacy implementation, THE extension MUST upgrade that workspace without asking, and MUST NOT stop another workspace's legacy agents. | `extension/vscode/src/host/implementation.ts` `stopLegacyAgents`; `extension/vscode/src/host/legacyCutover.ts` `stopLegacyRuns` | `extension/vscode/src/test/host.legacyCutover.test.ts` `stops a run another released window shows and keeps the unrecognized Pin entries…`; `extension/vscode/src/test/integration/cutover.ts` `legacyCutover` (`cutover-separate-workspaces`, `cutover-prior-owner`) | implemented |
| WIN-23 | WHEN the window looks for its 0.1.5 workspace, THE extension MUST take the key its window identity was handed over, ELSE the URI ledger's binding, ELSE for a window without a folder the key of the window record matching its identity and URI, ELSE `facade.workspaceKey`, ELSE `facade.orchestratorEmptyWorkspaceKey` from VS Code's workspace state. | `extension/vscode/src/host/implementation.ts` `legacyPredecessor`, `folderlessOwner`; `extension/vscode/src/record/workspace.ts` `resolveWorkspaceRecord` | `extension/vscode/src/test/record.windowIdentity.test.ts` `the continuing window retains its key across different editor sessions; a separate copied workspace does not` | implemented |
| WIN-24 | WHEN Facade Framework is connected and before the workspace reads its Pins, THE extension MUST list the legacy agents of the workspace at each supervisor of the home it finds - in the registry, at 0.1.5's socket names for the home, and as released listeners without a registry entry - and IF none runs, THEN skip the stop and recovery of running agents. | `extension/vscode/src/host/legacyCutover.ts` `stopLegacyRuns`, `inventory`, `open`; `extension/vscode/src/host/migration/supervisor.ts` `releasedPtydSockets`, `PtydClient` | `extension/vscode/src/test/host.legacyCutover.test.ts` `stops this workspace’s agents at the released home-suffixed supervisor without any registry…`, `stops nothing while the supervisor cannot list the workspace’s runs…`; `extension/vscode/src/test/legacySupervisor.test.ts` `observes the released supervisor with read-only requests` | implemented |
| WIN-25 | WHEN legacy agents of the workspace run, THE extension MUST copy the workspace's saved 0.1.5 Pins, unrecognized entries kept, into `legacy-cutover.json` before it stops any of them, and MUST give a Pin without a session the session of the agent it holds WHERE exactly one session is held by it with its CLI and folder. | `extension/vscode/src/host/legacyCutover.ts` `stopLegacyRuns`, `frozenPins`, `withHeldSession`; `extension/vscode/src/host/legacyPins.ts` `readLegacyPins` | `extension/vscode/src/test/host.legacyCutover.test.ts` `freezes the saved Pins before it stops the workspace’s agents…`, `stops a run another released window shows…`; `extension/vscode/src/test/host.legacyPinRecovery.test.ts` `a Pin saved before its CLI named the session takes the session of the agent it holds…` | implemented |
| WIN-26 | WHEN it stops the workspace's legacy agents, THE extension MUST stop only at a supervisor of protocol 17 whose listener it verified, MUST claim the workspace there, MUST record each stop before asking for it, and MUST ask for each with a 2-second grace; IF a supervisor speaks an earlier protocol, THEN it MUST stop nothing there and log that. | `extension/vscode/src/host/legacyCutover.ts` `stopAt`, `TERMINATE_GRACE_MS`; `extension/vscode/src/record/ownership.ts` `nextOwnerClaim` | `extension/vscode/src/test/host.legacyCutover.test.ts` `stops this workspace’s agents at the released home-suffixed supervisor…`; `extension/vscode/src/test/integration/cutover.ts` `legacyCutover` (`cutover-live`) | implemented |
| WIN-27 | THE extension MUST count a legacy agent's exit only where its supervisor lists it exited, its process is gone or another process holds its ID, and IF an exit is not confirmed, THEN it MUST NOT resume that session and MUST log it. | `extension/vscode/src/host/legacyCutover.ts` `reconcile`, `processGone`; `extension/vscode/src/host/implementation.ts` `stopLegacyAgents`, `resumeStopped` | `extension/vscode/src/test/host.legacyCutover.test.ts` `settles a missing queued run only on its exact supervisor’s verified list…`, `opens Facade Framework while an unconfirmed stop keeps its Pin pending…`; `extension/vscode/src/test/integration/cutover.ts` `legacyCutover` (`cutover-uncertain`) | implemented |
| WIN-28 | WHEN Pin restoration has run, THE extension MUST resume each stopped legacy agent's exact saved session where a Pin does not hold it, and MUST leave the agents a Pin holds to Pin restoration, once per Pin, logging a Pin that holds no agent; WHERE a stopped agent that no Pin holds has no saved session, or Facade Framework answers its resume with `session_not_found`, THE extension MUST start its CLI again on this machine, in its folder, with its 0.1.5 name, and log the start or its failure. A resumed session MUST get its saved name back when possible, AND a rename failure MUST be logged. | `extension/vscode/src/host/implementation.ts` `resumeStopped`; `extension/vscode/src/host/legacyCutover.ts` `observed`, `pinOf`; `extension/vscode/src/host/framework/index.ts` `activateFramework` | `extension/vscode/src/test/integration/cutover.ts` `legacyCutover` (`cutover-live`, `cutover-exited`); `extension/vscode/src/test/host.legacyPinRecovery.test.ts` `the upgrade starts again each stopped agent without a saved session…`, `the upgrade keeps the name 0.1.5 gave each agent it stops…` | implemented |
| WIN-29 | WHEN this home first upgrades a workspace from the legacy engine, THE extension MUST show the introduction once with Learn More opening facadecode.com's upgrade guide in the language of the extension's words, including when no agents run. It MUST log each stop, resume, start and failure, AND MUST NOT show a notification that sums up the recovery; a carried Pin's failure is reported as AGENT-33 says. A compatible update MUST NOT show the introduction. | `extension/vscode/src/host/implementation.ts` `stopLegacyAgents`, `resumeStopped`, `UPGRADE_PAGE`; `extension/vscode/src/host/notify.ts` `sitePage` | `extension/vscode/src/test/integration/cutover.ts` `legacyCutover`; `extension/vscode/src/test/host.legacyPinRecovery.test.ts` `the upgrade starts again each stopped agent without a saved session…` | implemented |
| WIN-30 | WHEN Pin restoration asks for a 0.1.5 Pin, THE extension MUST defer it while a legacy agent that may hold it or its session has no confirmed exit or a supervisor cannot be read, and MUST share one recovery per legacy session across windows and Pins in `legacy-cutover.json`. | `extension/vscode/src/host/legacyCutover.ts` `legacyPinMigration`, `heldAfterScan`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.recheckLegacyPins`, `LEGACY_RECHECK_MS` | `extension/vscode/src/test/host.legacyCutover.test.ts` `defers a new Pin recovery when released supervisor enumeration fails…`, `holds only the matching session across directories and shares one result across Pin IDs…`, `two workspace Pins for an exact legacy run share a durable recovery after exit…`; `extension/vscode/src/test/host.legacyPinRecovery.test.ts` `a carried Pin without a saved session waits for the legacy agents it holds…` | implemented |
| WIN-31 | THE Window Component MUST name Facade Extension in its extension pack and Facade Extension the component, MUST run as a UI extension activated once the editor has started, MUST contribute no command, view or setting, and MUST answer its commands only for the current editor session. | `extension/vscode/window/package.json`; `extension/vscode/package.json` `extensionPack`; `extension/vscode/scripts/build.mjs`; `extension/vscode/src/host/window.ts` `activate` | `extension/vscode/scripts/package.test.mjs` `the packaged window dependency runs locally, exports no API and contains no native backend or test driver`, `the window matches the Extension version…` | implemented |
| WIN-32 | WHEN the component is first asked for the window's identity, IT MUST read the token from `handover.json` in its log folder, or make a random one where the file is missing, MUST report a record without a valid token as damaged and one it cannot read as unreadable without making another, and MUST add its own version and a remote window's authority. | `extension/vscode/src/host/window.ts` `activate`; `extension/vscode/src/record/windowIdentity.ts` `windowToken`, `DamagedWindowRecord`; `extension/vscode/src/base/windowIdentity.ts` `isWindowIdentity` | `extension/vscode/src/test/host.activation.test.ts` `the identity command answers the current session with the persisted window token…`, `a damaged handover record: the window component reports the damage without inventing an identity`, `a handover record that cannot be read is reported as unreadable by the window component`; `extension/vscode/src/test/record.windowIdentity.test.ts` `a corrupt existing window record fails without inventing a different owner identity` | implemented |
| WIN-33 | WHERE the Window Component does not answer, THE extension MUST start without a window identity and without stale tab cleanup, and MUST NOT wait for the component or say that it is missing. | `extension/vscode/src/host/implementation.ts` `legacyPredecessor`; `extension/vscode/src/host/windowComponent.ts` `optionalTerminalOwner` | `extension/vscode/src/test/host.windowComponent.test.ts` `without a component, no terminal tabs are owned, and it is asked once` | implemented |
| WIN-34 | WHEN the new host's pinned tabs are open, THE extension MUST ask the component to retire, and THE component MUST close the earlier host's registered tabs of each title only where every agent of that title came back, each has no live process and their count matches, MUST dispose of the earlier tab of each agent that came back hidden, and MUST do so once per activation. | `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.retirePredecessor`; `extension/vscode/src/host/windowTerminals.ts` `WindowTerminals.retire`, `WindowTerminals.releaseHidden` | `extension/vscode/src/test/windowTerminals.test.ts` `a graceful local registry loss retires the complete old group after its two runs return: …`, `…after pinned tabs open, retirement includes hidden and confirmed unrecreated runs`, `…the group retire is once only…`, `a partial restore preserves the complete old resource group` | implemented |
| WIN-35 | WHEN the window activates with the component, THE extension MUST take the next numbered claim for the window, register it with the component and register each agent tab by its terminal object; THE component MUST refuse an older claim, and MUST write its registered tabs' titles to `terminals.json` as its host stops and read them once at its next start. | `extension/vscode/src/host/windowComponent.ts` `optionalTerminalOwner`; `extension/vscode/src/record/ownership.ts` `nextOwnerClaim`; `extension/vscode/src/host/windowTerminals.ts` `WindowTerminals.request`; `extension/vscode/src/record/windowTerminals.ts` `beginWindowTerminals`, `retireWindowTerminals`, `claimRetiredTerminals` | `extension/vscode/src/test/host.windowComponent.test.ts` `a component that answers for this window owns its terminal tabs; one that answers for another window is none`; `extension/vscode/src/test/windowTerminals.test.ts` `old activation, late finish and late cancel cannot replace or clear a newer capture`, `a native claim survives reloads without registration and is consumed by an exact successor…`; `extension/vscode/src/test/ownership.test.ts` `activation generations are durable, monotonic and workspace-qualified…` | implemented |
| WIN-36 | THE extension MUST create the `Facade Code` log channel before anything else at activation, MUST write it in English, except the error notifications about agents it copies and the reasons it takes from words meant for the person, MUST write a failed start's whole chain there, outermost first, and MUST open it only from a failed start's Show Log. | `extension/vscode/src/extension.ts` `activate`; `extension/vscode/src/host/service.ts` `chainOf`, `sayActivationFailed`; `extension/vscode/src/host/framework/index.ts` `activateFramework` (`log`); `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.notifyError`, `reportPinFailure`, `reportCrash` | `extension/vscode/src/test/host.activation.test.ts` `a window whose Facade Extension could not start: each of its commands says why…` | implemented |
| WIN-37 | THE extension MUST NOT write into the log a prompt, a message's text, a terminal's input or output, a CLI's arguments or the environment it sends Facade Framework, other than inside Facade Framework's errors and the output of `facade daemon`, which it copies as given, and inside the first 200 characters it quotes of a line from Facade Framework that is not JSON or of a message the panel or its webview refused. | `extension/vscode/src/host/framework/index.ts` `activateFramework` (`log`); `extension/vscode/src/host/service.ts` `chainOf`; `extension/vscode/src/host/framework/rpc.ts` `startupCommand`, `Connection.line`; `extension/vscode/src/ui/panel.ts` `PanelView.received`, `describe`; `extension/vscode/src/webview/panel.ts` (the `message` listener) | none | implemented |
| WIN-38 | WHEN the extension activates in a window whose default for a setting the manifest declares with a default differs from the manifest's or is missing, and the workspace has not reloaded for this version, THE extension MUST record this version in the workspace's `facade.reloadedForUpdate`, MUST reload the window with no notice, and MUST NOT decide the Facade home or start anything else first; WHERE every such default matches, or the workspace has reloaded for this version, it MUST start as WIN-1 says. | `extension/vscode/src/extension.ts` `activate`; `extension/vscode/src/host/service.ts` `reloadAfterUpdate` | `extension/vscode/src/test/host.activation.test.ts` `a window that an update by Restart Extensions left with the earlier version's settings reloads…`, `a window reloaded for an update starts nothing first…` | implemented |

### Invariants

- A window stops no agent: activation, a lost connection, a takeover and the upgrade's resumes end none.
  Only the person's Stop Agent (AGENT-12) and the upgrade's stop of the workspace's own legacy agents do.
- One Facade home per window, decided as it activates; one connection per extension host, to that home's daemon.
- Only the installed connection's answers, changes and endings count (CALL-6).
- The upgrade from 0.1.5 touches only its own workspace, and resumes a session only after that session's legacy agent
  has a confirmed exit: a conversation never runs twice.
- The Window Component never makes up an identity, and closes only tabs a registered predecessor opened, whose agents
  came back.
- The log is English but for the copies and reasons WIN-36 names; every word the person sees goes through the
  editor's localization.
- The extension writes no prompt, message text, terminal text, CLI arguments or environment it sends into the log;
  only what it copies or quotes can hold them (WIN-37).

### Change guide

| To change | Touch | Run | Update |
| --- | --- | --- | --- |
| Activation order and failure words | `extension/vscode/src/host/service.ts` `activateFacade`, `wordsOf`, `sayActivationFailed`; `extension/vscode/src/host/framework/index.ts` `activateFramework` | `npm run compile`, `npm test` (`host.activation.test.ts`, `windowsSecurity.test.ts`) | This file; the l10n bundles for a word |
| The bundled program and startup | `extension/vscode/src/host/framework/rpc.ts` `startDaemon`, `waitForStartup`, `startupFailureOf`; `extension/vscode/src/host/framework/connection.ts` `Link.reach` | `npm test` (`frameworkConnection.test.ts`) | This file; [Facade Framework interface](interfaces/framework.md); DEV-12 for the package |
| The Facade home | `extension/vscode/src/host/home.ts`; `extension/vscode/src/record/paths.ts` | `npm test` (`host.activation.test.ts`) | This file; CMD-13 for the setting |
| Reconnecting and takeover | `extension/vscode/src/host/framework/connection.ts` `Link` | `npm test` (`frameworkConnection.test.ts`); the `lifetime` and `shared-attach` journeys | This file; [Facade Framework interface](interfaces/framework.md) |
| The upgrade from 0.1.5 | `extension/vscode/src/host/implementation.ts`; `extension/vscode/src/host/legacyCutover.ts`; `extension/vscode/src/host/migration/supervisor.ts` | `npm test` (`host.legacyCutover.test.ts`, `legacySupervisor.test.ts`, `host.legacyPinRecovery.test.ts`); the `cutover-*` journeys with `FACADE_IT_RELEASED` and `FACADE_IT_CURRENT` | This file; [migration](../islands/migration.md) |
| The Window Component | `extension/vscode/src/host/window.ts`; `extension/vscode/src/host/windowComponent.ts`; `extension/vscode/src/host/windowTerminals.ts`; `extension/vscode/src/record/windowIdentity.ts`, `windowTerminals.ts`, `ownership.ts`; `extension/vscode/window/package.json` | `npm test` (`windowTerminals.test.ts`, `host.windowComponent.test.ts`, `record.windowIdentity.test.ts`, `ownership.test.ts`), `npm run test:package` | This file; [Window Component](../islands/window-component.md) |
| The reload after an update | `extension/vscode/src/extension.ts` `activate`; `extension/vscode/src/host/service.ts` `reloadAfterUpdate` | `npm test` (`host.activation.test.ts`) | This file; [storage](interfaces/storage.md) for its key |

Run the commands from `extension/vscode/`. A change to a rule's behavior renames the tests that cover it to cite its WIN-n.

### Pitfalls

- `facade.window.identity` does more than answer: its first call in a window makes the component write or read
  `home.json` (`extension/vscode/src/host/window.ts` `useWindowHome`). The upgrade's call in `legacyPredecessor` is what
  keeps `home.json` current; removing that call stops WIN-9.
- The `component` version in the identity reply is read by nothing yet; it stays, as part of the interface between
  two extensions installed and updated apart.
- `startupFailureOf` walks the error's `cause` chain. A startup error wrapped without its `cause` loses its kind and
  uses the generic sentence. Windows or Node can also report a block as an ordinary startup error (WIN-17).
- `Link.reach` without a limit retries for as long as something holds the socket; only a startup it ran has a
  deadline.
- `useFacadeHome` writes `process.env.FACADE_HOME`, which `facadeRoot` then reads: the home must be decided before
  anything calls `facadeRoot`, as `activateFacade` does.
- The window's identity lives in its log folder, which VS Code keeps for the window until the editor quits. After an
  editor restart a window without a folder has a new identity, which is why WIN-23 falls back to VS Code's stored keys.
- The upgrade's integration journeys need the published 0.1.5 pair (`FACADE_IT_RELEASED`) and the candidate pair
  (`FACADE_IT_CURRENT`); the unit tests drive fake supervisors.
- Nothing redacts the log (WIN-37): a new line that writes an agent's record, a panel card, a message, a screen or the
  environment sent with a start puts all of it there.
- After Restart Extensions an icon a version added or renamed stays blank until the window reloads, whatever its name
  or font (WIN-38). WIN-38 sees an update only through a setting's default, so an update that changes icons or views
  and no setting's default does not reload the window.
- `activate` must call `reloadAfterUpdate` before `activateFacade`: once the window has started, a reload applies the
  stop policy of WIN-21 to the workspace's agents.

### Inconsistencies and open questions

1. **Lost agent updates offer no action (for the owner).** WIN-20's notification offers nothing. The earlier text
   offered Reload Window where a reload restores the updates, once a test showed it does; no test has shown it yet
   (`extension/vscode/src/test/integration/frameworkWindowDriver.ts` `activate` records whether it does). Options: keep no
   action; offer Reload Window once a run shows that a reload restores the updates.
2. **A window that gives up reconnecting says nothing.** Under WIN-13 only the log says so; the cards keep
   `Reconnecting…`, and each later call fails with the reason. Options: a notification as WIN-20's; keep.
3. **A remote window's reload offer changes nothing.** A remote window's component reads `home.json` and offers a
   reload when the local windows' home changes (WIN-9), but in 0.1.6 nothing in a remote window uses that home: its
   extension host uses the remote machine's `facade.home` or `FACADE_HOME`. Options: drop the remote reading and its
   offer; keep it for a later use.
4. **`~\` on every platform.** `homePathOf` and the setting's pattern take `~\` as the home folder on macOS and Linux
   too, where `\` is a character of a file name; the earlier text gave `~\` on Windows alone. Options: keep; accept
   `~\` on Windows alone.
5. **Some log lines are in the editor's language.** The log copies the error notifications about agents
   (`extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.notifyError`, `reportPinFailure`, `reportCrash`) and
   some reasons, such as a lost connection or an unusable home, in the editor's language (WIN-36), while its other
   lines are English. Options: log their English words, as the other lines do; keep.
6. **Rules without a test:** WIN-13 and WIN-37. Parts without a test: the two workspace record read failures of
   WIN-16 at activation, WIN-33's start without a window identity, WIN-36's lines other than a failed start's, and
   WIN-38 in a real editor, whose tests give the window's defaults.
7. **An update that changes no setting's default does not reload (for the owner).** WIN-38 reads only the settings'
   defaults, so after Restart Extensions an update that adds icons and keeps every default leaves them blank until the
   person reloads. 0.1.6 adds `facade.stopAgentsOnWindowClose`, so the update from 0.1.5 reloads. Options: keep, and
   check at each release whether its icons or views changed; give the manifest a setting whose default each release
   changes.
8. **A canceled reload leaves the window unstarted (for the owner).** Where hot exit is off, VS Code asks to save
   unsaved editors before WIN-38's reload, and Cancel leaves the window without Facade Code until the person reloads
   it. Options: keep; start the window when the reload has not come within a few seconds.
