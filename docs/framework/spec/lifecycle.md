# Lifecycle

Use LIFE for agent references, working folders, stop, resume and daemon recovery. Use [START](#start-a-cli-and-release-its-first-prompt)
for launch, tools and cleanup. See [messaging](messaging.md) for notices, [terminals](terminals.md) for
Attach and [network](network.md) for connections.

## Rules

| ID | Rule |
| --- | --- |
| LIFE-1 | WHEN a start reserves an agent, THE daemon MUST commit the next number of its store counter before the run starts, MUST NOT lower the counter, and MUST NOT give a number twice on that machine, even when the start fails. |
| LIFE-2 | WHEN the daemon shows an agent's address, THE daemon MUST write `aN@<machine>`, with the machine's name when it selects only that machine among those it sees, else the first unique ID spelling (8 hex digits, full UUID, compact or uppercase UUID, `id:<hex>`). |
| LIFE-3 | WHEN a reference is parsed, THE parser MUST read `aN` and `#aN` as numbers and other text as names, MUST refuse empty text and digits alone, and MUST split at the last `@`, qualifying the reference only when the rest is a valid machine selector; a number with an invalid machine part MUST be refused. |
| LIFE-4 | WHEN a bare name is looked up, THE daemon MUST find runs whose stop was accepted and count them as ended. |
| LIFE-5 | WHEN a reference is `aN@machine`, THE daemon MUST select the machine among live machines and names seen before and MUST target that machine's `aN` without a search; several matching machines MUST be refused as ambiguous. |
| LIFE-6 | WHEN a name is qualified by a machine, THE daemon MUST find runs whose stop was accepted in both name searches and count them as ended. |
| LIFE-7 | WHEN matches are chosen, THE daemon MUST drop agents outside the caller's reach and those the operation rejects, MUST return the single remaining agent, MUST refuse several as `ambiguous_reference` with every candidate address, and with none MUST report the first rejected match (an ended one before other reasons), else `refused`, else `not_found`. |
| LIFE-8 | WHEN a name matches usable agents and at least one is running, THE daemon MUST keep only the running ones. |
| LIFE-9 | WHEN a start or rename supplies no name, THE daemon MUST choose at random from the configured `names` in `facade.json` or, by default, from the built-in pool. It MUST check local reservations and the names of running agents here and in the lists already received from connected machines, ignoring case and surrounding spaces. It MUST NOT query or wait for another machine and MAY reuse a name only when all are taken. WHEN a name is supplied, THE daemon MUST trim it and otherwise leave it unchanged. |
| LIFE-10 | Retired. See DAPI-21 and SHELL-13. |
| LIFE-11 | WHEN a person stops agents by scope (`--all`, `--local` or `--machine`), THE daemon MUST stop every running managed agent on each machine in scope that answers a passive probe, starting with the most recently started agent. THE daemon MUST NOT wake any machine and MUST report connected Guests as skipped. |
| LIFE-12 | WHEN the holder accepts stop requests, THE daemon MUST process them concurrently, with at most 32 stops in progress at once. IF the holder does not confirm the run's exit within 30 seconds of beginning the stop, THEN THE holder MUST mark the stop as failed and show the running agent again, including on the `agents` watch (DAPI-13). |
| LIFE-13 | IF a stop names an ended agent or a Guest, THEN THE daemon MUST refuse it as `ended` or `unsupported` and signal nothing. |
| LIFE-14 | WHEN the keeper reports a run's exit, THE daemon MUST save the first exit once, retrying from 0.5 s doubling to 30 s while the store refuses and delaying its idle exit meanwhile, and MUST keep the agent's last screen readable. |
| LIFE-15 | WHEN a run ends, THE daemon MUST set `how` to `stopped` if a stop ended it, else `normal` for code 0, else `crashed` for another code or a signal, and MUST omit it when neither is known; IF a stop ended it, THEN THE daemon MUST give the stop's caller as `stopped_by`, MUST keep it with the agent's state for the next daemon, and MUST omit it when the caller is not known. |
| LIFE-16 | WHEN a CLI exits for any reason, THE keeper MUST terminate the remaining processes in the CLI's job on Windows or in its verified process group on macOS and Linux. On macOS and Linux, for a CLI it forked, the keeper MUST verify the group through the unreaped leader. For a CLI it took over, it MUST verify the group through a previously recorded member that still belongs to it. |
| LIFE-17 | IF a recovered record has no exit and the keeper holds no run for it, THEN THE daemon MUST save an exit with reason `terminal_closed` at the time it notices and MUST NOT signal the recorded process ID. |
| LIFE-18 | Retired. See SHELL-6. |
| LIFE-19 | WHEN an agent is renamed, THE daemon MUST trim the name, give a blank one a default, save it in the record (the Guest table for a Guest) and keep the number, address, folder and session; THE Shell MUST refuse an all-space name. |
| LIFE-20 | WHEN the daemon starts, after recovery, and every hour, THE daemon MUST remove each agent whose exit is older than 30 days with its inbox, screen and run folders, and MUST remember the cause `expired` for a person's later `not_found`. |
| LIFE-21 | WHEN an agent is removed, THE daemon MUST stop it if it is still running. THE daemon MUST confirm that the CLI has exited. IT MUST then delete the agent's record and inbox in one transaction before removing the agent from the roster. After removing the agent from the roster, THE daemon MUST delete the agent's screen and run folders. IT MUST remember `removed` as the cause. |
| LIFE-22 | WHILE the services are stopped, crashed or handing over, THE store MUST keep every record, and THE next daemon MUST list each readable one. |
| LIFE-23 | WHEN a person lists resumable items, THE daemon MUST list, for each machine in scope, managed agents that have ended or whose stop has been accepted. It MUST include only agents with a recorded session and a CLI rule available in that machine's build. THE daemon MUST also list each saved session on this machine for the current folder if no agent record holds it, the CLI's entry is enabled and valid (SET-9), and the daemon can find the CLI's program. THE daemon MUST list the items newest first. WHEN the Shell requests a resume list across reachable machines, THE daemon MUST name each machine that fails to answer within the time limit in NET-26. |
| LIFE-24 | WHEN an agent to resume has a stop that was accepted, THE daemon MUST first wait until that stop settles. IF an agent to resume is running, a Guest, a custom program, has no recorded session, has lost its folder, or its session is in use by a running agent, or its CLI's entry is gone from `facade.json`, refused by it or set to another CLI, or the entry's program is not found, THEN THE daemon MUST refuse the resume with that reason, naming the file the login shell reads when the environment came from it. WHERE the rule specifies `session.new`, IF the daemon determines that the CLI has not saved the recorded or reported session, THEN THE daemon MUST resume the agent in a new session with a new ID and MUST NOT send the first prompt again (LIFE-48, START-64). |
| LIFE-25 | WHEN an ended agent resumes, THE daemon MUST wait up to 30 seconds for the agent's last run to be saved. THE daemon MUST continue the last session that run saved unless LIFE-24 requires a new one. THE daemon MUST keep the agent's record, including its number, name, folder, creator, saved arguments, model and effort. THE daemon MUST reread YOLO and the CLI entry from `facade.json`. THE daemon MUST use the caller's environment unless the request comes from another machine or supplies no environment, in which case it MUST use this machine's login environment. THE daemon MUST start the run with an empty screen. |
| LIFE-26 | WHEN a person supplies a resume reference, THE daemon MUST look for an agent first (LIFE-3 to LIFE-8), then check for a session match if the reference qualifies as a session selector. THE daemon MUST accept `<cli>:<id>` as a session selector even if an agent matched. IF no agent was found, THEN THE daemon MUST also accept a full session ID or an 8-character ID prefix. IF no agent matched directly and an agent's record holds the requested session, THEN THE daemon MUST treat that agent as a match. For a session selector, THE daemon MUST also look in the current folder for saved sessions that no agent record holds. IF the reference matches both an agent and an unheld saved session, or more than one unheld saved session, THEN THE daemon MUST refuse it as ambiguous. IF it matches neither an agent nor a session, THEN THE daemon MUST refuse it. IF there is a single match, THEN THE daemon MUST resume that agent or saved session subject to LIFE-24, LIFE-25 and LIFE-27. |
| LIFE-27 | WHEN a person resumes a saved session that no agent record holds, THE daemon MUST start a new agent in the session's folder and treat the start as a request from a person (LIFE-29). THE daemon MUST assign a new number and a default name, use the environment specified in LIFE-25 and take the arguments, model and effort only from the CLI's entry. |
| LIFE-28 | WHEN resumes of one agent overlap, THE daemon MUST install one run and answer the others with it; WHEN the agent lives on another machine, THE daemon MUST forward the resume there over the route that may install or upgrade Facade Framework there, and IF a needed upgrade fails, THEN the resume MUST fail with the install's error. |
| LIFE-29 | WHEN an agent starts another agent, THE daemon MUST record the caller as the new agent's creator and the caller's root as the new agent's root. THE daemon MUST refuse CLI arguments from a model. WHEN a person starts an agent, THE daemon MUST record no creator and MUST make the agent its own root. |
| LIFE-30 | Retired. See SEC-1 and SEC-8. |
| LIFE-31 | THE daemon MUST send these notices only to the managed agent's creator and only while the creator is running. WHEN the agent has waited for the person for 30 seconds, or has been in Error for 30 seconds, THE daemon MUST send its creator one 🔔 notice per incident, titled `Blocked` or `Error`. IF the agent is in Error because its CLI was not ready in time (START-44), THEN THE daemon MUST NOT send that notice. WHEN the agent's exit is saved, THE daemon MUST send its creator one notice titled `Ended`, unless the creator stopped the agent. |
| LIFE-32 | WHEN a creator ends, is stopped or is removed, THE daemon MUST NOT stop the agents it started. |
| LIFE-33 | WHEN the Shell starts an agent on this machine, THE Shell MUST resolve a relative folder against its current folder and supply its current folder if none is specified. WHEN a managed agent starts another agent on the same machine, THE daemon MUST resolve a relative folder against the caller's folder and use the caller's folder if none is specified. WHERE neither case applies, THE daemon MUST refuse a relative folder and MUST use the destination machine's login home if no folder is specified. |
| LIFE-34 | WHEN a start asks for a worktree, THE running machine MUST check the CLI's entry and the folder first, MUST refuse an existing branch or a used path, MUST create the branch at the checkout's HEAD in `<main checkout>.worktrees/<branch>` one creation at a time per repository, and MUST start the CLI there. |
| LIFE-35 | IF a start fails after creating its worktree, THEN THE daemon MUST keep the worktree and MUST name the branch and path in the error (`kept`); THE daemon MUST NOT delete a worktree. |
| LIFE-36 | WHEN a keeper or daemon starts, IT MUST take its lock in `framework/` before changing anything and hold it until the process exits. IF another process holds the lock, THEN the starting service MUST exit without change. |
| LIFE-37 | WHEN a command finds no daemon and no keeper, THE Shell MUST start the keeper, or on Windows from session 0 have the account's desktop session start it as NET-56 says, and THE keeper MUST start the daemon unless one holds the daemon lock; the services MUST outlive the starting terminal. |
| LIFE-38 | WHEN the daemon starts, IT MUST take its lock, read the clean-end note, connect to the keeper, open the store, recover every agent whose record it can read, recover pending messages and expire old records before accepting clients. |
| LIFE-39 | WHEN 30 consecutive seconds pass with no running agent, no listed Guest, no connected client, no open machine session, no busy keeper and no other work in progress (call, start, stop, send, handover, exit commit or screen write), THE daemon MUST stop accepting clients, wait for its writers to finish, remove its socket and exit. THE daemons at both ends of a machine session MUST count it as work (`Work::MachineSession`) from activation until it closes. |
| LIFE-40 | WHEN the daemon has ended and the keeper holds no CLI, THE keeper MUST exit; WHEN it gets SIGTERM or SIGINT, it MUST kill only groups already being stopped and exit; apart from a CLI whose start failed, it MUST NOT end a CLI the daemon did not ask it to stop. |
| LIFE-41 | WHEN the daemon crashes or sends no ping for 15 seconds while the keeper holds CLIs, THE keeper MUST end it if needed and start another after a delay of 0.5 s that doubles up to 30 s and starts over after a daemon that ran 60 s. |
| LIFE-42 | WHEN the keeper connection closes, THE daemon MUST keep its client connections, watches and terminals. WHILE no keeper is connected and the daemon has either a pending start or a run with no reported exit, THE daemon MUST reconnect to the keeper if one is running or start one if none is running. WHEN the daemon starts a keeper, THE daemon MUST use the launcher except on macOS, where it MUST use the file specified in START-66. THE daemon MUST use `agent.sync` to supply any missing terminals for runs with no reported exit before it marks the keeper ready. WHEN a start or stop needs a keeper, THE daemon MUST wait up to 10 seconds for it to be ready. |
| LIFE-43 | IF a handover request fails either the build requirements in NET-36 or the compatibility requirements in DAPI-42, THEN THE daemon MUST refuse it before making any changes. WHEN a handover request meets both sets of requirements, THE daemon MUST stage the build, allow up to 3 seconds for calls to finish, record a clean exit, send `closing` and exit. WHILE the handover is in progress, THE keeper MUST keep the CLIs running. |
| LIFE-44 | WHEN a program locates the Facade home, IT MUST use an absolute `FACADE_HOME`, refuse a relative one, treat an empty one as unset, and otherwise use its installation's home or, if it is not installed, `.facade` in `HOME` or `USERPROFILE`. WHERE a hook command specifies `--home <path>`, THE hook MUST use that path instead (START-67). WHERE a running daemon uses another path to the same Facade home, THE Shell MUST connect to that daemon. |
| LIFE-45 | THE daemon and keeper MUST each prune their own log in `framework/logs/` to the last 30 days (the daemon at start and hourly, the keeper on its first turn and hourly), and THE daemon MUST give a person's client at most 200 lines with the home written `~` and refuse a model. WHEN a hook writes to `framework/logs/hook.log` and the file exceeds 64 KiB, THE hook MUST start a new log. |
| LIFE-46 | WHEN the daemon starts and every hour thereafter, THE daemon MUST delete messages older than 30 days. |
| LIFE-47 | WHEN the daemon recovers, IT MUST delete screen and run folders whose agent has no record, and MUST keep those of unreadable records. |
| LIFE-48 | WHEN a CLI whose driver assigns a session ID at launch (Grok Build) starts, THE daemon MUST generate a random version 4 UUID, pass it using the rule's `session.new` arguments (`-s <id>`) and write it to the run's session file at launch. IF the person supplies a session ID through an option listed in `session.options`, THEN THE daemon MUST instead write that ID in canonical form to the file and MUST NOT add `session.new` arguments. IF the launch arguments include an option listed in the driver's `OPENS_SESSION` without a valid session ID, THEN THE daemon MUST refuse the start before the CLI runs and name the option as written. WHEN the agent resumes (LIFE-24), THE daemon MUST pass the rule's `session.resume` arguments (`--resume <id>`). A native `SessionStart` event MUST update the existing session file only if the hook's nearest Grok Build ancestor is the process the keeper started for this run. IF the hook cannot verify that its nearest Grok Build ancestor is the process the keeper started for this run, THEN THE daemon MUST keep the last ID attributed to the run or, if no event has updated it, the ID recorded at launch. WHERE the rule specifies `session.new` and the CLI reports its session only through a hook (Claude Code, Copilot, Qoder and Qwen Code), WHEN the launch arguments include none of the options listed in `session.options`, THE daemon MUST generate a random version 4 UUID, pass it to the CLI using `session.new` and record it in the run's session file at launch. If the launch arguments select a session, it MUST NOT add a session ID. In either case, it MUST update the file when the hook reports a new session ID. |
| LIFE-49 | WHEN the daemon finishes restoring the saved agent records, THE daemon MUST delete obsolete folders in `framework/startup/` without delaying clients. It MUST keep the folders for the attempt that started it, the current attempt and any attempt that began within the last 10 minutes. |

### Details

- (LIFE-1) A receipt, a notice or a Pin made for an agent stays bound to it, even after another agent takes its name.
- (LIFE-3) A machine selector can be a machine name, a full machine ID (a hyphenated UUID or 32 hexadecimal digits),
  the first 8 hexadecimal digits of the ID, or `id:` followed by 8 to 32 hexadecimal digits.
- (LIFE-4) NET-27 specifies which machines the daemon searches. Ended agents count as matches.
- (LIFE-6) For `Name@machine`, the daemon looks for `Name` on the specified machine. It also searches this machine and
  every other awake machine for the literal name `Name@machine`. If no known machine matches the part after `@`, the
  daemon runs only the literal search.
- (LIFE-7) The daemon rejects requests to stop or resize an ended agent, send it a message or type text or keys into
  its terminal. Its screen remains readable. A custom program cannot receive messages or be resumed. Callers can inspect
  or rename a Guest. They can also send it messages while it is online. No other operations target Guests.
- (LIFE-9) Two agents can share a name, for example when a newly connected machine's list has not arrived yet. Their
  addresses differ.
- (LIFE-11) Only a person can stop by scope. A sleeping machine runs no agents.
- (LIFE-12) The holder begins stops in the order it accepts them. Stops do not count toward the limit on starts in
  START-63. Repeated stop requests for the same run share one result. From the time the daemon accepts a stop until the
  stop settles, it rejects messages, text, keystrokes and Shell `attach` requests for that run with `ended`. The editor
  can still watch and resize the terminal until the CLI exits. The holder queues requests in memory, so a replacement
  daemon loses any stop the keeper has yet to begin. If the wait times out after 30 seconds, the holder reports
  `unavailable`. The keeper continues the stop. Facade Extension waits for the final response to Stop Agent and removal
  requests. WIN-21 specifies how long a closing window waits.
- (LIFE-15) The daemon attributes `facade stop` to the Shell even when the command runs in an agent's terminal. The
  caller may be unknown if the daemon was replaced between accepting the stop and saving the exit, or if an earlier
  build saved the exit without the caller. The exit code and signal are unknown if neither service held the terminal
  (LIFE-17) or a replacement keeper took over the CLI on macOS or Linux (KAPI-10).
- (LIFE-16) On macOS and Linux, processes that moved to a group of their own keep running.
- (LIFE-17) If both services end, the CLI's terminal closes. A CLI that ignores the hangup may keep running.
- (LIFE-21) After removing the agent from the roster, the daemon releases its actor and run. Messages the agent
  sent stay in the recipients' inboxes.
- (LIFE-23) Only a person can list resumable items or resume one (START-54). `facade resume --local` lists this
  machine's resumable agents from all folders and its saved sessions for the current folder. `facade resume --machine M`
  lists only resumable agents on M. The list of saved sessions includes only main conversations the CLI can reopen. It
  excludes subagent conversations and archived or hidden sessions. The recorded path must identify the current folder
  either as written or after path resolution. The list uses the title the CLI saved or, if none, the first prompt.
  A folder-scoped list of ended agents compares the stored path without resolving symbolic links.
  Asking through a link can omit agents started at its target or vice versa (FW-271).
  Check the CLI’s folder under `framework/crates/drivers/src/` for its session store.
- (LIFE-24) Claude Code, Copilot, Grok Build and Qoder have no saved session if they exit before the
  conversation begins, Grok Build before its first prompt.
- (LIFE-25) The daemon does not save a run's environment, so an agent may resume with a different environment.
- (LIFE-29) The daemon treats `facade start` as a request from a person even when an agent runs the command. The new
  agent has no creator, so the daemon sends no creator notices. Each Guest is the root of its own creation tree.
- (LIFE-31) The creator can be a managed agent or a Guest. The 30 seconds must be consecutive. A replacement daemon
  restarts the timer. The agent waits for the person when its CLI asks for permission, an answer or a sign-in, or shows
  a menu or dialog Facade Framework cannot name. Meanwhile its first prompt stays queued (START-42). A CLI that is not
  ready in time fails its first prompt, and that notice tells the creator (MSG-23). A message of the creator that failed
  because the agent ended gets no notice of its own, because the `Ended` notice covers it. A sign-in has its own text,
  because only the user can do it. Every other wait has the same text, which tells the creator how to respond.
- (LIFE-39) The keeper is busy while a start is pending or any run is in the daemon's run registry. A run can remain
  there after its process exits. The keeper is also busy while the daemon starts it, reconnects to it or hands terminals
  over to it. Once a run ends, a relay authenticated with that run's credential no longer counts as a client for the
  idle timer. The daemon still waits for the connection to close before exiting.
- (LIFE-41) Input that was still queued in the old daemon is lost.
- (LIFE-43) After a clean exit, the next daemon appends to each screen log. Otherwise it starts a new log for each
  screen.
- (LIFE-48) Facade Framework never infers a session from the screen or from recent files.
- (LIFE-49) A command may still be waiting for the result of a recent startup attempt.

## Not done

- The services start on demand (LIFE-37) and exit when idle (LIFE-39). Logging in does not start them.
- No automatic restart of a CLI that exits or crashes; a person resumes it.
- No stop of a creator's children when the creator ends; no stop or resume of a Guest.
- No removal of worktrees, branches or CLI history sessions.
- No Shell command, VS Code action or JetBrains action removes an agent's record. Other clients can
  request removal through `agent.remove` (LIFE-21). The daemon expires records more than 30 days
  after the agent exits (LIFE-20).
- No resume by a model: the MCP tools have none, and the daemon requires a person.
- No install or upgrade by a lookup, stop, rename or listing (`network.md`).
- No log size cap; logs are trimmed by age only.
- If `NAME` matches one running agent and an ended agent, `facade resume NAME` selects the running agent and reports
  "already running" (LIFE-8). To resume the ended agent, use its address.
- If several OpenCode agents start while OpenCode is creating its database, some may exit with `database is locked`.
  Their screens show `Error: Standalone server exited before reporting readiness`. Start those agents again once the
  database exists.

Known limits of stopping a CLI's processes (LIFE-16):

- When a CLI exits, the keeper can interrupt a background update of the CLI if the updater still belongs to the CLI's
  process group or, on Windows, to the CLI's job.
- If a keeper from Facade Framework 0.1.1 or earlier still manages any CLIs during an upgrade, it stays in place until
  it has no CLIs left and exits (LIFE-40). In the meantime, it also manages newly started CLIs. If a CLI exits or
  crashes without a stop request, that keeper does not stop the processes the CLI started.
- On macOS, if a CLI exits on its own just as the keeper tries to stop it, the keeper may log the warning
  `could not send SIGKILL: Operation not permitted (os error 1)`. The CLI and its processes have already ended.

Known limits of notices to a creator (LIFE-31):

- The daemon saves the exit and then the notice about it. If the daemon stops between the two, the creator never learns
  from a notice that the agent ended. We found this by reading the code and have not seen it in use.
- The notice about an agent that ended while no daemon was running can be lost if the creator is on another machine
  (MSG-23). We found this by reading the code and have not seen it in use.
- If a person leaves a menu open in the agent's terminal for 30 seconds, the creator is told that the agent is blocked.
- A machine with 0.1.0 or 0.1.1 also reports an agent whose tools disconnected or did not connect before its first turn,
  or whose CLI was not ready in time. The notice can then say only that the CLI reported an error without further details.

Known limit after a failed startup (LIFE-49):

- A rare delay affects `facade list` when run directly from the 0.1.0 or 0.1.1 build folder. If 0.1.2 has taken over a
  Facade home and its daemon fails to start, the command usually waits 75 seconds before reporting the error. This extra
  delay does not affect the `facade` command on `PATH`, older versions of Facade Extension or relays that were already
  running before the upgrade.

Known limits during agent starts, resumes and upgrades (LIFE-24, LIFE-42, LIFE-43). We found the first two cases by
reading the code and have not seen either in use.

- If an agent calls `start_agent` and its MCP connection closes before the keeper replies, the new agent's CLI can keep
  running even though the new agent never appears in the list. A person cannot see, stop or remove that agent through
  Facade Framework. The daemon stops the CLI when it next connects to a keeper or restarts. The keeper usually replies
  within a few milliseconds.
- If a resume times out after 10 seconds and the person immediately tries again, the agent can appear to have ended
  while its new CLI is still running. This can happen if the daemon receives the exit notice for the first CLI while
  waiting for the keeper to answer the second request.
- During an upgrade, the old daemon usually exits less than 0.2 seconds after the launchers switch to the new build. If
  the keeper crashes in that interval, the old daemon can exit before the replacement keeper takes over the terminals.
  In that case, all running agents end. We killed the keeper at that point in three tests and saw this every time.

## Invariants

- Only the keeper signals a run's CLI.
- For an installed run, the daemon saves the exit before the kernel releases the run. The agent cannot be resumed or
  removed until the exit is saved.
- Work accepted before the daemon decides to exit cancels the pending exit. Once the daemon decides to exit, it accepts
  no new work.

## Change guide

- [Find the scenarios](../README.md#rule-ids) in the tests (`framework/tests/tests/`). For endings, check state,
  notifications and recovery. For service changes, check both keeper recovery and daemon takeover.
- A retention change can unpin an Extension session. Test a Pin whose session disappears.
- For resume eligibility, check the daemon, kernel history and the driver's session reader together.
  Exercise the session parser and a full resume.
- If you change a CLI's `session` arguments, update its rule file. See
  [the CLI rule format](interfaces/cli-rule-format.md).

## Start a CLI and release its first prompt

START covers launch options, startup deadlines and cleanup. For YOLO check SEC-1 to SEC-4.
For run credentials check SEC-18 to SEC-21. MSG-28 sets the order of the first prompt and later messages.

### Startup rules

Find rules that cover just one CLI on [that driver’s page](../drivers/).

| ID | Rule |
| --- | --- |
| START-1 | WHEN the daemon prepares any run, THE daemon MUST drop inherited agent and session variables, MUST handle terminal variables as TERM-27 requires and MUST set `PWD`, `FACADE_HOME` and `FACADE_AGENT`. WHERE the run's entry `env` sets or removes variables, THE daemon MUST also set `FACADE_ENTRY_ENV` (START-57). |
| START-2 | Retired. See SEC-24. |
| START-3 | Retired. See SEC-18 and START-67. |
| START-4 | IF a relay first connects without a credential, its process ancestry matches no listed run, and either the keeper is an ancestor of the relay or the daemon cannot tell whether it is, THEN THE daemon MUST wait only for the runs already starting at that point. It MUST check exactly once more when the last of those runs is listed, fails to start, is canceled or ends, or after 10 seconds, whichever comes first. IF no runs were starting, THEN THE daemon MUST make the second check immediately. IF the process ancestry still matches no listed run, THEN THE daemon MUST treat the relay as a Guest. THE daemon MUST wait at most once per connection. On later requests, THE daemon MUST check the relay again without waiting for runs to start. |
| START-5 | WHEN a managed relay initializes, THE daemon MUST return the run's instructions. WHERE a Muse Code run has Facade Framework's tools, THE driver MUST configure a single session-start hook to report the session. |
| START-6 | THE wiring MUST NOT install a skill file. |
| START-7 | WHEN a start is composed, THE kernel MUST put the program first, followed in order by `launch.args`, YOLO's `work.args` if YOLO is on, the `session.new` arguments if Facade Framework supplies a new ID, any approval options the driver adds with YOLO off, the tool arguments, merged settings, session-report arguments and the person's words. THE kernel MUST place additions for unattended starts at the end of the person's options, before their `--`. |
| START-8 | WHEN a resume is composed, THE kernel MUST put the rule's `session.resume` arguments right after the program. |
| START-9 | THE daemon MUST treat `start_agent` as an unattended Agent-origin launch, Shell `start -d` and `resume -d` as unattended Person-origin launches, and other Shell and Facade Extension launches as attended Person-origin launches. |
| START-10 | WHILE a launch is unattended AND YOLO is on for the run, THE kernel MUST apply the `unattended` values in `launch.env` and THE CLI's driver MUST add any CLI-specific updater arguments and settings. WHILE YOLO is off, whoever starts the launch, and WHILE a launch is attended, THE kernel and the CLI's driver MUST NOT apply these additions. |
| START-11 | Retired. See SEC-2. |
| START-12 | Retired. See SEC-3. |
| START-13 | Retired. See SEC-4. |
| START-14 | Retired. See SEC-1. |
| START-15 | Retired. See SEC-8. |
| START-16 | WHEN a built-in CLI starts, THE daemon MUST give the run a `session` file for reports from the CLI's hook, plugin or extension, and a new token in `OSC7577_TOKEN`. THE first valid OSC 7577 report signed with that token MUST bind the sender PID for the run. Each subsequent report MUST come from that PID and have a time at least as recent as the last valid report, including across daemon replacement. WHEN the daemon recognizes a session ID in a valid report, it MUST record that ID unless the file already names it or cannot be read. A duplicate MUST preserve a transcript path even when a hook writes concurrently. WHEN Facade Framework supplies the session ID, THE daemon MUST record it in that file at launch (LIFE-48). IF a report names a path that does not yet exist, THEN THE daemon MUST treat the session as unsaved. IF the reported session ID and the transcript filename stem are both UUIDs and differ in a case-insensitive comparison, THEN THE session-start hook MUST record the transcript path with the reported ID in place of the stem. It MUST keep the same folder and extension. IF the daemon cannot read the session file, THEN it MUST keep the last recorded session and MUST retry one second later even if the file is unchanged and the CLI produces no output. IF that retry fails, THEN it MUST wait for CLI output or the end of the run before trying again. It MUST retry at each subsequent check triggered by CLI output and once more when the run ends. |
| START-17 | WHEN `facade hook session-start` runs, THE Shell MUST write only into its agent's single run folder, MUST skip Claude Code background jobs and MUST ignore Muse Code sessions other than `MUSE_SESSION_ID`. THE hook MUST locate the run's folder before reading its input or any CLI rule file. WHERE the hook command names a CLI, THE hook MUST use only that CLI's rule file and driver code. WHERE a hook command from an earlier version names no CLI, THE hook MUST use only the rule file and driver code for the CLI named in the agent's record. IF a hook command names no file in the run's folder and names a CLI different from the one in the agent's record, THEN THE hook MUST NOT save a session. THE shared Grok Build hook MUST accept a session report only if its nearest Grok Build ancestor is the process the keeper started for this run (LIFE-48). |
| START-18 | IF `facade-mcp` is missing, or THE CLI's driver has to add the tools to the person's own configuration and cannot, THEN THE daemon MUST start the CLI without Facade's tools and MUST record the reason in the launch notes and the log. WHERE `facade-mcp` is missing, the launch MUST otherwise equal one composed without the tools. A `facade` server that the person set up elsewhere MUST NOT keep the tools from a run. |
| START-19 | WHEN a run is prepared, THE daemon MUST write `launch-notes.json`. THE notes MUST say what Facade Framework could not provide and which of the person's settings do not apply to this run or conflict with it. THE notes MUST NOT list what Facade Framework added. IF the driver cannot add a shared session hook, THEN THE notes MUST include a warning. THE warning MUST preserve the full reason without adding punctuation at the end and MUST describe only the loss of session-change tracking for this run. |
| START-20 | THE wiring MUST pre-approve Facade's tools for Claude Code, Codex, Copilot, OpenCode, Qoder, Qwen Code, Antigravity, Devin, Oh My Pi and Kiro. WHILE YOLO is off, THE wiring MUST also pre-approve them for Grok Build. THE wiring MUST approve them through a hook for Muse Code and MUST NOT add approval for Pi or Kimi Code. |
| START-21 | WHEN the program on the run's `PATH` is an npm shim or, on Windows, Pi's or Muse Code's installer `.cmd`, THE daemon MUST start what it runs. IF a Muse batch wrapper remains and cmd.exe cannot pass the run settings, THE daemon MUST refuse the launch before the keeper with a repair message that holds no run credential (SEC-23). |
| START-22 | WHERE the platform is Windows, THE keeper MUST run `.cmd` and `.bat` programs through `cmd.exe /d /s /c`, MUST refuse an argument cmd.exe would read, and MUST refuse `.ps1`. |
| START-23 | WHEN Facade Framework asks a CLI to run `facade hook`, THE CLI's driver MUST write the command in a form the CLI passes on unchanged. THE Qoder and Qwen Code drivers MUST supply the program and its arguments separately. THE Copilot driver MUST write both a Bash command and a PowerShell command. For all other CLIs, THE driver MUST write a POSIX shell command on macOS and Linux. On Windows, THE driver MUST write a POSIX shell command for Claude Code and an encoded PowerShell command for the remaining CLIs in this group. |
| START-24 | WHEN a `custom` entry starts, THE daemon MUST start its program and arguments as given with only the START-1 environment, and MUST refuse a model, an effort, a prompt and a resume. |
| START-30 | Retired. |
| START-35 | THE drivers crate MUST NOT list Cursor's CLI (`agent`) among the built-ins and MUST list Grok Build in its place; an `agent` entry in `facade.json` MUST read as SET-18 requires. |
| START-39 | WHEN a Devin, Grok Build, Kimi Code or Kiro run starts, THE daemon MUST count it by CLI and by the real path of its project folder, and THE CLI's driver MUST add any missing shared entries for that run. WHEN a run ends, THE driver MUST NOT modify any project file that another run of the same CLI might read. In the run's other project files, THE driver MUST remove only its unchanged shared entries and MUST preserve the rest of each file byte for byte, except as specified in START-69. WHEN the daemon has recovered its runs at startup, IT MUST check each listed agent's project folder. IF no run of that agent's CLI remains there, THEN THE daemon MUST have the driver perform the same cleanup in that folder. IF the driver cannot remove an entry, THEN THE daemon MUST log the reason and MUST retry at the next startup if the agent is still listed. A missing session hook MUST NOT disable an independently configured MCP entry. |
| START-40 | Retired. See LIFE-29. |
| START-41 | Retired. See LIFE-33, SEC-22 and SEC-29. |
| START-42 | WHEN `start_agent` or `agent.start` supplies a prompt, THE daemon MUST hold it until the CLI has started (MSG-28) and is idle, or until the deadline in START-44. WHILE a question is on the CLI's screen or waits for the person, THE daemon MUST keep holding it. THE daemon MUST then offer it for delivery ahead of other messages under MSG-33, with a 29.5-second delivery window. Whether the CLI's tools have connected MUST NOT count. WHEN a Terminal client supplies the prompt, THE daemon MUST give it command-line origin and MUST NOT send a notice if it fails. |
| START-43 | Retired. See LIFE-31. |
| START-44 | WHEN a CLI with a rule starts or resumes, THE daemon MUST allow 30 seconds for it to show a state its rule recognizes. WHEN the deadline arrives, IF the same CLI used at least 100 milliseconds of CPU time or wrote at least 64 terminal bytes in the preceding five-second window, THEN THE daemon MUST allow five more seconds, up to 150 seconds from the start of the window in START-45. WHEN the daemon verifies the first Facade relay of the same run before the deadline, THE daemon MUST allow up to 120 seconds from that connection, within the same 150-second cap. IF the deadline passes with no recognized state, THEN THE daemon MUST show Error with reason `NotReady` and MUST keep the CLI running. |
| START-45 | WHILE a recognized question is on screen during startup, THE daemon MUST pause the start bound and MUST restart a 30-second window once it is answered. THE daemon MUST show Waiting for you with its kind, except while it is answering that same question under SEC-4, when it MUST show Starting without sending a wait notification (MSG-48). |
| START-46 | THE daemon MUST report in `tools_state` whether it gave a run its tools, and MUST NOT check whether the CLI connects to them. WHILE a run that got its tools is running, THE daemon MUST report `available`. WHERE the program has no rule, or its rule gives no tools, THE daemon MUST report `not_injected`. IF the daemon could not provide the tools, THEN IT MUST report `unavailable` with the reason `not_given` and show the agent in Error. WHEN a run that should have got tools ends, THE daemon MUST report `unavailable` with the reason `ended`. THE daemon MUST NOT send `connecting`, `not_connected`, `not_started` or `disconnected`. Clients MUST still accept them from Facade Framework 0.1.1 and earlier. |
| START-48 | Retired. See LIFE-23. |
| START-49 | Retired. See LIFE-26. |
| START-50 | Retired. See LIFE-24, LIFE-25 and START-56. |
| START-51 | Retired. See LIFE-24. |
| START-52 | Retired. See LIFE-27. |
| START-53 | Retired. See LIFE-25. |
| START-54 | IF an agent asks to resume or list resume candidates, THEN THE daemon MUST refuse. |
| START-55 | WHEN a run's process exits, THE daemon MUST release the run's claims on shared entries and then delete the files that only the running CLI needed (START-56). |
| START-56 | WHILE an agent is listed, THE daemon MUST keep its current run folder. WHEN the daemon creates a run folder for an agent (SEC-24), THE daemon MUST first remove all of that agent's previous run folders. IF the initial start fails, THEN THE daemon MUST delete the failed run's folder. WHEN a run ends, WHEN a resume fails to start the CLI or WHEN the daemon finds a readable record of an ended agent at startup, THE daemon MUST delete everything in the run folder except `session`, `launch-notes.json` and any `entry-refused` note from an earlier version. WHEN deleting a link, THE daemon MUST remove the link without following it. IF the daemon cannot delete a file, THEN THE daemon MUST log the reason and retry at the next daemon startup. |
| START-57 | WHEN a launch reuses a run's environment, THE daemon MUST undo the run's launch settings before applying the destination's entry. For each variable the source entry's `env` set or removed, THE daemon MUST then restore its own value or unset the variable if it has none, still before applying the destination's entry. Both steps MUST leave later changes intact. IF the daemon started inside a run, THEN THE daemon MUST NOT treat values set by that run as its own. IF the daemon has no value of its own for `PATH`, `HOME` (Unix) or `USERPROFILE` (Windows), THEN THE daemon MUST keep the inherited value of that variable. WHEN Copilot starts, THE driver MUST exclude other runs' instructions directories from the inherited list. WHEN OpenCode starts, THE driver MUST exclude other runs' session plugins from the inherited plugin list. IF the daemon cannot read a run's record in `FACADE_LAUNCH_ENV` for a variable, THEN THE daemon MUST unset that variable. |
| START-58 | Retired. See NET-9, NET-48 and NET-49. |
| START-59 | Retired. See LIFE-23 and NET-52. |
| START-62 | Retired. See LIFE-48. |
| START-63 | WHEN this machine has twice as many CLI starts or resumes in progress as the daemon can use cores, or 32 if that is fewer, THE daemon MUST queue new Shell or editor starts and resumes in the order they join the queue and MUST refuse `start_agent` before creating a worktree, an agent record or a process. A queued request MUST NOT appear in the agent roster. A slot MUST be released when its managed run reaches readiness, waits for the person, reports an error or ends, or its launch fails. |
| START-64 | WHEN the launch arguments select a session through an option listed in `session.options` or a CLI subcommand, THE daemon MUST pass the arguments to the CLI unchanged. WHEN saving arguments for a resume, THE daemon MUST omit each such option and its value, if any. IF a group of short options contains such an option, THEN THE daemon MUST omit the whole group. THE daemon MUST omit any session subcommand or session identifier it parses as a positional argument. WHEN the launch arguments include a prompt for the CLI, THE daemon MUST pass that prompt to the CLI unchanged and omit it from the saved arguments. WHERE the rule specifies `session.prompt`, THE daemon MUST omit each listed option and its value. IF the list includes `--`, THEN THE daemon MUST also omit `--` and everything after it. WHERE the rule omits `session.prompt`, THE daemon MUST omit all positional arguments, `--` and everything after it. WHEN a resume is composed, THE kernel MUST leave the same choice and the same prompt out of the saved words. |
| START-65 | WHERE the agent's machine is Windows, WHEN its daemon runs in session 0, THE daemon MUST set `outside_desktop` on each start and resume result to `task_failed` where its startup attempt records a failed desktop task, else to `signed_out` where its account had no signed-in desktop session as it started, and MUST log the failure; THE Shell MUST then print on stderr the warning for that reason, which names the machine, and MCP `start_agent` MUST give the same warning in `warning`, worded for an agent; Facade Extension, after each start and resume it makes, MUST show the Shell's two sentences, in its own language, each as a warning of its own. IF the value is one the build does not know, THEN THE Shell, MCP and Facade Extension MUST give no warning and no error. |
| START-66 | WHERE the platform is macOS, WHEN the Shell, a relay or the daemon starts the keeper, THE starter MUST start it from `<home>/framework/bin/.keeper/facade`, first giving that file the selected build's `facade` by renaming a new file over it where their bytes differ. WHERE macOS provides the private call that sets the responsible process, THE starter MUST start the keeper as its own responsible process. WHERE macOS provides both the call that sets the responsible process and the call that reports it, THE starter MUST check that the keeper is its own responsible process. IF the check fails and the keeper is still running, THEN THE starter MUST stop the keeper and fail the start with an error. IF either call is unavailable, THEN THE starter MUST still start the keeper and MUST skip the check. THE keeper MUST start the daemon and each CLI without changing their responsible process. |
| START-67 | WHEN Facade Framework writes a hook command, IT MUST specify the run's Facade home with `--home <path>`. WHEN Facade Framework writes an MCP server entry for Muse Code, IT MUST set the relay's environment variable `FACADE_HOME` in the entry to the reference `${FACADE_HOME}`. WHEN Facade Framework writes an MCP server entry for any other CLI, IT MUST set that variable in the entry to the path of the run's Facade home. THE entry MUST NOT set any other environment variable for the relay, except that Grok Build's shared table sets `FACADE_RUN_TOKEN` by reference (SEC-42). WHERE a hook command specifies `--home <path>`, THE Shell MUST use that path regardless of the value of `FACADE_HOME`. IF the run passed to the hook belongs to another Facade home, THEN THE Shell MUST NOT record any data for the run, MUST write one line about the mismatch to `framework/logs/hook.log` in the home named by the command, and MUST exit with status 0. |
| START-68 | Retired. |
| START-69 | WHEN a driver writes a project file to add or remove a shared entry (START-39), THE driver MUST preserve the file's mode. IF a file with several entries has been reformatted, THEN THE driver MUST remove only its unchanged entry and MUST preserve the other settings. IF an entry's values have changed, THEN THE driver MUST leave it intact, even if it occupies a whole file. IF the file contains only the inserted entry, THEN THE driver MUST delete the file and any empty parent folders inside the project, except when removing the entry restores a pre-existing empty JSON object or an earlier file format makes it impossible to tell whether that object was already there. IF the entry file is a symbolic link or, for an entry that occupies a whole file, any parent folder inside the project is a symbolic link, THEN THE driver MUST leave the link intact, skip the entry and explain why in the launch notes. |
| START-70 | WHERE a Linux CLI misses its native startup deadline (START-44), THE daemon MUST publish the startup error at the deadline. IF the kernel later confirms inotify exhaustion and the same run still has that startup error, THEN THE daemon MUST add the limit, visible descriptor count when readable, and commands to raise the limit. |
| START-71 | Retired. See START-46. |
| START-73 | WHERE a CLI's driver plans keys for a start (`start_keys()`), THE daemon MUST press them after the start or resume and before the first message, within the bound of START-44. THE daemon MUST check each request against the latest complete frame before it writes: a request for the message input only while the input is usable and nothing else types, a request for a dialog only while the driver recognizes the dialog as one that its keys opened. WHILE the keys are under way, THE daemon MUST hold the person's keys and calls. IF the person types before the first key, or the CLI asks a question while the keys are under way, THEN THE daemon MUST press no more of them in that run. THE daemon MUST hold messages until the plan ends. |

#### Details

- (START-4) The keeper starts every run. Its presence in the relay's process ancestry helps the daemon decide whether
  to wait for a run to be listed.
- (START-8) The remaining arguments follow START-7, except that session-report arguments come immediately after
  `launch.args` and any `work.args` added for YOLO.
- (START-9) A foreground start or resume attaches the Shell to the agent and requires a terminal for both standard
  input and standard output.
- (START-16) OSC 7577 is the public [Program Resume
  Protocol](https://www.superlogical.com/rex/docs/build/program-resume). GitHub Copilot CLI, Devin and Kiro use it and
  also report through their hooks. If the session file already contains the same ID, the daemon ignores the duplicate
  OSC 7577 report. A hook can still add the transcript path. Kimi Code loads session hooks only from the
  user's own settings, so Facade Framework relies on OSC 7577 to track the session. Kimi Code reports a new
  conversation's ID after the first message. Oh My Pi reports a session file path, and Muse Code uses a
  `resume` subcommand. Facade Framework cannot extract a session ID from either command. It gets Oh My Pi's session ID
  from an extension and Muse Code's from a `SessionStart` hook. Facade Framework takes only the session ID from the
  reported command and never runs the command. A valid report can establish the sender's process ID and update
  the timestamp even if it withdraws the resume command or names an unrecognized command. In either case,
  the saved session ID stays unchanged. A replacement daemon ignores terminal reports when the private run file
  lacks the token or sender state. After a temporary read failure, the next report can load the state again.
  If the daemon cannot save a change to the sender state, it stops processing the run's terminal reports.
  The daemon never replays a failed report. Output buffered during takeover also wakes the session follower
  after the daemon processes it, even if the previous daemon already saved the exit.
- (START-19) The warning names the file or link that was left unchanged, or gives the I/O error.
- (START-20) Pi has no approvals. With YOLO on, Grok Build's `--always-approve` also covers Facade's tools. Kimi Code
  takes approvals only from settings files. With YOLO off, it can ask before it uses Facade's tools.
- (START-39) Devin, Grok Build, Kimi Code and Kiro have no per-run entries. Devin, Grok Build and Kimi Code read MCP
  server definitions only from user and project files. Kiro V3 looks up agents by name in the user's or project's
  folder. Grok Build runs also share the session hook in `.grok/hooks/facade.json`. A session the person starts in that
  folder can see the shared entry, but the server requires a run credential to start (SEC-43). Kiro lists the shared
  agent as global while its entry is in the person's home folder.
- (START-42) `facade start` passes the words after the CLI's name to the CLI and leaves `prompt` unset.
- (START-57) `FACADE_ENTRY_ENV` stores variable names with fingerprints for values set and `null` for variables
  removed. It never stores the values. Startup uses `PATH` to find programs and `HOME` (Unix) or `USERPROFILE` (Windows)
  to find the home folder.
- (START-63) The limit helps each CLI meet the 30-second deadline during concurrent starts (START-44). A model can
  retry when another start finishes.
- (START-64) Examples of session selection include `claude --continue`, `codex resume <id>` and
  `codex --search resume <id>`. A resume also filters older records that saved the session choice and the prompt.
  Omitting the prompt prevents the agent from receiving the first task again.
- (START-66) For a protected folder such as Desktop, macOS checks the executable of the responsible process and
  remembers its access decision by the executable's path. A fixed keeper path for each Facade home lets one grant cover
  all its agents across upgrades. If each CLI were responsible for itself, macOS would ask again after every CLI update.
  Without the call that sets the responsible process, the keeper and its children inherit the starter's responsible
  process.
- (START-67) Muse Code rejects a literal value in a server's `env`. It resolves `${FACADE_HOME}` from its own
  environment, where START-1 sets the path.

### Startup limits

- Attended launches show the CLI's trust, warning and update prompts even with YOLO on. The person can answer them
  (START-10, SEC-3). Facade Framework never answers an update prompt.
- Facade Framework edits CLI configuration files only for shared project entries (START-39). The CLI may save settings
  supplied for a run. See the comments in `framework/crates/drivers/src/<cli>/settings.jsonc` for details.
- On Windows, if the account has no signed-in desktop session, the services run in the SSH session (NET-56). START-65
  only warns the caller.
- Facade Framework gives no hint when an agent lacks access to a protected folder on macOS. macOS prompts the person for
  access (START-66).

Known limits of what a run gets (START-18, START-46):

- **Tools that do not connect.** Facade Framework gives the CLI its tools but does not check whether the CLI connects to
  them (START-46). If it never does, or the connection closes, the agent works without them and its card does not say
  so. The first turn can begin before the tools are ready.
- **A `facade` server of the person's own.** Facade Framework generally skips this check and gives no warning
  (START-18). It still checks the files it updates in the workspace, including `.grok/config.toml` and
  `.devin/mcp_config.local.json`. The CLI's own order decides, as its documentation or source describes it. Each CLI's
  [page](../drivers/README.md) gives that order.
- **Help and version options end the run.** If you start an agent with its CLI's help or version option, the CLI prints
  the requested information and exits. The output remains on the agent's screen after the run ends.

Known limits of shared project entries (START-39), found by reading the code or seen only in tests:

- **A shared file saved at the same moment.** If you save `.kiro/agents/facade.json` after Facade Framework checks it
  but before it writes the file, Facade Framework can overwrite your changes. The same risk applies to Devin's, Grok
  Build's and Kimi Code's project files.
- **Two Facade homes in one project.** If you run the same CLI (Devin, Grok Build, Kimi Code or Kiro) from two Facade
  homes in one project folder, the second home cannot provide Facade tools while the first home's entry is in place. A
  launch note explains why. Once that entry is removed, a new run from the second home can add its own. Each entry names
  its own home's `facade-mcp`, so the other home treats it as a different server (SEC-42).
- **Your own copy of a shared entry.** Facade Framework recognizes its entry by its contents. If you had written exactly
  the same entry, Facade Framework removes that one too when the last run ends.
- **Shared project entries can remain too long or disappear too soon.** For Devin, Grok Build, Kimi Code and Kiro,
  agents running the same CLI in the same project folder share entries in the project's files (START-39). In rare cases,
  shared entries remain in the project files after a run ends or fails to start. This can happen if startup is
  interrupted before the keeper replies or if a CLI exits immediately and the daemon then fails to save the agent's
  record. If the daemon lists no agent for that CLI in that folder when it restarts, it leaves those entries in place.
  The entries then remain until another run of the same CLI in the same folder ends. In other rare cases, an entry
  disappears while an agent still needs it. This can happen if the daemon cannot read the project folder or the agent's
  record at startup. It can also happen if two Facade homes start Kiro at the same time and this is the first Kiro run
  in that folder for each home. Read from the code, not seen in use.

Known limits of starts and resumes (START-4, START-42, START-44, SEC-4, LIFE-31, START-64):

- **A relay can be mistaken for a Guest if the keeper exits during startup.** If the keeper exits after starting a CLI
  but before the daemon lists the agent, the CLI can keep running. The keeper no longer appears in the process ancestry
  of the CLI's relay. If the relay first connects without a credential during that interval, the daemon may treat it as
  a Guest without waiting for the agent to be listed (START-4). Read from the code, not seen in use.
- **Restored text can be mistaken for a startup question.** When you run `facade resume -d` with YOLO on, Facade
  Framework looks for a startup question for about 30 seconds from the time the CLI process starts. It searches the
  entire screen for rows matching the question, the answer and the selected answer. It does not check that the rows
  belong to the same question (SEC-4). Matching text in the restored conversation can cause Facade Framework to press
  `Enter` by mistake, sometimes after pressing `Down`. It stops as soon as anyone types into the agent. This can happen
  with Claude Code, Codex and Kiro. To avoid it, resume the agent in the foreground. Read from the code, not seen in
  use.
- **Two questions during automatic startup (START-45, SEC-4).** While the original question and answer
  remain visible, a second permission request or a new prompt without a wait report can leave the
  card at Starting. After a second of stillness, Down or Enter intended for the first question can
  reach the second. Other wait reports show Waiting for you. Messages stay blocked in either case.
  A test CLI reproduced the keypress. The startup recordings did not show this sequence (FW-568).
- **A question at the end of the start window.** If a CLI reports a question just before its start window ends
  (START-44) and shows it only afterwards, the 29.5-second delivery window for the first prompt can begin while the
  question is open (START-42). If the person does not answer in time, the prompt expires. The same happens if the daemon
  is replaced while a question holds the first prompt: the new daemon gives it 29.5 seconds at once. Facade Framework
  does not type the prompt while the question is open. We found this by reading the code and have not seen it in use.
- **A CLI that never becomes ready, started without a prompt.** If the CLI is not ready in time (START-44), the creator
  is told only if its first prompt then fails (MSG-23). Without a prompt, the creator is told nothing until its next
  message to the agent fails. We found this by reading the code and have not seen it in use.
- **Background starts from the Shell.** If an agent started with `facade start -d` waits for a person or enters Error,
  nobody receives a notice. Check `facade list`.
- **An unlisted flag can cause `facade resume` to repeat a subcommand.** If a flag missing from the CLI's rule file
  immediately precedes a session subcommand, Facade Framework saves the subcommand as the flag's value. This affects
  `resume` in Codex and Muse Code and `fork` in Codex. A later `facade resume` passes the subcommand again. Codex treats
  the repeated word as a prompt. Muse Code exits. Version 0.1.1 did not repeat the subcommand. For both CLIs,
  check `launch.arguments.flags` for options that take no value.

### Startup change guide

- **Launch options.** Compare the CLI's rule and launch preparation under
  drivers (`framework/crates/drivers/src/`). Exercise both YOLO settings, update controls and
  the environment in launch and provider tests. Keep any settings guidance consistent with the options.
- **Shared project files.** Check run preparation under `framework/crates/kernel/src/runtime/runs/`
  and cleanup in the driver together. Stop one of two runs sharing a folder before stopping the other
  (START-39).
- **First prompt.** Check readiness in `framework/crates/kernel/src/runtime/agent/`. Try a question
  just before the startup deadline as well as a run that never becomes ready.
