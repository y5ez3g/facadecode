# Lifecycle

## Guide

This document covers an agent's life in Facade Framework, from its start to the removal of its record, and the life
of the two local services that hold the agents. It says how a number such as `a5`, a name, or an address such as
`a5@laptop` or `Pixel@laptop` finds one agent, and which agent wins when several share a name. It covers
`facade stop`, the scope stops, a CLI that exits by itself, the Ended state and its reasons, `facade rename`, how long
records and files are kept, what can be resumed and what a resume restores, agents started by agents, `--workdir`
and `--worktree`, and the keeper and the daemon: how they start, exit when idle, replace each other after a crash
and hand over to a newer build. Machine routes, wakes and installs are in `network.md`; message and notice delivery
in `messaging.md`; screens and Attach in `terminals.md`; service startup progress in `startup.md`.
The keeper holds every CLI's terminal and the daemon holds the records, so either one can end and come back
without ending the CLIs.

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Running: start (its number aN is committed first)
    Running --> Ended: the CLI exits (normal or crashed)
    Running --> Ended: facade stop (stopped)
    Running --> Ended: no service held its terminal (terminal closed)
    Ended --> Running: facade resume (same aN, a new run)
    Ended --> [*]: 30 days after its exit (expired)
    Running --> [*]: Facade Extension remove (stops it first)
    Ended --> [*]: Facade Extension remove
    note right of Running
        Starting, Working, Waiting for you,
        Just finished, Idle, Error or Unknown
    end note
```

### Rules

1. **LIFE-1** Each machine numbers its agents `a1`, `a2`, ... from a counter in its store. A number is saved
   before the CLI starts, a failed start still uses it up, and no number is ever given twice on that machine.
2. **LIFE-2** An agent's copyable address is `aN@<machine>`. `<machine>` is the machine's name when that name
   selects only it, else an ID spelling that does, the 8-digit ID first.
3. **LIFE-3** `aN` and `#aN` are numbers. Anything else, such as `human`, `@Pixel` or `a5x`, is a name. Digits
   alone (`5`) are refused. Text with `@` is split at its last `@`; when the part after it is a valid machine
   selector, the reference names that machine.
4. **LIFE-4** A number or name without a machine is looked up on this machine and on every machine that is awake
   and reachable. Sleeping machines are not woken. Ended agents count. When nothing matches, the error names the
   machines that were not searched and suggests `<input>@<machine>` or `facade resume`. A name also finds a run
   whose stop has been accepted (LIFE-12), as its number does, and counts it as ended, so `facade status` and
   `facade resume` find the agent right after `facade stop`.
5. **LIFE-5** `aN@machine` goes straight to that machine's `aN`, without a search.
6. **LIFE-6** `Name@machine` looks for agents named `Name` on that machine, waking it if needed but never
   installing, and also for agents whose name is literally `Name@machine`. When no known machine matches the
   part after `@`, the whole text is a literal name. Both searches find runs whose stops have been accepted, as
   ended ones.
7. **LIFE-7** Only agents in the caller's reach count, and only those the operation can use: an ended agent
   cannot be stopped, sent to or typed into; a Guest cannot be stopped or resumed. Exactly one match is the
   agent. Several matches are refused as ambiguous, with each candidate's address. With no usable match, the
   error gives the reason a match was rejected (ended before the others), else out of reach, else not found.
   Once a stop is accepted, sending, typing, pressing keys and Shell `attach` by address are refused as `ended`.
   The editor can watch and resize the real screen until the CLI exits. The exact address still reads the screen.
8. **LIFE-8** When a name matches a running agent and an ended one, the running one wins.
9. **LIFE-9** When no name is supplied at startup or on rename, the daemon chooses at random from `names` in
   `facade.json` or, by default, from 140 built-in names. It checks local reservations and the names of running agents
   here and in the lists already received from connected machines. It ignores case and surrounding spaces and reuses a
   name only when all are taken. It does not wait for other machines. A newly connected machine's list may not have
   arrived yet, so two agents can share a display name. Their addresses remain unique. Supplied names are trimmed and
   may repeat.
10. **LIFE-10** `facade stop <AGENT>...` returns once each distinct target has an admission result, in first-seen
    order. It prints `Stopping {agent}.` for accepted stops and `Stopped {agent}.` for exits confirmed by the
    final response. It then reports the failures and exits 1 if any target failed (SHELL-13, DAPI-21).
11. **LIFE-11** `facade stop --all`, `--local` and `--machine M` stop every running managed agent of the scope,
    newest first, on machines that are awake. A sleeping machine is not woken: it runs no agent. They skip
    connected Guests with a note. The command returns with the scope's complete admission result. Only a person
    can stop by scope. The options exclude each other and agent names.
12. **LIFE-12** Each holder accepts stops into its own memory queue and admits up to 32 stops in order, with a
    pool separate from starts and resumes (START-63). The same run shares one stop and holds a place in the pool
    from the start of the stop until the run exits or the holder settles the stop failure. After admission, the
    stop outlives its caller's wait. A replacement daemon forgets queued work the keeper never began.
    The keeper hangs up the CLI with SIGHUP on macOS and Linux or closes its pseudo console on Windows. Three
    seconds later it kills what remains. The final response uses the actual exit or reports a stop failure. It
    can report `unavailable` after 30 seconds waiting for exit while the keeper continues stopping the run.
    The editor's explicit Stop Agent command and removal wait for the final response. On window close, the
    editor waits within its host’s shutdown time for that batch’s admission result or final response
    ([WIN-21](../../extension/spec/window.md#rules)). The holder restores visibility and logs a stop
    failure for a run that still lives: the `agents` watch, which showed the run ended by the stop, shows it
    running again.
13. **LIFE-13** Only a running managed agent can be stopped. An ended one fails as `ended`, a Guest as
    `unsupported`. A repeated stop for an accepted exact run shares its outcome.
14. **LIFE-14** When a CLI ends for any reason, the daemon saves its exit once, retrying until the store takes it.
    The agent is then Ended, and its last screen can still be read.
15. **LIFE-15** An ended agent says how it ended: `stopped` when a stop ended it, `normal` for exit code 0,
    `crashed` for another code or a signal, and nothing when no code or signal is known. A stopped agent also says
    who asked for the stop: a person in the Shell, a person in the Facade Extension, or the agent that asked. That
    is kept with the agent's state and outlives the daemon; a stop whose caller is not known says only `stopped`.
16. **LIFE-16** When a CLI exits for any reason, the keeper terminates the remaining processes in the CLI's job on
    Windows or in its process group on macOS and Linux. On macOS and Linux, processes in separate groups keep
    running.
17. **LIFE-17** When no service held a CLI's terminal, as when both services ended, the next daemon lists that
    agent as Ended with the reason `terminal_closed`. It never signals the recorded process ID.
18. **LIFE-18** A foreground `facade start`, `resume` or `attach` whose agent ends returns the agent's exit code,
    or 128 plus the signal's number, or 1 when neither is known.
19. **LIFE-19** `facade rename <AGENT> <NAME>` renames a running or ended managed agent, or a Guest, within the
    caller's reach. The number, address, folder and session stay. The Shell refuses a blank name; the daemon gives
    a blank name a default (LIFE-9).
20. **LIFE-20** An ended agent's record, inbox, screen folder and run folders are kept until 30 days after its
    exit. The daemon removes expired ones when it starts and every hour. A person who later names the agent by
    its exact reference gets `not_found` with `record_removal: expired`.
21. **LIFE-21** A removal, from the Facade Extension, stops a running agent first, then deletes its record with
    its inbox, then its screen and run folders, and remembers the cause `removed`.
22. **LIFE-22** Records outlive the services: an idle exit, a crash or a takeover keeps every record, and the next
    daemon lists them again.
23. **LIFE-23** `facade resume` lists, newest first, the ended managed agents, and those whose stop has been
    accepted, that have a recorded session and a CLI rule this build has, on every reachable machine (the Shell wakes sleeping ones without installing), and the sessions the CLIs saved
    for the current folder on this machine that no agent's record holds, for CLIs whose program starts there.
    `--local` stays on this machine; `--machine M` lists M's managed agents. Only a person can list or resume.
24. **LIFE-24** A managed agent can be resumed when it has ended, was started by a CLI's name (not as a custom
    program), has a recorded session, its folder still exists, and no running agent uses that session. Grok
    Build (`grok`) must also have saved the session in its history. It does so only after the first prompt. The
    CLI's entry must still be in `facade.json` for that CLI, its version must be supported (START-68) and its
    program must be found; otherwise the resume says why, naming the file the login shell reads when the
    environment came from it. A resume right after `facade stop` first waits until that stop has ended the CLI. If
    a Claude Code, Copilot or Qoder agent exits before its conversation begins, the CLI has no saved session to
    reopen. `facade resume` starts a new session with a new ID for the same agent without resending the start
    prompt.
25. **LIFE-25** A resume keeps the agent's number, address, name, folder, creator, CLI arguments, model and
    effort. It continues the session that the agent's last run saved last, unless LIFE-24 calls for a new one. If
    that run is still being saved, the resume waits for it, for up to 30 seconds. A resume reads YOLO and the
    CLI's entry from `facade.json` as it is now, runs with the caller's environment, or with the agent's machine's
    login environment when the resume comes from another machine, replaces the old run's folders, and starts the
    new run with an empty screen.
26. **LIFE-26** A resume reference is an agent reference (LIFE-3), `<cli>:<session ID>`, a full session ID, or the
    8-character prefix the listing shows. A session that an agent's record holds names that agent. A reference
    that names an agent and a saved session, or several saved sessions, is refused as ambiguous.
27. **LIFE-27** Resuming a saved session that no agent holds starts a new agent, with a new number and a default
    name, in the session's folder, with the environment of LIFE-25, the CLI's entry from `facade.json` and no
    arguments of its own.
28. **LIFE-28** Overlapping resumes of one agent make one run. A resume of an agent on another machine runs there;
    that route may install or upgrade Facade Framework there, and a failed upgrade fails the resume
    (`network.md`).
29. **LIFE-29** An agent started by an agent records it as its creator and joins its creation tree. An agent
    started by a person or the Facade Extension heads a tree of its own. On the creator's machine, a model's start
    takes the creator's environment without what the creator's entry `env` set or removed (START-57), and its
    folder unless one is given. A model cannot pass CLI arguments.
30. **LIFE-30** A person reaches every agent, and so does a model whose run has YOLO on. A model whose run has
    YOLO off reaches only its creation tree. Each start and resume reads YOLO from `facade.json` and keeps it for
    that run.
31. **LIFE-31** A creator gets one notice when its child has waited 30 seconds for permission, an answer or a
    sign-in, one when the child has been in Error for 30 seconds, and one when the child ends, saying how and
    whether it can be resumed. A creator that stopped the child gets no end notice.
32. **LIFE-32** Children are independent: a creator that ends, is stopped or is removed leaves its children
    running.
33. **LIFE-33** `--workdir DIR` sets the CLI's folder. A relative `DIR` is taken from the Shell's current folder
    when the agent runs on this machine and is refused for another machine. Without it, a start on this machine
    uses the Shell's current folder, and a start on another machine uses that machine's login home. A model's start
    on its own machine uses the model's folder, and a relative folder is taken from it.
34. **LIFE-34** `--worktree BRANCH` makes a new branch at the folder's checkout HEAD and a Git worktree for it at
    `<main checkout>.worktrees/<BRANCH>` on the machine that runs the CLI, then starts the CLI there. The branch
    must be new and the path unused. Two creations in one repository take turns.
35. **LIFE-35** A start that fails after making its worktree keeps it and says which branch and path stay.
    Facade Framework never removes a worktree.
36. **LIFE-36** One keeper and one daemon serve a Facade home. Each holds its lock, and a second one that cannot
    take the lock exits without changing anything.
37. **LIFE-37** A command that finds no service starts the keeper, and the keeper starts the daemon. The services
    outlive the terminal that started them. On Windows, a command in a login without a desktop has the account's
    signed-in desktop session start them (NET-56).
38. **LIFE-38** The daemon answers clients only after it has recovered every readable agent and the pending
    messages.
39. **LIFE-39** The daemon exits after 30 consecutive seconds with no running agent, no listed Guest, no connected
    client, no open machine session and no other work in progress. A machine session counts as work at both ends
    from the moment it opens, even for a list or a name lookup. The session closes after 10 idle minutes
    (`network.md`). The daemon's 30-second idle timer starts only after the session closes. Before exiting, the
    daemon stops accepting clients, waits for its writers to finish and removes its socket.
40. **LIFE-40** The keeper exits when the daemon has ended and it holds no CLI, or when it is asked to end. Apart
    from a CLI whose start failed, it never ends a CLI the daemon did not ask it to stop.
41. **LIFE-41** When the daemon dies while the keeper holds CLIs, the keeper starts another after 0.5 seconds,
    doubling up to 30 seconds while daemons keep ending within a minute. It kills a daemon silent for 15 seconds.
    The CLIs keep running, and the new daemon takes every terminal back.
42. **LIFE-42** When the keeper dies, the daemon keeps every terminal and client, starts another keeper and hands it
    the terminals. Starts and stops wait up to 10 seconds for it.
43. **LIFE-43** A command from a newer build asks an older daemon to hand over if NET-36 permits the replacement.
    The daemon refuses an equal or older build, a development build that would replace a release, or a build
    without a shared API version. Otherwise, it installs the new build, finishes the calls under way, says
    `closing` and exits, and the keeper starts the new build. The CLIs keep running.
    With live CLIs, the Windows keeper starts a verified clean takeover as soon as the departing daemon
    exits. The macOS and Linux keepers use their restart backoff. [Keeper scheduling](../islands/keeper.md#when-the-daemon-changes)
44. **LIFE-44** If a hook command specifies `--home <path>`, the hook uses that Facade home regardless of
    `FACADE_HOME` (START-67). Otherwise, programs use `FACADE_HOME` if it is an absolute path and reject a relative
    path. If `FACADE_HOME` is unset or empty, an installed program uses its installation's Facade home and any other
    program uses `.facade` in the user's home folder. A command that reaches the same home through a symbolic link
    uses the daemon already running there.
45. **LIFE-45** Each service writes its own log in `framework/logs/` and drops lines older than 30 days. A person's
    client can read the last 200 lines of the daemon's log; a model cannot. All hooks in a Facade home share
    `framework/logs/hook.log`. If the file exceeds 64 KiB, the next hook to write to it starts a new log.
46. **LIFE-46** The daemon keeps messages for 30 days.
47. **LIFE-47** At recovery the daemon deletes the screen and run folders of agents that have no record.
48. **LIFE-48** For Grok Build, whose session is chosen at launch, Facade Framework picks a new session ID (a random
    version 4 UUID) for each start and passes it with `-s`; the run's session file holds it from the launch, so
    the agent's record has its session at once. Where the person's words name the session, as `--resume <id>` or
    `-s <id>`, Facade Framework passes no `-s` of its own and the session file holds that ID, in lowercase, while
    the words keep it as written. Where they choose a session without naming its ID, as `--continue`,
    `--fork-session`, a bare `--resume` or `--resume <title>`, or give `-s`, `--session-id` or one of those a value
    that is not a UUID, Grok Build's only form of ID, as another CLI's ID, Grok Build would open a session Facade
    Framework cannot know, and the start is refused before the CLI runs:
    `Grok Build does not report which session --continue opens, so Facade Framework would not be able to resume this
    agent later.` The tip follows on a new line with two leading spaces. `  Tip: Use '--resume <session ID>' to name
    the session, or run 'facade resume' to choose a saved session.` A resume passes `--resume <id>`.
    During the run, Grok Build's native `SessionStart` hook reports session changes, including `/new`.
    The launch ID stays until an attributed event replaces it in the existing run session file. The hook
    compares the nearest Grok process's PID and birth identity with the current active run; a nested CLI,
    missing identity or reused PID cannot replace that run's session. No session is inferred from the screen
    or recent files. After the CLI saves the new session, stop and resume uses that session.
    For Claude Code, Copilot and Qoder, Facade Framework generates a session ID when the launch arguments do not
    select a session. It passes the ID with `--session-id` and records it at launch, so the agent can resume a
    saved conversation without waiting for the initial hook report. The hook still reports later changes, such
    as those made with `/clear` or `/resume`. If the launch arguments select a session, for example with
    `--continue` or `--resume <id>`, Facade Framework adds no ID and uses the ID the hook reports.
49. **LIFE-49** Each attempt to start the services has a folder in `framework/startup/` that records its progress and
    outcome. After restoring the saved agent records, the daemon deletes old startup folders in the background. It keeps
    the folders for the attempt that started it, the current attempt and any attempt that began within the last 10
    minutes. A command may still be following a recent attempt.

### Commands

| Command | What it does | Machines it wakes | Who can |
| --- | --- | --- | --- |
| `facade stop <AGENT>...` | Accepts each named running managed agent's stop and reports the batch (LIFE-10) | A machine named in the reference; never installs | A person; a model with `stop_agent`, within its reach |
| `facade stop --all` | Stops every running managed agent here and on every awake machine; skips Guests | None | A person |
| `facade stop --local`, `--machine M` | The same, on this machine or on `M` | None | A person |
| `facade rename <AGENT> <NAME>` | Renames a managed agent, running or ended, or a Guest | A machine named in the reference | A person, the Facade Extension |
| `facade resume` | Lists ended agents and saved sessions (LIFE-23) | Every sleeping machine with a saved route; never installs | A person |
| `facade resume --local`, `--machine M` | `--local`: this machine's ended agents and saved sessions; `--machine M`: M's ended managed agents | `M` only | A person |
| `facade resume [-d] <REFERENCE>` | Resumes an agent or starts one from a saved session | The agent's machine; that route may install or upgrade | A person |
| `facade start --workdir D --worktree B` | Chooses the folder, or makes a worktree (LIFE-33, LIFE-34) | The target machine; a start may install or upgrade | A person; a model with `start_agent` (`folder`, `worktree`, `machine`) |

### How an agent ends

| Cause | `state_detail` | `facade status` shows | Creator notice |
| --- | --- | --- | --- |
| A person stops it in the Shell | `how: stopped`, `stopped_by: {kind: command_line}` | `Ended (stopped by Shell)` | One |
| A person stops or removes it in the Facade Extension, or the Extension stops it as its window closes ([WIN-21](../../extension/spec/window.md#rules)) | `how: stopped`, `stopped_by: {kind: vs_code}` | `Ended (stopped by VS Code)` | One |
| An agent stops it, with `stop_agent` or `facade stop` in its terminal | `how: stopped`, `stopped_by: {kind: agent, machine_id, agent_id}` | `Ended (stopped by a3@devbox)` | None when that agent is its creator, else one |
| A stop whose caller is not known: one a replaced daemon accepted, or one an earlier build saved | `how: stopped` | `Ended (stopped)` | One |
| The CLI exits with code 0 | `how: normal` | `Ended (code 0)` | One |
| The CLI exits with another code, or a signal ends it | `how: crashed` | `Ended (code N)` or `Ended (signal SIGNAME)` | One |
| No service held its terminal | no `how`; `exit.reason` is `terminal_closed` | `Ended` | One, when the next daemon notices |
| A CLI a replacement keeper adopted ends (macOS, Linux: no exit code) | no `how` | `Ended` | One |

### Resuming each CLI

For Grok Build, Claude Code, Copilot and Qoder, Facade Framework generates and records a session ID at launch unless the
launch arguments select a session (LIFE-48). Hooks, plugins and extensions report the sessions that other CLIs open. The
four CLIs that receive an ID at launch can also report later session changes. The resume arguments come from each rule
in `framework/crates/drivers/src/<cli>/<cli>.json`. A start may choose the session with the CLI's own words, such as
`claude --continue`, `codex resume <id>` or `kiro-cli chat --resume-id <id>`: the CLI reports the session it opened, and
a resume uses only the arguments below, since the saved words leave the choice out (START-64). Each rule's
`session.options` lists the options that select a session. The daemon also omits the start prompt from the saved
arguments so a resumed agent does not receive its first task again (START-64). It uses `session.prompt` if the rule
specifies one. If the rule omits `session.prompt`, the daemon omits all positional arguments. For example, it omits
`"Fix the bug"` from `facade start codex "Fix the bug"` and `resume <id>` from `facade start codex resume <id>`.

| CLI (rule) | Resume arguments | Saved history session required |
| --- | --- | --- |
| Claude Code (`claude`) | `--resume <id>` to resume a saved session, `--session-id <id>` when Facade Framework supplies a new ID | No |
| Codex (`codex`) | `resume <id>` | No |
| Antigravity (`agy`) | `--conversation <id>` | No |
| Muse Code (`muse`) | `resume <id>` | No |
| OpenCode (`opencode`) | `--session <id>` | No |
| Pi (`pi`) | `--session <id>` | No |
| Devin (`devin`) | `--resume <id>` | No |
| Grok Build (`grok`) | `--resume <id>`; a new run gets `-s <id>` | Yes: saved once a prompt was sent |
| Kiro (`kiro-cli`) | `--resume-id <id>` | No |
| Qoder (`qoder`) | `--resume <id>` to resume a saved session, `--session-id <id>` when Facade Framework supplies a new ID | No |
| Oh My Pi (`omp`) | `--session <id>` | No |
| Copilot (`copilot`) | `--resume=<id>` to resume a saved session, `--session-id=<id>` when Facade Framework supplies a new ID | Yes, to reopen the session. If it is missing from the history, the agent starts a new session. |

A custom program from `facade.json` has no rule: it cannot be resumed.

### When a service changes

| Event | Keeper | Daemon | Agents |
| --- | --- | --- | --- |
| A command finds no service | Started by the command; starts the daemon | Takes its lock, recovers, then serves | Records come back as they were |
| 30 idle seconds, after the last machine session closed | Exits once the daemon has ended, holding no CLI | Stops accepting clients, waits for writers to finish, removes its socket and exits | None are running |
| A machine session is open, on either end | Unchanged | Stays: the session is its work until it closes after 10 idle minutes | Unchanged |
| The daemon crashes or stops pinging for 15 s | Starts another daemon after 0.5 s, doubling to 30 s | The new one takes every terminal back | Keep running; input queued in the dead daemon is lost, never sent twice |
| The keeper dies | A new one is started by the daemon | Keeps every terminal; hands them to the new keeper | Keep running |
| Both services die | Gone | The next one lists each agent Ended (`terminal_closed`) | Their terminals closed; a CLI that ignores hangup may still run |
| A newer build's command arrives | Keeps its own build and starts the new daemon; holding no CLI, it exits and the command starts new services | Hands over and exits | Keep running |

### Where things live

Paths are inside the Facade home unless they say otherwise.

| Path | Holds | Written by | Kept |
| --- | --- | --- | --- |
| `facade.json` | Settings: `yolo`, `names`, CLI entries | The person; Facade Framework writes a template when it is missing (SET-2) | Until the person changes it |
| `framework/facade.db` (with `-wal`, `-shm`) | The store: machine identity, counters, agent records, messages, Guests, saved connections, removal causes | Daemon | Ended records 30 days after exit; messages 30 days; counters and removal causes always |
| `framework/daemon.lock`, `framework/keeper.lock` | Which process serves this home | Daemon, keeper | Always |
| `framework/logs/daemon.log`, `framework/logs/keeper.log` | Each service's log, its standard error | Daemon, keeper | Lines from the last 30 days; no size cap |
| `framework/logs/hook.log` | Hooks given a run of another Facade home (START-67) | Hooks | Starts again once it exceeds 64 KiB |
| `framework/screens/<aN>/` | The agent's screen log and state file | Daemon | Until its record goes |
| `framework/runs/<aN>/<random>/` | The last run's session file and launch notes, and its settings and tool files | Daemon | Settings and tool files until the run ends (START-56); the rest until a resume replaces it or the record goes |
| `framework/runs/<aN>/creator-stop` | A creator's stop the keeper accepted | Keeper | Retired with the run folders |
| `framework/bin/<build>/` and the launchers | Installed builds | Installer, takeover | The current, previous and running builds and those changed in the last 10 minutes |
| `framework/bin/.keeper/facade` | On macOS, the program every keeper starts from (START-66) | Keeper start | Always; given the selected build's program before a keeper starts |
| `framework/clean-end` | The departing daemon's note of a clean handover | Daemon | Until the next daemon reads it |
| `framework/plugin-claims/` | Ownership of Antigravity plugins placed by 0.0.1 | Daemon | Until their last run ends |
| `framework/project-entries/` | What Facade Framework wrote to project entry files, and what they held before (STORE-16) | Daemon | Until the last run using the file ends and the daemon cleans up the file |
| `framework/startup/` | Startup attempts, one folder per generation | Launchers, the keeper and the daemon | Until the next daemon startup at which the folder is no longer needed (LIFE-49) |
| `framework/ssh/` | Dedicated SSH keys | See `network.md` | See there |
| `extension/` | Facade Extension workspace state and Pins | Facade Extension | Not covered here |
| `/tmp/facade-framework-<uid>/` (macOS, Linux) | `daemon-<key>.sock`, `keeper-<key>.sock` | Daemon, keeper | Removed when the service exits |
| `/tmp/facade-framework-<uid>/ssh-<key>/` (macOS, Linux) | The control sockets of shared SSH connections (NET-58) | Daemon, OpenSSH | Removed on daemon exit if empty |

### Scenarios

- You run `facade stop worker` while `worker` runs as `a3@laptop` and an ended agent has the same name. Facade
  Framework stops `a3`, hangs it up and waits for its exit. You see `Stopped worker (a3@laptop).`
- You run `facade stop worker` while agents on `laptop` and `gpu` are both named `worker` and running. Nothing is
  stopped. You see an error naming `a3@laptop` and `a1@gpu`; you stop one of them by its address.
- You run `facade stop --all`. Facade Framework stops each running managed agent on this machine and on awake
  machines, newest first. A sleeping machine stays asleep. A Guest is skipped and named in a note.
- You type `/exit` in an agent's CLI. The keeper reports exit code 0. `facade status a3` shows `Ended (code 0)`, and
  the agent that started it gets a notice that it ended and can be resumed.
- You run `facade resume` in a project folder. You see the ended agents of every machine you can reach and the
  CLI sessions saved for this folder. `facade resume a3@laptop` brings back `a3` in its own folder, with its
  session and an empty screen.
- You run `facade resume -d 0f3c9a1b`, a saved Codex session from that list. Facade Framework starts a new agent
  from it. You see `Started Bolt (a7@laptop) in the background from a saved codex session.`
- You run `facade rename a3 reviewer`. You see `Renamed "worker" to "reviewer" (a3@laptop).` Messages keep
  reaching `a3`.
- An agent starts a helper with `start_agent`. The helper works in the agent's folder and joins its tree. When the
  helper waits 30 seconds for permission, the agent gets a notice; when the helper ends, another.
- You run `facade start -d --worktree fix/login codex` in a repository. Facade Framework makes branch `fix/login`
  at HEAD and its worktree in `<repository>.worktrees/fix/login`. You see `Worktree: <path>`.
- No agent runs, no client is connected and no machine session is open. After 30 seconds the daemon exits, then
  the keeper. Your next command starts both, and every record is listed again.
- You run `facade list` on a machine with no agents, and it reaches the awake `gpu`. Both daemons now stay while
  that session is open; 10 minutes after its last work it closes, and each daemon exits 30 seconds later if
  nothing else holds it.
- The daemon crashes while three agents run. The keeper starts another, which takes the three terminals back. An
  attached Shell reconnects; keys typed meanwhile are reported as not sent.
- You install a newer build and run a command. The running daemon hands over and the keeper starts the new one.
  You see that the new build took over 3 agents; the CLIs never stopped.
- 31 days after `a3` ended, it is gone from `facade resume`, and `facade status a3@laptop` finds no agent.

### Why it works this way

- Numbers are never reused, so a receipt, notice or Pin made for an agent stays bound to it, even after another
  agent takes its name.
- Names are labels and may repeat; the address is the identity.
- Scope stops and unqualified lookups leave sleeping machines asleep: a sleeping daemon runs no agent.
- The keeper holds the terminals in a process of its own, so a daemon crash or a newer build never ends a CLI.
- The daemon serves no client until recovery ends, so a client never sees part of the list.
- The idle exit is decided under the same lock that accepts work: work accepted before the decision cancels it,
  and none is accepted after.
- An open machine session keeps both daemons, so a reply over a connection only one machine can open still comes
  back during the session's 10 idle minutes.
- A takeover notes a clean end, so the next daemon goes on writing each screen's log, which holds every byte the
  one before read. No CLI is asked to redraw after a clean end or a crash (MSG-43).
- A resume is a new launch: it reads YOLO and the CLI's entry as they are now, and keeps the agent's own
  arguments, model and effort.
- Ended records use the messages' 30-day window (`KEPT_FOR`), so an agent's record and its inbox go at the same
  age.

### Not done

- No automatic restart of a CLI that exits or crashes; a person resumes it.
- No stop of a creator's children when the creator ends; no stop or resume of a Guest.
- No removal of worktrees, branches or CLI history sessions.
- No Shell command removes an agent's record; only the Facade Extension removes one, and expiry does after 30 days.
- No resume by a model: the MCP tools have none, and the daemon requires a person.
- No install or upgrade by a lookup, stop, rename or listing (`network.md`).
- No log size cap; logs are trimmed by age only.

Known limits of stopping a CLI's processes (LIFE-16):

- When a CLI exits, the keeper can interrupt a background update of the CLI if the updater still belongs to the CLI's
  process group or, on Windows, to the CLI's job.
- If a keeper from Facade Framework 0.1.1 or earlier still manages any CLIs during an upgrade, it stays in place
  until it has no CLIs left and exits (LIFE-40). In the meantime, it also manages newly started CLIs. If a CLI exits
  or crashes without a stop request, that keeper does not stop the processes the CLI started.
- On Windows, if a CLI's version check takes longer than 2 seconds at startup, Facade Framework stops only the
  command that checks the version. Processes started by that command can keep running.
- On macOS, if a CLI exits on its own just as the keeper tries to stop it, the keeper may log the warning
  `could not send SIGKILL: Operation not permitted (os error 1)`. The CLI and its processes have already ended.

Known limit after a failed startup (LIFE-49):

- A rare delay affects `facade list` when run directly from the 0.1.0 or 0.1.1 build folder. If 0.1.2 has taken over a
  Facade home and its daemon fails to start, the command usually waits 75 seconds before reporting the error. This
  extra delay does not affect the `facade` command on `PATH`, older versions of Facade Extension or relays that were
  already running before the upgrade.

Known limits during agent starts, resumes and upgrades (LIFE-24, LIFE-42, LIFE-43).
We found the first two cases by reading the code and have not seen either in use.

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

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| LIFE-1 | WHEN a start reserves an agent, THE daemon MUST commit the next number of its store counter before the run starts, MUST NOT lower the counter, and MUST NOT give a number twice on that machine, even when the start fails. | `framework/crates/daemon/src/records/agents.rs` `Records::next_id`; `framework/crates/daemon/src/records/store/mod.rs` `NumberTable::allocate_number` | `framework/tests/tests/recovery.rs` `a_start_interrupted_before_its_record_is_undone_and_its_number_never_reused`; `framework/tests/tests/agents.rs` `agent_numbers_continue_after_restart` | implemented |
| LIFE-2 | WHEN the daemon shows an agent's address, THE daemon MUST write `aN@<machine>`, with the machine's name when it selects only that machine among those it sees, else the first unique ID spelling (8 hex digits, full UUID, compact or uppercase UUID, `id:<hex>`). | `framework/crates/daemon/src/network/machines.rs` `Network::agent_address`, `machine_address_part`; `framework/crates/base/src/protocol/address/selector.rs` `display_machine_selector`, `display_machine_id` | `framework/crates/base/src/protocol/address/mod.rs` `a_machine_is_shown_by_its_name_or_the_first_id_that_only_it_has` | implemented |
| LIFE-3 | WHEN a reference is parsed, THE parser MUST read `aN` and `#aN` as numbers and other text as names, MUST refuse empty text and digits alone, and MUST split at the last `@`, qualifying the reference only when the rest is a valid machine selector; a number with an invalid machine part MUST be refused. | `framework/crates/base/src/protocol/address/selector.rs` `parse_agent_address`, `AgentKey::parse`, `parse_machine_selector` | `framework/crates/base/src/protocol/address/mod.rs` `printed_addresses_are_read_back`, `public_agent_and_message_numbers_accept_the_legacy_hash` | implemented |
| LIFE-4 | WHEN a bare name is looked up, THE daemon MUST find runs whose stop was accepted and count them as ended. | `framework/crates/daemon/src/network/directory.rs` `Network::addressed_agent`, `Network::reachable_lookup_records`, `name_unsearched`, `unanswered_lookup`; `framework/crates/daemon/src/network/lookup.rs` `LookupCandidate::matches`, `LookupCandidate::running` | `framework/tests/tests/cli.rs` `stop_confirms_each_explicit_target_once`; `framework/tests/tests/resume.rs` `dapi_13_life_4_23_24_shell_14_a_resume_right_after_a_stop_waits_for_it_and_resumes`, `life_4_24_a_hundred_agents_stopped_at_once_resume_right_away_by_name`; `framework/tests/tests/machines_versions.rs` `life_4_6_net_27_bare_agent_names_find_peers_over_a_saved_route` | implemented |
| LIFE-5 | WHEN a reference is `aN@machine`, THE daemon MUST select the machine among live machines and names seen before and MUST target that machine's `aN` without a search; several matching machines MUST be refused as ambiguous. | `framework/crates/daemon/src/network/directory.rs` `Network::addressed_agent`; `framework/crates/daemon/src/network/machines.rs` `Network::select_machine` | `framework/tests/tests/machines_agents.rs` `life_5_msg_44_two_machines_start_message_attach_and_stop_the_same_agent` | implemented |
| LIFE-6 | WHEN a name is qualified by a machine, THE daemon MUST find runs whose stop was accepted in both name searches and count them as ended. | `framework/crates/daemon/src/network/directory.rs` `Network::addressed_agent`, `Network::query_agents`; `framework/crates/daemon/src/network/lookup.rs` `LookupCandidate::matches`; `framework/crates/daemon/src/network/machines.rs` `Network::open_route` | `framework/tests/tests/machines_versions.rs` `life_4_6_net_27_bare_agent_names_find_peers_over_a_saved_route`, `dapi_15_life_6_net_29_ovr_7_operations_on_an_older_machine_s_agent_do_not_upgrade_it` | implemented |
| LIFE-7 | WHEN matches are chosen, THE daemon MUST drop agents outside the caller's reach and those the operation rejects, MUST return the single remaining agent, MUST refuse several as `ambiguous_reference` with every candidate address, and with none MUST report the first rejected match (an ended one before other reasons), else `refused`, else `not_found`. | `framework/crates/daemon/src/network/lookup.rs` `lookup_matches`, `OperationTarget::rejection` | `framework/tests/tests/machines_add.rs` `life_7_net_6_a_saved_destination_refuses_a_different_peer_and_keeps_exact_agent_refs`; `framework/tests/tests/yolo.rs` `an_agent_whose_run_has_yolo_off_reaches_only_its_creation_tree`; `framework/tests/tests/agents.rs` `stop_returns_process_exit` | implemented |
| LIFE-8 | WHEN a name matches usable agents and at least one is running, THE daemon MUST keep only the running ones. | `framework/crates/daemon/src/network/lookup.rs` `lookup_matches` | none | implemented |
| LIFE-9 | WHEN a start or rename supplies no name, THE daemon MUST choose at random from the configured `names` in `facade.json` or, by default, from the built-in pool. It MUST check local reservations and the names of running agents here and in the lists already received from connected machines, ignoring case and surrounding spaces. It MUST NOT query or wait for another machine and MAY reuse a name only when all are taken. WHEN a name is supplied, THE daemon MUST trim it and otherwise leave it unchanged. | `framework/crates/daemon/src/records/agents.rs` `Records::reserve_name`, `default_name`; `framework/crates/daemon/src/network/remote_agents.rs` `Network::running_names` | `framework/crates/daemon/src/network/remote_agents.rs` `life_9_a_default_name_avoids_those_of_agents_running_on_connected_machines`; `framework/crates/daemon/src/records/agents.rs` `a_name_is_one_no_agent_has_while_one_is_left`; `framework/tests/tests/agents.rs` `concurrent_starts_reserve_unused_default_names`, `blank_names_get_defaults_and_supplied_names_are_trimmed` | implemented |
| LIFE-10 | WHEN `facade stop` gets agent references, THE daemon MUST resolve each with the stop operation and admit each distinct run once in first-seen order; THE Shell MUST print accepted and confirmed-ended items before the failures and exit 1 if any failed. | `framework/crates/daemon/src/control/stop.rs` `stop`; `framework/crates/facade/src/commands.rs` `stop`, `report_stop` | `framework/tests/tests/cli.rs` `stop_confirms_each_explicit_target_once`, `stop_keeps_successful_receipts_when_other_targets_fail_and_scopes_skip_guests` | implemented |
| LIFE-11 | WHEN a person stops by scope (`--all`, `--local`, `--machine`), THE daemon MUST stop every running managed agent of the scope that answers a passive probe, newest start first, MUST NOT wake a machine, and MUST report connected Guests as skipped; THE Shell MUST refuse combined scopes or a scope with agents. | `framework/crates/daemon/src/control/stop.rs` `stop`; `framework/crates/daemon/src/network/directory.rs` `query_scoped_agents`; `framework/crates/facade/src/commands.rs` `report_stop` | `framework/tests/tests/cli.rs` `conflicting_list_resume_and_stop_scopes_are_usage_errors_without_starting_facade`, `stop_keeps_successful_receipts_when_other_targets_fail_and_scopes_skip_guests`; `framework/tests/tests/machines_sessions.rs` `dapi_13_life_11_net_7_28_reachable_list_and_stop_query_awake_peers_without_waking_sleeping_ones` | implemented |
| LIFE-12 | WHEN the holder accepts a stop, THE daemon MUST keep the work without the caller and run up to 32 stops concurrently; THE keeper MUST hang up the run and kill what remains after 3 seconds; IF the holder does not confirm exit within its 30-second stop wait, THEN it MUST settle failure and restore visibility to the running agent, on the `agents` watch too (DAPI-13). | `framework/crates/daemon/src/control/stop.rs` `accept_stop`, `dispatch_stops`; `framework/crates/daemon/src/records/agents.rs` `AgentHandle::finish_stop`; `framework/crates/kernel/src/runtime/mod.rs` `Agent::stop`; `framework/crates/keeper/src/cli.rs` `begin_stop` | `framework/crates/daemon/src/control/stop.rs` `life_12_at_most_thirty_two_stops_hold_a_place`, `start_46_a_keeper_refusal_releases_the_previous_tools_reading`; `framework/tests/tests/agents.rs` `stop_sends_sigkill_after_the_kill_delay`, `a_stop_ends_a_cli_that_holds_its_console_s_closing_up_and_its_children_at_3_seconds` | implemented |
| LIFE-13 | IF a stop names an ended agent or a Guest, THEN THE daemon MUST refuse it as `ended` or `unsupported` and signal nothing. | `framework/crates/daemon/src/network/lookup.rs` `OperationTarget::rejection`; `framework/crates/daemon/src/control/stop.rs` `accept_stop`, `stop` | `framework/tests/tests/agents.rs` `stop_returns_process_exit`; `framework/tests/tests/cli.rs` `stop_keeps_successful_receipts_when_other_targets_fail_and_scopes_skip_guests` | implemented |
| LIFE-14 | WHEN the keeper reports a run's exit, THE daemon MUST save the first exit once, retrying from 0.5 s doubling to 30 s while the store refuses and delaying its idle exit meanwhile, and MUST keep the agent's last screen readable. | `framework/crates/daemon/src/control/runs.rs` `Control::save_exit`; `framework/crates/kernel/src/runtime/mod.rs` `follow_run`; `framework/crates/keeper/src/keeper/mod.rs` `Keeper::cli_ended` | `framework/tests/tests/agents.rs` `immediate_exit_is_recorded_with_exit_code`; `framework/tests/tests/recovery.rs` `a_failed_exit_commit_retains_evidence_and_delays_idle_until_it_succeeds`; `framework/tests/tests/memory.rs` `an_ended_agent_s_screen_leaves_memory_and_comes_back_when_read_or_shown`; `framework/crates/daemon/src/control/runs.rs` `a_run_is_held_until_the_store_takes_its_exit`, `msg_25_life_31_an_exit_after_the_actor_stopped_by_itself_reaches_the_creator` | implemented |
| LIFE-15 | WHEN a run ends, THE daemon MUST set `how` to `stopped` if a stop ended it, else `normal` for code 0, else `crashed` for another code or a signal, and MUST omit it when neither is known; IF a stop ended it, THEN THE daemon MUST give the stop's caller as `stopped_by`, MUST keep it with the agent's state for the next daemon, and MUST omit it when the caller is not known. | `framework/crates/kernel/src/runtime/agent/state.rs` `StateTracker::ended`, `Kept`; `framework/crates/daemon/src/control/stop.rs` `stopper`, `Control::accept_stop`, `Control::execute_stop`; `framework/crates/daemon/src/access/calls.rs` `Access::stopped_by`; `framework/crates/base/src/model/agent.rs` `HowEnded`, `Stopper`; `framework/crates/facade/src/commands.rs` `state_words` | `framework/crates/kernel/src/runtime/agent/state.rs` `an_ended_run_says_how_and_a_resumed_one_starts_anew_keeping_what_was_said`; `framework/tests/tests/states.rs` `an_ended_agent_says_whether_it_ended_normally_was_stopped_or_crashed`, `life_15_a_stopped_agent_names_who_stopped_it_after_the_daemon_restarts`; `framework/crates/facade/src/commands.rs` `inspect_describes_custom_programs_guests_and_ended_agents` | implemented |
| LIFE-16 | WHEN a CLI exits for any reason, THE keeper MUST terminate the remaining processes in the CLI's job on Windows or in its verified process group on macOS and Linux. On macOS and Linux, for a CLI it forked, the keeper MUST verify the group through the unreaped leader. For a CLI it took over, it MUST verify the group through a previously recorded member that still belongs to it. | `framework/crates/keeper/src/keeper/mod.rs` `Keeper::cli_ended`; `framework/crates/keeper/src/cli.rs` `Cli::kill_group`; `framework/crates/keeper/src/windows/cli.rs` `Cli::kill_job` | `framework/tests/tests/agents.rs` `life_16_a_cli_that_ends_by_itself_ends_the_processes_it_started`; `framework/tests/tests/keeper.rs` `life_16_a_replacement_keeper_ends_the_processes_a_cli_leaves` | implemented |
| LIFE-17 | IF a recovered record has no exit and the keeper holds no run for it, THEN THE daemon MUST save an exit with reason `terminal_closed` at the time it notices and MUST NOT signal the recorded process ID. | `framework/crates/kernel/src/runtime/recovery.rs` `Runtime::recover_agent`; `framework/crates/daemon/src/control/runs.rs` `Control::save_exit` | `framework/tests/tests/recovery.rs` `when_both_services_end_agents_are_ended_because_their_terminals_closed_and_nothing_is_signalled` | implemented |
| LIFE-18 | WHEN the agent of a foreground start, resume or attach ends, THE Shell MUST exit with its code, else 128 plus its signal's number, else 1. | `framework/crates/facade/src/attach/mod.rs` `exit_code` | `framework/tests/tests/attach.rs` `life_18_term_3_foreground_attach_returns_the_selected_process_exit_status` | implemented |
| LIFE-19 | WHEN an agent is renamed, THE daemon MUST trim the name, give a blank one a default, save it in the record (the Guest table for a Guest) and keep the number, address, folder and session; THE Shell MUST refuse an all-space name. | `framework/crates/daemon/src/control/mod.rs` `Control::rename`; `framework/crates/daemon/src/records/store/mod.rs` `Store::rename`; `framework/crates/facade/src/commands.rs` `rename`; `framework/crates/facade/src/arguments.rs` `validate` | `framework/tests/tests/messages.rs` `life_19_rename_trims_a_name_and_gives_a_blank_one_a_default`; `framework/tests/tests/configuration.rs` `a_blank_rename_and_a_guest_are_named_from_names`; `framework/tests/tests/watches.rs` `agents_watch_keeps_the_name_given_to_a_guest_while_it_joins` | implemented |
| LIFE-20 | WHEN the daemon starts, after recovery, and every hour, THE daemon MUST remove each agent whose exit is older than 30 days with its inbox, screen and run folders, and MUST remember the cause `expired` for a person's later `not_found`. | `framework/crates/daemon/src/control/stop.rs` `Control::expire_agents`, `Control::remove_stopped`; `framework/crates/daemon/src/lib.rs` `sweep_every_hour`; `framework/crates/daemon/src/records/time_limits.rs` `kept_since`, `KEPT_FOR`; `framework/crates/daemon/src/network/directory.rs` `Network::local_target` | `extension/vscode/src/test/integration/frameworkMultiWindow.ts` `missingSessionUnpin` | implemented |
| LIFE-21 | WHEN an agent is removed, THE daemon MUST stop a running one first, MUST delete the record and inbox in one transaction before the roster change, then the screen and run folders, and MUST remember the cause `removed`. | `framework/crates/daemon/src/control/stop.rs` `Control::remove`, `Control::remove_stopped`; `framework/crates/daemon/src/records/store/mod.rs` `Store::delete` | `framework/tests/tests/agents.rs` `remove_ends_a_running_agent_first_and_removes_an_ended_one`; `framework/tests/tests/recovery.rs` `a_removal_interrupted_after_its_record_is_deleted_is_finished_by_the_next_daemon`; `framework/crates/daemon/src/control/stop.rs` `an_agent_whose_record_is_not_deleted_stays_listed_with_its_screen` | implemented |
| LIFE-22 | WHILE the services are stopped, crashed or handing over, THE store MUST keep every record, and THE next daemon MUST list each readable one. | `framework/crates/daemon/src/control/runs.rs` `Control::recover` | `framework/tests/tests/lifecycle.rs` `the_services_exit_when_idle_and_the_records_survive` | implemented |
| LIFE-23 | WHEN a person lists resumable items, THE daemon MUST list ended managed agents, and those whose stop was accepted, with a recorded session and a CLI rule its build has on each machine of the scope and this machine's saved sessions for the folder that no record holds and whose CLI's program starts there, newest first; WHEN the Shell lists a reachable scope, THE daemon MUST wake sleeping machines without installing and MUST name a machine that does not answer within 10 seconds. | `framework/crates/daemon/src/control/resume.rs` `Control::resume_candidates`, `Control::local_resume_candidates`, `Control::saved_candidates`; `framework/crates/daemon/src/network/directory.rs` `Query::wakes`; `framework/crates/facade/src/commands.rs` `resume_list`, `resume_list_text` | `framework/tests/tests/resume.rs` `dapi_22_life_23_25_shell_14_start_48_53_resume_lists_a_stopped_agent_and_reuses_its_launch_choices`, `life_23_resume_does_not_list_an_agent_whose_cli_rule_this_build_lacks`, `dapi_13_life_4_23_24_shell_14_a_resume_right_after_a_stop_waits_for_it_and_resumes`; `framework/tests/tests/machines_sessions.rs` `dapi_16_life_23_net_26_resume_lists_other_machines_when_one_session_stops_answering` | implemented |
| LIFE-24 | WHEN an agent to resume has a stop that was accepted, THE daemon MUST first wait until that stop settles. IF an agent to resume is running, a Guest, a custom program, has no recorded session, has lost its folder, or its session is in use by a running agent, or its CLI's entry is gone from `facade.json`, refused by it or set to another CLI, or the CLI's version is not supported (START-68), or the entry's program is not found, THEN THE daemon MUST refuse the resume with that reason, naming the file the login shell reads when the environment came from it. IF Grok Build has not saved the session in its history, THEN THE daemon MUST refuse the resume (START-51). WHERE the rule specifies `session.new` and the CLI's driver either does not require a saved session or allows a new session in its place (Claude Code, Copilot and Qoder), IF the daemon determines that the CLI has not saved the recorded or reported session, THEN THE daemon MUST resume the agent in a new session with a new ID and MUST NOT resend the start prompt (LIFE-48, START-64). | `framework/crates/daemon/src/control/start.rs` `Control::claim_session`; `framework/crates/daemon/src/control/resume.rs` `Control::resume_agent`; `framework/crates/daemon/src/records/agents.rs` `AgentHandle::pending_stop`; `framework/crates/daemon/src/network/lookup.rs` `OperationTarget::rejection`; `framework/crates/daemon/src/control/launch/mod.rs` `resume_entry`; `framework/crates/kernel/src/runtime/runs/preparation/program.rs` `ProgramRequest::resolve`; `framework/crates/kernel/src/runtime/runs/preparation/session.rs` `to_resume`; `framework/crates/kernel/src/interface/session.rs` `Session::session_to_resume` | `framework/tests/tests/resume.rs` `life_24_start_24_50_resume_refuses_a_running_agent_one_without_a_rule_and_one_without_a_session`, `life_24_a_resume_without_its_folder_says_so_and_changes_nothing`, `dapi_13_life_4_23_24_shell_14_a_resume_right_after_a_stop_waits_for_it_and_resumes`, `life_4_24_a_hundred_agents_stopped_at_once_resume_right_away_by_name`; `framework/tests/tests/machines_agents.rs` `dapi_22_life_24_27_28_net_52_start_59_a_resume_from_another_machine_says_its_cli_is_missing_from_the_login_shell_s_path`; `framework/tests/tests/providers.rs` `grok_cannot_resume_a_session_without_a_prompt`; `framework/tests/tests/own_session.rs` `life_24_a_resume_of_a_conversation_that_never_began_starts_a_new_session`, `start_68_life_24_a_resume_refuses_a_cli_that_became_too_old` | implemented |
| LIFE-25 | WHEN an ended agent is resumed, THE daemon MUST wait for up to 30 seconds until its last run is saved, MUST continue the session that run saved last unless LIFE-24 requires a new one, MUST keep its number, name, folder, creator and saved launch options, MUST read YOLO and the entry from `facade.json` again, MUST use the caller's environment or, for a resume from another machine or without one, this machine's login environment, MUST replace the earlier run folders, and MUST start the run with an empty screen. | `framework/crates/daemon/src/control/resume.rs` `Control::resume_agent`, `resume_environment`; `framework/crates/daemon/src/control/launch/mod.rs` `resume_entry`; `framework/crates/kernel/src/runtime/mod.rs` `Agent::wait_drained`, `DrainedRun::resume`, `Runtime::launch`; `framework/crates/kernel/src/runtime/runs/mod.rs` `Runs::write_files` | `framework/tests/tests/resume.rs` `life_25_start_50_a_resumed_agent_keeps_its_id_name_and_session_and_starts_with_an_empty_screen`, `life_25_a_resume_continues_the_session_that_the_ended_run_saves_last`, `dapi_22_life_23_25_shell_14_start_48_53_resume_lists_a_stopped_agent_and_reuses_its_launch_choices`; `framework/tests/tests/yolo.rs` `a_resume_reads_yolo_from_the_settings_file_as_a_start_does`; `framework/crates/daemon/src/control/resume.rs` `a_resume_without_an_environment_of_its_own_reads_the_login_shell` | implemented |
| LIFE-26 | WHEN a resume reference is a session ID, `<cli>:<id>` or an 8-character prefix, THE daemon MUST resume the agent whose record holds it, else the saved session in the folder, and MUST refuse a reference that names an agent and a saved session, or several saved sessions, as ambiguous. | `framework/crates/daemon/src/control/resume.rs` `Control::resume_request`, `session_selector`, `saved_session_selector`, `matching_sessions` | `framework/tests/tests/resume.rs` `life_26_start_49_a_saved_row_s_reference_resumes_its_session_where_managed_sessions_share_its_prefix`, `life_26_start_49_an_ended_agent_s_session_id_resumes_that_agent` | implemented |
| LIFE-27 | WHEN a saved session no record holds is resumed, THE daemon MUST start a new agent with a new number and a default name in the session's folder, with the environment of LIFE-25, the CLI entry's launch choices and no arguments, model or effort of the request's own. | `framework/crates/daemon/src/control/resume.rs` `Control::resume_request`, `resume_environment`; `framework/crates/daemon/src/control/start.rs` `Control::start_once`; `framework/crates/facade/src/commands.rs` `resume` | `framework/tests/tests/resume.rs` `life_27_start_52_resuming_a_saved_session_after_removal_creates_a_new_agent`; `framework/tests/tests/own_session.rs` `start_68_life_27_a_saved_session_is_refused_a_cli_that_is_too_old`; `framework/tests/tests/machines_agents.rs` `dapi_22_life_24_27_28_net_52_start_59_a_resume_from_another_machine_says_its_cli_is_missing_from_the_login_shell_s_path` | implemented |
| LIFE-28 | WHEN resumes of one agent overlap, THE daemon MUST install one run and answer the others with it; WHEN the agent lives on another machine, THE daemon MUST forward the resume there over the route that may install or upgrade Facade Framework there, and IF a needed upgrade fails, THEN the resume MUST fail with the install's error. | `framework/crates/daemon/src/control/resume.rs` `Control::resume_agent`, `Control::forward_resume`; `framework/crates/daemon/src/network/machines.rs` `Network::open_route` | `framework/tests/tests/resume.rs` `life_28_two_editor_connections_resume_one_stopped_process`, `life_28_a_resume_waits_for_the_ended_run_s_exit_to_be_saved_before_saving_its_own_run`; `framework/tests/tests/machines_agents.rs` `dapi_22_life_24_27_28_net_52_start_59_a_resume_from_another_machine_says_its_cli_is_missing_from_the_login_shell_s_path` | implemented |
| LIFE-29 | WHEN an agent starts an agent, THE daemon MUST record the caller as creator and the caller's root as root, and a local child MUST take the creator's environment, less what the creator's entry `env` set or removed (START-57), and, without a folder, its folder; THE daemon MUST refuse CLI arguments from a model; other starts MUST head their own tree. | `framework/crates/daemon/src/control/start.rs` `Control::start_in`, `Control::start`; `framework/crates/daemon/src/access/mcp/verified_tools.rs` `start` | `framework/tests/tests/yolo.rs` `a_child_joins_its_creator_s_tree_and_the_person_s_start_heads_its_own`; `framework/tests/tests/configuration.rs` `an_agent_starts_agents_with_its_own_environment` | implemented |
| LIFE-30 | WHILE a model's run has YOLO off, THE daemon MUST limit its reach to its creation tree; a person and a YOLO-on run MUST reach every agent; each start and resume MUST read YOLO from `facade.json` and keep it for the run. | `framework/crates/daemon/src/network/lookup.rs` `Reach`, `Reach::from`; `framework/crates/daemon/src/control/start.rs` `Control::start_in`; `framework/crates/daemon/src/control/resume.rs` `Control::resume_agent` | `framework/tests/tests/yolo.rs` `an_agent_whose_run_has_yolo_off_reaches_only_its_creation_tree`, `each_launch_reads_yolo_from_the_settings_file_and_keeps_it_for_its_run` | implemented |
| LIFE-31 | WHEN a child has waited 30 seconds for permission, an answer or a sign-in, or has been in Error 30 seconds, or has ended, THE daemon MUST send its creator one notice; IF the creator stopped it, THEN THE daemon MUST NOT send an end notice; the end notice MUST be committed with the exit. | `framework/crates/daemon/src/bus/notices.rs` `Bus::report_incident`, `Bus::tell_creator`, `Bus::creator_end_notice`; `framework/crates/daemon/src/control/runs.rs` `Control::save_exit`; `framework/crates/daemon/src/records/store/mod.rs` `Store::record_exit` | `framework/tests/tests/notices.rs` `a_startup_permission_wait_and_prompt_failure_share_the_reserved_notice`, `a_continuous_error_reports_again_only_after_recovery_and_30_more_seconds`, `a_creator_stop_is_silent_and_another_agents_stop_reports_the_end_once`, `an_end_notice_is_not_sent_until_its_exit_is_saved`; `framework/crates/daemon/src/control/runs.rs` `a_run_is_held_until_the_store_takes_its_exit`, `msg_25_life_31_an_exit_after_the_actor_stopped_by_itself_reaches_the_creator` | implemented |
| LIFE-32 | WHEN a creator ends, is stopped or is removed, THE daemon MUST NOT stop its children. | `framework/crates/daemon/src/control/stop.rs` `Control::execute_stop`, `Control::remove` | none | implemented |
| LIFE-33 | WHEN a start names a relative folder, THE Shell MUST resolve it from its current folder for this machine, THE daemon MUST refuse it for another machine and MUST join it to a model caller's folder; WHEN no folder is given, a local Shell start MUST use the current folder and a start elsewhere the target's login home. | `framework/crates/facade/src/commands.rs` `start_folder`; `framework/crates/daemon/src/control/launch/mod.rs` `start_folder`, `Control::launch_context`; `framework/crates/daemon/src/control/start.rs` `Control::start` | `framework/tests/tests/cli.rs` `start_workdir_uses_the_invoking_shell_for_local_paths`; `framework/tests/tests/machines_agents.rs` `life_33_start_folder_uses_the_remote_login_folder_and_requires_absolute_paths`; `framework/tests/tests/mcp.rs` `mcp_3_11_12_17_each_tool_responds_as_its_golden_file_records`, `sec_28_each_tool_responds_through_a_relay_connection_as_its_golden_file_records`; `framework/crates/daemon/src/control/launch/mod.rs` `a_relative_start_folder_joins_the_callers_folder_or_is_refused` | implemented |
| LIFE-34 | WHEN a start asks for a worktree, THE running machine MUST check the CLI's entry and the folder first, MUST refuse an existing branch or a used path, MUST create the branch at the checkout's HEAD in `<main checkout>.worktrees/<branch>` one creation at a time per repository, and MUST start the CLI there. | `framework/crates/daemon/src/control/locations/worktrees.rs` `create_worktree`, `preflight`, `Repository::check_available`; `framework/crates/daemon/src/control/start.rs` `Control::start_once`, `Control::check_local_start` | `framework/tests/tests/windows.rs` `two_creations_of_one_branch_never_claim_the_other_s_branch`; `framework/tests/tests/machines_agents.rs` `life_34_a_remote_start_opens_a_worktree_at_the_remote_head`; `framework/tests/tests/configuration.rs` `a_start_its_settings_refuse_makes_no_worktree`; `framework/tests/tests/reliability.rs` `a_repeated_start_with_a_worktree_makes_no_second_worktree` | implemented |
| LIFE-35 | IF a start fails after creating its worktree, THEN THE daemon MUST keep the worktree and MUST name the branch and path in the error (`kept`); THE daemon MUST NOT delete a worktree. | `framework/crates/daemon/src/control/start.rs` `Control::start_once` | none | implemented |
| LIFE-36 | WHEN a keeper or daemon starts, IT MUST take its lock in `framework/` before changing anything, and IF the lock is held, THEN it MUST exit without change. | `framework/crates/base/src/bootstrap/service/mod.rs` `lock_home`; `framework/crates/daemon/src/lib.rs` `start_and_serve`; `framework/crates/keeper/src/lib.rs` `serve` | `framework/tests/tests/keeper.rs` `a_second_daemon_loses_the_home_lock_and_changes_nothing`; `framework/tests/tests/lifecycle.rs` `commands_starting_facade_together_start_one_keeper_and_one_daemon` | implemented |
| LIFE-37 | WHEN a command finds no daemon and no keeper, THE Shell MUST start the keeper, or on Windows from session 0 have the account's desktop session start it as NET-56 says, and THE keeper MUST start the daemon unless one holds the daemon lock; the services MUST outlive the starting terminal. | `framework/crates/facade/src/daemon_client.rs` `connect_or_start`, `StartedKeeper::start`; `framework/crates/base/src/bootstrap/start/mod.rs` `start_keeper`; `framework/crates/keeper/src/keeper/mod.rs` `Keeper::run` | `framework/tests/tests/lifecycle.rs` `a_daemon_outlives_the_terminal_that_launched_it`, `commands_starting_facade_together_start_one_keeper_and_one_daemon` | implemented |
| LIFE-38 | WHEN the daemon starts, IT MUST take its lock, read the clean-end note, connect to the keeper, open the store, recover agents and pending messages, and expire old records before it accepts clients. | `framework/crates/daemon/src/lib.rs` `start_and_serve`; `framework/crates/daemon/src/control/runs.rs` `Control::recover`; `framework/crates/daemon/src/bus/mod.rs` `Bus::take_up_messages` | `framework/tests/tests/recovery.rs` `a_hundred_agents_are_recovered_without_a_stall_kill_and_listed_all_at_once`, `a_killed_daemon_is_replaced_and_takes_back_every_agent` | implemented |
| LIFE-39 | WHEN 30 consecutive seconds pass with no running agent, no listed Guest, no connected client, no open machine session and no other work in progress (call, start, stop, send, handover, exit commit, keeper start or screen write), THE daemon MUST stop accepting clients, wait for its writers to finish, remove its socket and exit. THE daemons at both ends of a machine session MUST count it as work (`Work::MachineSession`) from activation until it closes. | `framework/crates/daemon/src/records/lifecycle/mod.rs` `Lifecycle::exit_when_idle`, `Lifecycle::is_busy`, `Lifecycle::finish_and_exit`; `framework/crates/daemon/src/lib.rs` `start_and_serve`; `framework/crates/daemon/src/control/mod.rs` `holds_agents`; `framework/crates/daemon/src/network/session.rs` `Peer::open`, `Peer::close` | `framework/tests/tests/lifecycle.rs` `the_services_exit_when_idle_and_the_records_survive`; `framework/crates/daemon/src/records/lifecycle/mod.rs` `no_work_is_accepted_once_the_daemon_decided_to_exit`, `an_ended_runs_relay_can_close_during_the_idle_interval`; `framework/crates/daemon/src/network/session.rs` `an_open_session_is_its_daemons_work_until_its_idle_close`; `framework/tests/tests/machines_sessions.rs` `life_39_net_19_20_23_51_an_idle_on_demand_session_and_idle_daemons_end_on_time` | implemented |
| LIFE-40 | WHEN the daemon has ended and the keeper holds no CLI, THE keeper MUST exit; WHEN it gets SIGTERM or SIGINT, it MUST kill only groups already being stopped and exit; apart from a CLI whose start failed, it MUST NOT end a CLI the daemon did not ask it to stop. | `framework/crates/keeper/src/keeper/mod.rs` `Keeper::daemon_gone`, `Keeper::on_deadlines`, `Keeper::shut_down` | `framework/tests/tests/keeper.rs` `a_keeper_and_daemon_asked_to_end_take_their_sockets_with_them`; `framework/tests/tests/lifecycle.rs` `the_services_exit_when_idle_and_the_records_survive` | implemented |
| LIFE-41 | WHEN the daemon crashes or sends no ping for 15 seconds while the keeper holds CLIs, THE keeper MUST end it if needed and start another after a delay of 0.5 s that doubles up to 30 s and starts over after a daemon that ran 60 s. | `framework/crates/keeper/src/supervisor.rs` `Supervisor::ended`, `Supervisor::due`, `Supervisor::kill`, `PING_TIMEOUT`, `MIN_RESTART_DELAY`, `MAX_RESTART_DELAY`, `RESTART_DELAY_RESET` | `framework/tests/tests/recovery.rs` `a_killed_daemon_is_replaced_and_takes_back_every_agent`, `a_daemon_that_stops_answering_is_replaced` | implemented |
| LIFE-42 | WHEN the keeper connection closes while runs need a keeper, THE daemon MUST keep every terminal, start a keeper through the launcher, or on macOS from the file START-66 names, and hand it each terminal before it is ready; starts and stops MUST wait up to 10 seconds for a ready keeper. | `framework/crates/kernel/src/runtime/runs/keeper_link/mod.rs` `KeeperLink::run`, `KeeperLink::reconnect`, `KeeperLink::connect_or_start`, `READY_WAIT`, `framework/crates/base/src/bootstrap/start/mod.rs` `keeper_program()` | `framework/tests/tests/keeper.rs` `a_dead_keeper_is_replaced_and_the_daemon_keeps_every_terminal` | implemented |
| LIFE-43 | WHEN the daemon receives a handover request, THE daemon MUST refuse it if the proposed build is no newer than its own, would replace a release with a development build, shares no daemon API version with it, or fails to support the keeper's negotiated API version while CLIs are running. Otherwise, it MUST stage the build, allow up to 3 s for calls to finish, record a clean exit, send `closing` and exit. The keeper MUST keep the CLIs running. | `framework/crates/facade/src/daemon_client.rs` `connect_with_takeover`, `ask_to_take_over`; `framework/crates/daemon/src/records/lifecycle/takeover.rs` `Lifecycle::take_over`, `Lifecycle::prepare_takeover`, `Lifecycle::hand_over`; `framework/crates/base/src/platform/build.rs` `takes_over`, `needs_own_home` | `framework/tests/tests/takeover.rs` `life_43_net_37_a_newer_build_s_command_takes_over_while_agents_run`, `life_43_net_36_the_daemon_refuses_a_takeover_by_an_equal_or_older_build`, `life_43_net_36_37_a_development_build_does_not_replace_a_release`, `life_43_net_39_a_start_a_stop_and_a_type_under_way_finish_before_the_takeover_ends` | implemented |
| LIFE-44 | WHEN a program locates the Facade home, IT MUST use an absolute `FACADE_HOME`, refuse a relative one, treat an empty one as unset, and otherwise use its installation's home or, if it is not installed, `.facade` in `HOME` or `USERPROFILE`. WHERE a hook command specifies `--home <path>`, THE hook MUST use that path instead (START-67). WHERE a running daemon uses another path to the same Facade home, THE Shell MUST connect to that daemon. | `framework/crates/base/src/platform/paths/mod.rs` `facade_home`, `home_from`, `framework_folder`; `framework/crates/base/src/bootstrap/service/mod.rs` `alternate_daemon_socket` | `framework/tests/tests/configuration.rs` `facade_home_selects_only_its_own_settings_and_agents`, `life_44_a_command_reaches_a_home_s_daemon_under_another_spelling` | implemented |
| LIFE-45 | THE daemon and keeper MUST each prune their own log in `framework/logs/` to the last 30 days (the daemon at start and hourly, the keeper on its first turn and hourly), and THE daemon MUST give a person's client at most 200 lines with the home written `~` and refuse a model. WHEN a hook writes to `framework/logs/hook.log` and the file exceeds 64 KiB, THE hook MUST start a new log. | `framework/crates/daemon/src/records/lifecycle/log_file.rs` `prune`, `last_lines`; `framework/crates/keeper/src/log.rs` `prune_log_if_due`; `framework/crates/base/src/platform/log.rs` `prune`, `append` | `framework/crates/base/src/platform/log.rs` `old_lines_go_with_the_lines_that_follow_them`, `life_45_a_shared_log_grows_to_its_limit_and_starts_again`; `framework/tests/tests/protocol.rs` `the_person_s_client_reads_the_daemon_s_log_and_an_agent_s_tool_is_refused` | implemented |
| LIFE-46 | WHEN the daemon starts and every hour thereafter, THE daemon MUST delete messages older than 30 days. | `framework/crates/daemon/src/lib.rs` `sweep`, `sweep_every_hour`; `framework/crates/daemon/src/records/time_limits.rs` `KEPT_FOR` | `framework/tests/tests/messages_restart.rs` `life_46_store_12_messages_older_than_30_days_go_as_a_daemon_starts` | implemented |
| LIFE-47 | WHEN the daemon recovers, IT MUST delete screen and run folders whose agent has no record, and MUST keep those of unreadable records. | `framework/crates/kernel/src/runtime/recovery.rs` `Recovery::recover`; `framework/crates/kernel/src/runtime/agent/screen/disk.rs` `Screens::delete_without_records`; `framework/crates/kernel/src/runtime/runs/mod.rs` `Runs::delete_folders_without_records` | none | implemented |
| LIFE-48 | WHEN a CLI whose driver assigns a session ID at launch (Grok Build) starts, THE daemon MUST generate a random version 4 UUID, pass it using the rule's `session.new` arguments (`-s <id>`) and write it to the run's session file at launch. IF the person supplies a session ID through an option listed in `session.options`, THEN THE daemon MUST instead write that ID in canonical form to the file and MUST NOT add `session.new` arguments. IF the launch arguments include an option listed in the driver's `OPENS_SESSION` without a valid session ID, THEN THE daemon MUST refuse the start before the CLI runs and name the option as written. IF the CLI has not saved the session to resume, THEN THE daemon MUST refuse the resume (LIFE-24). WHEN the agent resumes, THE daemon MUST pass the rule's `session.resume` arguments (`--resume <id>`). A native `SessionStart` event MUST update the existing session file only if the nearest Grok process matches the active run by both PID and birth identity. IF the Grok process is nested or the process identity is missing or has been reused, THEN THE daemon MUST keep the last ID attributed to the run or, if no event has updated it, the ID recorded at launch. WHERE the rule specifies `session.new` and the CLI reports its session only through a hook (Claude Code, Copilot and Qoder), WHEN the launch arguments include none of the options listed in `session.options`, THE daemon MUST generate a random version 4 UUID, pass it to the CLI using `session.new` and record it in the run's session file at launch. If the launch arguments select a session, it MUST NOT add a session ID. In either case, it MUST update the file when the hook reports a new session ID. | `framework/crates/kernel/src/interface/launch.rs` `compose`, `LaunchPlan::pick_session`; `framework/crates/drivers/src/grok/launch.rs` `prepare`, `named_session`, `setting`; `framework/crates/kernel/src/interface/entries.rs` `Entry::launch_options`; `framework/crates/kernel/src/runtime/runs/preparation/mod.rs` `Preparation::compose`; `framework/crates/drivers/src/grok/tools.rs` `runs_in`; `framework/crates/daemon/src/records/store/saved.rs` `run_process` | `framework/crates/kernel/src/interface/launch.rs` `life_48_a_cli_that_reports_its_session_starts_in_the_one_it_is_given`; `framework/tests/tests/own_session.rs` `life_48_a_new_session_resumes_without_a_report_from_its_cli`; `framework/crates/drivers/src/grok/session.rs` `a_grok_start_picks_its_session_id`, `a_grok_start_records_the_session_its_words_name`; `framework/crates/drivers/src/grok/launch.rs` `grok_refuses_a_start_whose_session_it_cannot_tell`; `framework/tests/tests/own_session.rs` `grok_records_and_resumes_the_session_its_words_name`, `grok_refuses_a_start_that_does_not_name_its_session`; `framework/tests/tests/providers.rs` `grok_starts_takes_messages_and_resumes_its_session`, `grok_cannot_resume_a_session_without_a_prompt`, `a_session_grok_saved_outside_facade_is_resumed`; `framework/tests/tests/own_session.rs` `grok_resumes_the_session_selected_by_its_attributed_native_hook`; `framework/crates/drivers/src/grok/tools.rs` `shared_session_hook_requires_the_nearest_cli_and_its_birth` | implemented |
| LIFE-49 | WHEN the daemon finishes restoring the saved agent records, THE daemon MUST delete obsolete folders in `framework/startup/` without delaying clients. It MUST keep the folders for the attempt that started it, the current attempt and any attempt that began within the last 10 minutes. | `framework/crates/base/src/bootstrap/service/startup/mod.rs` `delete_old_attempts`; `framework/crates/daemon/src/lib.rs` `start_and_serve` | `framework/crates/base/src/bootstrap/service/startup/mod.rs` `life_49_only_the_attempts_still_needed_are_kept`; `framework/tests/tests/lifecycle.rs` `life_49_a_starting_daemon_deletes_the_startup_attempts_no_one_needs` | implemented |

### Invariants

- An agent number names one agent on its machine for good. When its record goes, the address finds nothing;
  it never finds a newer agent.
- A record exists for as long as its agent runs. Only a removal or the 30-day expiry of an ended record deletes
  it, and a removal stops a running agent first.
- A run has at most one exit. The exit is saved before the creator's notice is sent and before the run is let go.
- Only the keeper signals a CLI, and only for a stop the daemon asked for. After the CLI exits, the keeper
  terminates the rest of its group only if the unreaped leader or a previously recorded member confirms that the
  group still belongs to the CLI.
- The daemon serves no client before recovery ends, and it exits idle only with no running agent, no Guest and
  no open machine session.
- The keeper never exits while it holds a CLI, except on SIGTERM or SIGINT.
- A resume keeps the agent's number; a saved-session resume makes a new agent.
- Facade Framework never writes `facade.json` and never deletes a worktree, a branch or a CLI's history session.

### Change guide

| To change | Touch | Run | Update |
| --- | --- | --- | --- |
| References and lookup | `framework/crates/base/src/protocol/address/selector.rs` `parse_agent_address`; `framework/crates/daemon/src/network/directory.rs` `Network::addressed_agent`; `framework/crates/daemon/src/network/lookup.rs` `lookup_matches`, `OperationTarget::rejection`; `framework/crates/daemon/src/network/machines.rs` `Network::select_machine` | Unit `-p facade-base address`, `-p facade-daemon records`; scenarios `machines_versions`, `commands`, `yolo` | This file; `docs/framework/islands/daemon.md` (records); `docs/framework/spec/interfaces/daemon-api.md` for wire errors |
| Stop and ending | `framework/crates/daemon/src/control/stop.rs` `Control::stop`, `Control::accept_stop`, `Control::dispatch_stops`; `framework/crates/daemon/src/records/agents.rs` `AgentHandle::accept_stop`; `framework/crates/daemon/src/control/runs.rs` `Control::save_exit`; `framework/crates/kernel/src/runtime/mod.rs` `Agent::stop`, `follow_run`; `framework/crates/kernel/src/runtime/agent/state.rs` `StateTracker::ended`; `framework/crates/daemon/src/access/calls.rs` `Access::stopped_by`; `framework/crates/keeper/src/cli.rs` `Cli::begin_stop`; `framework/crates/keeper/src/keeper/mod.rs` `Keeper::cli_ended`; `framework/crates/facade/src/commands.rs` `stop`, `report_stop`, `state_words` | Scenarios `agents`, `cli`, `states`, `endings`, `notices`, `recovery`, `mcp` | This file; `docs/framework/islands/keeper.md`; `docs/framework/islands/facade.md` |
| Rename | `framework/crates/daemon/src/control/mod.rs` `Control::rename`; `framework/crates/facade/src/commands.rs` `rename`; `framework/crates/facade/src/arguments.rs` `validate` | Scenarios `messages`, `configuration` | This file |
| Retention | `framework/crates/daemon/src/lib.rs` `sweep`, `sweep_every_hour`; `framework/crates/daemon/src/control/stop.rs` `Control::expire_agents`; `framework/crates/daemon/src/records/time_limits.rs` `KEPT_FOR`; `framework/crates/daemon/src/records/lifecycle/log_file.rs` `prune`; `framework/crates/keeper/src/log.rs` `prune_log_if_due` | Scenario `messages_restart`; the Facade Extension's `missing-session-unpin` run | This file; `docs/framework/islands/daemon.md` |
| Resume | `framework/crates/daemon/src/control/resume.rs` `Control::resume_request`, `Control::resume_agent`; `framework/crates/daemon/src/control/start.rs` `Control::claim_session`; `framework/crates/daemon/src/control/launch/mod.rs` `resume_entry`; the `session` member of `framework/crates/drivers/src/<cli>/<cli>.json` | Scenarios `resume`, `hooks`, `machines_agents`, `windows`, `yolo` | This file; `docs/framework/islands/drivers.md` for a rule change |
| Child agents | `framework/crates/daemon/src/control/start.rs` `Control::start_in`, `Control::start`; `framework/crates/daemon/src/bus/notices.rs` `Bus::creator_end_notice`; `framework/crates/daemon/src/network/lookup.rs` `Reach` | Scenarios `yolo`, `notices`, `configuration` | This file; `messaging.md` for notice text |
| Folders and worktrees | `framework/crates/facade/src/commands.rs` `start_folder`; `framework/crates/daemon/src/control/launch/mod.rs` `start_folder`; `framework/crates/daemon/src/control/locations/worktrees.rs` `create_worktree`; `framework/crates/daemon/src/control/start.rs` `Control::start_once` | Scenarios `cli`, `windows`, `machines_agents`, `reliability`, `configuration` | This file |
| Services | `framework/crates/daemon/src/records/lifecycle/mod.rs` `Lifecycle::exit_when_idle`; `framework/crates/daemon/src/records/lifecycle/takeover.rs` `Lifecycle::take_over`; `framework/crates/daemon/src/network/session.rs` `Peer::open`; `framework/crates/daemon/src/lib.rs` `start_and_serve`; `framework/crates/keeper/src/supervisor.rs` `Supervisor::ended`; `framework/crates/kernel/src/runtime/runs/keeper_link/mod.rs` `KeeperLink::connect_or_start`; `framework/crates/facade/src/daemon_client.rs` `connect_with_takeover` | Scenarios `lifecycle`, `keeper`, `recovery`, `takeover`, and `machines_sessions` for idle sessions; unit `-p facade-daemon session` | This file; `docs/framework/islands/keeper.md`, `docs/framework/islands/daemon.md`; `docs/framework/spec/interfaces/keeper-api.md` |

Run scenarios from `framework/` with `scripts/test-all.sh target/lifecycle.log -- -p facade-scenarios --test <name>`,
for example `--test lifecycle --test resume`, and unit tests the same way with `-p facade-daemon`,
`-p facade-kernel`, `-p facade-keeper` or `-p facade-base`.

### Pitfalls

- A normal stop on macOS could record a signal permission error after the CLI had exited, from a group with only
  exited members (#122 `c27abb6e0`).
- An ended run whose relay was still closing postponed the idle exit (#122 `bca16c818`); idle time now counts from
  the run's end (`framework/crates/daemon/src/records/lifecycle/mod.rs` `Work::EndedRunRelay`).
- `facade status`, `facade resume` and `list_agents` skipped sleeping machines (#124 `da1c64815`, `4ed90d946`,
  `f7cad00a9`).
- Services woken over SSH on Windows ended with the SSH session (#124 `aa9cd5ad0`, `616f849dc`, `f9d225a45`).
- A first independent Framework build could rank below an installed legacy build and be refused a takeover
  (#123 `77bb607c2`).
- `facade status` said `Ended (stopped by Facade)` after the product rename (#125 `fc178a9b9`, `6e4b1e88b`).
- Sends, Attach, stops, renames and the lookups behind them could install or upgrade Facade Framework on the
  agent's machine; since `6f5b121e8` only `machine add`, a start there and a resume onto it can.
- A start or resume onto an older machine that was already connected ran on its older build (fixed in `46bf81a6b`),
  and one whose upgrade failed still ran there (`0edc59821`); it now fails with the install's error.
- A daemon with no agents exited after 30 s while its machine session was still open, so a reply over a one-way
  connection could be lost; an open session counts as work on both ends since `0c954b4e7`.
- A saved session whose CLI's program was missing answered "no saved session"; since `db6b9c7c5` the resume says
  the program is missing, with the login shell's file.

### Inconsistencies and open questions

1. **A resume by a shared name picks the running agent.** `framework/crates/daemon/src/network/lookup.rs`
   `OperationTarget::rejection` lets a running agent stay a Resume candidate, `lookup_matches` then keeps only the
   running match (LIFE-8), and `framework/crates/daemon/src/control/resume.rs` `Control::resume_agent`
   rejects the request and reports that the agent is "already running". Effect: `facade resume worker` fails while
   an ended `worker` exists; the person must use its address. Options: reject running agents for Resume in `rejection`; or prefer ended matches for Resume.
3. **Blank rename.** `framework/crates/facade/src/arguments.rs` `validate` refuses an all-space name, while
   `framework/crates/daemon/src/control/mod.rs` `Control::rename` gives the Facade Extension a default name. Effect:
   the Shell cannot ask for a new default name. Options: pass blank names through; or keep the refusal and say so
   in help.
4. **Refusal wording.** A scope stop and a resume refuse a model with "Only a person can change machine
   connections" (`framework/crates/daemon/src/network/directory.rs` `require_person`, called by
   `framework/crates/daemon/src/control/stop.rs` `Control::stop` and `framework/crates/daemon/src/control/resume.rs`
   `Control::resume`). The MCP tools never send these calls, so only raw API clients see it. Options: a message
   per operation.
6. **Data retained indefinitely.** The daemon never deletes `agent_removals` rows
   (`framework/crates/daemon/src/records/store/mod.rs` `Store::delete`). The table grows slowly. Rows could expire
   after 30 days or stay indefinitely because each is small.
7. **Exit time of a closed terminal.** `framework/crates/kernel/src/runtime/recovery.rs` `Runtime::recover_agent` dates
   a `terminal_closed` exit when the next daemon notices it, which can be long after the CLI's end. Effect: the record
   is kept 30 days from that later time. Options: keep; or date it from the last known activity.
8. **No Shell removal.** Only the Facade Extension calls `agent.remove` (`extension/vscode/src/host/framework/agents.ts`);
   the Shell has no command, so from the Shell an ended agent's record stays up to 30 days, listed by
   `facade resume` when it has a session. Is that the intended product surface?
9. **Rules without a test:** LIFE-8, LIFE-32, LIFE-35 and LIFE-47. Parts without a test: the session-in-use refusal
   of LIFE-24 (`framework/crates/daemon/src/control/start.rs` `Control::claim_session`), the restart delays of
   LIFE-41, the keeper's prune schedule of LIFE-45, LIFE-28's failed upgrade for a resume (only a start's is
   tested: `framework/tests/tests/machines_versions.rs` `dapi_44_net_49_ovr_7_a_start_whose_upgrade_fails_says_why_and_the_open_session_still_serves`)
   and the end notice after a removal of a running child (`Control::remove` passes its caller to the stop, so a
   creator that removes its child gets no end notice, as for any stop it asks for). The forwarded resume of LIFE-28 is now tested by
   `framework/tests/tests/machines_agents.rs` `dapi_22_life_24_27_28_net_52_start_59_a_resume_from_another_machine_says_its_cli_is_missing_from_the_login_shell_s_path`.
10. **OpenCode's first start, several at once.** OpenCode creates its database the first time it runs with a new data
    folder, as on a machine or account where it has not run before. When several OpenCode agents start at once then,
    some of them stop with OpenCode's own `database is locked` while another one creates the database, and their
    screen shows `Error: Standalone server exited before reporting readiness`. Once the database exists, OpenCode
    agents start: three started at once all did. Effect: an agent that failed this way has to be started again.
    Decided: keep. The lock is OpenCode's own, and Facade Framework does not work around it.
