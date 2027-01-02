# Network

Use NET for routing, waking, installing and replacing builds over SSH. Each machine is one Facade home and daemon.
Check the [compatibility contract](../engineering.md#compatibility-contracts) for mixed versions.

## Rules

| ID | Rule |
| --- | --- |
| NET-1 | WHEN a request needs a machine that no session reaches, THE daemon MUST open the saved connections on its wake path; THE daemon MUST NOT open a saved connection when it starts or reopen one without a request. |
| NET-2 | WHEN an open session reaches the target, THE daemon MUST use it without installing, unless a start or resume must upgrade the target (NET-48). |
| NET-3 | WHEN several live routes reach a machine, THE daemon MUST select the shortest, then the lowest first-hop machine ID, and MUST NOT route through a session under recheck. |
| NET-4 | WHEN no live route reaches a machine, THE daemon MUST wake it through its own saved connection, else the shortest route to an online neighbour that saved one, else a remembered route of saved connections. WHEN the complete machine table of a directly authenticated peer shows that it has neither a live direct connection nor a saved connection to a next hop, THE daemon MUST retire the remembered paths that depend on that edge. WHEN persisting a route publication, THE daemon MUST commit its online peers' names, contact times, remembered paths and retirements together. |
| NET-5 | Retired. See SEC-39. |
| NET-6 | IF a saved connection reaches another machine ID, a machine ID appears with two boot IDs, or a route leads back to this home, THEN THE daemon MUST refuse the session. |
| NET-7 | WHEN the daemon probes a machine, THE daemon MUST run `machine serve --no-start`, MUST NOT start the other daemon or install, and MUST report a stopped daemon as sleeping. |
| NET-8 | WHEN the daemon wakes a machine, THE daemon MUST start the build installed there and MUST NOT install or upgrade it. |
| NET-9 | WHEN a start or a resume opens a direct route to its target, or finds it connected directly with an older build (NET-48), THE daemon MUST use the full wake, installing its own build where Facade Framework is missing and upgrading an older build. |
| NET-10 | WHEN a route has more than one hop, THE daemon MUST open the first hop, and every forwarding machine MUST open the next hop, without installing or upgrading. |
| NET-11 | IF Facade Framework is missing and the request may not install, THEN THE daemon MUST answer `not_found` with `unreached: not_installed` and the sentence that names what installs it. |
| NET-12 | IF the machine being dialed runs a newer build, THEN THE dialing side MUST refuse the session for every way of opening, saying to upgrade local Facade Framework. |
| NET-13 | WHILE an attempt on a saved connection runs, THE daemon MUST queue other requests on it, answer a stronger waiter with a weaker attempt's success unless a start or resume would get an older build (NET-50), and retry once for the strongest waiter after a weaker attempt fails. |
| NET-14 | WHILE a saved connection's last failure needs SSH interaction, THE daemon MUST fail every wake on it at once with that error. A local person MUST receive guidance to repeat `facade machine add` with the saved SSH options and remote home. Probes MUST still run. |
| NET-15 | WHEN the daemon opens a route, THE daemon MUST bound each login, serve and handshake step by 10 s, MUST NOT bound the whole opening or the install step, and MUST let the attempt finish after its caller stops waiting. WHEN saved SSH setup fails, THE daemon MUST map SSH diagnostics to fixed causes. THE local person's saved login diagnostic MUST name the machine and saved SSH address, report the cause or missing reply, and give repair guidance as appropriate (NET-14, SEC-13). WHEN the Facade deadline expires, THE diagnostic MUST give the time allowed. |
| NET-16 | WHILE a request is in flight, an Attach watch is open, `machine connect` holds the session or a table update crosses it, THE daemon MUST keep the session open and count it as work. |
| NET-17 | Retired. See NET-18. |
| NET-18 | WHEN nothing has held a session for 10 minutes, THE daemon MUST close it. THE daemon MUST NOT close a session for inactivity before then. |
| NET-19 | WHEN a session opens, THE daemon MUST start that end's own idle timer; WHEN it closes, THE daemon MUST keep the saved connection's settings. |
| NET-20 | THE dialing side MUST pass `ServerAliveInterval=10` and `ServerAliveCountMax=3` to OpenSSH, and THE daemon MUST NOT reset an idle timer for keepalives. |
| NET-21 | WHEN a session closes, THE daemon MUST fail all pending requests on that session and MUST NOT reconnect on its own. For each unsent request, THE daemon MUST report that it did not run. For each request already sent, THE daemon MUST report that the outcome is unknown. |
| NET-22 | WHEN another machine sends `machine.sleeping`, THE daemon MUST mark that machine as sleeping. |
| NET-23 | Retired. See LIFE-39 and NET-18. |
| NET-24 | WHEN a request names one machine and asks for its status, CLI list, location list, agent list or resume list, THE daemon MUST wake that machine regardless of the caller. WHEN the Shell requests status or a resume list across reachable machines or a model lists agents, THE daemon MUST wake each machine it queries. WHEN the daemon queries machines for any other list or lookup, THE daemon MUST probe them without waking them, except when resolving `name@X` as specified in NET-27. Examples of requests that do not wake machines include the Shell's list of running agents across reachable machines, an editor's resume list across reachable machines, a lookup by agent name or number alone (NET-27) and a stop by scope even if it names one machine (LIFE-11). |
| NET-25 | Retired. See NET-29. |
| NET-26 | WHEN the daemon requests agent records, THE daemon MUST wait at most 10 seconds in total for awake machines to reply, regardless of the caller. WHEN the Shell requests a CLI listing or a resume list, THE daemon MUST wait at most 10 seconds for each awake machine to reply. |
| NET-27 | WHEN a caller specifies an agent by number and machine (`a3@X`), THE daemon MUST NOT contact X to resolve the address. WHEN a caller specifies an agent by name and machine (`name@X`), THE daemon MUST wake X and read its agent records. IF X lists an agent named `name` and answers the subsequent search for the literal name `name@X`, but another online machine does not answer that search by the deadline in NET-26, THEN THE daemon MUST continue the lookup with the matches it found. WHEN a caller gives only an agent's name or number, THE daemon MUST probe reachable machines without waking them. IF that lookup finds no match and at least one online machine did not answer, THEN THE daemon MUST return `unavailable` and list every such machine in `unanswered`. IF that lookup finds no match and every online machine answered, THEN THE daemon MUST return `not_found` and name each machine it did not search. |
| NET-28 | Retired. See LIFE-11. |
| NET-29 | WHEN an operation needs a connection to a machine, THE daemon MUST open the route without installing or upgrading Facade Framework unless the operation is `machine add`, a start on that machine or a resume on that machine. WHEN the daemon runs a query or reads the receipt for a start whose deadline has passed, THE daemon MUST NOT install or upgrade Facade Framework on any machine. |
| NET-30 | WHEN a send needs another machine, THE daemon MUST open the route within the send's deadline: the Shell's `--timeout` (30 s by default, 1 to 300 s) or 29.5 s for a model. |
| NET-31 | WHEN a model's `start_agent` names another machine, THE daemon MUST wake it without a time limit and, IF the 30 s window has passed, THEN MUST only read an earlier receipt of the same call, over a route opened by a wake only. |
| NET-32 | WHEN a notice or a reply to `send -r` must reach another machine, THE daemon MUST open the route as it would for a message. IF no route opens by the delivery deadline or the call to the other machine fails, THEN THE daemon MUST NOT retry the call or keep the item for later. IF either failure occurs for a notice, THEN THE daemon MUST log the failure. IF either failure occurs for a reply, THEN THE daemon MUST return an error to the replying agent. |
| NET-33 | WHEN a person runs `machine add`, THE Shell MUST log in (batch mode first), install or upgrade the other machine to its build, save the connection, and print the one-way note unless `--bidirectional` saves a return connection. WHEN the verified machine ID matches a saved connection, THE daemon MUST update that connection. |
| NET-34 | WHILE `machine connect` runs, THE daemons on both ends MUST hold the session as foreground and stay awake; THE Shell MUST serve the build installed on the other machine without installing or upgrading it and, IF Facade Framework is missing there, THEN MUST fail naming `facade machine add`. |
| NET-35 | WHEN a person removes a machine, THE Shell MUST use only the saved connection to that machine for any login and MUST NOT install anything. |
| NET-36 | THE launchers, a handover, the installers and `facade upgrade` MUST move only to a newer build and MUST NOT move from a release to a development build. |
| NET-37 | WHEN a command's build is newer than the running daemon's and NET-36 permits the replacement, THE Shell MUST ask it to hand over, except `facade status` without an agent; WHEN older, THE Shell MUST use the daemon as it is. IF a development build would replace an older release selected or running in the home, THEN THE Shell MUST refuse the command before starting any service or requesting a handover and MUST tell the person to set `FACADE_HOME`. |
| NET-38 | Retired. See LIFE-43. |
| NET-39 | WHILE a handover drains, THE daemon MUST answer new calls `upgrading`, give calls under way 3 s, keep sends for the next daemon and leave agents running in the keeper. |
| NET-40 | WHEN an installer runs, THE installer MUST verify the SHA-256 and the BUILD before any change, then select the build with `facade daemon --takeover` or `--install-only`. WHEN PATH changes are enabled, THE installer MUST check the shell profiles or Windows user PATH even when the selected build stays the same, add missing entries and report the result to the person. On Unix THE installer MUST replace an exact copy of the block written by 0.1.0 and 0.1.1 with one line and MUST leave all other text in a profile as it is. |
| NET-41 | WHEN a person runs `facade upgrade`, THE Shell MUST change only this machine, pick a newer release or the given newer version, and run its installer pinned to that BUILD without PATH changes. |
| NET-42 | WHEN Facade Framework is installed over SSH, THE other machine MUST download and run the installer pinned to the dialing machine's BUILD in its own home with `--no-path`; IF that fails, THEN THE error MUST end with the manual install command. |
| NET-43 | WHERE the machine runs Windows, THE launchers MUST be copies renamed aside while in use, and SSH logins MUST NOT use connection sharing. |
| NET-44 | WHEN a command starts a sleeping home and NET-36 allows the command's build to replace the selected build, THE Shell MUST install and select the command's build first. |
| NET-45 | THE local machine MUST change build only through an installer, `facade upgrade` or a newer command run here, or another machine's `machine add`, start or resume onto it over a direct connection. |
| NET-46 | WHEN an SSH session opens, THE dialing machine MUST compare builds, and THE accepting machine MUST check only the API version and the IDs; WHEN a start or resume targets a directly connected machine, THE daemon MUST compare the build its session reported. |
| NET-47 | THE daemon MUST offer and accept machine API v1 only and MUST refuse a call or a field it does not know when it decodes the request. |
| NET-48 | WHEN a start or resume targets a machine connected directly, with a saved connection from here and an older build, THE daemon MUST reopen the saved connection with the full wake instead of using the open session; queries and operations on running agents MUST keep using the open session. |
| NET-49 | IF the upgrade of NET-48 fails or leaves the build older, THEN THE daemon MUST fail the start or resume with the install's error, MUST NOT run it on the older build, and MUST keep the open session serving; a later start or resume MUST try again. |
| NET-50 | WHEN a weaker attempt or another connection reaches an older machine while a start or resume waits on its saved connection, THE daemon MUST NOT answer that waiter with the older build and MUST start the full wake for it. |
| NET-51 | Retired. See LIFE-39. |
| NET-52 | IF Facade Framework cannot find the CLI's program when looking it up by name to resume a saved session or an ended agent, THEN THE daemon MUST return `not_found` with `program_not_on_path`. WHERE the login shell supplied `PATH`, THE daemon MUST also name the file that shell reads. THE Shell MUST print "Could not resume" followed by the target and the daemon's advice. |
| NET-53 | WHEN a stamped build's saved Unix command login uses an exec command of at most 8 KiB, THE initiator MUST put the bootstrap in the exec command and send the expected machine ID, v1 hello and first table in the first stdin. WHEN the installed build matches, THE peers MUST verify the IDs and confirm both initial tables before dispatching requests. WHEN the installed build differs, THE bootstrap MUST discard the prefetched input and wait for the ordinary decision. WHEN the initiator's build ID has no source stamp or the exec command exceeds the limit, IT MUST use the sequential bootstrap. |
| NET-54 | WHEN an authenticated saved dial opens a session, THE daemon MUST remember its reader for later dials. IF the early bootstrap or a saved reader fails before identifying the login, THE attempt MUST try the sequential bootstrap once before issuing a build decision or forwarded request. A saved hint requires fresh discovery. |
| NET-55 | WHEN a background agents watch uses a new machine session, THE daemon MUST wait until the first foreground reply is read or queued, or 500 ms have elapsed since session activation with no foreground request in flight, or 3 s have elapsed since session activation. |
| NET-56 | WHERE the platform is Windows, WHEN a command running in session 0 starts a sleeping home and a signed-in session belongs to the same account SID, THE Shell MUST select the programs, then start the services in that session through the one-shot scheduled task of SEC-46, which runs the selected build's `facade daemon --detach` through its `conpty\OpenConsole.exe --headless`; THE Shell MUST follow that start through the startup records and MUST delete the task once the start is underway or 10 seconds have passed. IF no such session exists, the task cannot be created or run, or no start is underway within 10 seconds, THEN THE Shell MUST start the keeper in its own login, and where the task failed it MUST record why in the startup attempt for the daemon (START-65) and, unless the command is `machine serve` or SSH administration, say why on stderr. |
| NET-57 | WHERE the platform is Windows, WHEN the daemon prepares a run's environment, THE daemon MUST replace the `SSH_CLIENT`, `SSH_CONNECTION` and `SSH_TTY` that the starting command sent with its own values, and leave out those it does not have. |
| NET-58 | WHERE the platform is macOS or Linux, WHEN the daemon uses a saved SSH connection, THE daemon MUST first ensure that the Facade home's private control folder exists and pass OpenSSH a `ControlPath` in that folder. IF the daemon cannot create the folder or verify that it is private, THEN THE daemon MUST log the reason and proceed without setting `ControlMaster` or `ControlPath`. WHEN the daemon exits, THE daemon MUST remove the folder if it is empty and MUST leave it in place otherwise. |

### Details

- (NET-3) When a machine reconnects, the daemon checks the earlier session and waits for a reply on that session
  before routing through it again.
- (NET-4) Remembered routes survive a restart. If a query discovers a retired hop while opening the first hop, it
  omits the affected route from its results. A request that explicitly names the destination by ID still reports the
  error.
- (NET-9) For `facade resume NAME@X`, even the lookup uses a full wake if the route to X is direct.
- (NET-10) `internal.ensure_route` carries only a Boolean `wake` flag. Each forwarding machine enforces its own
  limits. Installing Facade Framework on an intermediate machine would change a machine the person did not name.
- (NET-12) The machine with the newer build can still initiate a session with the machine running the older build.
  Both machines can then use that session.
- (NET-18) Only one end of a one-way connection can open a session. The ten-minute idle period lets a late reply or
  notice travel back over it. `facade send -r` waits at most 300 seconds for a reply, and a new CLI has at most 150
  seconds to become ready (START-44), so nothing has to hold the session open for them.
- (NET-22) Only versions 0.1.0 and 0.1.1 send `machine.sleeping` before exiting when idle.
- (NET-24) `facade list` leaves out sleeping machines without a warning, because they run no agents. It warns about
  every other machine that did not answer.
- (NET-26) The 10-second limit excludes the time it takes to wake machines. All requests for agent records in a single
  query share the same deadline. For the Shell's CLI listings and resume lists, each machine has its own 10-second
  limit. For a resume list across reachable machines, the daemon lists local sessions before it sends the requests.
- (NET-27) A machine rename or a new name conflict refreshes the addresses in open `agents` watches (DAPI-19). An
  address copied before that keeps its old spelling. If another reachable machine now has the old name, the address
  selects the agent with that number there.
- (NET-30) The time covers the lookup, the wake and the delivery.
- (NET-33) Login can take up to 120 seconds, because a person may have to respond. Installation has no time limit. The
  `machine link` process that opened the connection then carries the session.
- (NET-34) Login has the same 120-second limit as `machine add`.
- (NET-35) If the other machine cannot be reached, the Shell warns about the key that stays there, removes the
  connection here and exits with 1.
- (NET-37) The exception for `facade status` without an agent lets a newer command inspect the running services
  without replacing them.
- (NET-39) The daemon records a clean exit if it stops reading every agent's terminal in time. The next daemon reads
  the output that is left. All machine sessions close when the daemon exits.
- (NET-46) When the SSH session opens, the bootstrap checks the remote build and decides whether to run it or install
  the dialing machine's build.
- (NET-52) Facade Framework searches `PATH` for the program by name. For OpenCode, if the settings omit the program
  and the search fails, Facade Framework also checks `~/.opencode/bin`. If the settings specify a file path and the file
  cannot be run, the error omits `program_not_on_path`.
- (NET-53) Logins that use a C shell and logins on Windows also use the sequential bootstrap. Shell startup files must
  leave stdin available to noninteractive SSH commands. Reading it can consume the first protocol messages.
- (NET-55) A foreground reply answers a forwarded call or an Attach request. The snapshot includes ended agents.
- (NET-56) In the Windows SSH login we tested, OpenSSH did not follow user-created folder links, Windows Credential
  Manager was unavailable and the session used the full administrator token. Some CLIs could not be found or asked for a
  sign-in.
- (NET-57) On Windows, Antigravity stores its sign-in in a file instead of Windows Credential Manager when it sees
  `SSH_CLIENT` or `SSH_CONNECTION`.
- (NET-58) The system may clear `/tmp`, so the daemon creates the folder again if it is missing. If the person's
  `ControlPersist` keeps a connection open, its socket stays and the next daemon can reuse the connection.

## Saved SSH failure causes

The dialing machine maps OpenSSH diagnostics to the messages below (NET-15). The person there also sees the machine's
name, the saved SSH address and instructions for fixing the connection. When a remote machine reports a route failure,
the receiving daemon keeps the message only if it matches one in the table. Otherwise it uses
`The SSH connection failed.` It retains structured details, such as which machine is sleeping, and the guidance in
NET-11 and NET-12.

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

## Install and upgrade

- **Installers.** `framework/install.sh` and `framework/install.ps1` install the requested version or, by default, the
  latest stable build. They download it from GitHub Releases and fall back to facadecode.com. They also accept a local
  package with its `SHA256SUMS` file. The temporary folder must be outside the Facade home. If the selected build is the
  same as or newer than the requested build, the installer leaves it in place.
- **PATH (NET-40).** On Unix, one line in each profile puts the home's `framework/bin` first:
  `export PATH="$HOME/.facade/framework/bin:$PATH"`, or the full path for a home elsewhere. The installer adds the
  line if it is missing. It also accepts the full path for the default home. An exact copy of the block that 0.1.0
  and 0.1.1 wrote becomes the line. The installer writes into the file itself, which keeps symbolic links and
  permissions. With several homes the last line in a profile wins. An edited block stays in place and
  the installer adds the missing line below it. A nested shell can list the folder twice in PATH
  without changing which program runs (FW-565). Fish has its entry in
  `conf.d/facade.fish`. On Windows, check the user PATH even if the machine PATH contains the folder. When the
  build stays the same, keep an existing entry in place in both the user and process PATH. When it changes, put its
  home first. Skip PATH setup for `--no-path` (`-NoPath` on Windows) and upgrade receipts (NET-41).
- **`facade daemon --takeover`** selects the build in a sleeping home, or asks the running daemon to hand over (LIFE-43,
  NET-39). `facade daemon --install-only` refuses while services run.
- Only a local terminal can request a handover.
- **Over SSH.** The remote machine runs its own installer and handles the handover so its agents keep running (NET-42).
  The dialing machine checks that the remote launcher reports the expected build.
- **Old builds.** The installer keeps the new build, the previously selected build, the builds the daemon and keeper are
  running and any build modified in the last ten minutes. It deletes the rest.
- **Windows.** The launchers are copies. If a launcher is in use, the installer renames it. A later installation deletes
  the renamed copy (NET-43).

## Not done

- Saved connections open on demand. There is no automatic reconnect.
- The machine protocol has no ping.
- There is no downgrade. `facade upgrade` affects only the local machine.
- Installation cannot go through another machine. A query, an operation on a running agent
  or `machine connect` cannot install a build.
- The handshake does not compare the builds' operation lists.
- If the remote installation outlasts the 30-second window for `start_agent`, installation continues but the agent does
  not start (NET-31). The model reads `timeout` or that the outcome is unknown. It can try again after installation
  finishes.
- During `facade start --machine X`, the Shell shows no progress while X installs Facade Framework.
- Only the dialing side sends keepalives. The accepting side may take minutes to detect a lost connection. A request
  with no deadline can wait that long. An idle session can keep the accepting daemon awake for up to ten minutes.
- If only the destination saved the connection and its build is older, a start or resume over that session uses the
  older build (NET-48).
- On Linux, systemd can stop services and agents started over SSH when the login session ends. Facade Framework checks
  `KillOnlyUsers` if that list is nonempty and `KillUserProcesses` otherwise. `KillExcludeUsers` takes precedence.
  Enabling linger does not prevent this. An administrator can add the user to `KillExcludeUsers`. `facade machine add`
  and `facade machine connect` warn when the policy applies. Facade Framework leaves system settings unchanged.

Known limits (LIFE-44, NET-27, SEC-33, SEC-36, SEC-37):

- When `start_agent` fails to upgrade Facade Framework on another machine, it usually reports only that the SSH
  connection failed, but running the installer on that machine or using `facade machine add` can reveal the cause.
- A manually configured `facade-mcp` cannot connect to a running daemon if `FACADE_HOME` points to the same folder
  through a different path. The same applies to `facade machine serve` if the path given to `facade machine add --home`
  differs from the path the remote daemon uses. For example, `/tmp/facade` and `/private/tmp/facade` on macOS can refer
  to the same folder. Use the exact path the daemon started with. Other commands and agents started by Facade Framework
  are unaffected (LIFE-44). We found this by reading the code and have not seen it in use.
- On Windows, `facade machine add --bidirectional` and `facade machine remove --bidirectional` wait for someone to
  answer the Windows permission prompt. There is no time limit. If no one can see the prompt, as can happen over SSH,
  press Ctrl+C and run the command again from an Administrator terminal.
- If someone adds a machine again while `facade machine remove` is still contacting it, the removal deletes the new
  connection too. With `--bidirectional`, it also removes the new key. Wait for the removal to finish, then add the
  machine again. We found this by reading the code and have not seen it in use.
- An agent's name can contain `@`, and a machine that does not answer cannot report its agents. Suppose `Later` runs
  on `gpu` and an agent on `devbox` has the full name `Later@gpu`. If `devbox` does not answer, a message to
  `Later@gpu` goes to `Later` on `gpu` without a warning that two agents match. The same applies to other operations,
  such as stopping the agent (NET-27).

## Change guide

- Apply ENG-8 and ENG-9 when changing messages between machines.
  Machine API v1 rejects unknown argument fields. The [daemon API](interfaces/daemon-api.md) lists the operations.
- Run the `machines_*`, `install`, `takeover*` and `lifecycle` scenarios and the `network` unit tests in
  `facade-daemon`. For installer changes, also run `ci/test_native_install.py`. In debug builds,
  `FACADE_TEST_SESSION_IDLE_MS` sets how long an idle session stays open.
- For a bootstrap change, include the opt-in Unix check for a saved connection opened from a cold
  start in both directions. Use absolute program paths for the [older builds](../engineering.md#compatibility-checks).
- For Windows service startup or SSH environment changes (NET-56, NET-57, SEC-46), run the Windows
  desktop tests in `framework/crates/base/src/bootstrap/`. With both services stopped in a test home,
  start them over SSH once with the desktop account signed in and once signed out. With approval
  (ENG-24), start Antigravity over SSH and check its sign-in.
