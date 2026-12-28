# Network

## Guide

This area covers how Facade Framework machines reach each other. A machine is one Facade home with its own
daemon. `facade machine add` saves an SSH connection to another machine, one way or with `--bidirectional`, and
`facade machine connect` holds a temporary one. Requests can travel through a third machine. This page covers
when an SSH session opens, what keeps it open and when it closes, which commands wake another machine and which
install or upgrade Facade Framework there, how one build replaces another, and what works between machines of
different builds. Code is cited as file plus symbol. The
Reference table carries the code and the test for each rule.

```mermaid
flowchart TD
    Req[A request needs machine X] --> Live{Does an open session reach X?}
    Live -- yes --> Up{"A start or resume onto an older X, connected directly, with a saved connection?"}
    Up -- no --> Use[Use it as it is: no install]
    Up -- yes --> FWake
    Live -- no --> Path{Wake path to X?}
    Path -- none --> NoPath[Refused: no saved connection]
    Path -- yes --> Way{What asked?}
    Way -- "list, stop all, a bare agent name" --> Probe["Probe: machine serve --no-start"]
    Way -- "query or operation" --> QWake["Wake: start the installed build"]
    Way -- "start or resume onto X, direct route" --> FWake["Full wake: may install or upgrade"]
    Way -- "start or resume, route through others" --> QWake
    Probe --> Ver{Build on X against this one}
    QWake --> Ver
    FWake --> Ver
    Ver -- newer --> Refuse[Refused: upgrade local Facade Framework]
    Ver -- "missing, may not install" --> NotInst[Refused: not installed, nothing installed]
    Ver -- "missing or older, full wake" --> Inst[X installs the build of this machine]
    Ver -- "older, other ways, or equal" --> Serve[X serves the build it has]
    Inst --> Serve
    Inst -- fails --> Fail[The start or resume fails with the install's error; an open session keeps serving]
    Serve --> Open[Session open: both daemons stay; requests, Attach, connect and result waits hold it]
    Open -- "nothing holds it for 10 minutes" --> Close[Session closes, the saved settings stay; each daemon's 30 s idle countdown starts]
```

### Rules

1. **NET-1** An SSH session opens only when something needs it: a request for a machine no session reaches,
   `facade machine add`, or `facade machine connect`. Saved connections stay closed when the daemon starts, and
   nothing reopens a session by itself.
2. **NET-2** A request to a machine that an open session already reaches uses that session as it is, with no
   install, except that a start or resume onto an older machine reopens its saved connection to upgrade it
   (NET-48).
3. **NET-3** Among live routes the shortest wins, then the one whose first hop has the lowest machine ID. A
   session that is being rechecked after a reconnect carries no routes.
4. **NET-4** A machine without a live route is woken along this machine's saved connection to it; else the
   shortest route to an online neighbour that saved a connection to it; else a remembered route made of saved
   connections, which survives a restart. A directly authenticated peer's complete machine table retires each
   remembered path through one of its hops when it shows neither a live direct session nor a saved connection
   to that next machine ID. Until that proof arrives, the path stays available for a wake. A route publication
   commits the names, contact times, remembered paths and retirements in one store transaction (STORE-2).
5. **NET-5** Each machine on a route removes itself and passes the request on over its own direct session. It
   first checks that the caller matches the session the request came from and that no machine repeats.
   Forwarded agent operations name agents by exact reference.
6. **NET-6** A saved connection reaches only the machine ID it was saved for. A machine ID seen with two boot
   IDs, or a route that leads back to this home, is refused.
7. **NET-7** A probe asks the other machine to serve only if its daemon already runs. It never starts that daemon
   and never installs; a stopped daemon is reported as sleeping.
8. **NET-8** A wake starts the daemon of the build installed on the other machine and never installs or upgrades
   it. A model's start whose window has passed reads its receipt over a wake (NET-31).
9. **NET-9** Only a start or a resume onto a machine opens it with the full wake, and only over a direct
   connection: Facade Framework is installed there when missing and upgraded when older, to this machine's exact
   build, also when a session to it is already open (NET-48). `facade machine add` installs or upgrades from the
   Shell (NET-33); `facade machine connect` does not (NET-34).
10. **NET-10** A machine on the way to the target, whether the first hop of a longer route or a machine that
    forwards the request, is only woken, whatever the request asked for.
11. **NET-11** Where the other machine has no Facade Framework and the request may not install, it is refused:
    "Facade Framework is not installed on X; nothing was installed. Start an agent there over a direct
    connection, or use the CLI command 'facade machine add' to install it."
12. **NET-12** Whoever dials refuses a machine with a newer build, for every way of opening: "Facade Framework on X
    is newer than local build B. Upgrade local Facade Framework and retry."
13. **NET-13** Each saved connection runs one attempt at a time. A request that arrives meanwhile waits for it. A
    stronger request takes a weaker attempt's success, unless a start or resume would get an older build
    (NET-50); a failed weaker attempt is retried once for the strongest request still waiting.
14. **NET-14** Once a saved login needs a person (a password, a key or a host key), every wake fails at once with
    that error until a session opens again. The local person gets guidance to repeat `facade machine add` with
    the same address and SSH options and to reuse `--home` if supplied. Probes still try.
15. **NET-15** Opening a route has no overall time limit. Each login, serve and handshake step has 10 seconds; the
    install step has none. An attempt keeps running when the request that started it stops waiting. A saved SSH
    setup failure reports a fixed cause. At the dialing machine, a saved login failure gives the person the same
    diagnostic in a direct query, a failed saved hop and the machine list. It names the machine and saved SSH
    address and describes the SSH failure or the missing reply from Facade Framework. A Facade deadline reports
    the time it allowed for that step. A failure before the login responds explains how to update a changed
    address. A failure that needs interaction gives the repair guidance in NET-14.
    Agents, forwarded requests and the daemon log get the safe cause. An incoming saved-route failure from an
    older peer is classified at the reply boundary before it can reach a query or another hop (SEC-13).
16. **NET-16** A session stays open while a request is in flight on it, an Attach watch is open, a
    `machine connect` holds it, or a machine table update crosses it. These count as work on both daemons, and the
    open session itself keeps them awake until it closes (NET-51).
17. **NET-17** A `facade send -r` waiting for its reply, and a model's remote start owing its start result, keep
    this machine's session on the route open until the result arrives or the wait ends: 300 seconds on the
    recipient's side, 180 seconds for a start result. The held session keeps both daemons awake, as every open
    session does (NET-51); a middle machine's own session is not held.
18. **NET-18** A session that nothing holds closes after 10 minutes.
19. **NET-19** Each end of a session runs its own idle timer. A closed session leaves its saved settings for the
    next request.
20. **NET-20** Keepalive is OpenSSH's, on the dialing side only (`ServerAliveInterval=10`,
    `ServerAliveCountMax=3`). The machine protocol has no ping, and keepalives do not reset the idle timer.
21. **NET-21** When a session drops, requests waiting on it fail: not executed if they were not sent, outcome
    unknown if they were. Nothing reconnects; the next request opens the route again. A send with a request ID is
    forwarded once more after an outcome-unknown failure.
22. **NET-22** A daemon exits for being idle only once no machine session is open (NET-51). It first tells any
    peer still linked, which marks it sleeping; other peers saw the session close, and their next probe reports
    it sleeping.
23. **NET-23** The daemon exits after 30 idle seconds. Client connections, starts, stops, sends and open machine
    sessions count; a listed Guest or a running agent keeps it awake; a result wait does not, apart from the
    session it keeps open. So a sleeping machine runs no agents.
24. **NET-24** A person's `status`, CLI listing and resume list wake the machines they ask, and so does a model's
    `list_agents`. A person's or the editor's list of running agents only probes. A query that names one machine
    wakes it, for any caller.
25. **NET-25** A query never installs or upgrades Facade Framework, whether or not it names a machine.
26. **NET-26** Once a queried machine is awake, the query waits up to 10 seconds for its answer. `list_agents`
    answers within its 10 seconds with the machines that answered.
27. **NET-27** `a3@X` contacts no machine to resolve the agent. `name@X` wakes X and reads its records. A name or
    number alone probes every machine without waking and, when nothing matches, names the machines it did not
    search.
28. **NET-28** `facade stop --all` and its `--local` and `--machine` forms never wake a machine.
29. **NET-29** Every operation other than `machine add`, a start on a machine and a resume onto it only wakes: a
    send, Attach, screen, type, stop, rename or inspect of a running agent, the lookups behind them, notices,
    `machine rename`, CLI and location listings, remote status, and the receipt read of an expired start (NET-31).
30. **NET-30** A send opens its route within the send's own time: the Shell's `--timeout`, 30 seconds by default
    and 1 to 300 seconds, or 29.5 seconds for a model's send.
31. **NET-31** A model's `start_agent` on another machine waits for the wake without a limit. When its 30-second
    window has passed by then, it only reads an earlier receipt of the same call and does not start the agent;
    that read only wakes the machine.
32. **NET-32** Notices, start results and replies to `send -r` for another machine open their route as a send
    does; without a route they fail once and are logged.
33. **NET-33** `facade machine add` logs in, in batch mode first, installs or upgrades the other machine to this
    machine's build, saves the connection and leaves a link process carrying the session. Adding the same Facade
    home by its new SSH address replaces the connection after confirming the machine ID. Without
    `--bidirectional` it says that the other machine can reach this one only while a session is open; with it,
    the other machine saves a connection back.
34. **NET-34** `facade machine connect` holds a two-way session and keeps both daemons awake until Ctrl+C or a
    lost connection. Its login only wakes: an older build connects as it is, a newer one is refused (NET-12), and a
    home without Facade Framework fails with "Facade Framework is not installed on X. 'facade machine connect' can
    only start an existing installation." and the tip "Please install it with 'facade machine add …'."
35. **NET-35** `facade machine list` works on the local table. `facade machine remove` also logs in over the saved
    connection, to take this machine's key back from the other machine, and `remove --bidirectional` to remove its
    return connection too. Neither installs anything, and without a saved connection a removal works on this machine
    alone.
36. **NET-36** A newer build replaces an older one, never the reverse: the launchers, a handover, the installers
    and `facade upgrade` all refuse to go back. A development build replaces only another development build
    (LIFE-43).
37. **NET-37** A command from a newer build asks an older daemon to hand over if NET-36 permits the replacement.
    `facade status` without an agent never does. An older command uses a newer daemon as it is. If a development
    build would replace an older release, the command fails and tells the person to set `FACADE_HOME` to the
    absolute path of a temporary folder.
38. **NET-38** A handover checks that the build is newer, that a daemon API is shared and, with agents running,
    that the keeper's API is supported, before it changes anything. A refusal leaves everything as it was.
39. **NET-39** During a handover, new calls answer `upgrading`, calls under way get 3 seconds, sends are kept for
    the next daemon, and agents keep running in the keeper, which is not replaced while it holds CLIs.
40. **NET-40** The installers check the download's SHA-256 and the package's BUILD before they change anything,
    then select the build through `facade daemon --takeover`, or `--install-only`.
41. **NET-41** `facade upgrade` changes only this machine. It picks a newer stable release, or the given newer
    version, and runs its installer pinned to that BUILD, without PATH changes.
42. **NET-42** An install over SSH puts the dialing machine's exact build on the other machine: that machine
    downloads the installer and the release itself and runs them in its own home. A failure ends with the
    command that installs it by hand.
43. **NET-43** On Windows the launchers are copies, renamed aside while in use; Windows OpenSSH shares no
    connections; a Windows machine at the far end gets a PowerShell bootstrap and `install.ps1`.
44. **NET-44** A command that starts a sleeping home first installs and selects its own build when NET-36 allows
    the command's build to replace the selected build.
45. **NET-45** This machine changes build when a person here runs an installer, `facade upgrade` or a command of
    a newer build, and when another machine runs `machine add`, a start or a resume onto it over a direct
    connection.
46. **NET-46** The other machine's build is checked when an SSH session opens, by the dialing machine, and for a
    start or resume onto a directly connected machine, against the build its session reported (NET-48). The
    accepting machine checks the API version and the IDs, not the build.
47. **NET-47** Machines speak machine API v1 only and do not compare their lists of operations. A call or a field
    the other side does not know is refused when that side decodes the request.
48. **NET-48** A start or resume onto a machine that is connected directly, that this machine saved a connection
    to, and whose build is older reopens that saved connection with the full wake instead of using the open
    session. The installer there takes over its services, so its agents keep running, and an Attach open there
    keeps working while the old session closes as its daemon hands over. Queries and operations on running
    agents keep using the open session.
49. **NET-49** When that upgrade fails, the start or resume fails with the install's error, the one a failed
    install onto a machine without Facade Framework gives, and nothing runs on the older build. The open session
    keeps serving queries, sends and Attach, and a later start or resume tries again. An install that leaves the
    build older fails it too: "Facade Framework on X still runs build B after its upgrade."
50. **NET-50** A start or resume waiting on a saved connection behind a weaker attempt, a query's or a probe's, or
    answered by another connection to that machine, is never handed an older build: it keeps waiting, and the
    daemon starts the full wake for it.
51. **NET-51** An open machine session counts as work for the daemons on both ends, the one that dialed and the
    one serving it, from when it opens until it closes. A daemon with no agent stays for the session's 10 idle
    minutes, and its 30-second idle countdown starts when the session closes.
52. **NET-52** A resume still finds a saved session or an ended agent whose CLI is not on the PATH, and fails
    with `program_not_on_path`. Where that PATH came from the login shell, as for a resume from another machine,
    the error names the file that shell reads; the Shell prints "Could not resume NAME. PROGRAM was not found on
    PATH." and that advice.
53. **NET-53** A stamped build's saved Unix command login sends the bootstrap in a bounded SSH exec command.
    Its first stdin carries the expected machine ID, machine hello and initial table. An exact build match starts
    serving immediately. The accepting Shell relays the early table after checking the expected machine ID.
    Each daemon checks the peer and confirms its table before using the routes, so the first request can follow the
    last confirmation in the same flight. A different build discards the prefetched input before reading the
    initiator's serve or install decision. Unstamped builds and exec commands over 8 KiB use the sequential
    bootstrap. C shells and Windows also use it with their native logins.
54. **NET-54** An admitted saved SSH login remembers its reader across daemon restarts. An explicit home gives
    the platform for a first dial. With a default home and no reader, OpenSSH identifies the server before the
    login. If the early bootstrap or saved reader cannot open the login, the current request tries the
    sequential bootstrap once. It rediscovers a saved hint, reuses a first dial's discovery, and records the
    reader of the successful session.
55. **NET-55** A new machine session defers its background `agents` watch until the daemon reads or queues
    the first foreground reply on that session, or 500 ms from activation. A foreground reply answers a
    forwarded call or Attach request. On the answering side the reply precedes the background watch in
    the writer queue. Without a first reply, the watch starts at the grace limit, unless a foreground request
    is still in flight then: the watch waits for its reply, or until it is abandoned, but no longer than 3 s
    from activation. The snapshot includes all visible agent records, including ended ones (DAPI-19).
56. **NET-56** On Windows, a command in a login without a desktop, such as an SSH login, that starts a sleeping
    home starts the services in the account's own desktop session when the account is signed in there. A one-shot
    scheduled task runs `facade daemon --detach` in that session through the build's console host, without a
    window, and is deleted once that start is underway; the command follows it as any other start (LIFE-37).
    With no signed-in desktop session of the account, or when the task cannot be made or starts nothing within
    10 seconds, the services start in the command's own login as before. Where the task failed, a command that a
    person reads says why; `machine serve` and SSH administration, whose standard error goes to the machine that
    dialed, do not. While the services run outside a desktop, each start and resume says so (START-65). SEC-46 says
    how the task runs. The local Shell warning says that Facade Framework started in this SSH session, not in the
    Windows desktop session, because of the recorded reason. Its Tip says to wait until this machine's agents end,
    then open a terminal on the Windows desktop using the same account as the SSH session and run `facade status`.
    The warning keeps the reason's words, removing trailing periods before adding its sentence-ending period; the
    daemon log keeps `started outside the Windows desktop because {why}` without a final period.
57. **NET-57** On Windows, what a run can reach depends on its daemon's login, not on the login of the command
    that started it. So a run gets `SSH_CLIENT`, `SSH_CONNECTION` and `SSH_TTY` from the daemon, or not at all
    when the daemon has none, in place of the command's. Some CLIs choose where to keep their sign-ins from these
    variables: Antigravity keeps them in a file, not in the Credential Manager, when it sees either of the first
    two.
58. **NET-58** On macOS and Linux, saved SSH connections to the same login can share an OpenSSH control socket in
    `/tmp/facade-framework-<uid>/ssh-<key>/`. The system may clear `/tmp`, so the daemon checks this Facade home's
    private folder before each connection attempt and recreates it if necessary. If the folder is unavailable or not
    private, the daemon logs why and leaves connection sharing to OpenSSH. On exit, the daemon removes the folder only
    if empty. If the user's `ControlPersist` setting keeps the connection open, the socket remains and the next daemon
    can reuse the connection.

### Saved SSH failure causes

OpenSSH diagnostics are classified inside the dialing process. Published causes use the fixed sentences below.
The person on the dialing machine sees the machine name, saved SSH address and relevant repair guidance
(NET-14, NET-15, SEC-13).
When an older peer returns a route-opening error, the receiving daemon derives its cause and keeps only structured
route information, such as a sleeping machine's identity. An unrecognized SSH failure uses the final row.
A route reply for a missing installation or a dialing machine that needs an upgrade carries the fixed
Facade Framework reason and recovery guidance (NET-11, NET-12).

| Cause | Diagnostic |
| --- | --- |
| Timeout | The SSH connection timed out. |
| Refused connection | The SSH connection was refused. |
| Missing server identification | The SSH server did not send valid identification. |
| Host key verification | The SSH host key could not be verified. |
| Authentication | SSH authentication failed. |
| Host name resolution | The SSH host name could not be resolved. |
| Configuration | OpenSSH could not read its configuration. |
| Other SSH failure | The SSH connection failed. |

### Ways to open a route

| Way | Used by | What runs on the other machine | Its daemon asleep | Facade Framework missing | Older build there | Newer build there | Code |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Live route | any request while a session reaches X | nothing new | — | — | used as it is, except that a start or resume over a direct session with a saved connection reopens it with the full wake (NET-48) | used as it is | `framework/crates/daemon/src/network/connections/wake.rs` `Connections::open_route()`, `framework/crates/daemon/src/network/connections/topology.rs` `Topology::runs_older()` |
| Probe (`ConnectOnly`) | `list`, `stop --all`, a bare agent name | `facade machine serve --no-start` | stays asleep; reported sleeping | refused (NET-11) | served as it is | refused (NET-12) | `framework/crates/base/src/bootstrap/ssh/mod.rs` `serve_arguments()`, `framework/crates/facade/src/daemon_client.rs` `machine_socket()` |
| Wake (`WakeOnly`) | queries, operations, every machine on the way | `facade machine serve` | started | refused (NET-11) | served as it is | refused (NET-12) | `framework/crates/daemon/src/network/machines.rs` `Network::open_route()`, `framework/crates/daemon/src/network/connections/wake.rs` `Connections::open_route()` |
| Full wake (`WakeOrInstall`) | a start or resume onto X over a direct route | `facade machine serve` | started | installs this machine's build | upgrades to this machine's build, also over an open session (NET-48); a failure fails the start or resume (NET-49) | refused (NET-12) | `framework/crates/daemon/src/network/machines.rs` `Network::open_route()`, `framework/crates/daemon/src/network/connections/saved.rs` `Connections::saved_attempt()`, `framework/crates/base/src/bootstrap/ssh/mod.rs` `bootstrap_action()` |

### Agent addresses in lists

Agent lists derive their addresses from the daemon's current view of machines (LIFE-2). A machine rename
or a new name conflict refreshes the affected addresses in open `agents` watches and in later snapshots
(DAPI-19). The records keep the same agent and machine IDs.

An address copied before a refresh keeps its old spelling. If the original machine is renamed and its
old name becomes a unique match for another reachable machine, a new send using the old address can
reach the agent with the same number on that machine (LIFE-5, NET-27).

### Commands

Agent lookups (NET-27) come first for every command that names an agent. For the local machine, every command
except `facade status` without an agent can hand the running daemon over to its own newer build (NET-37), and a
command that starts a sleeping home selects its own newer build (NET-44). Outcomes not given in a row are those of
its way of opening above.

| Command | Machines contacted | Way, install, upgrade | Deadlines | Asleep · unreachable · missing · older · newer | Code |
| --- | --- | --- | --- | --- | --- |
| `facade status` | every machine with a route, a saved path or a remembered route; then each awake one for its CLIs | wake each; no install | waking: none; each CLI list 10 s once awake | asleep: woken. Unreachable, missing, newer: the machine's line reads "Could not list CLIs: " and the reason. Older: answers | `framework/crates/daemon/src/access/calls.rs` `Access::status_request()`, `framework/crates/facade/src/commands.rs` `status()` |
| `facade status AGENT` | lookup, then the agent's machine | wake; no install | none | as the wake | `framework/crates/daemon/src/access/calls.rs` `Access::agent_operation()` |
| `facade list` | every known machine, probed; records from the awake ones | probe | records 10 s; probes: no overall limit | asleep: left out without a warning. Unreachable, missing, newer: "Warning: Could not get results from machine "X": " and the reason, then the tip "Run 'facade machine list' to check the connection status." Older: listed | `framework/crates/daemon/src/network/directory.rs` `Network::list_scoped_agents()`, `framework/crates/facade/src/commands.rs` `report_machines()` |
| `facade list --local` | none | none | — | — | `framework/crates/daemon/src/network/directory.rs` `Network::query_scoped_agents()` |
| `facade list --machine X` | X | wake; no install | waking: none; records 10 s, then an error | asleep: woken. Unreachable: "Could not connect to machine "X": " and the reason. Missing: the NET-11 sentence. Older: listed. Newer: an error | `framework/crates/daemon/src/network/directory.rs` `Network::list_scoped_agents()`, `framework/crates/facade/src/errors.rs` `query_failed()` |
| `facade start CLI`, `start -d CLI` | none | none | — | — | `framework/crates/facade/src/commands.rs` `start()` |
| `facade start --machine X CLI`, with or without `-d` | X, along the route | direct route: full wake, installs or upgrades X. Through another machine: every machine only wakes | waking: none; the forwarded start: none from the Shell | asleep: woken. Unreachable: SSH's message. A login that needs a person: "SSH requires a response in the terminal." with the add command. Missing, direct: installed; a failed install ends with "To install Facade Framework B manually on X, run:" and the command. Missing, through another machine: the NET-11 sentence. Older: upgraded when direct, also over an open session; a failed upgrade fails the start with the install's error while the open session keeps serving (NET-49); used as it is through another machine. Newer: refused. Without `-d` the Shell then attaches | `framework/crates/daemon/src/control/start.rs` `Control::start()`, `framework/crates/daemon/src/network/connections/wake.rs` `Connections::open_route()` |
| `facade start --machine X` without a CLI | X | wake, to list X's CLIs | 10 s once awake | "Could not list the CLIs on "X": " and the reason, or as `list --machine` | `framework/crates/daemon/src/access/calls.rs` `Access::cli_list_request()`, `framework/crates/facade/src/errors.rs` `cli_list_failed()` |
| `facade resume` (the list) | every known machine; sessions from the awake ones | wake each; no install | waking: none; sessions 10 s per machine | one warning per machine that did not answer, as `facade list` | `framework/crates/daemon/src/control/resume.rs` `Control::resume_candidates()` |
| `facade resume --machine X` (the list) | X | wake; no install | waking: none; sessions 10 s | as `list --machine` | `framework/crates/daemon/src/control/resume.rs` `Control::resume_candidates()` |
| `facade resume REF` onto X, with or without `-d` | lookup, then X | as `start --machine`: full wake only over a direct route; a `name@X` lookup for a resume takes the same wake | waking: none; the forwarded resume: none | as `start --machine`. A CLI missing from X's login-shell PATH: "Could not resume NAME. PROGRAM was not found on PATH." and the file that shell reads (NET-52) | `framework/crates/daemon/src/control/resume.rs` `Control::remote_resume_target()`, `framework/crates/daemon/src/control/resume.rs` `Control::forward_resume()`, `framework/crates/facade/src/errors.rs` `agent_failure()` |
| `facade send TO TEXT`, `-w`, `-r` | lookup, then the recipient's machine | wake; no install | `--timeout`, 30 s by default and 1 to 300 s, covers the lookup, the wake and the delivery. Plain: until saved in the inbox; `-w`: until delivered; `-r`: until the reply, holding the session (NET-17) | asleep: woken within the time, else "The delivery deadline passed before the message was sent." Missing: the NET-11 sentence. Older: used as it is | `framework/crates/daemon/src/bus/delivery/mod.rs` `Bus::admit_send()` |
| `facade attach AGENT` | lookup, then the agent's machine | wake; no install | the first screen 10 s; then held until detach or exit | as the wake | `framework/crates/daemon/src/access/topics.rs` `Access::watch_remote_screen()` |
| `facade screen`, `type`, `rename AGENT` | lookup, then the agent's machine | wake; no install | none from the Shell | as the wake | `framework/crates/daemon/src/access/calls.rs` `Access::agent_operation()` |
| `facade stop AGENT…` | lookup, then each agent's machine | wake; no install | none from the Shell | as the wake | `framework/crates/daemon/src/control/stop.rs` `Control::stop()` |
| `facade stop --all`, with `--local` or `--machine X` | the scope's machines, probed | probe; each stop goes over the live route; Guests are skipped | none | asleep: skipped, since it runs no agents (NET-23) | `framework/crates/daemon/src/control/stop.rs` `Control::stop()` |
| `facade machine add …` | the SSH destination | its own login; installs or upgrades to this build | the login probe 120 s; the install: none | missing or older: installed or upgraded; a failure reads "Could not install Facade Framework B on X." with the reason and the manual command. Newer: "Facade Framework on X is newer than local version B." and the tip "Please update Facade Framework on this machine, then try again." | `framework/crates/facade/src/machine/mod.rs` `add()`, `framework/crates/facade/src/machine/login.rs` `bootstrap_ssh()` |
| `facade machine connect …` | the SSH destination | its own interactive login; wakes only, no install or upgrade | the login probe 120 s; then held until Ctrl+C | missing: "Facade Framework is not installed on X. 'facade machine connect' can only start an existing installation." and the tip "Please install it with 'facade machine add …'." Older: connects as it is. Newer: as `machine add` | `framework/crates/facade/src/machine/mod.rs` `foreground()`, `framework/crates/facade/src/machine/login.rs` `bootstrap_ssh()`, `machine_command_tip()` |
| `facade machine list` | none | none | — | — | `framework/crates/daemon/src/access/calls.rs` `Access::dispatch_api_call()` |
| `facade machine remove X`, `--bidirectional` | X over the saved login, where one is saved | no install | — | a failure on X is reported and the local removal still happens | `framework/crates/daemon/src/network/machines.rs` `Network::remove_machine()`, `framework/crates/facade/src/machine/roster.rs` `remove()`, `remove_both()`, `framework/crates/facade/src/machine/admin.rs` `remove_over_ssh()` |
| `facade machine rename X NAME` | X when X is another machine | wake; no install | none | as the wake | `framework/crates/daemon/src/access/calls.rs` `Access::dispatch_api_call()` |
| `facade upgrade [--version X.Y.Z]` | no machine; the release servers | this machine only (NET-41) | — | — | `framework/crates/facade/src/upgrade.rs` `run()` |
| MCP `list_agents` | every known machine; then each one that answered and is online, for its CLIs | wake each; no install | 10 s in all: the roster answers 2 s early with the machines that answered, the wakes stop 1 s before that | a machine still waking is reported as "The machine did not respond before the request deadline" | `framework/crates/daemon/src/access/mcp/verified_tools.rs` `list()`, `framework/crates/daemon/src/access/relays/mod.rs` `Access::relay_clis()` |
| MCP `start_agent` with `machine` | X, along the route | as `start --machine` | a 30 s window for the effect; the wake is not cut short | when the wake outlasts the window, the start does not run; the receipt read only wakes: `operation_timeout`, or "The original start result is unknown. Check the destination's agent list before starting another agent." | `framework/crates/daemon/src/access/mcp/verified_tools.rs` `start()`, `framework/crates/daemon/src/network/directory.rs` `Network::forward_start_receipt()` |
| MCP `stop_agent`, `type_text`, `press_keys` | lookup, then the agent's machine | wake; no install | 30 s | as the wake | `framework/crates/daemon/src/access/mcp/verified_tools.rs` `stop()`, `framework/crates/daemon/src/access/mcp/verified_tools.rs` `type_into()` |
| MCP `send_message` | lookup, then the recipient's machine | wake; no install | 30 s less a 0.5 s grace; returns once the message is saved | as `facade send` | `framework/crates/daemon/src/access/mcp/message_tools.rs` `send_verified()` |
| MCP `read_screen` | lookup, then the agent's machine | wake; no install | none | as the wake | `framework/crates/daemon/src/access/mcp/verified_tools.rs` `screen()` |
| MCP `read_messages` | none; the caller's own inbox | none | the caller's `timeout_seconds`, else 10 s | — | `framework/crates/daemon/src/access/mcp/verified_tools.rs` `inbox_read()` |
| A notice (🔔), a start result or a reply to `send -r` for another machine | the receiving machine | wake; no install | the delivery time | without a route: fails once and is logged | `framework/crates/daemon/src/bus/delivery/mod.rs` `Bus::routed_call()` |
| Facade Extension: another machine's CLIs (`cli.list`) or folders (`location.list`); `daemon.status` scoped to a machine | that machine | wake; no install | none | as the wake | `framework/crates/daemon/src/access/calls.rs` `Access::cli_list_request()`, `Access::location_request()`, `Access::status_request()` |

### Install and upgrade

| Path | Runs on | When | What happens | Running agents | On failure | Code |
| --- | --- | --- | --- | --- | --- | --- |
| `install.sh` | macOS, Linux | the person runs it; `facade upgrade` and installs over SSH run it too | Takes the latest stable BUILD or `--version`; downloads the package and `SHA256SUMS` from GitHub releases, then facadecode.com, or takes `--package`; checks SHA-256 and that the package reports its BUILD (and `--expected-build`); the temporary folder must be outside the home. Then runs the package's `facade daemon --takeover`, or `--install-only` with `--no-activate`. A same or older build changes nothing: "Facade Framework V is already installed". Adds PATH lines to shell profiles unless `--no-path` or `FACADE_UPGRADE_REPORT=1` | keep running (handover) | download, checksum or BUILD errors stop before any change; a refused handover leaves the running build | `framework/install.sh` `download_release`, `read_build`, `daemon "$mode"` |
| `install.ps1` | Windows | as `install.sh` | The same steps, with the zip that includes the ConPTY files; `-NoActivate` runs `--install-only`; the user PATH is changed in the registry | as `install.sh` | as `install.sh` | `framework/install.ps1` `$mode`, `Update-StandalonePath` |
| `facade daemon --takeover`, `--install-only` | the installing machine | the installers call it | Sleeping home: installs the build and points the launchers at it when it is newer. Running services: asks the daemon to hand over. `--install-only` works only on a sleeping home | as the handover | Both commands report the error in NET-37 if a development build would replace an older release. `--install-only` with running services: "Services for … are still running." and the tip "Run 'facade daemon --takeover' with the version you want to install, or stop the services before installing." For `facade upgrade` the agents that block a handover are passed back | `framework/crates/facade/src/daemon_client.rs` `takeover()`, `install_only()`, `framework/crates/base/src/bootstrap/install/mod.rs` `select_if_idle()` |
| Daemon handover (`daemon.upgrade`) | the machine itself | a command of a newer build meets an older daemon; the installers | Only a local terminal may ask. Checks the build, the daemon API and, with agents running, the keeper API; installs the build, settles the MCP relays and points the launchers at it; drains (NET-39); notes a clean end when every agent went quiet in time; says `closing` to every connection and exits; the keeper starts the new daemon from the launcher | keep running in the keeper; attached terminals reconnect; the keeper is not replaced while it holds CLIs; machine sessions end with the old daemon. A command prints "Note: Updated Facade Framework from A to B. N agents kept running." | a refusal changes nothing: "Could not update Facade Framework from A to B: " and the cause, naming the agents to stop when the keeper API differs. A new daemon that does not answer: "Facade Framework B did not respond within 14 seconds after taking over" | `framework/crates/daemon/src/records/lifecycle/takeover.rs` `Lifecycle::prepare_takeover()`, `Lifecycle::hand_over()`, `framework/crates/facade/src/daemon_client.rs` `connect_with_takeover()` |
| `facade upgrade [--version X.Y.Z]` | the machine where it runs | the person runs it | Picks the latest stable build if it is newer than the selected one, or the given version if newer; runs that release's installer pinned to its version and BUILD, without PATH changes; prints the result. No other machine is contacted | as the handover | "Could not update Facade Framework while incompatible agents are running." and the tip "Stop these agents before trying again: …"; an HTTP error per asset; "Could not update Facade Framework. The installer failed (…)." | `framework/crates/facade/src/upgrade.rs` `run()`, `install_version()`, `framework/crates/base/src/bootstrap/installer/mod.rs` `upgrade_command()` |
| Install or upgrade over SSH | the other machine | a full wake that opens a new session (NET-9) or reopens an open one to upgrade it (NET-48); `machine add` | The dialing machine's build, pinned: the other machine downloads the installer and the release itself and runs them with `--version`, `--expected-build`, its home and `--no-path`, so its own handover runs there; then it checks that its launcher reports the build and serves | keep running there (handover) | the new session ends; the error ends with "To install Facade Framework B manually on X, run:", the command and the offline package hint; an open session to X keeps serving, and the start or resume fails with that error (NET-49) | `framework/crates/base/src/bootstrap/ssh/mod.rs` `bootstrap_command()`, `remote_install_command()`, `framework/crates/daemon/src/network/ssh.rs` `Pipes::open()`, `framework/crates/daemon/src/network/connections/saved.rs` `Connections::saved_failed()` |
| Windows | Windows machines, local or remote | — | Launchers are copies of the build's programs; one in use is renamed aside and deleted by a later install; a file names the current build. A Windows machine at the far end gets a PowerShell or cmd bootstrap and `install.ps1`. Windows OpenSSH has no connection sharing. The Shell runs the home's launcher as a child process instead of replacing itself. `facade upgrade` runs `powershell.exe` and checks that the temporary folder is outside the home | as the handover | as `install.ps1` and the install over SSH | `framework/crates/base/src/bootstrap/install/windows.rs` `Bin::link_launchers()`, `framework/crates/base/src/bootstrap/ssh/mod.rs` `ssh_supports_control_master()`, `framework/crates/base/src/bootstrap/install/mod.rs` `run_in_selected_home()` |
| A sleeping home started by a command | the machine itself | any command while the services are stopped | A command whose build is newer than the selected one installs and selects its own build, then starts the keeper and the daemon. On Windows, a command in a login without a desktop has the account's signed-in desktop session start them (NET-56) | none run: the home slept | the start reports its stage and log | `framework/crates/base/src/bootstrap/start/mod.rs` `start_keeper()` |

### Mixed builds

| Operation | This machine newer | This machine older |
| --- | --- | --- |
| Queries: `status`, `list`, the resume list, `list_agents` | work; the older machine answers with its own build | the newer machine is shown unreachable with "newer than local build", unless a session that it dialed is open |
| Operations on running agents, notices, `machine rename` | work on the older build; nothing upgrades it | refused, as queries |
| A start or resume onto a machine | direct: upgraded first, also over an open session when this machine saved a connection to it (NET-48); a failed upgrade fails the start (NET-49); through another machine, or over the other machine's connection alone: the older build is used | refused |
| `machine add` | the other machine is upgraded | refused |
| `machine connect` | connects to the older build as it is (NET-34) | refused |
| Any call over a session already open, whoever dialed | works where the older side knows the call and its fields (NET-47) | the same |

The initiator supplies its bootstrap script. A matching build can read the early v1 frames (NET-53).
When builds differ, the script uses the ordinary decision and the installed peer sees the existing v1
handshake on the same SSH stream. An older initiator's script also uses the ordinary handshake.
Each daemon chooses when to ask for its own background agents watch (NET-55). Both builds answer the
same v1 watch request when it comes.

Code: `framework/crates/base/src/bootstrap/ssh/mod.rs` `bootstrap_action()`, `framework/crates/daemon/src/network/connections/wake.rs`
`Connections::open_route()`, `framework/crates/daemon/src/network/connections/topology.rs` `Topology::check_peer()`,
`Topology::runs_older()`.

### Scenarios

- You run `facade list` while a saved machine sleeps. Facade Framework probes it without waking it and lists the
  awake machines' agents. You see no line for the sleeping machine (NET-7, NET-24).
- You run `facade status`. Facade Framework wakes every saved machine with the build it has and lists each one's
  CLIs. For a machine without Facade Framework you see "Could not list CLIs:" and the NET-11 sentence (NET-8,
  NET-11, NET-25).
- You run `facade start --machine staging codex` and staging, saved directly, has no Facade Framework. staging
  downloads and installs your exact build, then the agent starts and the Shell attaches. If the download fails,
  you see the reason and the command that installs it by hand (NET-9, NET-42).
- You run the same start to a machine reached through another one. Facade Framework installs nothing on the way
  or behind it, and you see the NET-11 sentence (NET-10, NET-11).
- You send to `a3@devbox`, and devbox runs an older build. Facade Framework wakes devbox with that build and
  delivers; devbox stays on its build (NET-29).
- devbox runs a newer build than yours. You run `facade list`. You see "Warning: Could not get results from
  machine "devbox": Facade Framework on … is newer than local build B. Upgrade local Facade Framework and
  retry." (NET-12)
- You run `facade send -r --timeout 300 a3@devbox "…"` over a one-way connection and the reply comes after four
  minutes. Both ends keep the session open for the wait, and you see the reply (NET-17).
- An agent on your machine sends to an agent on devbox over a one-way connection, and the answer comes back as a
  new message six minutes later. The idle session is still open and keeps both daemons, so the answer arrives;
  after 10 idle minutes it would need a return connection or `machine connect` (NET-18, NET-51).
- You run `facade machine connect staging` and staging has no Facade Framework. Nothing is installed, and you see
  "Facade Framework is not installed on staging. 'facade machine connect' can only start an existing installation."
  and the tip "Please install it with 'facade machine add staging'." (NET-34)
- You listed devbox a minute ago, so a session is open, and devbox runs an older build. You run `facade start
  --machine devbox codex`. devbox is upgraded first, and its running agents and an Attach you had open there keep
  running (NET-48).
- The same upgrade fails to download. You see the install's error and the manual command, nothing starts, and
  `facade list --machine devbox` and Attach still work over the open session (NET-49).
- A saved machine loses power during `facade screen a3@devbox`. About 30 seconds later OpenSSH gives up and you
  see an error saying the machine session closed (NET-20, NET-21).
- You install a newer build with `install.sh` while agents run. The running daemon hands over, the agents keep
  running and you see the update headline (NET-36, NET-39, NET-40).
- A model calls `start_agent` on a machine that needs a long install. The install finishes, the agent does not
  start, and the model reads `operation_timeout` or that the outcome is unknown (NET-31).
- You resume a session saved on devbox whose CLI is not on devbox's login PATH. You see "Could not resume …
  PROGRAM was not found on PATH." and the file devbox's login shell reads, not that no session matched (NET-52).

### Why it works this way

- A query never installs because that is the product rule since commit `82b042f2f`: "a query never installs or
  upgrades Facade Framework, whether or not it names a machine". Before it, `facade status` could install through
  its per-machine CLI listing after a session dropped (commit `4ed90d946`), and `list --machine` and
  `resume --machine` opened their machine with the wake that installs.
- Machines on the way only wake, without a protocol change: `internal.ensure_route` carries only `wake: bool` and
  its arguments reject unknown fields, so a new field would make older machines on the way refuse it. The
  forwarding machine lowers the attempt itself (`framework/crates/daemon/src/network/connections/wake.rs`
  `passing_through()`, `framework/crates/base/src/protocol/api_v1/daemon/peer.rs`
  `InternalEnsureRouteArgs`, commit `6f5b121e8`).
- The idle close is 10 minutes so that a reply over a connection only one machine can open still comes back
  (`framework/crates/daemon/src/network/activity.rs` `IDLE_DELAY`, commit `228273a5a`). Debug builds let tests set
  it through `FACADE_TEST_SESSION_IDLE_MS` (`framework/crates/daemon/src/network/activity.rs` `idle_delay()`).
- An open session counts as work on both ends because the 10 minutes mean nothing once a daemon exits: before
  commit `0c954b4e7`, a daemon with no agent left after 30 s and took its sessions with it
  (`framework/crates/daemon/src/network/session.rs` `Peer::open()`).
- A start or resume reopens an open session to upgrade because otherwise whether it upgraded depended on whether a
  session happened to be open (commit `46bf81a6b`); a failed upgrade fails it rather than running on the older
  build, the decided option (commit `0edc59821`, `framework/crates/daemon/src/network/connections/saved.rs` `Saved::seen()`).
- `machine connect` only wakes because the install rule names only `machine add`, a start and a resume (commit
  `d6e02007d`, `framework/crates/facade/src/machine/mod.rs` `foreground()`).
- Result waits hold a session because over a one-way connection only one machine can open it, so it must not
  close before the result arrives (`framework/crates/daemon/src/bus/result_waits.rs` module doc).
- A query waits 10 seconds for an awake machine because a remote login environment alone may take 3 seconds and
  a relay adds two hops (`framework/crates/daemon/src/network/directory.rs` `LIST_DEADLINE`, commit `986806fe9`,
  after `facade status` waited 386 seconds in the field).
- In Framework 0.0.3, `facade machine remove` removed saved connections and SSH authorizations. Remembered
  routes had no removal command. After a machine acquired a new ID, `facade list` and `facade status` could
  keep querying the obsolete ID and paths through it even after it vanished from `facade machine list`.
  The same name can belong to a sleeping machine with a valid saved connection. The exact next hop in a
  complete authenticated table lets the daemon retire just the broken remembered paths, including those
  restored from an older store, while keeping the current machine and saved wake paths available (NET-4,
  NET-35). If a query across machines learns that proof while opening its first hop, it drops the retired route from
  the query results as well. An explicit request for that ID still reports the usual error.
- The build is compared when a session opens because that is when the bootstrap reads `facade --version` on the
  other machine and chooses between serving and installing (`framework/crates/daemon/src/network/ssh.rs`
  `Pipes::probe()`).
- `facade status` does not hand the daemon over, so a newer client can look at a running service without
  upgrading it (`framework/crates/facade/src/main.rs` `run()`, commit `c5abc7a28`).

### Not done

- No always-on connections and no automatic reconnect; saved connections open on demand
  (`framework/crates/daemon/src/network/connections/saved.rs` module doc).
- No ping in the machine protocol and no keepalive from the accepting side
  (`framework/crates/daemon/src/network/session.rs` `Peer::read()`).
- No downgrade (`framework/crates/base/src/bootstrap/install/mod.rs` `Bin::should_select()`).
- `facade upgrade` does not upgrade other machines (`framework/crates/facade/src/upgrade.rs` `run()`).
- No install through another machine (a machine in between that still runs 0.0.1 can install on the machine
  behind it), and no install by a query, an operation on a running agent or `machine connect`
  (`framework/crates/daemon/src/network/connections/wake.rs` `passing_through()`,
  `framework/crates/daemon/src/network/machines.rs` `Network::open_route()`).
- A machine in the middle does not keep its own session for a result wait
  (`framework/crates/daemon/src/network/connections/mod.rs` `Connections::hold_route()`).
- No comparison of operation lists between builds (`framework/crates/base/src/protocol/api_v1/daemon/mod.rs`
  `decode_hello_result()`).

Known limits (LIFE-44, SEC-33, SEC-36, SEC-37):

- A manually configured `facade-mcp` cannot connect to a running daemon if `FACADE_HOME` points to the
  same folder through a different path. The same applies to `facade machine serve` if the path given to
  `facade machine add --home` differs from the path the remote daemon uses. For example, `/tmp/facade` and
  `/private/tmp/facade` on macOS can refer to the same folder. Use the exact path the daemon started with. Other
  commands and agents started by Facade Framework are unaffected (LIFE-44). We found this by reading the code and
  have not seen it in use.
- On Windows, `facade machine add --bidirectional` and `facade machine remove --bidirectional` wait for someone to
  answer the Windows permission prompt. There is no time limit. If no one can see the prompt, as can happen over SSH,
  press Ctrl+C and run the command again from an Administrator terminal.
- If someone adds a machine again while `facade machine remove` is still contacting it, the removal deletes the new
  connection too. With `--bidirectional`, it also removes the new key. Wait for the removal to finish, then add the
  machine again. We found this by reading the code and have not seen it in use.

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| NET-1 | WHEN a request needs a machine that no session reaches, THE daemon MUST open the saved connections on its wake path; THE daemon MUST NOT open a saved connection when it starts or reopen one without a request. | `framework/crates/daemon/src/network/connections/saved.rs` `Connections::open_saved_hop()`, `Connections::restore_saved_ssh()` | `framework/tests/tests/machines_sessions.rs` `net_1_16_a_saved_watch_keeps_ssh_open_until_detach_and_idle_dials_nothing` | implemented |
| NET-2 | WHEN an open session reaches the target, THE daemon MUST use it without installing, unless a start or resume must upgrade the target (NET-48). | `framework/crates/daemon/src/network/connections/wake.rs` `Connections::open_route()` | none | implemented |
| NET-3 | WHEN several live routes reach a machine, THE daemon MUST select the shortest, then the lowest first-hop machine ID, and MUST NOT route through a session under recheck. | `framework/crates/daemon/src/network/connections/routes.rs` `preferred()`, `framework/crates/daemon/src/network/connections/topology.rs` `Topology::routable_links()` | `framework/crates/daemon/src/network/connections/mod.rs` `a_new_incoming_session_routes_ahead_of_an_earlier_silent_one`; `framework/tests/tests/machines_routes.rs` `net_3_15_three_machines_switch_routes_and_keep_saved_ssh_diagnostics` | implemented |
| NET-4 | WHEN no live route reaches a machine, THE daemon MUST wake it through its own saved connection, else the shortest route to an online neighbour that saved one, else a remembered route of saved connections. WHEN the complete machine table of a directly authenticated peer shows that it has neither a live direct connection nor a saved connection to a next hop, THE daemon MUST retire the remembered paths that depend on that edge. WHEN persisting a route publication, THE daemon MUST commit its online peers' names, contact times, remembered paths and retirements together. | `framework/crates/daemon/src/network/connections/topology.rs` `Topology::wake_path()`, `Topology::has_broken_hop()`, `Topology::publish()`; `framework/crates/daemon/src/records/store/machines.rs` `Store::remember_topology()` | `framework/tests/tests/machines_routes.rs` `net_4_sec_40_ensure_route_reopens_the_intermediates_saved_hop`, `net_4_a_replaced_home_retires_only_its_broken_remembered_paths`, `framework/tests/tests/machines_versions.rs` `net_4_an_upgraded_home_retires_a_replaced_hop_from_a_released_store`, `framework/tests/tests/machines_routes.rs` `net_4_a_topology_publication_survives_a_daemon_crash_as_one_version`; `framework/crates/daemon/src/network/connections/mod.rs` `a_partial_machine_table_cannot_retire_remembered_paths`, `a_route_event_keeps_its_own_names_and_remembered_paths`; `framework/crates/daemon/src/records/store/machines.rs` `a_topology_batch_reopens_as_one_complete_version` | implemented |
| NET-5 | WHEN a forwarded request arrives, THE daemon MUST refuse it unless its caller matches the session or a route in that session's table, the route starts here, no machine repeats, and every agent target is an exact reference on the destination. | `framework/crates/daemon/src/network/connections/mod.rs` `Connections::receive()`, `validate_request()` | `framework/tests/tests/machines_routes.rs` `dapi_35_net_5_initial_and_live_machine_advertisements_route_exact_calls` | implemented |
| NET-6 | IF a saved connection reaches another machine ID, a machine ID appears with two boot IDs, or a route leads back to this home, THEN THE daemon MUST refuse the session. | `framework/crates/daemon/src/network/connections/mod.rs` `expected()`, `framework/crates/daemon/src/network/connections/topology.rs` `Topology::check_peer()` | `framework/tests/tests/machines_add.rs` `life_7_net_6_a_saved_destination_refuses_a_different_peer_and_keeps_exact_agent_refs` | implemented |
| NET-7 | WHEN the daemon probes a machine, THE daemon MUST run `machine serve --no-start`, MUST NOT start the other daemon or install, and MUST report a stopped daemon as sleeping. | `framework/crates/daemon/src/network/connections/saved.rs` `Connections::saved_attempt()`, `framework/crates/base/src/bootstrap/ssh/mod.rs` `serve_arguments()` | `framework/tests/tests/machines_sessions.rs` `dapi_13_life_11_net_7_28_reachable_list_and_stop_query_awake_peers_without_waking_sleeping_ones` | implemented |
| NET-8 | WHEN the daemon wakes a machine, THE daemon MUST start the build installed there and MUST NOT install or upgrade it. | `framework/crates/daemon/src/network/connections/wake.rs` `Connections::open_route()`, `framework/crates/daemon/src/network/machines.rs` `Network::open_route()` | `framework/tests/tests/machines_versions.rs` `dapi_15_net_8_25_status_wakes_saved_machines_without_installing` | implemented |
| NET-9 | WHEN a start or a resume opens a direct route to its target, or finds it connected directly with an older build (NET-48), THE daemon MUST use the full wake, installing its own build where Facade Framework is missing and upgrading an older build. | `framework/crates/daemon/src/network/machines.rs` `Network::open_route()`, `framework/crates/base/src/bootstrap/ssh/mod.rs` `bootstrap_action()` | `framework/tests/tests/machines_versions.rs` `dapi_15_net_9_11_25_42_ovr_7_sec_40_a_query_that_names_a_machine_installs_nothing`, `dapi_36_net_9_10_ovr_7_sec_40_a_start_through_another_machine_installs_nothing_behind_it`, `dapi_44_net_9_48_ovr_7_start_58_a_start_upgrades_an_older_machine_it_is_already_connected_to` | implemented |
| NET-10 | WHEN a route has more than one hop, THE daemon MUST open the first hop, and every forwarding machine MUST open the next hop, without installing or upgrading. | `framework/crates/daemon/src/network/connections/wake.rs` `passing_through()`, `Connections::open_route()`, `framework/crates/daemon/src/network/connections/mod.rs` `Connections::receive()` | `framework/tests/tests/machines_versions.rs` `dapi_36_net_9_10_ovr_7_sec_40_a_start_through_another_machine_installs_nothing_behind_it` | implemented |
| NET-11 | IF Facade Framework is missing and the request may not install, THEN THE daemon MUST answer `not_found` with `unreached: not_installed` and the sentence that names what installs it. | `framework/crates/daemon/src/network/ssh.rs` `Pipes::open()` | `framework/tests/tests/machines_versions.rs` `dapi_15_net_9_11_25_42_ovr_7_sec_40_a_query_that_names_a_machine_installs_nothing`; `framework/crates/facade/src/errors.rs` `a_query_without_an_installation_says_what_installs_it` | implemented |
| NET-12 | IF the machine being dialed runs a newer build, THEN THE dialing side MUST refuse the session for every way of opening, saying to upgrade local Facade Framework. | `framework/crates/base/src/bootstrap/ssh/mod.rs` `bootstrap_action()`, `framework/crates/daemon/src/network/ssh.rs` `Pipes::open()` | `framework/tests/tests/machines_add.rs` `net_12_ovr_7_ssh_refuses_a_newer_remote_home_before_serving`; `framework/crates/daemon/src/network/directory.rs` `a_name_not_found_keeps_the_unsearched_machines_on_the_wire` | implemented |
| NET-13 | WHILE an attempt on a saved connection runs, THE daemon MUST queue other requests on it, answer a stronger waiter with a weaker attempt's success unless a start or resume would get an older build (NET-50), and retry once for the strongest waiter after a weaker attempt fails. | `framework/crates/daemon/src/network/connections/saved.rs` `Connections::queue_saved()`, `answer_failed()`, `Saved::seen()` | `framework/crates/daemon/src/network/connections/saved.rs` `a_failed_attempt_answers_weaker_waiters_and_retries_for_the_strongest`; `framework/tests/tests/machines_versions.rs` `dapi_44_net_13_50_ovr_7_a_start_behind_a_query_s_connection_still_upgrades_the_older_machine` | implemented |
| NET-14 | WHILE a saved connection's last failure needs SSH interaction, THE daemon MUST fail every wake on it at once with that error. A local person MUST receive guidance to repeat `facade machine add` with the saved SSH options and remote home. Probes MUST still run. | `framework/crates/daemon/src/network/connections/saved.rs` `Connections::queue_saved()`, `framework/crates/daemon/src/network/ssh.rs` `FailedAttempt::for_caller()` | `framework/tests/tests/machines_routes.rs` `net_14_a_first_hop_that_needs_a_login_names_the_machine_behind_it`; `framework/crates/daemon/src/network/ssh.rs` `a_saved_login_refusal_exposes_only_its_safe_cause` | implemented |
| NET-15 | WHEN the daemon opens a route, THE daemon MUST bound each login, serve and handshake step by 10 s, MUST NOT bound the whole opening or the install step, and MUST let the attempt finish after its caller stops waiting. WHEN saved SSH setup fails, THE daemon MUST map SSH diagnostics to fixed causes. THE local person's saved login diagnostic MUST name the machine and saved SSH address, report the cause or missing reply, and give repair guidance as appropriate (NET-14, SEC-13). WHEN the Facade deadline expires, THE diagnostic MUST give the time allowed. | `framework/crates/daemon/src/network/wire.rs` `in_time()`, `framework/crates/daemon/src/network/ssh.rs` `Pipes::prepare()`, `FailedAttempt::describe_saved_login()`, `framework/crates/daemon/src/network/session.rs` `SshCause::classify_native()`, `framework/crates/daemon/src/network/connections/saved.rs` `Connections::start_attempt()`, `Connections::saved_failed()` | `framework/crates/daemon/src/network/ssh.rs` `a_saved_login_timeout_names_the_machine_and_address_for_the_person`, `saved_login_diagnostics_match_the_cause_and_stage`; `framework/tests/tests/machines_routes.rs` `net_3_15_three_machines_switch_routes_and_keep_saved_ssh_diagnostics`, `net_15_sec_13_a_failed_first_hop_names_the_machine_and_the_machine_in_between` | implemented |
| NET-16 | WHILE a request is in flight, an Attach watch is open, `machine connect` holds the session or a table update crosses it, THE daemon MUST keep the session open and count it as work. | `framework/crates/daemon/src/network/session.rs` `Peer::start_request()`, `Incoming::serve()`, `Peer::begin_foreground()`, `Peer::hold_table_sync()` | `framework/tests/tests/machines_sessions.rs` `net_1_16_a_saved_watch_keeps_ssh_open_until_detach_and_idle_dials_nothing`, `dapi_4_net_16_34_a_foreground_connection_keeps_both_daemons_awake_until_it_closes`, `net_16_a_machine_table_sync_gives_an_idle_machine_and_its_session_30_seconds_again` | implemented |
| NET-17 | WHILE a `send -r` waits for its reply or a remote start owes its start result, THE daemon MUST keep its session on the route open, up to 300 s on the recipient's side and 180 s for a start result, and MUST NOT count that hold itself as daemon work; the open session counts (NET-51). | `framework/crates/daemon/src/bus/delivery/mod.rs` `Bus::admit_send()`, `framework/crates/daemon/src/control/start.rs` `Control::start()`, `framework/crates/daemon/src/bus/result_waits.rs` `ResultWaits::keep()`, `framework/crates/daemon/src/network/session.rs` `Peer::hold_open()` | `framework/tests/tests/machines_sessions.rs` `msg_46_net_17_a_one_way_send_waiting_for_a_late_reply_keeps_its_session`; `framework/crates/daemon/src/bus/result_waits.rs` `a_start_result_is_waited_for_a_start_and_a_send` | implemented |
| NET-18 | WHEN nothing has held a session for 10 minutes, THE daemon MUST close it. | `framework/crates/daemon/src/network/activity.rs` `IDLE_DELAY`, `idle_delay()`, `Activity::reap()` | `framework/crates/daemon/src/network/activity.rs` `a_session_stays_open_ten_minutes_after_its_last_work` | implemented |
| NET-19 | WHEN a session opens, THE daemon MUST start that end's own idle timer; WHEN it closes, THE daemon MUST keep the saved connection's settings. | `framework/crates/daemon/src/network/connections/mod.rs` `Registered::activate_with_saved()`, `Connections::withdraw_link()` | `framework/tests/tests/machines_sessions.rs` `life_39_net_19_20_23_51_an_idle_on_demand_session_and_idle_daemons_end_on_time` | implemented |
| NET-20 | THE dialing side MUST pass `ServerAliveInterval=10` and `ServerAliveCountMax=3` to OpenSSH, and THE daemon MUST NOT reset an idle timer for keepalives. | `framework/crates/base/src/bootstrap/ssh/mod.rs` `connection_args()`, `framework/crates/daemon/src/network/activity.rs` `Activity::hold()` | `framework/tests/tests/machines_add.rs` `net_20_ssh_arguments_for_add_connect_and_saved_sessions`, `framework/tests/tests/machines_sessions.rs` `life_39_net_19_20_23_51_an_idle_on_demand_session_and_idle_daemons_end_on_time` | implemented |
| NET-21 | WHEN a session closes, THE daemon MUST fail its waiting requests as not executed if unsent and outcome unknown if sent, MUST NOT reconnect by itself, and MUST forward a send with a request ID once more after an outcome-unknown failure. | `framework/crates/daemon/src/network/session.rs` `Peer::close()`, `framework/crates/daemon/src/bus/delivery/mod.rs` `Bus::admit_send()` | `framework/tests/tests/machines_agents.rs` `dapi_40_net_21_raw_input_on_a_cut_peer_link_reports_unknown_and_arrives_once`, `framework/tests/tests/machines_messages.rs` `msg_45_net_21_a_cross_machine_send_replays_its_original_settlement_after_reconnect` | implemented |
| NET-22 | WHEN a daemon exits for being idle, which happens only with no machine session open (NET-51), THE daemon MUST send `machine.sleeping` to every peer still linked, and THE peer MUST mark it sleeping. | `framework/crates/daemon/src/network/connections/mod.rs` `Connections::announce_sleeping()`, `framework/crates/daemon/src/network/connections/topology.rs` `Topology::observe_sleeping()`, `framework/crates/daemon/src/records/lifecycle/mod.rs` `Lifecycle::exit_when_idle()` | none | implemented |
| NET-23 | WHEN 30 s pass with no counted work, no listed Guest, no running agent, no busy keeper and no screen checkpoint, THE daemon MUST exit; an open machine session MUST count as work, and a result hold MUST NOT. | `framework/crates/daemon/src/records/lifecycle/mod.rs` `Lifecycle::exit_when_idle()`, `framework/crates/daemon/src/control/mod.rs` `holds_agents()`, `framework/crates/daemon/src/access/server/connection.rs` `serve()`, `framework/crates/daemon/src/network/session.rs` `Peer::open()` | `framework/tests/tests/lifecycle.rs` `the_services_exit_when_idle_and_the_records_survive`; `framework/tests/tests/machines_sessions.rs` `net_23_an_editor_keeps_its_daemon_while_an_idle_on_demand_session_closes`, `life_39_net_19_20_23_51_an_idle_on_demand_session_and_idle_daemons_end_on_time` | implemented |
| NET-24 | WHEN a person asks for status, a CLI listing or the resume list, or a model lists agents, THE daemon MUST wake each machine asked; WHEN a person or the editor lists running agents, THE daemon MUST only probe; WHEN a query names one machine, THE daemon MUST wake it. | `framework/crates/daemon/src/network/directory.rs` `Query::wakes()`, `Network::query_agents()` | `framework/crates/daemon/src/network/directory.rs` `a_query_wakes_the_machines_for_a_person_or_a_model_s_list` | implemented |
| NET-25 | WHEN any query runs, THE daemon MUST NOT install or upgrade Facade Framework on any machine. | `framework/crates/daemon/src/network/machines.rs` `Network::open_route()`, `framework/crates/daemon/src/network/directory.rs` `Network::query_machine_states()` | `framework/tests/tests/machines_versions.rs` `dapi_15_net_8_25_status_wakes_saved_machines_without_installing`, `dapi_15_net_9_11_25_42_ovr_7_sec_40_a_query_that_names_a_machine_installs_nothing` | implemented |
| NET-26 | WHEN a queried machine is awake, THE daemon MUST wait at most 10 s for its answer; WHEN `list_agents` runs, THE relay MUST take the roster 2 s before the tool's 10 s with the machines that answered. | `framework/crates/daemon/src/network/directory.rs` `LIST_DEADLINE`, `framework/crates/daemon/src/access/mcp/verified_tools.rs` `list()` | `framework/tests/tests/machines_sessions.rs` `net_26_list_agents_answers_in_time_when_a_machine_never_answers`, `net_26_status_lists_other_machines_when_one_session_stops_answering`, `dapi_16_life_23_net_26_resume_lists_other_machines_when_one_session_stops_answering` | implemented |
| NET-27 | WHEN an agent is named `a3@X`, THE daemon MUST NOT contact X to resolve it; WHEN named `name@X`, THE daemon MUST wake X and read its records; WHEN named alone, THE daemon MUST probe without waking and, finding nothing, MUST name the machines it did not search. | `framework/crates/daemon/src/network/directory.rs` `Network::addressed_agent()`, `name_unsearched()` | `framework/crates/daemon/src/network/directory.rs` `a_name_not_found_names_the_sleeping_machines_it_skipped`; `framework/tests/tests/machines_versions.rs` `life_4_6_net_27_bare_agent_names_find_peers_over_a_saved_route` | implemented |
| NET-28 | WHEN a person stops all agents in a scope, THE daemon MUST probe the scope's machines and MUST NOT wake any. | `framework/crates/daemon/src/control/stop.rs` `Control::stop()` | `framework/tests/tests/machines_sessions.rs` `dapi_13_life_11_net_7_28_reachable_list_and_stop_query_awake_peers_without_waking_sleeping_ones` | implemented |
| NET-29 | WHEN any operation other than `machine add`, a start on X or a resume onto X needs X, THE daemon MUST open X without installing or upgrading; the receipt read of an expired start is such an operation. | `framework/crates/daemon/src/network/machines.rs` `Network::open_route()`, `framework/crates/daemon/src/access/calls.rs` `Access::agent_operation()`, `framework/crates/daemon/src/access/topics.rs` `Access::watch_remote_screen()`, `framework/crates/daemon/src/network/directory.rs` `Network::forward_start_receipt()` | `framework/tests/tests/machines_versions.rs` `dapi_15_life_6_net_29_ovr_7_operations_on_an_older_machine_s_agent_do_not_upgrade_it` | implemented |
| NET-30 | WHEN a send needs another machine, THE daemon MUST open the route within the send's deadline: the Shell's `--timeout` (30 s by default, 1 to 300 s) or 29.5 s for a model. | `framework/crates/daemon/src/bus/delivery/mod.rs` `Bus::admit_send()`, `framework/crates/facade/src/arguments.rs` `send_timeout()`, `framework/crates/daemon/src/access/mcp/message_tools.rs` `send_verified()` | none | implemented |
| NET-31 | WHEN a model's `start_agent` names another machine, THE daemon MUST wake it without a time limit and, IF the 30 s window has passed, THEN MUST only read an earlier receipt of the same call, over a route opened by a wake only. | `framework/crates/daemon/src/control/start.rs` `Control::start()`, `framework/crates/daemon/src/network/directory.rs` `Network::forward_start_receipt()` | `framework/tests/tests/takeover_messages.rs` `net_31_a_remote_start_replayed_after_its_deadline_answers_only_a_saved_receipt` | implemented |
| NET-32 | WHEN a notice, a start result or a reply to `send -r` must reach another machine, THE daemon MUST open the route as a send does and, IF none opens before the delivery time, THEN MUST fail once and log it. | `framework/crates/daemon/src/bus/delivery/mod.rs` `Bus::routed_call()` | `framework/tests/tests/machines_sessions.rs` `net_32_background_notices_open_a_saved_connection_after_the_idle_close`, `msg_27_net_32_a_one_way_notice_without_a_connection_is_dropped_and_logged_once` | implemented |
| NET-33 | WHEN a person runs `machine add`, THE Shell MUST log in (batch mode first), install or upgrade the other machine to its build, save the connection, and print the one-way note unless `--bidirectional` saves a return connection. WHEN the verified machine ID matches a saved connection, THE daemon MUST update that connection. | `framework/crates/facade/src/machine/mod.rs` `add()`, `framework/crates/facade/src/machine/login.rs` `bootstrap_ssh()`, `framework/crates/facade/src/machine/admin.rs` `one_way_note()`, `link()`, `framework/crates/daemon/src/records/store/machines.rs` `Store::save_verified_ssh()` | `framework/tests/tests/machines_add.rs` `net_33_an_authenticated_batch_readd_updates_the_same_saved_machine`, `net_33_sec_31_35_a_one_way_add_says_how_to_keep_a_connection_open`, `net_33_sec_32_34_37_38_bidirectional_add_proves_each_key_then_removes_only_the_paired_authorizations` | implemented |
| NET-34 | WHILE `machine connect` runs, THE daemons on both ends MUST hold the session as foreground and stay awake; THE Shell MUST serve the build installed on the other machine without installing or upgrading it and, IF Facade Framework is missing there, THEN MUST fail naming `facade machine add`. | `framework/crates/facade/src/machine/mod.rs` `foreground()`, `framework/crates/facade/src/machine/login.rs` `bootstrap_ssh()`, `machine_command_tip()`, `framework/crates/daemon/src/network/connections/mod.rs` `Connections::handshake()` | `framework/tests/tests/machines_sessions.rs` `dapi_4_net_16_34_a_foreground_connection_keeps_both_daemons_awake_until_it_closes`, `framework/tests/tests/machines_versions.rs` `dapi_15_37_net_34_ovr_7_shell_19_a_foreground_connection_installs_nothing` | implemented |
| NET-35 | WHEN a person lists machines, THE Shell MUST use the local table only; WHEN a person removes one, THE Shell MUST log in only over the saved connection to it, and MUST NOT install anything. | `framework/crates/daemon/src/network/machines.rs` `Network::remove_machine()`, `framework/crates/facade/src/machine/roster.rs` `remove()`, `remove_both()`, `framework/crates/facade/src/machine/admin.rs` `remove_over_ssh()` | `framework/tests/tests/machines_sessions.rs` `net_35_cold_roster_and_local_lists_never_use_a_saved_ssh_route`, `framework/tests/tests/machines_add.rs` `net_35_daemon_and_shell_remove_only_the_selected_saved_route`, `authorization::net_35_sec_36_a_plain_remove_takes_this_machine_s_key_back_and_says_what_it_did`, `authorization::net_35_sec_37_bidirectional_remove_confirms_peer_identity_before_revoking_remote_authorization` | implemented |
| NET-36 | THE launchers, a handover, the installers and `facade upgrade` MUST move only to a newer build and MUST NOT move from a release to a development build. | `framework/crates/base/src/bootstrap/install/mod.rs` `Bin::should_select()`, `refuse_over_release()`, `framework/crates/base/src/platform/build.rs` `takes_over()`, `framework/crates/daemon/src/records/lifecycle/takeover.rs` `Lifecycle::prepare_takeover()`, `framework/crates/facade/src/upgrade.rs` `run()` | `framework/tests/tests/takeover.rs` `life_43_net_36_the_daemon_refuses_a_takeover_by_an_equal_or_older_build`, `life_43_net_36_37_a_development_build_does_not_replace_a_release`, `framework/tests/tests/install.rs` `net_36_upgrade_skips_download_when_neither_product_tag_is_newer` | implemented |
| NET-37 | WHEN a command's build is newer than the running daemon's and NET-36 permits the replacement, THE Shell MUST ask it to hand over, except `facade status` without an agent; WHEN older, THE Shell MUST use the daemon as it is. IF a development build would replace an older release selected or running in the home, THEN THE Shell MUST refuse the command before starting any service or requesting a handover and MUST tell the person to set `FACADE_HOME`. | `framework/crates/facade/src/daemon_client.rs` `connect_with_takeover()`, `framework/crates/facade/src/main.rs` `run()` | `framework/tests/tests/takeover.rs` `life_43_net_37_a_newer_build_s_command_takes_over_while_agents_run`, `net_37_a_newer_build_s_status_reports_the_running_service_without_upgrading_it`, `net_37_an_older_build_s_command_and_server_work_with_the_running_facade`, `life_43_net_36_37_a_development_build_does_not_replace_a_release` | implemented |
| NET-38 | WHEN asked to hand over, THE daemon MUST refuse before any change unless the build is newer, a daemon API is shared and, with agents running, the keeper's API is supported. | `framework/crates/daemon/src/records/lifecycle/takeover.rs` `Lifecycle::prepare_takeover()` | `framework/tests/tests/takeover.rs` `dapi_42_net_38_v1_takeover_refuses_disjoint_daemon_and_keeper_sets_before_installing` | implemented |
| NET-39 | WHILE a handover drains, THE daemon MUST answer new calls `upgrading`, give calls under way 3 s, keep sends for the next daemon and leave agents running in the keeper. | `framework/crates/daemon/src/records/lifecycle/takeover.rs` `Lifecycle::hand_over()`, `framework/crates/daemon/src/records/lifecycle/mod.rs` `Lifecycle::settle()` | `framework/tests/tests/takeover_messages.rs` `net_39_a_call_made_while_the_daemon_before_drains_is_refused_and_repeated_at_the_next_daemon`, `framework/tests/tests/takeover.rs` `life_43_net_39_a_start_a_stop_and_a_type_under_way_finish_before_the_takeover_ends`, `arch_20_net_39_term_8_an_attached_terminal_reconnects_through_a_takeover_and_its_keys_arrive_once` | implemented |
| NET-40 | WHEN an installer runs, THE installer MUST verify the SHA-256 and the BUILD before any change, then select the build with `facade daemon --takeover` or `--install-only`. | `framework/install.sh` `read_build`, `framework/install.ps1` `Read-Build`, `framework/crates/facade/src/daemon_client.rs` `takeover()` | `ci/test_native_install.py` `test_wrong_build_pin_is_refused_before_home_selection` | implemented |
| NET-41 | WHEN a person runs `facade upgrade`, THE Shell MUST change only this machine, pick a newer release or the given newer version, and run its installer pinned to that BUILD without PATH changes. | `framework/crates/facade/src/upgrade.rs` `run()`, `install_version()`, `framework/crates/base/src/bootstrap/installer/mod.rs` `upgrade_command()` | `framework/tests/tests/install.rs` `net_41_a_fixed_upgrade_resolves_the_tagged_build_and_pins_it`, `net_41_a_fixed_upgrade_keeps_a_newer_build_selected_in_the_home` | implemented |
| NET-42 | WHEN Facade Framework is installed over SSH, THE other machine MUST download and run the installer pinned to the dialing machine's BUILD in its own home with `--no-path`; IF that fails, THEN THE error MUST end with the manual install command. | `framework/crates/base/src/bootstrap/ssh/mod.rs` `bootstrap_command()`, `remote_install_command()`, `framework/crates/daemon/src/network/ssh.rs` `Pipes::open()` | `framework/tests/tests/machines_versions.rs` `dapi_15_net_9_11_25_42_ovr_7_sec_40_a_query_that_names_a_machine_installs_nothing` | implemented |
| NET-43 | WHERE the machine runs Windows, THE launchers MUST be copies renamed aside while in use, and SSH logins MUST NOT use connection sharing. | `framework/crates/base/src/bootstrap/install/windows.rs` `Bin::link_launchers()`, `framework/crates/base/src/bootstrap/ssh/mod.rs` `ssh_supports_control_master()` | `framework/tests/tests/install.rs` `net_43_a_windows_upgrade_refuses_temp_inside_the_selected_home` | implemented |
| NET-44 | WHEN a command starts a sleeping home and NET-36 allows the command's build to replace the selected build, THE Shell MUST install and select the command's build first. | `framework/crates/base/src/bootstrap/start/mod.rs` `start_keeper()` | `framework/tests/tests/commands.rs` `facade_runs_from_its_build_s_folder_and_runs_name_the_launchers` | implemented |
| NET-45 | THE local machine MUST change build only through an installer, `facade upgrade` or a newer command run here, or another machine's `machine add`, start or resume onto it over a direct connection. | `framework/crates/daemon/src/network/machines.rs` `Network::open_route()`, `framework/crates/facade/src/machine/login.rs` `bootstrap_ssh()`, `framework/crates/facade/src/daemon_client.rs` `connect_with_takeover()` | none | implemented |
| NET-46 | WHEN an SSH session opens, THE dialing machine MUST compare builds, and THE accepting machine MUST check only the API version and the IDs; WHEN a start or resume targets a directly connected machine, THE daemon MUST compare the build its session reported. | `framework/crates/daemon/src/network/ssh.rs` `Pipes::open()`, `framework/crates/daemon/src/network/connections/topology.rs` `Topology::check_peer()`, `Topology::runs_older()` | none | implemented |
| NET-47 | THE daemon MUST offer and accept machine API v1 only and MUST refuse a call or a field it does not know when it decodes the request. | `framework/crates/daemon/src/network/wire.rs` `introduce()`, `framework/crates/daemon/src/access/calls.rs` `Access::serve_target()`, `framework/crates/base/src/protocol/api_v1/daemon/peer.rs` `InternalEnsureRouteArgs` | `framework/tests/tests/machines_add.rs` `net_47_machine_serve_refuses_invalid_v1_offers_before_opening_the_daemon`, `framework/tests/tests/machines_messages.rs` `net_47_a_v1_peer_without_notice_support_keeps_the_link` | implemented |
| NET-48 | WHEN a start or resume targets a machine connected directly, with a saved connection from here and an older build, THE daemon MUST reopen the saved connection with the full wake instead of using the open session; queries and operations on running agents MUST keep using the open session. | `framework/crates/daemon/src/network/connections/topology.rs` `Topology::runs_older()`, `framework/crates/daemon/src/network/connections/wake.rs` `Connections::open_route()`, `framework/crates/daemon/src/network/connections/saved.rs` `Connections::queue_saved()` | `framework/tests/tests/machines_versions.rs` `dapi_44_net_9_48_ovr_7_start_58_a_start_upgrades_an_older_machine_it_is_already_connected_to` | implemented |
| NET-49 | IF the upgrade of NET-48 fails or leaves the build older, THEN THE daemon MUST fail the start or resume with the install's error, MUST NOT run it on the older build, and MUST keep the open session serving; a later start or resume MUST try again. | `framework/crates/daemon/src/network/connections/saved.rs` `Connections::saved_failed()`, `Saved::seen()`, `Saved::opened()` | `framework/tests/tests/machines_versions.rs` `dapi_44_net_49_ovr_7_a_start_whose_upgrade_fails_says_why_and_the_open_session_still_serves` | implemented |
| NET-50 | WHEN a weaker attempt or another connection reaches an older machine while a start or resume waits on its saved connection, THE daemon MUST NOT answer that waiter with the older build and MUST start the full wake for it. | `framework/crates/daemon/src/network/connections/saved.rs` `Saved::seen()`, `Connections::adopt_saved()`, `framework/crates/daemon/src/network/connections/mod.rs` `Registered::activate_with_saved()` | `framework/tests/tests/machines_versions.rs` `dapi_44_net_13_50_ovr_7_a_start_behind_a_query_s_connection_still_upgrades_the_older_machine` | implemented |
| NET-51 | WHILE a machine session is open, THE daemons on both ends MUST count it as work, so that each one's 30 s idle exit starts only after it closes. | `framework/crates/daemon/src/network/session.rs` `Peer::open()`, `Peer::close()`, `framework/crates/daemon/src/lib.rs` `start_and_serve()` | `framework/crates/daemon/src/network/session.rs` `an_open_session_is_its_daemons_work_until_its_idle_close`; `framework/tests/tests/machines_sessions.rs` `life_39_net_19_20_23_51_an_idle_on_demand_session_and_idle_daemons_end_on_time` | implemented |
| NET-52 | WHEN a resume names a saved session or an ended agent whose CLI is not on the PATH, THE daemon MUST fail with `program_not_on_path` and, WHERE the PATH came from the login shell, name the file that shell reads; THE Shell MUST print "Could not resume" with that advice. | `framework/crates/daemon/src/control/resume.rs` `Control::saved_candidates()`, `resume_environment()`, `framework/crates/kernel/src/runtime/runs/preparation/program.rs` `ProgramRequest::command()`, `framework/crates/facade/src/errors.rs` `agent_failure()` | `framework/tests/tests/machines_agents.rs` `dapi_22_life_24_27_28_net_52_start_59_a_resume_from_another_machine_says_its_cli_is_missing_from_the_login_shell_s_path` | implemented |
| NET-53 | WHEN a stamped build's saved Unix command login uses an exec command of at most 8 KiB, THE initiator MUST put the bootstrap in the exec command and send the expected machine ID, v1 hello and first table in the first stdin. WHEN the installed build matches, THE peers MUST verify the IDs and confirm both initial tables before dispatching requests. WHEN the installed build differs, THE bootstrap MUST discard the prefetched input and wait for the ordinary decision. WHEN the initiator's build ID has no source stamp or the exec command exceeds the limit, IT MUST use the sequential bootstrap. | `framework/crates/base/src/bootstrap/ssh/mod.rs` `cold_unix_bootstrap_command()`, `framework/crates/daemon/src/network/ssh.rs` `Pipes::open()`, `framework/crates/daemon/src/network/wire.rs` `initial_frames()`, `exchange_tables()`, `framework/crates/facade/src/machine/connection.rs` `serve_stdio()` | `framework/crates/base/tests/home_ssh.rs` `a_cold_unix_bootstrap_reports_before_receiving_stdin`, `an_oversize_unix_bootstrap_uses_the_sequential_login`; `framework/tests/tests/machines_add.rs` `net_53_a_saved_default_home_uses_one_ssh_login_after_daemon_restart`, `net_53_an_unstamped_build_uses_the_sequential_ssh_bootstrap` | implemented |
| NET-54 | WHEN an authenticated saved dial opens a session, THE daemon MUST remember its reader for later dials. IF the early bootstrap or a saved reader fails before identifying the login, THE attempt MUST try the sequential bootstrap once before issuing a build decision or forwarded request. A saved hint requires fresh discovery. | `framework/crates/daemon/src/network/ssh.rs` `discover_reader()`, `Pipes::prepare()`, `framework/crates/daemon/src/network/connections/mod.rs` `Registered::activate_with_saved()`, `framework/crates/daemon/src/records/store/machines.rs` `Store::remember_ssh_reader()` | `framework/tests/tests/machines_add.rs` `net_54_a_saved_reader_is_replaced_after_the_login_shell_changes`, `net_54_a_first_cold_dial_can_use_the_sequential_login` | implemented |
| NET-55 | WHEN a background agents watch uses a new machine session, THE daemon MUST wait until the first foreground reply is read or queued, or 500 ms have elapsed since session activation with no foreground request in flight, or 3 s have elapsed since session activation. | `framework/crates/daemon/src/network/connections/mod.rs` `Connections::watch_with_observer()`, `framework/crates/daemon/src/network/session.rs` `Peer::wait_for_agent_watch()` | `framework/crates/daemon/src/network/connections/mod.rs` `the_first_send_answers_before_the_agents_watch`, `framework/crates/daemon/src/network/session.rs` `the_agents_watch_starts_after_the_idle_grace`, `the_agents_watch_waits_past_the_grace_for_a_reply_in_flight`, `the_agents_watch_starts_when_the_request_in_flight_is_abandoned`, `the_agents_watch_starts_at_the_cap_without_a_reply`, `framework/tests/tests/machines_sessions.rs` `dapi_19_net_55_an_idle_route_syncs_active_and_ended_agent_records` | implemented |
| NET-56 | WHERE the platform is Windows, WHEN a command running in session 0 starts a sleeping home and a signed-in session belongs to the same account SID, THE Shell MUST select the programs, then start the services in that session through the one-shot scheduled task of SEC-46, which runs the selected build's `facade daemon --detach` through its `conpty\OpenConsole.exe --headless`; THE Shell MUST follow that start through the startup records and MUST delete the task once the start is underway or 10 seconds have passed. IF no such session exists, the task cannot be created or run, or no start is underway within 10 seconds, THEN THE Shell MUST start the keeper in its own login, and where the task failed it MUST record why in the startup attempt for the daemon (START-65) and, unless the command is `machine serve` or SSH administration, say why on stderr. | `framework/crates/base/src/bootstrap/start/mod.rs` `start_keeper()`, `framework/crates/base/src/bootstrap/start/desktop.rs` `start_in_desktop()`, `own_desktop_session()`, `taken_over()`; `framework/crates/base/src/bootstrap/service/startup/mod.rs` `Attempt::note_desktop_failure`; `framework/crates/facade/src/daemon_client.rs` `StartedKeeper::check`, `StartedKeeper::finish`, `shell_connection()`; `framework/crates/facade/src/main.rs` `run` | `framework/crates/base/src/bootstrap/start/desktop.rs` `net_56_only_a_signed_in_session_of_the_same_account_is_chosen`, `net_56_task_scheduler_takes_the_task_and_deletes_it`; `framework/tests/tests/lifecycle.rs` `net_56_a_command_without_a_desktop_has_the_desktop_start_the_services`, `net_56_a_failed_desktop_start_says_why`, `net_56_a_daemon_that_answers_first_does_not_lose_the_reason` | implemented |
| NET-57 | WHERE the platform is Windows, WHEN the daemon prepares a run's environment, THE daemon MUST replace the `SSH_CLIENT`, `SSH_CONNECTION` and `SSH_TTY` that the starting command sent with its own values, and leave out those it does not have. | `framework/crates/base/src/platform/system/mod.rs` `replace_logon_variables()`; `framework/crates/kernel/src/runtime/runs/preparation/environment.rs` `build()` | `framework/crates/base/src/platform/system/mod.rs` `net_57_a_run_has_its_daemon_s_ssh_variables`; `framework/crates/kernel/src/runtime/runs/preparation/environment.rs` `net_57_a_run_has_the_daemon_s_ssh_variables_on_windows` | implemented |
| NET-58 | WHERE the platform is macOS or Linux, WHEN the daemon uses a saved SSH connection, THE daemon MUST first ensure that the Facade home's private control folder exists and pass OpenSSH a `ControlPath` in that folder. IF the daemon cannot create the folder or verify that it is private, THEN THE daemon MUST log the reason and proceed without setting `ControlMaster` or `ControlPath`. WHEN the daemon exits, THE daemon MUST remove the folder if it is empty and MUST leave it in place otherwise. | `framework/crates/base/src/bootstrap/ssh/mod.rs` `ssh_control_dir()`, `remove_ssh_control_dir()`; `framework/crates/daemon/src/network/connections/mod.rs` `Connections::control_dir()`; `framework/crates/daemon/src/records/lifecycle/mod.rs` `remove_endpoints_and_exit()` | `framework/crates/base/src/bootstrap/ssh/mod.rs` `net_58_the_control_folder_is_made_again_and_removed_only_when_empty`; `framework/tests/tests/machines_sessions.rs` `net_58_a_saved_connection_survives_a_cleaned_tmp_and_leaves_no_folder` | implemented |

### Invariants

- A query or an operation on a running agent never installs or upgrades: both open routes only with a probe or
  the wake (`framework/crates/base/src/bootstrap/ssh/mod.rs` `RemoteStart`;
  `framework/crates/daemon/src/network/machines.rs` `Network::open_route()`).
- Only starts, resumes and the query before a resume ask `Network::open_route()` for a full wake (`WakeOrInstall`).
  `passing_through()` rules out installation and upgrades on every machine except the target of a direct route
  (`framework/crates/daemon/src/network/connections/wake.rs`).
- An open session's build is compared only for a start or resume onto a directly connected machine; every other
  request uses it as it is (`framework/crates/daemon/src/network/connections/topology.rs` `Topology::runs_older()`).
- A start or resume that needs an install never runs on an older build: it gets the upgraded route or the
  install's error (`framework/crates/daemon/src/network/connections/saved.rs` `Saved::seen()`).
- A daemon with an open machine session does not exit for being idle
  (`framework/crates/daemon/src/network/session.rs` `Peer::open()`).
- A machine whose daemon sleeps runs no agents (`framework/crates/daemon/src/control/mod.rs` `holds_agents()`).
- Every forwarded agent target is an exact reference on the destination
  (`framework/crates/daemon/src/network/connections/mod.rs` `validate_request()`).
- A saved connection has at most one attempt in flight (`framework/crates/daemon/src/network/connections/saved.rs`
  `Connections::queue_saved()`).
- A session's idle timer runs only while nothing holds it (`framework/crates/daemon/src/network/activity.rs`
  `Activity::hold()`).
- A machine ID has one boot ID across all live paths (`framework/crates/daemon/src/network/connections/routes.rs`
  `LiveIdentities::observe()`).
- Builds only move forward (`framework/crates/base/src/bootstrap/install/mod.rs` `Bin::should_select()`).

### Change guide

- Which route a request takes: `framework/crates/daemon/src/network/machines.rs` (`Network::open_route()`),
  `framework/crates/daemon/src/network/directory.rs` (`Query::wakes()`, `Network::query_agents()`),
  `framework/crates/base/src/bootstrap/ssh/mod.rs` (`RemoteStart`).
- What a wake may do on the other machine: `framework/crates/daemon/src/network/connections/saved.rs`
  (`Connections::saved_attempt()`), `framework/crates/daemon/src/network/ssh.rs` (`Pipes::open()`),
  `framework/crates/base/src/bootstrap/ssh/mod.rs` (`bootstrap_action()`, `bootstrap_command()`). The Shell's own
  logins are in `framework/crates/facade/src/machine/login.rs` (`bootstrap_ssh()`).
- Anything sent between machines: follow the compatibility review in `docs/framework/islands/engineering.md`; v1
  arguments reject unknown fields (`framework/crates/base/src/protocol/api_v1/daemon/peer.rs`), and
  `docs/framework/spec/interfaces/daemon-api.md` lists the operations.
- Session life: `framework/crates/daemon/src/network/activity.rs` and `framework/crates/daemon/src/network/session.rs`.
  Scenario tests set `FACADE_TEST_SESSION_IDLE_MS` in each test home (`framework/tests/src/home.rs`).
- Install and upgrade: `framework/install.sh`, `framework/install.ps1`, `framework/crates/base/src/bootstrap/install/mod.rs`,
  `framework/crates/daemon/src/records/lifecycle/takeover.rs`, `framework/crates/facade/src/upgrade.rs`,
  `framework/crates/facade/src/daemon_client.rs`.
- Tests: `cargo test -p facade-scenarios --test 'machines_*'`, `--test install`, `--test 'takeover*'`
  and `--test lifecycle`;
  `cargo test -p facade-daemon network`; `ci/test_native_install.py` for the installers.
  The opt-in `released_builds_keep_saved_cold_dials_compatible` scenario uses the 0.0.1 and 0.0.2
  programs named by `FACADE_TEST_RELEASE_001` and `FACADE_TEST_RELEASE_002` in isolated homes.
  Build the candidate with `FACADE_BUILD` set to its source commit time and full hash, separated by
  a dot. The candidate must rank above the released 0.0.2 build.
- Where services woken over SSH run on Windows, and the SSH variables their runs get (NET-56, NET-57, SEC-46):
  `framework/crates/base/src/bootstrap/start/desktop.rs`. Run its tests on Windows, then cold-start a test home
  over real SSH, once while the account is signed in to the desktop and once while it is not. From that SSH login,
  start Antigravity: it should be signed in.
- Docs: `docs/framework/islands/architecture.md` (A machine connects on demand),
  `docs/framework/spec/interfaces/daemon-api.md` (DAPI-15), `docs/framework/spec/overview.md`,
  `docs/framework/islands/daemon.md`, `docs/product.md`, and this page.

### Pitfalls

- A login startup hook that reads stdin can consume the early SSH frames. Startup files used for
  a non-interactive SSH command need to leave stdin available for the bootstrap and machine protocol.
- An operation on a running agent upgraded an older machine, and a machine on the way did a full wake that could
  install its own build behind it. Each caller of `Network::open_route` now specifies what the daemon may do on the
  target machine. `passing_through` prevents installation and upgrades along a route with more than one hop (commit
  `6f5b121e8`).
- A reply over a one-way connection was lost once the session idled for 30 seconds; the idle close became 10
  minutes (commit `228273a5a`).
- `list --machine` and `resume --machine` opened their machine with the wake that installs (commit `82b042f2f`),
  and `facade status` could install through its per-machine CLI listing (commit `4ed90d946`).
- A newer client's `facade status` upgraded the running service; status now reports without a handover (commit
  `c5abc7a28`).
- A query on an awake machine had no answer limit: `facade status` waited 386 seconds in the field (commit
  `986806fe9`). `list_agents` lost its whole roster to one silent machine (commit `1d3bc60c5`).
- After a network cut, a dead incoming session kept routing replies for about nine minutes, until TCP gave up; a
  new incoming session now makes earlier ones answer before they route (commit `08ed1ec22`).
- Windows OpenSSH ended the services that an SSH session had woken when that session closed; they now break away
  from the session's job (commit `aa9cd5ad0`).
- Services woken over SSH on Windows ran in the SSH login, where Windows OpenSSH's RedirectionGuard does not
  follow folder links that users made, the Credential Manager does not open and the token is the full
  administrator one: Codex was not found, Copilot and Antigravity asked for a sign-in and Kiro warned that it
  ran as Administrator. They now start in the account's desktop session when it is signed in (NET-56).
- A run started from an SSH login on Windows got that login's SSH variables, so Antigravity kept its sign-in in a
  file and asked for one even while its daemon ran in the desktop. Runs now get their daemon's (NET-57).
- Result holds were kept after a failed start; they are released on failure (commit `9c71a76b6`).
- `machine connect` installed and upgraded through `Bootstrap::Serve`; it only wakes since commit `d6e02007d`.
- A start or resume onto an older machine that was already connected ran on its build (commit `46bf81a6b`); one
  queued behind a query's connection, or whose upgrade failed, still did until commit `0edc59821`.
- An expired start's receipt read opened its route with the install-capable wake (commit `0dee259c2`).
- A daemon with no agent exited 30 s after its last work and closed its sessions, so the 10-minute idle close
  rarely applied (commit `0c954b4e7`).
- A resume whose CLI was not on the PATH said that no saved session matched (commit `db6b9c7c5`).

### Inconsistencies and open questions

1. **A newer machine is refused although the protocol matches.** Current: whoever dials refuses a newer build for
   every way of opening (`framework/crates/base/src/bootstrap/ssh/mod.rs` `bootstrap_action()`,
   `BootstrapAction::UpgradeLocal`), though both sides speak machine API v1 (`framework/crates/daemon/src/network/wire.rs`
   `introduce()`). The newer machine can still dial the older one, and both then use that session
   (`framework/crates/daemon/src/network/connections/topology.rs` `Topology::check_peer()`). Effect: whether two machines work
   together depends on which one dialed; an older machine cannot list, start on or reach a newer one until a
   person upgrades it, while the decided rule says older and newer builds work together in both directions.
   Options: (a) keep refusing; (b) serve a newer build when the API version matches, in every way of opening;
   (c) serve it for probes and wakes only and refuse a start or resume; (d) as (b), and tell the person this
   machine is older. Decided 2026-11-30: (a), keep refusing with a clear message; it is a known issue of 0.0.2.
2. **Who may upgrade this machine.** Current: another machine's `machine add`, start or resume onto this one over
   a direct connection installs or upgrades it (NET-45), and a `facade` program outside any home's
   `framework/bin` hands the daemon over to its newer build (`framework/crates/base/src/bootstrap/install/mod.rs`
   `run_in_selected_home()`, `framework/crates/facade/src/daemon_client.rs` `connect_with_takeover()`). The decided
   rule says the local machine is upgraded only by the person, through an install script, `facade upgrade` or the
   Facade Extension. The Facade Extension's own install path was not traced for this page. Effect: the rule can be
   read as forbidding what the start rule allows. Decided 2026-11-30: on its own machine only the person upgrades
   Facade Framework; another machine upgrades it only through `machine add`, a start or a resume over a direct
   connection (NET-9, NET-45).
3. **`start_agent` on a machine that needs a long install does not start.** Current: NET-31
   (`framework/crates/daemon/src/control/start.rs` `Control::start()`). Effect: the install happens, the agent does
   not start, and the model reads that the outcome is unknown. Options: (a) keep; (b) count the 30 s window from
   the end of the wake; (c) answer "installed; start again".
4. **No progress while another machine installs.** Current: the installer's output on the other machine goes to
   its standard error, which the dialing side keeps for error messages (`framework/crates/base/src/bootstrap/ssh/mod.rs`
   `unix_install_script()`, `framework/crates/daemon/src/network/ssh.rs` `Pipes::spawn()`). No progress text was
   found in the daemon or Shell sources, so what a person sees during `start --machine X` is not confirmed.
   Options: (a) keep; (b) print "Installing Facade Framework B on X…" before the install step.
5. **Result waits keep only this machine's session.** Current: through a middle machine, its own session to the
   far machine is not held (`framework/crates/daemon/src/network/connections/mod.rs` `Connections::hold_route()`). Effect: a reply
   over a one-way connection behind a middle machine is lost if that session closes first; the 10 minutes make it
   rarer. Options: (a) keep; (b) forward the hold to the middle machine.
6. **The accepting side notices a silent drop late.** Current: no keepalive on the side that did not dial
   (`framework/crates/daemon/src/access/calls.rs` `Access::cli_list_request()` comment). Effect: a request without a
   deadline over such a session can wait for minutes, and an idle half-dead session can stay up to 10 minutes
   there, keeping that daemon awake (NET-51). Options: (a) keep; (b) a machine-protocol ping timed by the
   accepting side; (c) a server-side SSH alive setting where Facade Framework controls it.
7. **`facade list` says nothing about sleeping machines.** Current: they are left out of the warnings
   (`framework/crates/facade/src/errors.rs` `machine_query_unanswered()`), while a lookup that finds nothing names
   them (`framework/crates/daemon/src/network/directory.rs` `name_unsearched()`). Effect: no sign that a sleeping
   machine exists; no agent is missing, since it runs none. Options: (a) keep; (b) add one line naming them.
8. **Which calls differ between released builds.** Current: compatibility rests on machine API v1 and on the
   older side knowing each call and field (NET-47). Which ones changed since each release is not visible in the
   code of one commit. Options: (a) list them from the release history; (b) test a pair of released builds in both
   directions.
9. **Rules without a covering test:** NET-2, NET-15, NET-22, NET-30, NET-45 and NET-46, and the Attach that ends
    during NET-48's handover. Options: (a) add scenario tests; (b) accept them as covered by review.
10. **The sleeping notice has almost no one to tell.** Current: a daemon exits for being idle only with no session
    open (NET-51), so `machine.sleeping` reaches only a session that opened as it decided to exit
    (`framework/crates/daemon/src/network/connections/mod.rs` `Connections::announce_sleeping()`). Effect: peers learn that it
    sleeps from the closed session and their next probe. Options: (a) keep it as a safeguard; (b) remove it.
11. **A start over the other machine's connection alone runs on its older build.** Current: NET-48 applies only
    where this machine saved a connection to the target (`framework/crates/daemon/src/network/connections/topology.rs`
    `Topology::runs_older()`); over the target's own session to here, the start runs on the older build. Effect: whether a start upgrades still depends on who saved the connection. Options: (a) keep;
    (b) refuse such a start with a message naming the older build.

Settled since `740a19649`: `machine connect` installs and upgrades (now wakes only, NET-34); a start or resume over
an open session does not upgrade (NET-48, NET-49); a start that joins a wake in progress does not install
(NET-50); the daemon's 30 s exit before the session's 10 minutes (NET-51).
