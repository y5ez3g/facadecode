# VS Code responsibilities

Find the owner of a VS Code change here. [Architecture](../architecture.md) defines the boundaries.
The island map (`extension/vscode/islands.json`) lists files, dependencies and permitted imports.

[Framework connection](#framework-connection) · [Workspace agents](#workspace-agents) · [Launch and locations](#launch-and-locations) · [Panel and pickers](#panel-and-pickers) · [Terminal view](#terminal-view) · [Window Component](#window-component) · [Upgrade from 0.1.5](#upgrade-from-015)

## Framework connection

The client locates the Framework build, owns the daemon connection and renews watches after a disconnect. The UI consumes snapshots through ports. See the [contract](../spec/interfaces/framework.md).

Keep the current handshake, live watches and outstanding requests in memory. Caller-visible failure
reasons belong to the client contract.

### Boundaries

It never does these:

- Decide what a failure says to the person. It gives a reason and a kind; the root words a failed start
  (WIN-15, WIN-16), and each caller words its own operation
  (CALL-13).
- Show anything: no notification, no panel, no tab.
- Know agents, Pins, locations or the workspace. It carries calls and changes as Facade Framework typed them.
- Edit `extension/vscode/src/base/frameworkProtocol.ts`, which Facade Framework's protocol test generates.
- Read `facade.home`. It takes the Facade home it is given.

### Pitfalls

- A held socket can keep a retry alive. Only a startup the window initiated has its deadline.
- A refused or ended watch gets one end notice. Drop it before reconnecting (WIN-20).
- Preserve the startup error's cause. A successful notification only reaches the socket buffer.
- Fake daemons need an explicit answer for every new request.

## Workspace agents

Combine live snapshots with saved Pins. A failure to read the roster must not turn into a write of an empty roster. See [workspace agents](../spec/vscode/workspace-agents.md) and [storage](../spec/interfaces/storage.md).

Keep the shared roster, restoration round and carried Pins under their own locks. Keep watch
snapshots separate from individual inspection results.

### Boundaries

It never does these:

- Start, stop or resume an agent without a person's action or a Pin: no restart of a crashed agent, no retry loop.
- Call `agent.remove`, or delete a worktree, a session or a record of Facade Framework's.
- Draw a card, a picker or a tab: the panel draws the facts it gives, the pickers send the person's choices to it,
  and Terminal view opens, marks and closes the tabs it asks for.
- Decide which cards a filter shows: it gives each card its folder and `pin`, and the panel's model applies Auto.
- Read or write `facade.json`, except to read the entry type for a carried 0.1.5 Pin.
- Stop 0.1.5's agents or read its supervisors: the upgrade from 0.1.5 is the migration island's.
- Keep anything in VS Code's workspace state but a window without a folder's key.

### How the roster changes

- Only this island writes the roster, the restore round and the carried Pins file, and each write is one read and one
  whole-file write under the file's lock.
- An agent is named by its machine ID and number everywhere in the island; a name never selects an agent.
- Restore Pins once per workspace opening, in one window under the round lock. Apply AGENT-21
  when removing a Pin.

### Pitfalls

- Draw cards from the watch. Inspecting a record for restoration must never create a card.
- A different start time means a new run. Replace the old tab even if the agent ID stayed the same.
- Avoid writes for unchanged JSON. Notify only if the saved roster differs from this window's.
- Failure to read carried Pins cannot finish an incomplete import or authorize pruning.
  Log local recovery errors and notify on Framework refusals.

## Launch and locations

Keep the machine, location and program together from selection to launch. Refresh the available choices without applying a stale selection to another machine. See [New Agent rules](../spec/vscode/pickers.md#new-agent).

Keep location data per machine and folder. Keep draft paths per machine and draft branches per
folder for the life of the picker. Preserve the launch environment rules in TAB-39 to TAB-44.

It keeps nothing on disk of its own. Install 'facade' Command in PATH, once the person confirms, writes the person's
shell startup files or, on Windows, the stored user PATH (TAB-44).

### Boundaries

It never does these:

- Run Git or work out a folder's kind: a location is what `location.list` reports on the folder's machine
  (EXT-17), and a folder not read yet, or that cannot be read, shows as a plain folder.
- Make a worktree: New Location's branch goes into the start's `worktree`, and Facade Framework makes the worktree as
  the agent starts (LIFE-34).
- Send `agent.start`, add an agent to the roster or open its tab: New Agent's one start goes to Workspace agents,
  which does those (AGENT-4).
- Ask another machine while New Agent opens without a menu target (PICK-58). Only Location asks for a folder
  of that machine's agents that memory does not know, a chosen location's `cli.list` and a typed path's
  `location.list` (PICK-15, PICK-25, PICK-27).
- Take where New Agent starts from the panel's filter (PICK-16).
- Drop a folder's locations from what the pickers and Auto use because its read failed: the folder keeps what memory
  had (PICK-56).
- Change the PATH of the extension host or of the window's terminals: Install changes the person's own startup files
  or user PATH, and only after they confirm (TAB-41, TAB-43).

### How a launch gets its target

- Use cached locations immediately. Refresh displayed folders on their own machines (PICK-55).
  Allow only the current read to publish results and share an in-flight read of one folder.
- Compare resolved local paths case-insensitively on Windows and macOS. Match remote paths exactly.
- New Agent Here... uses the named machine (PICK-58). Keep the CLI list under the cursor stable.
  A late answer updates the next opening only. Send at most one start after the person chooses.
- Each New Agent opens independently of previous starts (PICK-23).
- The extension adds no PATH to its own environment or to its terminals'; only Install, once confirmed, changes the
  person's PATH.

### Pitfalls

- A folder can become a repository while a window stays open. Distinguish the initial watch read
  (PICK-54) from later refreshes in Filter, Go to Agent and card details. Keep a pending choice
  through a location change. Refreshing the workspace for every unknown folder wastes calls.
- Preserve earlier locations on read failure. Treat a vanished local workspace folder separately
  (PICK-56). Keep a rejected path available so the person can correct it.
- Pick and prefetch for the same first usable workspace folder. Only the newest request for a
  machine and folder can populate its CLI list. If it fails, forget the list.
- Earlier builds may have left launch preferences in workspace state. New Agent ignores them (PICK-23).
- A local start reads integrated terminal settings without running a shell. Variables set only in
  shell startup files can be missing (TAB-39). A PATH change reaches later terminals. On Windows it
  can require restarting VS Code.

## Panel and pickers

Build the list from snapshots and preferences. The page sends an action and its target to the host. Only the host calls the editor or Framework. Check [cards](../spec/vscode/panel.md) and [pickers](../spec/vscode/pickers.md) separately.

Keep card facts, order, selection, filtering and menus in the host. The webview owns transient
scroll, keyboard and popup state. The Workspace agents island owns persisted Pin order.
The Panel and pickers island writes no files. Where Edit in facade.json finds no `facade.json`,
it reads this machine's `cli.list` first, so that Facade Framework writes its template there
(SET-2), then opens it.

### Boundaries

It never does these:

- Call Facade Framework itself. Every call goes through what root gives it: the `Agents` and `LocationCatalog` ports,
  `agent.resume_list`, a resume, `machine.rename` and `machine.remove`, and for Edit in facade.json the status that
  names the settings file and this machine's `cli.list`.
- Decide an agent's state. A card says Facade Framework's state, adding only `Reconnecting…`.
- Open or close a terminal. Workspace agents and Terminal view handle that together.
- Change a machine. Manage Machines asks Facade Framework to rename or remove one, and runs Shell's `facade machine add`
  in a terminal to add one or sign in to one.
- Put a rule in the page. The page imports no module but its own, and other code imports only `webview/protocol.ts`
  of it.
- Send card updates to the page while the view is hidden.

### How the page talks to the host

Call Framework through the interfaces supplied at composition. The webview can use only its own
code. Only the protocol crosses that boundary (ISL-9). Both sides validate the whole message.
Adding a field to just one side can break the exchange.

### Pitfalls

- When settings are missing, the initial local CLI list request creates the template (SET-2).
- Launch owns New Agent even when a picker here opens it.
- A hidden card's state change sends no page update. Changing Auto also changes which abnormal
  exits the workspace reports.
- Only integration builds may include the page probe and test commands.

## Terminal view

An editor tab owns the attachment, while Framework owns the run. Reuse an open view for the same target. Treat reopening a pinned tab separately from choosing an agent. See [terminals](../spec/vscode/terminals.md).

Keep one attachment per agent in a window. Keep view identity, decoder state and size with that
attachment. Serialize Pin marks and track borrowed focus. A split copy becomes an ordinary terminal.

### Boundaries

It never does these:

- Start, stop, resume or rename an agent. It tells Workspace agents what the person did on a tab, and they act.
- Save or remove a Pin. It reports a tab's pin, unpin and marked close; Workspace agents save the Pin.
- Read or write Facade Framework's records. It watches a screen and types; nothing else goes on the wire from here.
- Compose a launch environment (TAB-39 to TAB-41) or install `facade` on PATH (TAB-43 and TAB-44).
- Close a stale tab of an earlier extension host: it registers its tabs, and the Window Component closes stale ones.
- Use a tab's title to tell which agent it shows.

### What survives a tab closing

- Identify a tab by its terminal. Discard callbacks from an old view or watch. Send input only
  from a drawn, attached tab outside borrowed focus.
- Remove the association before disposing of the terminal. Otherwise a close event can remove
  the person's Pin. Closing the view must never send a stop.

### Pitfalls

The editor can replace tab objects without an event and report an active terminal before showing
its tab. Check which editor is actually in front. Hold marks until restoration completes or its
60-second limit expires.

## Window Component

The workspace extension and the Window Component can run on different machines. Pass only the operations the local editor must perform across that boundary. See [window rules](../spec/vscode/window.md).

Keep local window identity, activation claims and registrations together. A remote window reads
the home remembered locally. Check [cross-version commands](../spec/vscode/commands.md#commands-between-the-two-parts)
before changing the exchange.

### Boundaries

It never does these:

- Start, stop or talk to an agent, or connect to Facade Framework.
- Make up an identity where its record is damaged or unreadable.
- Close a terminal it cannot tie to an earlier host's agent that came back: a person's own terminal, a tab with a
  live process, a group of tabs whose count does not match.
- Answer a caller of another editor session.
- Contribute a command, view or setting: its commands are registered at run time and called by the workspace
  extension alone.

### Pitfalls

- The `component` version in the identity reply is read by nothing yet. It stays: the two components are installed and
  updated apart, and the reply is their interface.
- `home.json` is written or read only once `facade.window.identity` has been asked in that window; that ask is the
  upgrade's, in `legacyPredecessor`.
- The registry's candidates are the terminals open when the component started, not later ones: a tab opened after
  its start is never retired.
- A terminal's displayed title can carry a spinner frame; titles are compared with the frame removed (`unspun`).
- An old terminal that never reports its process ID within 10 seconds keeps its own title group from being retired,
  and no other.

## Upgrade from 0.1.5

Keep the 0.1.5 adapter separate from normal startup. Check the original records and resulting Pins against DATA-9 and DATA-10 with the [previous build](../quality/acceptance.md#the-previous-build).

### What belongs here

- Finding the 0.1.5 workspace a window continues (`legacyPredecessor`).
- `legacy-cutover.json` in the extension folder: every legacy agent it saw, with its supervisor, process and session,
  the stops it asked for and the exits it confirmed; each workspace's frozen Pins and the entries it could not read;
  and each carried Pin's shared recovery.
- The client of the legacy supervisor's protocol, versions 8 to 17 (`PtydClient`), and the discovery of its
  listeners (`releasedPtydSockets`, the registry under `ptyd/sockets/`).
- The reading of 0.1.5's saved Pins, `facade.pins` in `workspaces/<key>/workspace-state.json` (`readLegacyPins`).
- The home-wide engine announcement, and the log lines of each stop, resume, start and failure.

### Boundaries

It never does these:

- Start a supervisor, or write the supervisor's registry, sockets or workspace files.
- Stop an agent of another workspace, or at a supervisor whose listener it has not verified.
- Resume a session before its legacy agent's exit is confirmed.
- Restore a Pin itself: Pin restoration does (AGENT-31,
  AGENT-33), asking this island when a carried Pin may go on.
- Read or change Facade Framework's store: its resumes go through the window's connection.

### Pitfalls

- A failure to stop is never a failed start: `stopLegacyAgents` logs it and the window starts without the upgrade.
  A damaged `legacy-cutover.json` therefore also skips the upgrade, and the log says why.
- A queued agent of protocol 17 has PID 0 until its process starts; only its own supervisor's list settles it.
- The released supervisor's socket name holds a build hash of its installation; discovery reads the names in the
  socket folder or the pipe namespace, so a listener without a registry entry is still found.
- Comments and some names say `cutover`, `ptyd` and `migration`; in what a person reads, the words are the upgrade
  from 0.1.5 and the legacy implementation.
