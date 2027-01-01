# VS Code window and Window Component

Use WIN for activation, remote windows, upgrades and connection errors.
See the [Framework contract](../interfaces/framework.md) for the operations each window sends.

A lost connection leaves agents running (LIFE-22). Closing or reloading applies WIN-21.
AGENT-17 to AGENT-30 cover how the workspace saves and restores Pins.

## Rules

### Activation and the bundled Facade Framework

| ID | Rule |
| --- | --- |
| WIN-1 | WHEN the editor has started a window, THE extension MUST activate in its workspace extension host and, unless WIN-38 reloads the window, MUST decide the Facade home, find the 0.1.5 workspace, start and connect Facade Framework, stop the workspace's legacy agents, then open the roster, the terminals and the panel, in that order; only after that MAY the Command Palette offer every command. |
| WIN-2 | WHEN the window activates, THE extension MUST check that `facadeFrameworkVersion` is a version, MUST run its bundled program's `facade daemon --takeover` with `FACADE_HOME` set to the window's home, and MUST NOT download or build Facade Framework; IF the manifest has no valid version, THEN the start MUST fail. |
| WIN-3 | WHEN the window connects and no daemon listens, THE extension MUST run the home's launcher `facade daemon --detach`, follow the startup with the bundled program's `facade daemon --await-startup`, and accept only a hello whose `pid` is the daemon the startup reported, before the startup's deadline. |

### The window's Facade home

| ID | Rule |
| --- | --- |
| WIN-4 | WHEN the window activates, THE extension MUST take as its Facade home the usable `facade.home` of the user's or the remote machine's settings, ELSE `FACADE_HOME`, ELSE `.facade` in the user's home folder; it MUST read a blank or `null` value as unset, MUST NOT read a workspace's value, and MUST keep the home until the window reloads. |
| WIN-5 | WHEN `facade.home` is read, THE extension MUST take it as usable only where it is absolute, on Windows on a drive or a share, or starts with `~/` or `~\`, which it MUST resolve in the user's home folder; a value of another JSON type MUST be unusable. |
| WIN-6 | IF `facade.home` is set and unusable, THEN THE extension MUST start nothing and say `The "facade.home" setting has an invalid path: "{0}". Open Settings and enter an absolute path or a path starting with ~/.` with Open Settings at `@id:facade.home`; IF `FACADE_HOME` is set and not absolute, THEN it MUST start nothing and say `FACADE_HOME is set to a relative path: "{0}". Set it to an absolute path.`; an empty `FACADE_HOME` MUST count as unset. |
| WIN-7 | WHERE `facade.home` is set and usable, THE extension MUST set its extension host's `FACADE_HOME` to that folder and add it to the window's terminals' environment; WHERE it is unset, it MUST leave `FACADE_HOME` unchanged and add none. |
| WIN-8 | WHEN `facade.home` changes while the window runs, also after an unusable value stopped it, THE extension MUST offer `The "facade.home" setting changed. Select Reload Window to apply the change.` with Reload Window, unless the new value names the folder in use, written another way, through a link or in other letter case on Windows and macOS, or, where none was set, the folder `FACADE_HOME` or `~/.facade` gives. |
| WIN-9 | WHEN a local window's component is first asked for the window's identity, and WHEN `facade.home` changes after that, THE component MUST write a usable value's folder to `home.json` in its global storage, remove the file where none is set and leave it for an unusable value; WHEN a remote window's component is first asked, it MUST read that file, else `FACADE_HOME`, else `~/.facade`, MUST watch it, and MUST offer WIN-8's reload when it names another folder. |

### One connection per extension host

| ID | Rule |
| --- | --- |
| WIN-10 | THE extension MUST keep one connection per extension host to the daemon of that host's Facade home, and MUST send every call and watch of the window through it. |
| WIN-11 | WHEN the window activates, THE extension MUST try to connect every 0.5 s for up to 10 s and, IF nothing listens, THEN start Facade Framework and wait until that startup's deadline; IF it cannot connect, THEN the start MUST fail. |
| WIN-12 | WHEN the connection closes, THE extension MUST log it, MUST tell every watch it is disconnected, and MUST connect again every 0.5 s, starting Facade Framework once where nothing listens; WHEN connected again, it MUST ask for every watch again. |
| WIN-13 | IF Facade Framework cannot be started again or does not answer within that startup's deadline, THEN THE extension MUST stop reconnecting, log `Facade Framework cannot be reached again: {0}` and fail every later call with that reason. |

### A newer Facade Framework takes over

| ID | Rule |
| --- | --- |
| WIN-14 | WHEN Facade Framework sends `closing`, THE extension MUST acknowledge it as CALL-10 says, log `A newer Facade Framework is taking over.` and reconnect as WIN-12 says, keeping its cards and tabs; a call refused as `upgrading` MUST be sent again on the new connection. |

### When Facade Framework cannot start

| ID | Rule |
| --- | --- |
| WIN-15 | IF the window cannot start, connect or set itself up, THEN THE extension MUST show in the panel and in an error notification `Facade Code could not start: {0}. Select Show Log for details.` WHERE Facade Framework's program itself could not be run, ELSE `Facade Code could not start: {0}. Select Show Log for details.`, with the innermost reason alone, MUST offer Show Log, and MUST offer Reload Window only where the innermost failure is a connection that closed or did not answer in time. |
| WIN-16 | IF the start fails as a row of the failure table says, THEN THE extension MUST say that row's words instead, with that row's action alone. |
| WIN-17 | WHERE the window runs on Windows, IF starting Facade Framework returns native error 225 or 226, THEN THE extension MUST say `Windows Security blocked Facade Code from starting. Select Learn More for troubleshooting steps.` with Learn More as its sole action, opening facadecode.com's Windows Security page in the language of the extension's words. Otherwise it MUST use the applicable startup failure row. |
| WIN-18 | WHILE the start has failed, each of THE extension's commands MUST show the failure's notification again. |

### Failed user actions and lost agent updates

| ID | Rule |
| --- | --- |
| WIN-19 | WHEN an operation the person started in a window fails, THE extension MUST tell it in that window alone as one error notification, offering Edit in facade.json only where this machine's settings file caused it (`configuration_invalid`), and MUST NOT notify the person of an agent's own failures. |
| WIN-20 | WHEN Facade Framework ends or refuses the agents watch, THE extension MUST show `Facade Code stopped receiving agent updates: {0}. Open Output and select Facade Code for details.` with no action, log the reason in English, and MUST NOT ask for the watch again before the window reloads. |

### Closing or reloading a window

| ID | Rule |
| --- | --- |
| WIN-21 | WHEN the workspace extension deactivates, IT MUST preserve Pins. IF Pin recovery finishes with time left before the shared deactivation deadline and `facade.stopAgentsOnWindowClose` selects targets, IT MUST send one request and wait within that deadline for a complete admission, final result or refusal on the same connection and request ID. IF Pin recovery consumes the remaining time, IT MUST end deactivation without sending the stop. The default MUST select the roster and all descendants. A connection loss or takeover MUST NOT initiate the stop. |

### The upgrade from 0.1.5

| ID | Rule |
| --- | --- |
| WIN-22 | WHEN a window activates and agents of its 0.1.5 workspace still run in the legacy implementation, THE extension MUST upgrade that workspace without asking, and MUST NOT stop another workspace's legacy agents. |
| WIN-23 | WHEN the window looks for its 0.1.5 workspace, THE extension MUST take the key its window identity was handed over, ELSE the URI ledger's binding, ELSE for a window without a folder the key of the window record matching its identity and URI, ELSE `facade.workspaceKey`, ELSE `facade.orchestratorEmptyWorkspaceKey` from VS Code's workspace state. |
| WIN-24 | WHEN Facade Framework is connected and before the workspace reads its Pins, THE extension MUST list the legacy agents of the workspace at each supervisor of the home it finds - in the registry, at 0.1.5's socket names for the home, and as released listeners without a registry entry - and IF none runs, THEN skip the stop and recovery of running agents. |
| WIN-25 | WHEN legacy agents of the workspace run, THE extension MUST copy the workspace's saved 0.1.5 Pins, unrecognized entries kept, into `legacy-cutover.json` before it stops any of them, and MUST give a Pin without a session the session of the agent it holds WHERE exactly one session is held by it with its CLI and folder. |
| WIN-26 | WHEN it stops the workspace's legacy agents, THE extension MUST stop only at a supervisor of protocol 17 whose listener it verified, MUST claim the workspace there, MUST record each stop before asking for it, and MUST ask for each with a 2-second grace; IF a supervisor speaks an earlier protocol, THEN it MUST stop nothing there and log that. |
| WIN-27 | THE extension MUST count a legacy agent's exit only where its supervisor lists it exited, its process is gone or another process holds its ID, and IF an exit is not confirmed, THEN it MUST NOT resume that session and MUST log it. |
| WIN-28 | WHEN Pin restoration has run, THE extension MUST resume each stopped legacy agent's exact saved session where a Pin does not hold it, and MUST leave the agents a Pin holds to Pin restoration, once per Pin, logging a Pin that holds no agent; WHERE a stopped agent that no Pin holds has no saved session, or Facade Framework answers its resume with `session_not_found`, THE extension MUST start its CLI again on this machine, in its folder, with its 0.1.5 name, and log the start or its failure. A resumed session MUST get its saved name back when possible, AND a rename failure MUST be logged. |
| WIN-29 | WHEN this home first upgrades a workspace from the legacy engine, THE extension MUST show the introduction once with Learn More opening facadecode.com's upgrade guide in the language of the extension's words, including when no agents run. It MUST log each stop, resume, start and failure, AND MUST NOT show a notification that sums up the recovery; a carried Pin's failure is reported as AGENT-33 says. A compatible update MUST NOT show the introduction. |
| WIN-30 | WHEN Pin restoration asks for a 0.1.5 Pin, THE extension MUST defer it while a legacy agent that may hold it or its session has no confirmed exit or a supervisor cannot be read, and MUST share one recovery per legacy session across windows and Pins in `legacy-cutover.json`. |

### The Window Component

| ID | Rule |
| --- | --- |
| WIN-31 | THE Window Component MUST name Facade Extension in its extension pack and Facade Extension the component, MUST run as a UI extension activated once the editor has started, MUST contribute no command, view or setting, and MUST answer its commands only for the current editor session. |
| WIN-32 | WHEN the component is first asked for the window's identity, IT MUST read the token from `handover.json` in its log folder, or make a random one where the file is missing, MUST report a record without a valid token as damaged and one it cannot read as unreadable without making another, and MUST add its own version and a remote window's authority. |
| WIN-33 | WHERE the Window Component does not answer, THE extension MUST start without a window identity and without stale tab cleanup, and MUST NOT wait for the component or say that it is missing. |
| WIN-34 | WHEN the new host's pinned tabs are open, THE extension MUST ask the component to retire, and THE component MUST close the earlier host's registered tabs of each title only where every agent of that title came back, each has no live process and their count matches, MUST dispose of the earlier tab of each agent that came back hidden, and MUST do so once per activation. |
| WIN-35 | WHEN the window activates with the component, THE extension MUST take the next numbered claim for the window, register it with the component and register each agent tab by its terminal object; THE component MUST refuse an older claim, and MUST write its registered tabs' titles to `terminals.json` as its host stops and read them once at its next start. |

### The log

| ID | Rule |
| --- | --- |
| WIN-36 | THE extension MUST create the `Facade Code` log channel before anything else at activation, MUST write it in English, except the error notifications about agents it copies and the reasons it takes from words meant for the person, MUST write a failed start's whole chain there, outermost first, and MUST open it only from a failed start's Show Log. |
| WIN-37 | THE extension MUST NOT write into the log a prompt, a message's text, a terminal's input or output, a CLI's arguments or the environment it sends Facade Framework, other than inside Facade Framework's errors and the output of `facade daemon`, which it copies as given, and inside the first 200 characters it quotes of a line from Facade Framework that is not JSON or of a message the panel or its webview refused. |

### An update the window has not loaded

| ID | Rule |
| --- | --- |
| WIN-38 | WHEN the extension activates in a window whose default for a setting the manifest declares with a default differs from the manifest's or is missing, and the workspace has not reloaded for this version, THE extension MUST record this version in the workspace's `facade.reloadedForUpdate`, MUST reload the window with no notice, and MUST NOT decide the Facade home or start anything else first; WHERE every such default matches, or the workspace has reloaded for this version, it MUST start as WIN-1 says. |

## Activation

Each step of activation names itself in the log when it fails; the person sees only the innermost reason (WIN-15).

| Step | What it does | Its failure in the log |
| --- | --- | --- |
| The update | Compares the window's defaults for the extension's settings with the manifest's; where they differ, reloads the window and starts nothing (WIN-38) | None: nothing it does can fail the start |
| The Facade home | `facade.home`, else `FACADE_HOME`, else `~/.facade` (WIN-4) | The home's own words (WIN-16) |
| The 0.1.5 workspace | Asks the Window Component for the window's identity, then the URI ledger (WIN-23) | None: a missing component leaves the ledger |
| Facade Framework | Checks `facadeFrameworkVersion`, runs `facade daemon --takeover`, connects (WIN-2, WIN-3, WIN-11) | `Could not connect to Facade Framework.` |
| The upgrade from 0.1.5 | Stops this workspace's legacy agents (WIN-24 to WIN-27) | Logged; the window starts all the same |
| The workspace | Opens the roster and the Pin restoration record (AGENT-1, DATA-5, DATA-4) | `Could not open the workspace state.` |
| The terminals | Asks the Window Component for its terminal registry (WIN-35); opens no tab yet | `Could not set up the terminals.` |
| The panel | Watches the machines and agents, registers the panel and commands | `Could not set up the Panel.` |
| Afterwards | Pin restoration (AGENT-23), the 0.1.5 sessions (WIN-28), stale tabs (WIN-34) | Notifications of their own |

## The Facade home

On Windows, `C:\` and `\\server\share` qualify as absolute. A path like `\folder` lacks a drive or share (WIN-5).

| `facade.home` | `FACADE_HOME` | The window's home |
| --- | --- | --- |
| Unset, blank or `null` | Unset or empty | `~/.facade` |
| Unset, blank or `null` | `/data/facade` | `/data/facade` |
| Unset, blank or `null` | `facade` (relative) | No home (WIN-6). See the [failure table](#when-facade-framework-cannot-start). |
| `~/work/facade` | Anything | `~/work/facade` in the user's home folder; `FACADE_HOME` becomes it |
| `/srv/facade` | Anything | `/srv/facade`; `FACADE_HOME` becomes it |
| `facade`, `\facade` on Windows, or `42` | Anything | No home (WIN-5). |

The home is the window's for its life. A remote window's home is the remote machine's, from that machine's
`facade.home` or environment, so a local window and a remote one each reach the agents of their own machine's home.
The home is shared with Facade Framework, whose files there are its own
(STORE-1); the extension keeps its own in `extension/`
(DATA-1).

## When Facade Framework cannot start

| Failure | Words | Action |
| --- | --- | --- |
| The hello selects a version the window did not offer, or is refused as a different version (CALL-3) | `Facade Code cannot connect to this version of its background service. Update the Facade Code extension, then reload the window.` | None |
| A Facade Framework program cannot be found | `Facade Code is missing a required program. Reinstall the Facade Code extension.` | None |
| `FACADE_HOME` is not absolute (WIN-6) | `FACADE_HOME is set to a relative path: "{0}". Set it to an absolute path.` | None |
| On macOS and Linux, the socket's folder is not this user's own (CALL-1) | `Facade Code cannot start because the temporary folder "{0}" belongs to another account. Ask your administrator to verify the folder’s ownership for your VS Code account, then reload the window.`, `{0}` that folder | None |
| The socket path is occupied by a file or symbolic link (CALL-1) | Identify the item and ask the person to move the item or the link and reload the window. | None |
| The installed version information is invalid | `Facade Code could not start because its version information is invalid. Reinstall the Facade Code extension.` | None |
| `facade.home` is not usable (WIN-5) | `The "facade.home" setting has an invalid path: "{0}". Open Settings and enter an absolute path or a path starting with ~/.`, `{0}` the value as typed, or its JSON | Open Settings |
| The workspace's roster cannot be read (DATA-4) | `Facade Code could not read workspace agent records from "{0}": {1}. Fix the reported problem, then reload the window.` The fields name the file and the underlying problem. | None |
| The workspace's Pin restoration record cannot be read (DATA-5) | `Facade Code could not read pinned agent records from "{0}": {1}. Fix the reported problem, then reload the window.` The fields name the file and the underlying problem. | None |
| On Windows, the program's startup returns native error 225 or 226 (WIN-17) | `Windows Security blocked Facade Code from starting. Select Learn More for troubleshooting steps.` | Learn More |
| Facade Framework's program could not be run otherwise | `Facade Code could not start: {0}. Select Show Log for details.`, the innermost reason | Show Log |
| Anything else: the terminals, a connection that closed or did not answer in time, Facade Framework exiting with an error or refusing | `Facade Code could not start: {0}. Select Show Log for details.`, the innermost reason | Show Log; Reload Window where Facade Framework did not answer in time or the connection closed |

225 and 226 are Windows' codes for blocking or removing a file flagged by security software. Windows or Node
errors without either code use the other rows in the table. The panel shows the same words and offers Learn More
where the notification has it.

## The upgrade from 0.1.5

For a carried Pin, retry after four seconds if a legacy supervisor is unreadable or the old agent’s exit
is unconfirmed. Check `legacy-cutover.json` before retrying in another window (WIN-30).

0.1.5 ran every agent in a background supervisor of the legacy implementation, one per Facade home, which marked each
agent with its workspace and outlived window reloads. From 0.1.6 on, agents run in Facade Framework alone. A window
moves its own workspace's legacy agents there on the first upgrade from 0.1.5.

1. It finds the 0.1.5 workspace it continues (WIN-23).
2. It asks this home's supervisors which agents of that workspace still run (WIN-24).
3. It copies the workspace's Pins into `legacy-cutover.json` (WIN-25), then stops those agents and confirms each exit
   (WIN-26, WIN-27).
4. Pin restoration runs for the workspace, the carried Pins included
   (AGENT-23, AGENT-31, WIN-30).
5. It resumes each other stopped agent's saved session, or starts the agent again where it has none (WIN-28), and
   logs what became of each (WIN-29).

Recovering both pinned and unpinned sessions lets people return to the conversations that were open before the
upgrade. When two windows share a workspace, the migration applies to that workspace once. The first window of a home migrating from 0.1.5 introduces the Rust engine, even with no running agents.

| Outcome | Words |
| --- | --- |
| Introduction | `Facade Code now uses Facade Framework, an engine written in Rust. Select Learn More to read the upgrade guide.` |

The log names each agent the upgrade could not recover and why: an unconfirmed exit, a Pin that could not be restored,
or a refused resume or restart.

## The Window Component

The Window Component is the small UI-side extension `facade.facadecode-window`, titled Facade Code Window Component.
VS Code runs a workspace extension where the workspace is, which for a remote window is the remote machine; only a UI
extension runs where the window is and sees what belongs to the window itself: its log folder, its terminal objects
across a restart of the workspace's host, and its remote authority.

| Command | Asked by | Answers |
| --- | --- | --- |
| `facade.window.identity` | The upgrade, as the window activates (WIN-23) | The window's identity, its remote authority and the component's version; or that its record is damaged or unreadable |
| `facade.window.terminalOwner` | The terminals, as the window activates (WIN-35) | The window's identity, to make the window's claim |
| `facade.window.terminals` | The terminals: `activate`, then `begin`, `finish` or `cancel` for each tab, then `retire` (WIN-34, WIN-35) | Whether it took the request; a ticket for `begin` |
| `facade.window.legacyInstance` | Pin restoration of a window without a folder (DATA-9) | The 0.1.5 window instance its identity record names |

Each command answers only a caller that sends the current editor session (`vscode.env.sessionId`): a late caller of an
earlier session gets nothing. The first `facade.window.identity` of a window also starts the component's work on the
home: a local window's writes `home.json`, a remote window's reads it (WIN-9).

## The log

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
| `Facade Framework refused to watch {0}: {1}` | A watch was refused (CALL-4) |
| `Facade Code stopped receiving agent updates: {0}` | WIN-20 |
| `Stopped {0} legacy agents of workspace {1}: {2}.`, the resumes and the starts | The upgrade from 0.1.5 (WIN-26, WIN-28) |
| `Facade Extension could not start: {0}` | A failed start, the chain outermost first, joined by ` <- ` (WIN-15) |
| An error notification about an agent, as shown, in the editor's language | A crash, or an agent the window could not open, pin, unpin or resume |
| `Facade Framework sent a line that is not JSON: {0}`, with the line's first 200 characters | A line from Facade Framework could not be read (WIN-37) |
| `The panel refused a message from its webview: {0}` and `The panel's webview failed: The panel refused a message: {0}`, with the message's first 200 characters | The panel or its webview refused a message (WIN-37) |

Keep the full chain of causes in the log. For startup failures, show the explanation and
recovery action specified by WIN-16.

## Why it works this way

- The home is decided once: a window that switched homes while running would show one home's agents through another's
  connection. A reload is the one clean point to switch, so a change offers it.
- `facade.home` beats `FACADE_HOME` because the person set it for this machine on purpose, and `FACADE_HOME` is often
  set by a tool or a test for something else.
- An unusable home stops the window rather than falling back to `~/.facade`: a fallback would start agents in a home
  the person did not mean, with other settings and other agents.
- The extension carries Facade Framework so that a window works without a separate install, and runs it through the
  home's launcher so that every window, Shell and agent of that home use one build.
- A window ends an agent only through the person's Stop Agent (AGENT-12) and the setting it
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

## Not done

- No reload offered for lost agent updates (WIN-20).
- No download or build of Facade Framework at activation, and no Facade Framework other than the home's build.
- No upgrade of a workspace until a window activates 0.1.6 or later, and no stop at a supervisor of an earlier protocol.
- No `agents.log`, `events.jsonl`, diagnostics report or diagnostics command: the Output log is the one log.
- No redaction: the log hides or masks nothing (WIN-37).
- No wait for a missing Window Component and no notice of it (WIN-33).
- No support for untrusted or virtual workspaces (EXT-16).
- No notice of WIN-38's reload, and no second reload for one version in a workspace.

## Pitfalls

- The first `facade.window.identity` call makes the component read or write `home.json`.
  Without the call during upgrade, the file can go stale and break WIN-9.
- The `component` version in the identity reply is read by nothing yet; it stays, as part of the interface between
  two extensions installed and updated apart.
- Preserve the cause when wrapping a startup failure. Otherwise the window loses the specific
  error. Windows or Node can still report a generic failure (WIN-17).
- A socket held open can keep an unbounded reconnect alive. Only a startup the window initiated
  has its startup deadline.
- Decide the Facade home before any component resolves paths from the environment.
- The window's identity lives in its log folder, which VS Code keeps for the window until the editor quits. After an
  editor restart a window without a folder has a new identity, which is why WIN-23 falls back to VS Code's stored keys.
- The upgrade's integration journeys need the published 0.1.5 pair (`FACADE_IT_RELEASED`) and the candidate pair
  (`FACADE_IT_CURRENT`); the unit tests drive fake supervisors.
- Nothing redacts the log (WIN-37): a new line that writes an agent's record, a panel card, a message, a screen or the
  environment sent with a start puts all of it there.
- After Restart Extensions an icon a version added or renamed stays blank until the window reloads, whatever its name
  or font (WIN-38). WIN-38 sees an update only through a setting's default, so an update that changes icons or views
  and no setting's default does not reload the window.
- Check for the update before activation. A reload after activation applies WIN-21 to live agents.

## Inconsistencies and open questions

1. **Lost agent updates offer no action (for the owner).** WIN-20's notification offers nothing. The earlier text
   offered Reload Window if a reload could restore the updates. No run has shown this yet.
   The owner can keep the notice as it is or offer Reload Window once the integration check
   shows that a reload restores the updates.
2. **A window that gives up reconnecting says nothing.** Under WIN-13 only the log says so; the cards keep
   `Reconnecting…`, and each later call fails with the reason. Options: a notification as WIN-20's; keep.
3. **A remote window's reload offer changes nothing.** A remote window's component reads `home.json` and offers a
   reload when the local windows' home changes (WIN-9), but in 0.1.6 nothing in a remote window uses that home: its
   extension host uses the remote machine's `facade.home` or `FACADE_HOME`. Options: drop the remote reading and its
   offer; keep it for a later use.
4. **`~\` on every platform.** `homePathOf` and the setting's pattern take `~\` as the home folder on macOS and Linux
   too, where `\` is a character of a file name; the earlier text gave `~\` on Windows alone. Options: keep; accept
   `~\` on Windows alone.
5. **Some log lines are in the editor's language.** The log copies agent error notifications,
   Pin and crash failures, and reasons such as connection or home failures in the editor's
   language (WIN-36). The rest is English. The choice between keeping these lines and logging
   their English equivalents remains open.
6. **An update that changes no setting's default does not reload (for the owner).** WIN-38 reads only the settings'
   defaults, so after Restart Extensions an update that adds icons and keeps every default leaves them blank until the
   person reloads. 0.1.6 adds `facade.stopAgentsOnWindowClose`, so the update from 0.1.5 reloads. Options: keep, and
   check at each release whether its icons or views changed; give the manifest a setting whose default each release
   changes.
7. **A canceled reload leaves the window unstarted (for the owner).** Where hot exit is off, VS Code asks to save
   unsaved editors before WIN-38's reload, and Cancel leaves the window without Facade Code until the person reloads
   it. Options: keep; start the window when the reload has not come within a few seconds.
