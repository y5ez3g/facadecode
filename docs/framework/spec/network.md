# Network

## Guide

This area covers how Facade Framework machines reach each other. A machine is one Facade home with its own
daemon. `facade machine add` saves an SSH connection to another machine, one way or with `--bidirectional`, and
`facade machine connect` holds a temporary one. Requests can travel through a third machine. This page covers
when an SSH session opens, what keeps it open and when it closes, which commands wake another machine and which
install or upgrade Facade Framework there, how one build replaces another, and what works between machines of
different builds. It describes the code at the PR3 head `740a19649`. Code is cited as file plus symbol; the
Reference table carries the code and the test for each rule.

```mermaid
flowchart TD
    Req[A request needs machine X] --> Live{Does an open session reach X?}
    Live -- yes --> Use[Use it as it is: no build check, no install]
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
    Serve --> Open[Session open: requests, Attach, connect and result waits hold it]
    Open -- "nothing holds it for 10 minutes" --> Close[Session closes, the saved settings stay]
```

### Rules

1. **NET-1** An SSH session opens only when something needs it: a request for a machine no session reaches,
   `facade machine add`, or `facade machine connect`. Saved connections stay closed when the daemon starts, and
   nothing reopens a session by itself.
2. **NET-2** A request to a machine that an open session already reaches uses that session as it is: no build
   check and no install.
3. **NET-3** Among live routes the shortest wins, then the one whose first hop has the lowest machine ID. A
   session that is being rechecked after a reconnect carries no routes.
4. **NET-4** A machine without a live route is woken along this machine's saved connection to it; else the
   shortest route to an online neighbour that saved a connection to it; else a remembered route made of saved
   connections, which survives a restart.
5. **NET-5** Each machine on a route removes itself and passes the request on over its own direct session. It
   first checks that the caller matches the session the request came from and that no machine repeats.
   Forwarded agent operations name agents by exact reference.
6. **NET-6** A saved connection reaches only the machine ID it was saved for. A machine ID seen with two boot
   IDs, or a route that leads back to this home, is refused.
7. **NET-7** A probe asks the other machine to serve only if its daemon already runs. It never starts that daemon
   and never installs; a stopped daemon is reported as sleeping.
8. **NET-8** A wake starts the daemon of the build installed on the other machine and never installs or upgrades
   it.
9. **NET-9** Only a start or a resume onto a machine opens it with the full wake, and only over a direct
   connection: Facade Framework is installed there when missing and upgraded when older, to this machine's exact
   build. `facade machine add` and `facade machine connect` install or upgrade from the Shell (NET-33, NET-34).
10. **NET-10** A machine on the way to the target, whether the first hop of a longer route or a machine that
    forwards the request, is only woken, whatever the request asked for.
11. **NET-11** Where the other machine has no Facade Framework and the request may not install, it is refused:
    "Facade Framework is not installed on X, and nothing was installed. Starting an agent there over a direct
    connection installs it, as does adding the machine directly with 'facade machine add'."
12. **NET-12** Whoever dials refuses a machine with a newer build, for every way of opening: "Facade Framework on X
    is newer than local build B. Upgrade local Facade Framework and retry."
13. **NET-13** Each saved connection runs one attempt at a time. A request that arrives meanwhile waits for it. A
    stronger request takes a weaker attempt's success; a failed weaker attempt is retried once for the strongest
    request still waiting.
14. **NET-14** Once a saved login needs a person (a password, a key or a host key), every wake fails at once with
    that error, which carries the `facade machine add` command to repeat, until a session opens again. Probes
    still try.
15. **NET-15** Opening a route has no overall time limit. Each login, serve and handshake step has 10 seconds; the
    install step has none. An attempt keeps running when the request that started it stops waiting.
16. **NET-16** A session stays open while a request is in flight on it, an Attach watch is open, a
    `machine connect` holds it, or a machine table update crosses it. These also keep both daemons awake.
17. **NET-17** A `facade send -r` waiting for its reply, and a model's remote start owing its start result, keep
    this machine's session on the route open until the result arrives or the wait ends: 300 seconds on the
    recipient's side, 60 seconds for a start result. They do not keep the daemon awake, and a middle machine's
    own session is not held.
18. **NET-18** A session that nothing holds closes after 10 minutes.
19. **NET-19** Each end of a session runs its own idle timer. A closed session leaves its saved settings for the
    next request.
20. **NET-20** Keepalive is OpenSSH's, on the dialing side only (`ServerAliveInterval=10`,
    `ServerAliveCountMax=3`). The machine protocol has no ping, and keepalives do not reset the idle timer.
21. **NET-21** When a session drops, requests waiting on it fail: not executed if they were not sent, outcome
    unknown if they were. Nothing reconnects; the next request opens the route again. A send with a request ID is
    forwarded once more after an outcome-unknown failure.
22. **NET-22** A daemon that exits for being idle tells its peers first, and they mark it sleeping.
23. **NET-23** The daemon exits after 30 idle seconds. Client connections, starts, stops, sends and machine
    sessions with work count; a listed Guest or a running agent keeps it awake; an idle session or a result wait
    does not. So a sleeping machine runs no agents.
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
    `machine rename`, CLI and location listings and remote status.
30. **NET-30** A send opens its route within the send's own time: the Shell's `--timeout`, 30 seconds by default
    and 1 to 300 seconds, or 29.5 seconds for a model's send.
31. **NET-31** A model's `start_agent` on another machine waits for the wake without a limit. When its 30-second
    window has passed by then, it only reads an earlier receipt of the same call and does not start the agent.
32. **NET-32** Notices, start results and replies to `send -r` for another machine open their route as a send
    does; without a route they fail once and are logged.
33. **NET-33** `facade machine add` logs in, in batch mode first, installs or upgrades the other machine to this
    machine's build, saves the connection and leaves a link process carrying the session. Without
    `--bidirectional` it says that the other machine can reach this one only while a session is open; with it,
    the other machine saves a connection back.
34. **NET-34** `facade machine connect` holds a two-way session and keeps both daemons awake until Ctrl+C or a
    lost connection. Its login installs or upgrades like `machine add`.
35. **NET-35** `facade machine list` and `facade machine remove` work on the local table. `remove --bidirectional`
    also logs in to the other machine to remove its return connection, and installs nothing.
36. **NET-36** A newer build replaces an older one, never the reverse: the launchers, a handover, the installers
    and `facade upgrade` all refuse to go back.
37. **NET-37** A command of a newer build asks an older running daemon to hand over. `facade status` without an
    agent never does. An older command uses a newer daemon as it is.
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
44. **NET-44** A command that starts a sleeping home first installs and selects its own build when it is newer.
45. **NET-45** This machine changes build when a person here runs an installer, `facade upgrade` or a command of
    a newer build, and when another machine runs `machine add`, `machine connect`, a start or a resume onto it
    over a direct connection.
46. **NET-46** The other machine's build is checked only when an SSH session opens, by the dialing machine. The
    accepting machine checks the API version and the IDs, not the build.
47. **NET-47** Machines speak machine API v1 only and do not compare their lists of operations. A call or a field
    the other side does not know is refused when that side decodes the request.

### Ways to open a route

| Way | Used by | What runs on the other machine | Its daemon asleep | Facade Framework missing | Older build there | Newer build there | Code |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Live route | any request while a session reaches X | nothing new | — | — | used as it is | used as it is | `framework/crates/daemon/src/network/wake.rs` `Network::open_route()` |
| Probe (`Passive`) | `list`, `stop --all`, a bare agent name | `facade machine serve --no-start` | stays asleep; reported sleeping | refused (NET-11) | served as it is | refused (NET-12) | `framework/crates/base/src/platform/ssh.rs` `serve_arguments()`, `framework/crates/facade/src/daemon_client.rs` `machine_socket()` |
| Wake (`WakeInstalled`) | queries, operations, every machine on the way | `facade machine serve` | started | refused (NET-11) | served as it is | refused (NET-12) | `framework/crates/daemon/src/machine_service.rs` `Daemon::ensure_machine_route()`, `framework/crates/daemon/src/network/wake.rs` `Network::wake_installed_route()` |
| Full wake (`Wake`) | a start or resume onto X over a direct route | `facade machine serve` | started | installs this machine's build | upgrades to this machine's build | refused (NET-12) | `framework/crates/daemon/src/machine_service.rs` `Daemon::ensure_route_to_run()`, `framework/crates/daemon/src/network/saved.rs` `Network::saved_attempt()`, `framework/crates/base/src/platform/ssh.rs` `bootstrap_action()` |

### Commands

Agent lookups (NET-27) come first for every command that names an agent. For the local machine, every command
except `facade status` without an agent can hand the running daemon over to its own newer build (NET-37), and a
command that starts a sleeping home selects its own newer build (NET-44). Outcomes not given in a row are those of
its way of opening above.

| Command | Machines contacted | Way, install, upgrade | Deadlines | Asleep · unreachable · missing · older · newer | Code |
| --- | --- | --- | --- | --- | --- |
| `facade status` | every machine with a route, a saved path or a remembered route; then each awake one for its CLIs | wake each; no install | waking: none; each CLI list 10 s once awake | asleep: woken. Unreachable, missing, newer: the machine's line reads "could not be listed: " and the reason. Older: answers | `framework/crates/daemon/src/service.rs` `Daemon::status_request()`, `framework/crates/facade/src/commands.rs` `status()` |
| `facade status AGENT` | lookup, then the agent's machine | wake; no install | none | as the wake | `framework/crates/daemon/src/service.rs` `Daemon::agent_operation()` |
| `facade list` | every known machine, probed; records from the awake ones | probe | records 10 s; probes: no overall limit | asleep: left out without a warning. Unreachable, missing, newer: "warning: Could not query machine "X": " and the reason, then "Run 'facade machine list' to check machine status." Older: listed | `framework/crates/daemon/src/network_operations.rs` `Daemon::list_scoped_agents()`, `framework/crates/facade/src/commands.rs` `report_machines()` |
| `facade list --local` | none | none | — | — | `framework/crates/daemon/src/network_operations.rs` `Daemon::query_scoped_agents()` |
| `facade list --machine X` | X | wake; no install | waking: none; records 10 s, then an error | asleep: woken. Unreachable: "Could not connect to machine "X": " and the reason. Missing: the NET-11 sentence. Older: listed. Newer: an error | `framework/crates/daemon/src/network_operations.rs` `Daemon::list_active_agents()`, `framework/crates/facade/src/errors.rs` `query_failed()` |
| `facade start CLI`, `start -d CLI` | none | none | — | — | `framework/crates/facade/src/commands.rs` `start()` |
| `facade start --machine X CLI`, with or without `-d` | X, along the route | direct route: full wake, installs or upgrades X. Through another machine: every machine only wakes | waking: none; the forwarded start: none from the Shell | asleep: woken. Unreachable: SSH's message. A login that needs a person: "SSH needs interaction." with the add command. Missing, direct: installed; a failed install ends with "To install Facade Framework B manually on X, run:" and the command. Missing, through another machine: the NET-11 sentence. Older: upgraded when direct, used as it is otherwise. Newer: refused. Without `-d` the Shell then attaches | `framework/crates/daemon/src/service.rs` `Daemon::start_request()`, `framework/crates/daemon/src/network/wake.rs` `Network::open_route()` |
| `facade start --machine X` without a CLI | X | wake, to list X's CLIs | 10 s once awake | "Could not list the CLIs on "X": " and the reason, or as `list --machine` | `framework/crates/daemon/src/service.rs` `Daemon::cli_list_request()`, `framework/crates/facade/src/errors.rs` `cli_list_failed()` |
| `facade resume` (the list) | every known machine; sessions from the awake ones | wake each; no install | waking: none; sessions 10 s per machine | one warning per machine that did not answer, as `facade list` | `framework/crates/daemon/src/resume.rs` `Daemon::api_resume_candidates()` |
| `facade resume --machine X` (the list) | X | wake; no install | waking: none; sessions 10 s | as `list --machine` | `framework/crates/daemon/src/resume.rs` `Daemon::api_resume_candidates()` |
| `facade resume REF` onto X, with or without `-d` | lookup, then X | as `start --machine`: full wake only over a direct route; a `name@X` lookup for a resume takes the same wake | waking: none; the forwarded resume: none | as `start --machine` | `framework/crates/daemon/src/resume.rs` `Daemon::remote_resume_target()`, `framework/crates/daemon/src/resume.rs` `Daemon::forward_resume()` |
| `facade send TO TEXT`, `-w`, `-r` | lookup, then the recipient's machine | wake; no install | `--timeout`, 30 s by default and 1 to 300 s, covers the lookup, the wake and the delivery. Plain: until saved in the inbox; `-w`: until delivered; `-r`: until the reply, holding the session (NET-17) | asleep: woken within the time, else "the delivery time expired before the message was sent". Missing: the NET-11 sentence. Older: used as it is | `framework/crates/daemon/src/delivery.rs` `Daemon::admit_send()` |
| `facade attach AGENT` | lookup, then the agent's machine | wake; no install | the first screen 10 s; then held until detach or exit | as the wake | `framework/crates/daemon/src/topics.rs` `Daemon::watch_remote_screen()` |
| `facade screen`, `type`, `rename AGENT` | lookup, then the agent's machine | wake; no install | none from the Shell | as the wake | `framework/crates/daemon/src/service.rs` `Daemon::agent_operation()` |
| `facade stop AGENT…` | lookup, then each agent's machine | wake; no install | none from the Shell | as the wake | `framework/crates/daemon/src/service.rs` `Daemon::stop_selected()` |
| `facade stop --all`, with `--local` or `--machine X` | the scope's machines, probed | probe; each stop goes over the live route; Guests are skipped | none | asleep: skipped, since it runs no agents (NET-23) | `framework/crates/daemon/src/service.rs` `Daemon::stop_selection()` |
| `facade machine add …` | the SSH destination | its own login; installs or upgrades to this build | the login probe 120 s; the install: none | missing or older: installed or upgraded; a failure reads "Could not install Facade Framework B on X." with the reason and the manual command. Newer: "Facade Framework on X is newer than local build B. Upgrade local Facade Framework and retry." | `framework/crates/facade/src/machine.rs` `add()`, `framework/crates/facade/src/machine.rs` `bootstrap_ssh()` |
| `facade machine connect …` | the SSH destination | its own interactive login; installs or upgrades like `machine add` | the login probe 120 s; then held until Ctrl+C | as `machine add` | `framework/crates/facade/src/machine.rs` `foreground()` |
| `facade machine list` | none | none | — | — | `framework/crates/daemon/src/service.rs` `Daemon::dispatch_api_call()` |
| `facade machine remove X`, `--bidirectional` | none; with `--bidirectional`, X over the saved login | no install | — | with `--bidirectional`, a failure on X is reported beside the local removal | `framework/crates/daemon/src/machine_service.rs` `Daemon::remove_machine()`, `framework/crates/facade/src/machine/admin.rs` `remove()` |
| `facade machine rename X NAME` | X when X is another machine | wake; no install | none | as the wake | `framework/crates/daemon/src/service.rs` `Daemon::dispatch_api_call()` |
| `facade upgrade [--version X.Y.Z]` | no machine; the release servers | this machine only (NET-41) | — | — | `framework/crates/facade/src/upgrade.rs` `run()` |
| MCP `list_agents` | every known machine; then each one that answered and is online, for its CLIs | wake each; no install | 10 s in all: the roster answers 2 s early with the machines that answered, the wakes stop 1 s before that | a machine still waking is reported as "the machine did not answer within the call's time" | `framework/crates/daemon/src/mcp/verified_tools.rs` `list()`, `framework/crates/daemon/src/relays.rs` `Daemon::relay_clis()` |
| MCP `start_agent` with `machine` | X, along the route | as `start --machine` | a 30 s window for the effect; the wake is not cut short | when the wake outlasts the window, the start does not run: `operation_timeout`, or "The original start's outcome is unknown. Check the destination's agent list before repeating it." | `framework/crates/daemon/src/mcp/verified_tools.rs` `start()`, `framework/crates/daemon/src/network_operations.rs` `Daemon::forward_start_receipt()` |
| MCP `stop_agent`, `type_text`, `press_keys` | lookup, then the agent's machine | wake; no install | 30 s | as the wake | `framework/crates/daemon/src/mcp/verified_tools.rs` `stop()`, `framework/crates/daemon/src/mcp/verified_tools.rs` `type_into()` |
| MCP `send_message` | lookup, then the recipient's machine | wake; no install | 30 s less a 0.5 s grace; returns once the message is saved | as `facade send` | `framework/crates/daemon/src/mcp/message_tools.rs` `send_verified()` |
| MCP `read_screen` | lookup, then the agent's machine | wake; no install | none | as the wake | `framework/crates/daemon/src/mcp/verified_tools.rs` `screen()` |
| MCP `read_messages` | none; the caller's own inbox | none | the caller's `timeout_seconds`, else 10 s | — | `framework/crates/daemon/src/mcp/verified_tools.rs` `inbox_read()` |
| A notice (🔔), a start result or a reply to `send -r` for another machine | the receiving machine | wake; no install | the delivery time | without a route: fails once and is logged | `framework/crates/daemon/src/waits.rs` `Daemon::routed_call()` |
| Facade Extension: another machine's CLIs (`cli.list`) or folders (`location.list`); `daemon.status` scoped to a machine | that machine | wake; no install | none | as the wake | `framework/crates/daemon/src/service.rs` `Daemon::cli_list_request()`, `Daemon::location_request()`, `Daemon::status_request()` |

### Install and upgrade

| Path | Runs on | When | What happens | Running agents | On failure | Code |
| --- | --- | --- | --- | --- | --- | --- |
| `install.sh` | macOS, Linux | the person runs it; `facade upgrade` and installs over SSH run it too | Takes the latest stable BUILD or `--version`; downloads the package and `SHA256SUMS` from GitHub releases, then facadecode.com, or takes `--package`; checks SHA-256 and that the package reports its BUILD (and `--expected-build`); the temporary folder must be outside the home. Then runs the package's `facade daemon --takeover`, or `--install-only` with `--no-activate`. A same or older build changes nothing: "Facade Framework V is already installed". Adds PATH lines to shell profiles unless `--no-path` or `FACADE_UPGRADE_REPORT=1` | keep running (handover) | download, checksum or BUILD errors stop before any change; a refused handover leaves the running build | `framework/install.sh` `download_release`, `read_build`, `daemon "$mode"` |
| `install.ps1` | Windows | as `install.sh` | The same steps, with the zip that includes the ConPTY files; `-NoActivate` runs `--install-only`; the user PATH is changed in the registry | as `install.sh` | as `install.sh` | `framework/install.ps1` `$mode`, `Update-StandalonePath` |
| `facade daemon --takeover`, `--install-only` | the installing machine | the installers call it | Sleeping home: installs the build and points the launchers at it when it is newer. Running services: asks the daemon to hand over. `--install-only` works only on a sleeping home | as the handover | `--install-only` with running services: "Services for … are running. Use 'facade daemon --takeover' with the candidate or stop the services before installing". For `facade upgrade` the agents that block a handover are passed back | `framework/crates/facade/src/daemon_client.rs` `takeover()`, `install_only()`, `framework/crates/base/src/platform/programs.rs` `select_running_if_idle()` |
| Daemon handover (`daemon.upgrade`) | the machine itself | a command of a newer build meets an older daemon; the installers | Only a local terminal may ask. Checks the build, the daemon API and, with agents running, the keeper API; installs the build, settles the MCP relays and points the launchers at it; drains (NET-39); notes a clean end when every agent went quiet in time; says `closing` to every connection and exits; the keeper starts the new daemon from the launcher | keep running in the keeper; attached terminals reconnect; the keeper is not replaced while it holds CLIs; machine sessions end with the old daemon. A command prints "note: upgraded Facade Framework A to B. N agents kept running" | a refusal changes nothing: "could not upgrade Facade Framework A to B: " and the cause, naming the agents to stop when the keeper API differs. A new daemon that does not answer: "Facade Framework B did not respond within 14 seconds of taking over" | `framework/crates/daemon/src/lifecycle/takeover.rs` `Lifecycle::prepare_takeover()`, `Lifecycle::hand_over()`, `framework/crates/facade/src/daemon_client.rs` `connect_with_takeover()` |
| `facade upgrade [--version X.Y.Z]` | the machine where it runs | the person runs it | Picks the latest stable build if it is newer than the selected one, or the given version if newer; runs that release's installer pinned to its version and BUILD, without PATH changes; prints the result. No other machine is contacted | as the handover | "Could not upgrade Facade Framework. Stop incompatible running agents first: …"; an HTTP error per asset; "Could not upgrade Facade Framework. Installer failed (…)." | `framework/crates/facade/src/upgrade.rs` `run()`, `install_version()`, `framework/crates/base/src/platform/install.rs` `upgrade_command()` |
| Install or upgrade over SSH | the other machine | a full wake that opens a new session (NET-9); `machine add`; `machine connect` | The dialing machine's build, pinned: the other machine downloads the installer and the release itself and runs them with `--version`, `--expected-build`, its home and `--no-path`, so its own handover runs there; then it checks that its launcher reports the build and serves | keep running there (handover) | the session ends; the error ends with "To install Facade Framework B manually on X, run:", the command and the offline package hint | `framework/crates/base/src/platform/ssh.rs` `bootstrap_command()`, `remote_install_command()`, `framework/crates/daemon/src/network/ssh.rs` `Pipes::open()` |
| Windows | Windows machines, local or remote | — | Launchers are copies of the build's programs; one in use is renamed aside and deleted by a later install; a file names the current build. A Windows machine at the far end gets a PowerShell or cmd bootstrap and `install.ps1`. Windows OpenSSH has no connection sharing. The Shell runs the home's launcher as a child process instead of replacing itself. `facade upgrade` runs `powershell.exe` and checks that the temporary folder is outside the home | as the handover | as `install.ps1` and the install over SSH | `framework/crates/base/src/platform/programs/windows.rs` `Bin::link_launchers()`, `framework/crates/base/src/platform/ssh.rs` `ssh_supports_control_master()`, `framework/crates/base/src/platform/programs.rs` `run_in_selected_home()` |
| A sleeping home started by a command | the machine itself | any command while the services are stopped | A command whose build is newer than the selected one installs and selects its own build, then starts the keeper and the daemon | none run: the home slept | the start reports its stage and log | `framework/crates/base/src/platform/programs.rs` `start_keeper()` |

### Mixed builds

| Operation | This machine newer | This machine older |
| --- | --- | --- |
| Queries: `status`, `list`, the resume list, `list_agents` | work; the older machine answers with its own build | the newer machine is shown unreachable with "newer than local build", unless a session that it dialed is open |
| Operations on running agents, notices, `machine rename` | work on the older build; nothing upgrades it | refused, as queries |
| A start or resume onto a machine | direct: upgraded first when a session opens; over an open session the agent runs on the older build; through another machine: the older build is used | refused |
| `machine add`, `machine connect` | the other machine is upgraded | refused |
| Any call over a session already open, whoever dialed | works where the older side knows the call and its fields (NET-47) | the same |

Code: `framework/crates/base/src/platform/ssh.rs` `bootstrap_action()`, `framework/crates/daemon/src/network/wake.rs`
`Network::open_route()`, `framework/crates/daemon/src/network/topology.rs` `Topology::check_peer()`.

### Scenarios

- You run `facade list` while a saved machine sleeps. Facade Framework probes it without waking it and lists the
  awake machines' agents. You see no line for the sleeping machine (NET-7, NET-24).
- You run `facade status`. Facade Framework wakes every saved machine with the build it has and lists each one's
  CLIs. For a machine without Facade Framework you see "could not be listed:" and the NET-11 sentence (NET-8,
  NET-11, NET-25).
- You run `facade start --machine staging codex` and staging, saved directly, has no Facade Framework. staging
  downloads and installs your exact build, then the agent starts and the Shell attaches. If the download fails,
  you see the reason and the command that installs it by hand (NET-9, NET-42).
- You run the same start to a machine reached through another one. Facade Framework installs nothing on the way
  or behind it, and you see the NET-11 sentence (NET-10, NET-11).
- You send to `a3@devbox`, and devbox runs an older build. Facade Framework wakes devbox with that build and
  delivers; devbox stays on its build (NET-29).
- devbox runs a newer build than yours. You run `facade list`. You see "warning: Could not query machine
  "devbox": Facade Framework on … is newer than local build B. Upgrade local Facade Framework and retry." (NET-12)
- You run `facade send -r --timeout 300 a3@devbox "…"` over a one-way connection and the reply comes after four
  minutes. Both ends keep the session open for the wait, and you see the reply (NET-17).
- An agent on your machine sends to an agent on devbox over a one-way connection, and the answer comes back as a
  new message six minutes later, while both machines run agents. The idle session is still open, so the answer
  arrives; after 10 idle minutes it would need a return connection or `machine connect` (NET-18, NET-23).
- A saved machine loses power during `facade screen a3@devbox`. About 30 seconds later OpenSSH gives up and you
  see an error saying the machine session closed (NET-20, NET-21).
- You install a newer build with `install.sh` while agents run. The running daemon hands over, the agents keep
  running and you see the update headline (NET-36, NET-39, NET-40).
- A model calls `start_agent` on a machine that needs a long install. The install finishes, the agent does not
  start, and the model reads `operation_timeout` or that the outcome is unknown (NET-31).

### Why it works this way

- A query never installs because that is the product rule since commit `82b042f2f`: "a query never installs or
  upgrades Facade Framework, whether or not it names a machine". Before it, `facade status` could install through
  its per-machine CLI listing after a session dropped (commit `4ed90d946`), and `list --machine` and
  `resume --machine` opened their machine with the wake that installs.
- Machines on the way only wake, without a protocol change: `internal.ensure_route` carries only `wake: bool` and
  its arguments reject unknown fields, so a new field would make older machines on the way refuse it. The
  forwarding machine lowers the attempt itself (`framework/crates/daemon/src/network/wake.rs`
  `RouteAttempt::passing_through()`, `framework/crates/base/src/protocol/api_v1/daemon/peer.rs`
  `InternalEnsureRouteArgs`, commit `6f5b121e8`).
- The idle close is 10 minutes so that a reply over a connection only one machine can open still comes back
  (`framework/crates/daemon/src/network/activity.rs` `IDLE_DELAY`, commit `228273a5a`). Debug builds let tests set
  it through `FACADE_TEST_SESSION_IDLE_MS` (`framework/crates/daemon/src/network/activity.rs` `idle_delay()`).
- Result waits hold a session because over a one-way connection only one machine can open it, so it must not
  close before the result arrives (`framework/crates/daemon/src/result_waits.rs` module doc).
- A query waits 10 seconds for an awake machine because a remote login environment alone may take 3 seconds and
  a relay adds two hops (`framework/crates/daemon/src/network_operations.rs` `LIST_DEADLINE`, commit `986806fe9`,
  after `facade status` waited 386 seconds in the field).
- The build is compared when a session opens because that is when the bootstrap reads `facade --version` on the
  other machine and chooses between serving and installing (`framework/crates/daemon/src/network/ssh.rs`
  `Pipes::probe()`).
- `facade status` does not hand the daemon over, so a newer client can look at a running service without
  upgrading it (`framework/crates/facade/src/main.rs` `run()`, commit `c5abc7a28`).

### Not done

- No always-on connections and no automatic reconnect; saved connections open on demand
  (`framework/crates/daemon/src/network/saved.rs` module doc).
- No ping in the machine protocol and no keepalive from the accepting side
  (`framework/crates/daemon/src/network/session.rs` `Peer::read()`).
- No downgrade (`framework/crates/base/src/platform/programs.rs` `Bin::should_select()`).
- `facade upgrade` does not upgrade other machines (`framework/crates/facade/src/upgrade.rs` `run()`).
- No install through another machine, and no install by a query or an operation on a running agent
  (`framework/crates/daemon/src/network/wake.rs` `RouteAttempt::passing_through()`,
  `framework/crates/daemon/src/machine_service.rs` `Daemon::ensure_machine_route()`).
- A machine in the middle does not keep its own session for a result wait
  (`framework/crates/daemon/src/network/mod.rs` `Network::hold_route()`).
- No comparison of operation lists between builds (`framework/crates/base/src/protocol/api_v1/daemon.rs`
  `decode_hello_result()`).

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| NET-1 | WHEN a request needs a machine that no session reaches, THE daemon MUST open the saved connections on its wake path; THE daemon MUST NOT open a saved connection when it starts or reopen one without a request. | `framework/crates/daemon/src/network/saved.rs` `Network::open_saved_hop()`, `Network::restore_saved_ssh()` | `framework/tests/tests/machines.rs` `a_saved_watch_keeps_ssh_open_until_detach_and_idle_dials_nothing` | implemented |
| NET-2 | WHEN an open session reaches the target, THE daemon MUST use it without checking the target's build or installing. | `framework/crates/daemon/src/network/wake.rs` `Network::open_route()` | none | implemented |
| NET-3 | WHEN several live routes reach a machine, THE daemon MUST select the shortest, then the lowest first-hop machine ID, and MUST NOT route through a session under recheck. | `framework/crates/daemon/src/network/routes.rs` `preferred()`, `framework/crates/daemon/src/network/topology.rs` `Topology::routable_links()` | `framework/crates/daemon/src/network/tests.rs` `a_new_incoming_session_routes_ahead_of_an_earlier_silent_one`; `framework/tests/tests/machines.rs` `three_machines_switch_routes_and_keep_saved_ssh_diagnostics` | implemented |
| NET-4 | WHEN no live route reaches a machine, THE daemon MUST wake it through its own saved connection, else the shortest route to an online neighbour that saved one, else a remembered route of saved connections. | `framework/crates/daemon/src/network/topology.rs` `Topology::wake_path()`, `Topology::publish()` | `framework/tests/tests/machines.rs` `ensure_route_reopens_the_intermediates_saved_hop` | implemented |
| NET-5 | WHEN a forwarded request arrives, THE daemon MUST refuse it unless its caller matches the session or a route in that session's table, the route starts here, no machine repeats, and every agent target is an exact reference on the destination. | `framework/crates/daemon/src/network/mod.rs` `Network::receive()`, `validate_request()` | `framework/tests/tests/machines.rs` `initial_and_live_machine_advertisements_route_exact_calls` | implemented |
| NET-6 | IF a saved connection reaches another machine ID, a machine ID appears with two boot IDs, or a route leads back to this home, THEN THE daemon MUST refuse the session. | `framework/crates/daemon/src/network/mod.rs` `expected()`, `framework/crates/daemon/src/network/topology.rs` `Topology::check_peer()` | `framework/tests/tests/machines.rs` `a_saved_destination_refuses_a_different_peer_and_keeps_exact_agent_refs` | implemented |
| NET-7 | WHEN the daemon probes a machine, THE daemon MUST run `machine serve --no-start`, MUST NOT start the other daemon or install, and MUST report a stopped daemon as sleeping. | `framework/crates/daemon/src/network/saved.rs` `Network::saved_attempt()`, `framework/crates/base/src/platform/ssh.rs` `serve_arguments()` | `framework/tests/tests/machines.rs` `reachable_list_and_stop_query_awake_peers_without_waking_sleeping_ones` | implemented |
| NET-8 | WHEN the daemon wakes a machine, THE daemon MUST start the build installed there and MUST NOT install or upgrade it. | `framework/crates/daemon/src/network/wake.rs` `Network::wake_installed_route()`, `framework/crates/daemon/src/machine_service.rs` `Daemon::ensure_machine_route()` | `framework/tests/tests/machines.rs` `status_wakes_saved_machines_without_installing` | implemented |
| NET-9 | WHEN a start or a resume opens a direct route to its target, THE daemon MUST use the full wake, installing its own build where Facade Framework is missing and upgrading an older build. | `framework/crates/daemon/src/machine_service.rs` `Daemon::ensure_route_to_run()`, `framework/crates/base/src/platform/ssh.rs` `bootstrap_action()` | `framework/tests/tests/machines.rs` `a_query_that_names_a_machine_installs_nothing`, `a_start_through_another_machine_installs_nothing_behind_it` | implemented |
| NET-10 | WHEN a route has more than one hop, THE daemon MUST open the first hop, and every forwarding machine MUST open the next hop, without installing or upgrading. | `framework/crates/daemon/src/network/wake.rs` `RouteAttempt::passing_through()`, `Network::open_route()`, `framework/crates/daemon/src/network/mod.rs` `Network::receive()` | `framework/tests/tests/machines.rs` `a_start_through_another_machine_installs_nothing_behind_it` | implemented |
| NET-11 | IF Facade Framework is missing and the request may not install, THEN THE daemon MUST answer `not_found` with `unreached: not_installed` and the sentence that names what installs it. | `framework/crates/daemon/src/network/ssh.rs` `Pipes::open()` | `framework/tests/tests/machines.rs` `a_query_that_names_a_machine_installs_nothing`; `framework/crates/facade/src/tests/errors.rs` `a_query_without_an_installation_says_what_installs_it` | implemented |
| NET-12 | IF the machine being dialed runs a newer build, THEN THE dialing side MUST refuse the session for every way of opening, saying to upgrade local Facade Framework. | `framework/crates/base/src/platform/ssh.rs` `bootstrap_action()`, `framework/crates/daemon/src/network/ssh.rs` `Pipes::open()` | `framework/tests/tests/machines.rs` `ssh_refuses_a_newer_remote_home_before_serving`; `framework/crates/daemon/src/network_operations.rs` `a_name_not_found_keeps_the_unsearched_machines_on_the_wire` | implemented |
| NET-13 | WHILE an attempt on a saved connection runs, THE daemon MUST queue other requests on it, answer a stronger waiter with a weaker attempt's success, and retry once for the strongest waiter after a weaker attempt fails. | `framework/crates/daemon/src/network/saved.rs` `Network::queue_saved()`, `answer_failed()` | `framework/crates/daemon/src/network/saved.rs` `a_failed_attempt_answers_weaker_waiters_and_retries_for_the_strongest` | implemented |
| NET-14 | WHILE a saved connection's last failure needs SSH interaction, THE daemon MUST fail every wake on it at once with that error, which carries the `facade machine add` command; probes MUST still run. | `framework/crates/daemon/src/network/saved.rs` `Network::queue_saved()`, `framework/crates/daemon/src/network/ssh.rs` `ssh_failure()` | `framework/tests/tests/machines.rs` `a_first_hop_that_needs_a_login_names_the_machine_behind_it`; `framework/crates/daemon/src/network/ssh.rs` `a_login_request_gives_the_person_s_own_ssh_arguments` | implemented |
| NET-15 | WHEN the daemon opens a route, THE daemon MUST bound each login, serve and handshake step by 10 s, MUST NOT bound the whole opening or the install step, and MUST let the attempt finish after its caller stops waiting. | `framework/crates/daemon/src/network/wire.rs` `in_time()`, `framework/crates/daemon/src/network/ssh.rs` `Pipes::open()`, `framework/crates/daemon/src/network/saved.rs` `Network::start_attempt()` | none | implemented |
| NET-16 | WHILE a request is in flight, an Attach watch is open, `machine connect` holds the session or a table update crosses it, THE daemon MUST keep the session open and count it as work. | `framework/crates/daemon/src/network/session.rs` `Peer::start_request()`, `Incoming::serve()`, `Peer::begin_foreground()`, `Peer::hold_table_sync()` | `framework/tests/tests/machines.rs` `a_saved_watch_keeps_ssh_open_until_detach_and_idle_dials_nothing`, `a_foreground_connection_keeps_both_daemons_awake_until_it_closes`, `a_machine_table_sync_gives_an_idle_machine_and_its_session_30_seconds_again` | implemented |
| NET-17 | WHILE a `send -r` waits for its reply or a remote start owes its start result, THE daemon MUST keep its session on the route open, up to 300 s on the recipient's side and 60 s for a start result, and MUST NOT count that hold as daemon work. | `framework/crates/daemon/src/delivery.rs` `Daemon::admit_send()`, `framework/crates/daemon/src/service.rs` `Daemon::start_request()`, `framework/crates/daemon/src/result_waits.rs` `ResultWaits::keep()`, `framework/crates/daemon/src/network/session.rs` `Peer::hold_open()` | `framework/tests/tests/machines.rs` `a_one_way_send_waiting_for_a_late_reply_keeps_its_session`; `framework/crates/daemon/src/result_waits.rs` `a_start_result_is_waited_for_a_start_and_a_send` | implemented |
| NET-18 | WHEN nothing has held a session for 10 minutes, THE daemon MUST close it. | `framework/crates/daemon/src/network/activity.rs` `IDLE_DELAY`, `idle_delay()`, `Activity::reap()` | `framework/crates/daemon/src/network/activity.rs` `a_session_stays_open_ten_minutes_after_its_last_work` | implemented |
| NET-19 | WHEN a session opens, THE daemon MUST start that end's own idle timer; WHEN it closes, THE daemon MUST keep the saved connection's settings. | `framework/crates/daemon/src/network/mod.rs` `Registered::activate_with_saved()`, `Network::withdraw_link()` | `framework/tests/tests/machines.rs` `an_idle_on_demand_session_and_idle_daemons_end_on_time` | implemented |
| NET-20 | THE dialing side MUST pass `ServerAliveInterval=10` and `ServerAliveCountMax=3` to OpenSSH, and THE daemon MUST NOT reset an idle timer for keepalives. | `framework/crates/base/src/platform/ssh.rs` `connection_args()`, `framework/crates/daemon/src/network/activity.rs` `Activity::hold()` | `framework/tests/tests/machines.rs` `ssh_arguments_for_add_connect_and_saved_sessions`, `an_idle_on_demand_session_and_idle_daemons_end_on_time` | implemented |
| NET-21 | WHEN a session closes, THE daemon MUST fail its waiting requests as not executed if unsent and outcome unknown if sent, MUST NOT reconnect by itself, and MUST forward a send with a request ID once more after an outcome-unknown failure. | `framework/crates/daemon/src/network/session.rs` `Peer::close()`, `framework/crates/daemon/src/delivery.rs` `Daemon::admit_send()` | `framework/tests/tests/machines.rs` `raw_input_on_a_cut_peer_link_reports_unknown_and_arrives_once`, `a_cross_machine_send_replays_its_original_settlement_after_reconnect` | implemented |
| NET-22 | WHEN a daemon exits for being idle, THE daemon MUST send `machine.sleeping` to every peer, and THE peer MUST mark it sleeping. | `framework/crates/daemon/src/network/mod.rs` `Network::announce_sleeping()`, `framework/crates/daemon/src/network/topology.rs` `Topology::observe_sleeping()` | `framework/tests/tests/machines.rs` `a_remote_start_opens_a_worktree_at_the_remote_head` | implemented |
| NET-23 | WHEN 30 s pass with no counted work, no listed Guest, no running agent, no busy keeper and no screen checkpoint, THE daemon MUST exit; an idle machine session and a result hold MUST NOT count as work. | `framework/crates/daemon/src/lifecycle/mod.rs` `Lifecycle::exit_when_idle()`, `framework/crates/daemon/src/lib.rs` `holds_agents()`, `framework/crates/daemon/src/server/connection.rs` `serve()` | `framework/tests/tests/lifecycle.rs` `the_services_exit_when_idle_and_the_records_survive`; `framework/tests/tests/machines.rs` `an_editor_keeps_its_daemon_while_an_idle_on_demand_session_closes` | implemented |
| NET-24 | WHEN a person asks for status, a CLI listing or the resume list, or a model lists agents, THE daemon MUST wake each machine asked; WHEN a person or the editor lists running agents, THE daemon MUST only probe; WHEN a query names one machine, THE daemon MUST wake it. | `framework/crates/daemon/src/network_operations.rs` `Query::wakes()`, `Daemon::query_agents()` | `framework/crates/daemon/src/network_operations.rs` `a_query_wakes_the_machines_for_a_person_or_a_model_s_list` | implemented |
| NET-25 | WHEN any query runs, THE daemon MUST NOT install or upgrade Facade Framework on any machine. | `framework/crates/daemon/src/machine_service.rs` `Daemon::ensure_machine_route()`, `framework/crates/daemon/src/network_operations.rs` `Daemon::probe_machine_queries()` | `framework/tests/tests/machines.rs` `status_wakes_saved_machines_without_installing`, `a_query_that_names_a_machine_installs_nothing` | implemented |
| NET-26 | WHEN a queried machine is awake, THE daemon MUST wait at most 10 s for its answer; WHEN `list_agents` runs, THE relay MUST take the roster 2 s before the tool's 10 s with the machines that answered. | `framework/crates/daemon/src/network_operations.rs` `LIST_DEADLINE`, `framework/crates/daemon/src/mcp/verified_tools.rs` `list()` | `framework/tests/tests/machines.rs` `list_agents_answers_in_time_when_a_machine_never_answers`, `status_lists_other_machines_when_one_session_stops_answering` | implemented |
| NET-27 | WHEN an agent is named `a3@X`, THE daemon MUST NOT contact X to resolve it; WHEN named `name@X`, THE daemon MUST wake X and read its records; WHEN named alone, THE daemon MUST probe without waking and, finding nothing, MUST name the machines it did not search. | `framework/crates/daemon/src/network_operations.rs` `Daemon::addressed_agent()`, `name_unsearched()` | `framework/crates/daemon/src/network_operations.rs` `a_name_not_found_names_the_sleeping_machines_it_skipped`; `framework/tests/tests/machines.rs` `bare_agent_names_find_peers_over_a_saved_route` | implemented |
| NET-28 | WHEN a person stops all agents in a scope, THE daemon MUST probe the scope's machines and MUST NOT wake any. | `framework/crates/daemon/src/service.rs` `Daemon::stop_selection()`, `Daemon::stop_selected()` | `framework/tests/tests/machines.rs` `reachable_list_and_stop_query_awake_peers_without_waking_sleeping_ones` | implemented |
| NET-29 | WHEN any operation other than `machine add`, a start on X or a resume onto X needs X, THE daemon MUST open X without installing or upgrading. | `framework/crates/daemon/src/machine_service.rs` `Daemon::ensure_machine_route()`, `framework/crates/daemon/src/service.rs` `Daemon::agent_operation()`, `framework/crates/daemon/src/topics.rs` `Daemon::watch_remote_screen()` | `framework/tests/tests/machines.rs` `operations_on_an_older_machine_s_agent_do_not_upgrade_it` | implemented |
| NET-30 | WHEN a send needs another machine, THE daemon MUST open the route within the send's deadline: the Shell's `--timeout` (30 s by default, 1 to 300 s) or 29.5 s for a model. | `framework/crates/daemon/src/delivery.rs` `Daemon::admit_send()`, `framework/crates/facade/src/cli.rs` `send_timeout()`, `framework/crates/daemon/src/mcp/message_tools.rs` `send_verified()` | none | implemented |
| NET-31 | WHEN a model's `start_agent` names another machine, THE daemon MUST wake it without a time limit and, IF the 30 s window has passed, THEN MUST only read an earlier receipt of the same call. | `framework/crates/daemon/src/service.rs` `Daemon::start_request()`, `framework/crates/daemon/src/network_operations.rs` `Daemon::forward_start_receipt()` | `framework/tests/tests/upgrade.rs` `a_remote_start_replayed_after_its_deadline_answers_only_a_saved_receipt` | implemented |
| NET-32 | WHEN a notice, a start result or a reply to `send -r` must reach another machine, THE daemon MUST open the route as a send does and, IF none opens before the delivery time, THEN MUST fail once and log it. | `framework/crates/daemon/src/waits.rs` `Daemon::routed_call()` | `framework/tests/tests/machines.rs` `background_notices_open_a_saved_connection_after_the_idle_close`, `a_one_way_notice_without_a_connection_is_dropped_and_logged_once` | implemented |
| NET-33 | WHEN a person runs `machine add`, THE Shell MUST log in (batch mode first), install or upgrade the other machine to its build, save the connection, and print the one-way note unless `--bidirectional` saves a return connection. | `framework/crates/facade/src/machine.rs` `add()`, `bootstrap_ssh()`, `one_way_note()`, `framework/crates/facade/src/machine/admin.rs` `link()` | `framework/tests/tests/machines.rs` `an_authenticated_batch_readd_updates_the_same_saved_machine`, `a_one_way_add_says_how_to_keep_a_connection_open`, `bidirectional_add_proves_each_key_then_removes_only_the_paired_authorizations` | implemented |
| NET-34 | WHILE `machine connect` runs, THE daemons on both ends MUST hold the session as foreground and stay awake; THE Shell MUST install or upgrade the other machine as `machine add` does. | `framework/crates/facade/src/machine.rs` `foreground()`, `framework/crates/daemon/src/network/mod.rs` `Network::handshake()` | `framework/tests/tests/machines.rs` `a_foreground_connection_keeps_both_daemons_awake_until_it_closes` | implemented |
| NET-35 | WHEN a person lists or removes machines, THE Shell MUST use the local table only, except that `remove --bidirectional` MUST log in to the other machine without installing. | `framework/crates/daemon/src/machine_service.rs` `Daemon::remove_machine()`, `framework/crates/facade/src/machine/admin.rs` `remove()` | `framework/tests/tests/machines.rs` `cold_roster_and_local_lists_never_use_a_saved_ssh_route`, `daemon_and_shell_remove_only_the_selected_saved_route`, `bidirectional_remove_confirms_peer_identity_before_revoking_remote_authorization` | implemented |
| NET-36 | THE launchers, a handover, the installers and `facade upgrade` MUST move only to a newer build. | `framework/crates/base/src/platform/programs.rs` `Bin::should_select()`, `framework/crates/daemon/src/lifecycle/takeover.rs` `Lifecycle::prepare_takeover()`, `framework/crates/facade/src/upgrade.rs` `run()` | `framework/tests/tests/upgrade.rs` `the_daemon_refuses_a_takeover_by_an_equal_or_older_build`, `upgrade_skips_download_when_neither_product_tag_is_newer` | implemented |
| NET-37 | WHEN a command's build is newer than the running daemon's, THE Shell MUST ask it to hand over, except `facade status` without an agent; WHEN older, THE Shell MUST use the daemon as it is. | `framework/crates/facade/src/daemon_client.rs` `connect_with_takeover()`, `framework/crates/facade/src/main.rs` `run()` | `framework/tests/tests/upgrade.rs` `a_newer_build_s_command_takes_over_while_agents_run`, `a_newer_build_s_status_reports_the_running_service_without_upgrading_it`, `an_older_build_s_command_and_server_work_with_the_running_facade` | implemented |
| NET-38 | WHEN asked to hand over, THE daemon MUST refuse before any change unless the build is newer, a daemon API is shared and, with agents running, the keeper's API is supported. | `framework/crates/daemon/src/lifecycle/takeover.rs` `Lifecycle::prepare_takeover()` | `framework/tests/tests/upgrade.rs` `v1_takeover_refuses_disjoint_daemon_and_keeper_sets_before_installing` | implemented |
| NET-39 | WHILE a handover drains, THE daemon MUST answer new calls `upgrading`, give calls under way 3 s, keep sends for the next daemon and leave agents running in the keeper. | `framework/crates/daemon/src/lifecycle/takeover.rs` `Lifecycle::hand_over()`, `framework/crates/daemon/src/lifecycle/mod.rs` `Lifecycle::settle()` | `framework/tests/tests/upgrade.rs` `a_call_made_while_the_daemon_before_drains_is_refused_and_repeated_at_the_next_daemon`, `a_start_a_stop_and_a_type_under_way_finish_before_the_takeover_ends`, `an_attached_terminal_reconnects_through_a_takeover_and_its_keys_arrive_once` | implemented |
| NET-40 | WHEN an installer runs, THE installer MUST verify the SHA-256 and the BUILD before any change, then select the build with `facade daemon --takeover` or `--install-only`. | `framework/install.sh` `read_build`, `framework/install.ps1` `Read-Build`, `framework/crates/facade/src/daemon_client.rs` `takeover()` | `ci/test_native_install.py` `test_wrong_build_pin_is_refused_before_home_selection` | implemented |
| NET-41 | WHEN a person runs `facade upgrade`, THE Shell MUST change only this machine, pick a newer release or the given newer version, and run its installer pinned to that BUILD without PATH changes. | `framework/crates/facade/src/upgrade.rs` `run()`, `install_version()`, `framework/crates/base/src/platform/install.rs` `upgrade_command()` | `framework/tests/tests/upgrade.rs` `a_fixed_upgrade_resolves_the_tagged_build_and_pins_it`, `a_fixed_upgrade_keeps_a_newer_build_selected_in_the_home` | implemented |
| NET-42 | WHEN Facade Framework is installed over SSH, THE other machine MUST download and run the installer pinned to the dialing machine's BUILD in its own home with `--no-path`; IF that fails, THEN THE error MUST end with the manual install command. | `framework/crates/base/src/platform/ssh.rs` `bootstrap_command()`, `remote_install_command()`, `framework/crates/daemon/src/network/ssh.rs` `Pipes::open()` | `framework/tests/tests/machines.rs` `a_query_that_names_a_machine_installs_nothing` | implemented |
| NET-43 | WHERE the machine runs Windows, THE launchers MUST be copies renamed aside while in use, and SSH logins MUST NOT use connection sharing. | `framework/crates/base/src/platform/programs/windows.rs` `Bin::link_launchers()`, `framework/crates/base/src/platform/ssh.rs` `ssh_supports_control_master()` | `framework/tests/tests/upgrade.rs` `a_windows_upgrade_refuses_temp_inside_the_selected_home` | implemented |
| NET-44 | WHEN a command starts a sleeping home and its build is newer than the selected one, THE Shell MUST install and select its own build first. | `framework/crates/base/src/platform/programs.rs` `start_keeper()` | `framework/tests/tests/commands.rs` `facade_runs_from_its_build_s_folder_and_runs_name_the_launchers` | implemented |
| NET-45 | THE local machine MUST change build only through an installer, `facade upgrade` or a newer command run here, or another machine's `machine add`, `machine connect`, start or resume onto it over a direct connection. | `framework/crates/daemon/src/machine_service.rs` `Daemon::ensure_route_to_run()`, `framework/crates/facade/src/machine.rs` `bootstrap_ssh()`, `framework/crates/facade/src/daemon_client.rs` `connect_with_takeover()` | none | implemented |
| NET-46 | WHEN an SSH session opens, THE dialing machine MUST compare builds, and THE accepting machine MUST check only the API version and the IDs. | `framework/crates/daemon/src/network/ssh.rs` `Pipes::open()`, `framework/crates/daemon/src/network/topology.rs` `Topology::check_peer()` | none | implemented |
| NET-47 | THE daemon MUST offer and accept machine API v1 only and MUST refuse a call or a field it does not know when it decodes the request. | `framework/crates/daemon/src/network/wire.rs` `introduce()`, `framework/crates/daemon/src/network_operations.rs` `Daemon::serve_target()`, `framework/crates/base/src/protocol/api_v1/daemon/peer.rs` `InternalEnsureRouteArgs` | `framework/tests/tests/machines.rs` `machine_serve_refuses_invalid_v1_offers_before_opening_the_daemon`, `a_v1_peer_without_notice_support_keeps_the_link` | implemented |

### Invariants

- A query or an operation on a running agent never installs or upgrades: both open routes only with a probe or
  the wake (`framework/crates/daemon/src/network/wake.rs` `Network::probe_route()`, `Network::wake_installed_route()`;
  `framework/crates/daemon/src/machine_service.rs` `Daemon::ensure_machine_route()`).
- Only `Daemon::ensure_route_to_run()` asks for the full wake, and `RouteAttempt::passing_through()` lowers it on
  every machine but the target of a direct route (`framework/crates/daemon/src/network/wake.rs`).
- An open session is never checked for its build again (`framework/crates/daemon/src/network/wake.rs`
  `Network::open_route()`).
- A machine whose daemon sleeps runs no agents (`framework/crates/daemon/src/lib.rs` `holds_agents()`).
- Every forwarded agent target is an exact reference on the destination
  (`framework/crates/daemon/src/network/mod.rs` `validate_request()`).
- A saved connection has at most one attempt in flight (`framework/crates/daemon/src/network/saved.rs`
  `Network::queue_saved()`).
- A session's idle timer runs only while nothing holds it (`framework/crates/daemon/src/network/activity.rs`
  `Activity::hold()`).
- A machine ID has one boot ID across all live paths (`framework/crates/daemon/src/network/routes.rs`
  `LiveIdentities::observe()`).
- Builds only move forward (`framework/crates/base/src/platform/programs.rs` `Bin::should_select()`).

### Change guide

- Which route a request takes: `framework/crates/daemon/src/machine_service.rs` (`Daemon::ensure_machine_route()`,
  `Daemon::ensure_route_to_run()`), `framework/crates/daemon/src/network_operations.rs` (`Query::wakes()`,
  `Daemon::query_agents()`), `framework/crates/daemon/src/network/wake.rs` (`RouteAttempt`).
- What a wake may do on the other machine: `framework/crates/daemon/src/network/saved.rs`
  (`Network::saved_attempt()`), `framework/crates/daemon/src/network/ssh.rs` (`Pipes::open()`),
  `framework/crates/base/src/platform/ssh.rs` (`bootstrap_action()`, `bootstrap_command()`). The Shell's own
  logins are in `framework/crates/facade/src/machine.rs` (`bootstrap_ssh()`).
- Anything sent between machines: follow the compatibility review in `docs/framework/ENGINEERING.md`; v1
  arguments reject unknown fields (`framework/crates/base/src/protocol/api_v1/daemon/peer.rs`), and
  `framework/protocol/DAEMON.md` lists the operations.
- Session life: `framework/crates/daemon/src/network/activity.rs` and `framework/crates/daemon/src/network/session.rs`.
  Scenario tests set `FACADE_TEST_SESSION_IDLE_MS` in each test home (`framework/tests/src/home.rs`).
- Install and upgrade: `framework/install.sh`, `framework/install.ps1`, `framework/crates/base/src/platform/programs.rs`,
  `framework/crates/daemon/src/lifecycle/takeover.rs`, `framework/crates/facade/src/upgrade.rs`,
  `framework/crates/facade/src/daemon_client.rs`.
- Tests: `cargo test -p facade-scenarios --test machines`, `--test upgrade` and `--test lifecycle`;
  `cargo test -p facade-daemon network`; `ci/test_native_install.py` for the installers.
- Docs: `docs/framework/ARCHITECTURE.md` (A machine connects on demand), `docs/framework/FEATURES.md` (Folders and
  machines; Restarts and diagnostics), `framework/protocol/DAEMON.md` (Machine sessions), `docs/framework/islands/daemon.md`,
  `docs/PRODUCT.md`, `framework/CHANGELOG.md`, and this page.

### Pitfalls

- An operation on a running agent upgraded an older machine, and a machine on the way did a full wake that could
  install its own build behind it; fixed by `ensure_route_to_run` and `RouteAttempt::passing_through` (commit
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
- Result holds were kept after a failed start; they are released on failure (commit `9c71a76b6`).

### Inconsistencies and open questions

1. **A newer machine is refused although the protocol matches.** Current: whoever dials refuses a newer build for
   every way of opening (`framework/crates/base/src/platform/ssh.rs` `bootstrap_action()`,
   `BootstrapAction::UpgradeLocal`), though both sides speak machine API v1 (`framework/crates/daemon/src/network/wire.rs`
   `introduce()`). The newer machine can still dial the older one, and both then use that session
   (`framework/crates/daemon/src/network/topology.rs` `Topology::check_peer()`). Effect: whether two machines work
   together depends on which one dialed; an older machine cannot list, start on or reach a newer one until a
   person upgrades it, while the decided rule says older and newer builds work together in both directions.
   Options: (a) keep refusing; (b) serve a newer build when the API version matches, in every way of opening;
   (c) serve it for probes and wakes only and refuse a start or resume; (d) as (b), and tell the person this
   machine is older. The PR3 team estimates (b) at about a day: the API version is known only after the machine
   hello, v1 types reject unknown fields, and mixed builds are tested only with the local machine newer.
2. **`facade machine connect` installs and upgrades.** Current: its login uses `Bootstrap::Serve`, which may
   install (`framework/crates/facade/src/machine.rs` `foreground()`, `bootstrap_ssh()`). The decided rule names only
   `machine add`, a start and a resume. `framework/protocol/DAEMON.md` (Resume, locations and status) names
   `machine.connect` for Add only, while `docs/framework/FEATURES.md` (Folders and machines) says an explicit
   connection installs. Effect: a temporary
   connection can upgrade the other machine, and the documents disagree. Options: (a) make its login wake only;
   (b) add `machine connect` to the rule and the documents.
3. **Who may upgrade this machine.** Current: another machine's `machine add`, `machine connect`, start or resume
   onto this one over a direct connection installs or upgrades it (NET-45), and a `facade` program outside any
   home's `framework/bin` hands the daemon over to its newer build (`framework/crates/base/src/platform/programs.rs`
   `run_in_selected_home()`, `framework/crates/facade/src/daemon_client.rs` `connect_with_takeover()`). The decided
   rule says the local machine is upgraded only by the person, through an install script, `facade upgrade` or the
   Facade Extension. The Facade Extension's own install path was not traced for this page. Effect: the rule can be
   read as forbidding what the start rule allows. Options: (a) read "the person" as the person on either machine;
   (b) refuse an install on a machine that has its own saved connection back; (c) take over only from programs in
   a home's `framework/bin`.
4. **A start or resume over an open session does not upgrade.** Current: when a session already reaches X, the
   full wake returns at once and the agent runs on whatever build X has (`framework/crates/daemon/src/network/wake.rs`
   `Network::open_route()`). Effect: whether `start --machine X` upgrades an older X depends on whether a session
   happened to be open, now for up to 10 minutes after any request. Options: (a) keep; (b) compare the build in the
   open session and reopen it to upgrade; (c) refuse with a message naming the older build.
5. **A start that joins a wake in progress does not install.** Current: requests wait for the attempt in progress,
   and a successful wake also answers a waiting full wake (`framework/crates/daemon/src/network/saved.rs`
   `Network::queue_saved()`, `Saved::seen()`). Effect: a start at the same moment as `facade status` runs on an
   older build without upgrading; when the wake fails, the start's own full wake follows. Options: (a) keep;
   (b) let a full wake start its own attempt after a weaker one.
6. **`start_agent` on a machine that needs a long install does not start.** Current: NET-31
   (`framework/crates/daemon/src/service.rs` `Daemon::start_request()`). Effect: the install happens, the agent does
   not start, and the model reads that the outcome is unknown. Options: (a) keep; (b) count the 30 s window from
   the end of the wake; (c) answer "installed; start again".
7. **No progress while another machine installs.** Current: the installer's output on the other machine goes to
   its standard error, which the dialing side keeps for error messages (`framework/crates/base/src/platform/ssh.rs`
   `unix_install_script()`, `framework/crates/daemon/src/network/ssh.rs` `Pipes::spawn()`). No progress text was
   found in the daemon or Shell sources, so what a person sees during `start --machine X` is not confirmed.
   Options: (a) keep; (b) print "Installing Facade Framework B on X…" before the install step.
8. **The protocol document understates upgrades.** Current: `framework/protocol/DAEMON.md` (Machine sessions)
   says an installed remote program "tries its existing serve command", but a full wake upgrades an older one
   (`framework/crates/base/src/platform/ssh.rs` `bootstrap_action()`). Options: (a) reword it; (b) keep.
9. **Result waits keep only this machine's session.** Current: through a middle machine, its own session to the
   far machine is not held (`framework/crates/daemon/src/network/mod.rs` `Network::hold_route()`). Effect: a reply
   over a one-way connection behind a middle machine is lost if that session closes first; the 10 minutes make it
   rarer. Options: (a) keep; (b) forward the hold to the middle machine.
10. **The accepting side notices a silent drop late.** Current: no keepalive on the side that did not dial
    (`framework/crates/daemon/src/service.rs` `Daemon::cli_list_request()` comment). Effect: a request without a
    deadline over such a session can wait for minutes, and an idle half-dead session can stay up to 10 minutes
    there. Options: (a) keep; (b) a machine-protocol ping timed by the accepting side; (c) a server-side SSH alive
    setting where Facade Framework controls it.
11. **The daemon's 30 seconds and the session's 10 minutes.** Current: an idle session does not keep its daemon
    awake (`framework/crates/daemon/src/network/session.rs` `Peer::hold_open()`), so a machine with no agent,
    client or work still exits after 30 s and its sessions end with it
    (`framework/crates/daemon/src/lifecycle/mod.rs` `Lifecycle::exit_when_idle()`). Effect: the 10 minutes apply only
    while each daemon stays awake for something else; in the reply case the recipient runs an agent and the sender
    waits with a client or an agent. Options: (a) keep; (b) let a session that carried a request in the last
    10 minutes keep its daemon.
12. **`facade list` says nothing about sleeping machines.** Current: they are left out of the warnings
    (`framework/crates/facade/src/errors.rs` `machine_query_unanswered()`), while a lookup that finds nothing names
    them (`framework/crates/daemon/src/network_operations.rs` `name_unsearched()`). Effect: no sign that a sleeping
    machine exists; no agent is missing, since it runs none. Options: (a) keep; (b) add one line naming them.
13. **Which calls differ between released builds.** Current: compatibility rests on machine API v1 and on the
    older side knowing each call and field (NET-47). Which ones changed since each release is not visible in the
    code of one commit. Options: (a) list them from the release history; (b) test a pair of released builds in both
    directions.
14. **Rules without a covering test:** NET-2, NET-15, NET-30, NET-45 and NET-46. Options: (a) add scenario tests;
    (b) accept them as covered by review.
