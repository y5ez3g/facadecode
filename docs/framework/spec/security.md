# Security

Use SEC for YOLO, reach, run tokens, Guests, trust and SSH keys. See [launch](lifecycle.md#start-a-cli-and-release-its-first-prompt) for tool setup
and [network](network.md) for the connection between machines.

## Rules

| ID | Rule |
| --- | --- |
| SEC-1 | WHEN the daemon prepares a start or resume, THE daemon MUST read the YOLO setting from `facade.json` in the Facade home where the agent will run (the executing home). THE daemon MUST treat the setting as on unless the file sets `yolo` to `false`. IF a problem affects the file as a whole (SET-5), THEN THE daemon MUST refuse the launch. THE daemon MUST record the run's YOLO setting (SEC-9) and keep it unchanged until the run ends. |
| SEC-2 | WHILE YOLO is on for the run, THE kernel MUST add the arguments listed in `launch.yolo.work` to every launch, and THE CLI's driver MUST apply the CLI's YOLO settings to every launch. WHILE YOLO is off, THE kernel MUST NOT add the rule's `work` arguments, and THE CLI's driver MUST NOT apply the CLI's YOLO settings. WHILE YOLO is on, WHERE a CLI can turn its sandbox off for one run, THE launch MUST turn it off. Copilot gets `--no-sandbox`, a new Grok Build session gets `GROK_SANDBOX=off`, Devin gets `DEVIN_SANDBOX=false` if the launch environment gives it a nonempty value, and Qwen Code gets `QWEN_SANDBOX=false`. WHILE YOLO is off, THE drivers MUST NOT add an option that sets the CLI's approval mode. |
| SEC-3 | WHEN a launch is unattended (MCP `start_agent`, Shell `start -d` or `resume -d`) AND YOLO is on for the run (SEC-9), THE kernel MUST add the arguments listed in `launch.yolo.startup` and THE CLI's driver MUST apply the CLI's startup settings. Otherwise, THE kernel and the CLI's driver MUST NOT make these additions. |
| SEC-4 | WHERE the CLI's rule defines `reading.startup.question`, WHILE the daemon watches for that question on an unattended start or resume with YOLO on, WHEN a still screen matches the question and answer patterns but not the selected answer pattern, THE daemon MUST send the selection keys at most once per launch. WHILE the daemon watches for that question on such a launch, WHEN a still screen matches the question, answer and selected answer patterns, THE daemon MUST send the confirmation key once. THE daemon MUST send the selection keys or the confirmation key only if the screen meets the conditions for that action when the daemon decides to send the keys. IF the CLI's rule does not define the question, the launch is attended or YOLO is off, THEN THE daemon MUST NOT answer. THE daemon MUST NOT answer after recovering the run, after a person presses a key in an attached terminal, after a Shell command or an MCP call types into the agent or after confirming an answer for that launch. WHEN the question has been absent from the screen for one full second after confirmation, THE daemon MUST log that the question was answered. IF the question is still on screen five seconds after confirmation, THEN THE daemon MUST log that it was not answered. |
| SEC-5 | Retired. See SET-11. |
| SEC-6 | WHEN a run gets Facade Framework's tools, THE CLI's driver MUST include any permissions the CLI's wiring specifies for those tools, whether YOLO is on or off. |
| SEC-7 | WHEN a relay joins as a Guest, THE daemon MUST commit this machine's YOLO as the Guest's snapshot (false when the settings cannot be read) and MUST keep an existing snapshot for that Guest. |
| SEC-8 | WHERE the caller is a person or an agent with YOLO on, THE daemon MUST allow the caller to reach every agent. WHERE the caller is an agent with YOLO off, THE daemon MUST limit the caller's reach to agents in the same creation tree (those whose root agent ID and root machine ID both match the caller's). WHEN an agent requests a list of agents, THE daemon MUST list only agents within the caller's reach. IF a caller specifies an agent ID outside the caller's reach, THEN THE daemon MUST refuse the call with "<id> is outside your creation tree; YOLO is off, so the request was not executed". THE daemon MUST NOT match a name outside the caller's reach. |
| SEC-9 | WHEN an agent starts another agent, THE daemon MUST enable YOLO for the new agent only if YOLO is on both in the executing home and for the caller. IF YOLO is on in the executing home but off for the caller, THEN THE daemon MUST add a launch note. WHEN a person starts an agent, THE daemon MUST use the executing home's YOLO setting. |
| SEC-10 | WHEN a call about an existing agent arrives, local or forwarded, THE holding daemon MUST apply the reach of the call's caller; WHILE the caller is an agent with YOLO off, THE daemon MUST NOT stream other machines' agent changes to it. |
| SEC-11 | THE daemon MUST NOT apply reach to starts, machine lists, CLI lists or locations. |
| SEC-12 | WHEN a relay calls the daemon, THE daemon MUST admit only operations open to client kind `mcp`; IF an agent caller, local or forwarded, asks for a people-only operation, THEN THE daemon MUST refuse it (an operation closed to `mcp` is refused as "<operation> is unavailable to this client"; a people-only operation checked by `require_person` is refused as "Only a person can change machine connections", whatever the operation). |
| SEC-13 | WHEN an agent caller lists or queries machines, THE daemon MUST limit SSH diagnostics to a fixed cause and remove each connection's SSH transport and SSH interaction. Only a local person MAY receive the saved destination and repair guidance. WHEN a peer reports a saved-route failure, THE receiving daemon MUST discard the peer's free-form diagnostic after deriving the fixed cause. |
| SEC-14 | THE daemon MUST listen on a Unix socket in `/tmp/facade-framework-<uid>/`, a folder owned by the user and made 0700 (refusing a folder another user owns), or on a named pipe owned by the daemon's account SID with an access list that admits only that SID. |
| SEC-15 | WHEN the relay connects, THE relay MUST check that the daemon end runs as its own user before writing its hello. THE relay MUST match the Unix peer UID or the Windows server process's account SID. IF Windows denies opening the server process for query, THE relay MUST match the connected pipe's owner SID instead. THE Windows client socket MUST make the same check. |
| SEC-16 | IF a hello of kind `mcp` arrives without the relay contract, THEN THE daemon MUST refuse it and end the connection; WHEN a `terminal` or `ide` hello arrives, THE daemon MUST act for the person. |
| SEC-17 | WHEN a relay says hello, THE daemon MUST identify it by the socket's peer PID and that process's birth, and IF either cannot be read, THEN THE daemon MUST refuse with "The relay's process cannot be read". |
| SEC-18 | WHEN the daemon prepares a run of a built-in CLI, THE daemon MUST generate a new 256-bit run token from the operating system's random source and encode it as 64 lowercase hexadecimal digits. WHERE Facade Framework supplies the run's MCP server entry, THE daemon MUST pass the token to the relay only as `--run-credential`, except where SEC-21 applies. WHERE the run gets Facade Framework's tools, THE daemon MUST keep only the token's SHA-256 digest for verification, in memory and in the store. |
| SEC-19 | WHEN a relay presents a token, THE daemon MUST act for the installed running run with that digest; WHILE that run is starting, THE daemon MUST wait up to 10 seconds, then refuse with "…still starting; try again"; IF the run ended, THEN THE daemon MUST refuse with "…no longer available"; IF no run has it, THEN THE daemon MUST answer `initialize` and the tool list as for a Guest, MUST refuse every tool call with "this relay's run credential matches no run…", MUST log that once for the relay without the token, and MUST NOT join the relay as a Guest. |
| SEC-20 | WHEN a recovered daemon restores a run's digest, THE daemon MUST restore it only for the held agent whose PID, birth and run number match the stored record. |
| SEC-21 | WHERE a server entry holds no run identity (Antigravity's plugin; OpenCode's inline configuration; the project entry of Devin, Grok Build, Kimi Code or Kiro, SEC-42), THE CLI's driver MUST keep the token out of the entry and in `FACADE_RUN_TOKEN`, and THE shell launcher MUST unset it and pass it as `--run-credential`. WHERE a Windows shared entry invokes `facade-mcp.exe --run-credential-from-env`, THE relay MUST remove the token from its process environment before opening the daemon pipe and pass it in the hello args as `--run-credential` (SEC-43). |
| SEC-22 | WHEN a relay says hello, THE daemon MUST drop `FACADE_RUN_TOKEN` (any case) from the environment it keeps; WHEN a launch inherits a run's environment, THE daemon MUST remove the run's identity variables and the rule's wiring. |
| SEC-23 | THE daemon MUST redact the run token in the shown and stored launch command and launch notes. THE kernel MUST omit the token from the command's debug representation. WHEN cmd.exe refuses an argument, THE diagnostic MUST use its position and omit its value. A Muse batch refusal MUST omit the credential from the caller error, launch notes, daemon log and keeper log. THE daemon MUST log failed tools-presence checks without details. |
| SEC-24 | WHEN the daemon prepares a run of a built-in CLI, THE daemon MUST create a new folder at `<home>/framework/runs/<agent>/<16 random hex>/` and write the run's files there before the CLI starts. WHERE the platform is Unix, THE daemon MUST use mode 0700 for folders and 0600 for new files. |
| SEC-25 | WHEN a relay without a token calls, THE daemon MUST check whether the CLI process recorded for a managed run is a live ancestor of the relay. IF it is, THEN THE CLI's driver MUST verify the session evidence and every process between the CLI and the relay. WHEN the daemon first verifies that the relay belongs to a managed run, THE daemon MUST commit a binding between the authenticated peer process and the original agent and CLI process before acting for that run. WHEN the relay reconnects, THE daemon MUST verify that the relay still belongs to the same run. IF a native relay reconnects without a saved binding, THEN THE daemon MUST refuse the call. IF the evidence differs or two runs match, THEN THE daemon MUST refuse the call. |
| SEC-26 | WHEN a relay on its first connection presents no run token and proves no run at its first tool call, THE daemon MUST join it as a Guest known by its relay process, commit the Guest's number, relay process identity and YOLO setting before listing it, and end it when the relay disconnects without answering `closing`. |
| SEC-27 | WHEN a tool call runs, THE daemon MUST act only for the actor bound to that relay connection, and IF that run or Guest is no longer current, THEN THE daemon MUST answer "This relay's run has ended". |
| SEC-28 | THE daemon MUST give Guests and managed agents the same eight tools, and IF a call would type into, read, stop, remove or resume a Guest, THEN THE daemon MUST refuse it. |
| SEC-29 | WHEN a managed agent starts another agent on the same machine, THE daemon MUST use the creator's CLI process environment after removing the run's identity and wiring (SEC-22) and undoing the changes made by the run's launch settings and by `env` in the creator's CLI entry (START-57). WHEN a Guest starts an agent on the same machine, THE daemon MUST use the Guest's relay environment. THE daemon MUST keep both the managed agent's CLI environment and the Guest's relay environment only in memory. WHEN a start targets another machine, THE sending daemon MUST send only the launch context (terminal colors and the unattended flag), and THE executing daemon MUST use its login environment. |
| SEC-30 | Retired. See KAPI-2. |
| SEC-31 | WHEN `machine add` runs, THE Shell MUST first try the person's noninteractive SSH credentials, and IF they work (also after a host-key confirmation), THEN THE Shell MUST save the connection without changing any authorized_keys. |
| SEC-32 | WHEN sign-in needs credentials, THE SSH helper on the other machine MUST append this home's Ed25519 key (`<home>/framework/ssh/id_ed25519`) as `<key> # facade:<name>:<machine ID>` unless that key is already there, THE helper MUST replace the file atomically, keeping an existing file's owner, mode and access list, THE Shell MUST prove a login with that key alone, and IF the proof fails or the stream ends first, THEN THE helper MUST remove the appended line. |
| SEC-33 | WHERE the account is in the Windows Administrators group, THE SSH code MUST use `%ProgramData%\ssh\administrators_authorized_keys`, creating it when missing with owner Administrators and access for Administrators and SYSTEM only, and MUST say "writing <path> requires an Administrator terminal" on access errors; otherwise it MUST use `~/.ssh/authorized_keys`, created with an owner-only list. WHERE a two-way add or removal needs to edit that file and the process may not, THE Shell MUST print "Asking Windows for administrator permission to edit <path>." and make the edit as SEC-47 says; IF permission is not given, THEN an add MUST warn as for any key it could not write, and a removal MUST report the error and name `facade machine remove --bidirectional <ID>` to run in an Administrator terminal. |
| SEC-34 | WHEN `--bidirectional` follows a confirmed forward, THE other machine MUST dial `<account>@<source address>` on the default SSH port with its own credentials first, else send its key for this machine to append and prove; IF the return fails, THEN THE Shell MUST roll back the key it appended, THE SSH helper MUST roll back the host trust it added, and THE Shell MUST keep the forward connection and exit 1. |
| SEC-35 | WHEN a connection is saved for the first time or a foreground connection meets a new machine, THE Shell MUST print the trust note; WHEN an add is one-way, THE Shell MUST print the one-way note with the `machine connect` command; WHEN a key is installed, THE Shell MUST say which account it lets log in where. |
| SEC-36 | WHEN a person runs `machine remove` without `--bidirectional`, THE Shell MUST have the machine asked over the saved connection, through `machine.remove` with the `plain` scope (SEC-48), to remove the lines marked with this machine's ID, MUST have the saved connection removed whatever the answer, MUST say what became of each, and MUST NOT edit this machine's key files; IF the removal there is not confirmed, THEN THE Shell MUST warn, give the commands that take the key back and exit 1. |
| SEC-37 | WHEN `machine remove --bidirectional` runs over a saved connection, Facade Framework MUST confirm the remote machine ID, have the SSH helper ask its own daemon to remove the return connection and revoke this machine's lines (the helper revoking again itself), then clean up locally, and MUST exit 1 if either side is unconfirmed; IF the saved connection logs in with Facade Framework's own key alone and the other machine refuses that login, THEN THE Shell MUST report that the other machine's side could not be checked, clean up locally and exit 0. WHERE there is no saved connection, or no machine here has the full machine ID given, THE daemon MUST clean up this machine alone, and THE Shell MUST exit 0 once it is done. THE Shell MUST pass the words that name the machine to `machine.remove` (SEC-48), and MUST ask Windows for permission only where the result says that this machine's key file needs an administrator. |
| SEC-38 | WHEN revoking a peer, THE SSH code MUST remove only lines `ssh-ed25519 <key> # facade:<name>:<that ID>` in canonical form, and WHEN rolling back, only the lines that attempt appended. |
| SEC-39 | WHEN a forwarded call arrives, THE daemon MUST accept it only if the caller's machine is the authenticated peer or a machine the peer routes to, the route starts on this machine, every hop is a UUIDv4 machine ID, no machine appears twice, the route never returns to its origin and each agent target is an exact reference to an agent on the destination machine. THE daemon MUST serve each accepted call as the specified caller. |
| SEC-40 | THE daemon MUST treat a machine as reachable if it appears in the live table (direct sessions and advertised path vectors) or has a remembered route. THE daemon MUST open saved hops along a route on demand. |
| SEC-41 | WHEN a managed run starts, THE daemon MUST end its instructions with "YOLO is on: you can reach agents on all reachable machines." or "YOLO is off: you can reach only your start chain: its first agent and every agent started under it." |
| SEC-42 | WHERE the CLI is Devin, Grok Build, Kimi Code or Kiro, THE CLI's driver MUST provide one shared entry per folder for runs of that CLI, named `facade_managed` for Kimi Code and `facade` for the others. THE entry MUST contain no run token or agent ID. Devin uses `.devin/mcp_config.local.json`. Grok Build uses a `[mcp_servers.facade]` table in `.grok/config.toml`. The table references `FACADE_RUN_TOKEN` and sets `FACADE_HOME` to the path of the run's Facade home. The Kimi Code driver adds the entry to `.kimi-code/mcp.json` in the project folder. It also adds it at the checkout root unless the root is the project folder or the checkout contains the person's home folder. Kimi Code reads one of these files. Kiro uses the entire `.kiro/agents/facade.json` file, which the driver identifies by its JSON value. THE daemon MUST recognize Grok Build's table by its values even if Grok Build has reformatted the file. THE daemon MUST recognize entries that Facade Framework 0.1.1 wrote without an explicit Facade home path so it can reuse or remove those entries. IF the contents of the person's file prevent Facade Framework from adding its entry, THEN the run MUST start without Facade Framework's tools and its launch notes MUST explain why. |
| SEC-43 | WHEN the shared entry starts, THE shell launcher MUST start no relay and THE direct Windows relay MUST exit before opening the daemon pipe unless the CLI's environment gives `FACADE_RUN_TOKEN` as 64 lowercase hex digits (none, or a `${…}` passed on unexpanded, counts as no token), so that a Devin, Grok Build, Kimi Code or Kiro session the person starts in that folder gets no Facade tools from the entry. |
| SEC-44 | Retired. |
| SEC-45 | Retired. See SET-9. |
| SEC-46 | WHERE the platform is Windows, WHEN the Shell starts the services through a scheduled task (NET-56), THE task MUST name the Shell's own account SID as its principal, MUST use the interactive token at the least privilege level, MUST store no password, MUST run at normal priority and MUST be named `Facade Framework start <16 hex>`; THE Shell MUST choose only a session whose user SID equals its own and MUST delete the task after the start. |
| SEC-47 | WHEN the Shell needs administrator permission to edit the Administrators key file, THE Shell MUST run `facade machine authorized-keys` through Windows' permission prompt. THE command MUST accept only `add <full machine ID> <marker name> <ed25519 key>` or `remove <full machine ID>`, the latter also with `--ask`, with which it raises that prompt itself for a caller that cannot, such as Facade Extension; it MUST name the file itself, MUST write it as SEC-33 says and MUST NOT connect to the daemon or the network. IF the permission is not given, THEN THE Shell MUST report the edit as not made. |
| SEC-48 | WHEN `machine.remove` specifies a `scope`, THE daemon MUST refuse the request without removing anything if `keep_authorization` is `true`. WHEN `machine.remove` omits `scope`, THE daemon MUST refuse the request without removing anything unless `keep_authorization` is `true`. WHEN a valid `machine.remove` request specifies a `scope` and this machine has a saved connection to the other machine, THE daemon MUST use that connection to ask the other machine to perform its part of the removal before deleting the saved connection, MUST limit the SSH exchange to 120 seconds and MUST report the other machine's outcome in `there`. WHERE there is no saved connection, THE daemon MUST NOT use SSH and MUST omit `there`. WHEN `machine.remove` has the `plain` scope, THE daemon MUST NOT edit this machine's key files. WHEN `machine.remove` has the `bidirectional` scope, THE daemon MUST follow the sequence specified in SEC-37, MUST give this machine's key file outcome in `authorization`, and MUST NOT ask for administrator permission. WHEN `machine.remove` omits `scope` and sets `keep_authorization` to `true`, THE daemon MUST NOT use SSH or edit this machine's key files. It MUST refuse the request if the machine is unknown here. For a known machine, it MUST remove any saved connection to that machine or, if there is none, return a result without a transport. |

### Details

- (SEC-2) With YOLO on, `--approval-mode yolo` overrides the approval mode in the person's own Oh My Pi configuration.
- (SEC-4) `reading.startup.question` in the CLI's rule file defines the question and the answer. Depending on the CLI,
  Facade Framework trusts the folder, accepts Kiro's warning or keeps Codex's current model. For about 30 seconds after
  the CLI process starts, the daemon looks for the question on a complete screen that shows text and has been still for
  one second. Sending the selection keys starts a separate 10-second wait for the answer to appear selected. The daemon
  does not recheck the screen between deciding to send a key and sending it. It stops trying to answer if it starts
  typing a message, the CLI reports that it is working or a person presses a key in an attached terminal. Text or keys
  from a Shell command or an MCP call also end the search. Queuing a message leaves the search active so the daemon
  can answer the question before it types the message.
- (SEC-10) Only the agent's holder knows the agent's creation tree and the run's YOLO setting.
- (SEC-12) Check the Audience column in the [operations table](interfaces/daemon-api.md#operations)
  before changing who may call an operation. Only a person can stop every agent at once.
- (SEC-14) On Windows, the pipe also accepts connections from the same account in another login session, including
  SSH.
- (SEC-15) The relay sends its UTF-8 environment variables in `hello`. They may contain API keys.
- (SEC-21) Claude Code, GitHub Copilot CLI, Pi, Oh My Pi, Qoder and Qwen Code get the token in a file
  in the run's private folder.
- (SEC-25) A nested session such as `claude -p` can use the CLI's own relay entry without a run token. It has separate
  session evidence and joins as a Guest.
- (SEC-33) An administrator's SSH session on Windows is elevated, so the remote SSH helper can write
  `administrators_authorized_keys`.
- (SEC-34) If the other machine cannot find or update `known_hosts`, the Shell reports the full cause and any cleanup
  failures, then gives one tip on verifying the return host. For other return connection failures, it suggests keeping
  `facade machine connect` open while remote agents need this machine.
- (SEC-36) Without a saved connection, nothing changes on the other machine. The Shell explains this and suggests
  `facade machine remove --bidirectional` to revoke that machine's access here.
- (SEC-37) A machine that already revoked this machine's key may refuse the SSH login.
- (SEC-42) Version 0.1.0 also wrote entries without a Facade home path. Grok Build writes the whole file again when it
  saves a setting. For a run in the home folder, that file is the person's own `~/.grok/config.toml`.
- (SEC-46) Agents in the Windows desktop session can use the account's Credential Manager sign-ins, clipboard and
  screen. They get the desktop session's limited token even if the SSH login has a full administrator token.
- (SEC-47) `facade machine authorized-keys` cannot identify its caller. If the edit requires elevation, someone at the
  desktop must approve the Windows prompt.
- (SEC-48) `expected_machine_id` takes precedence over the machine's name. The other machine may already have acted,
  so the daemon continues a scoped removal even if the caller disconnects. The removal can succeed even if remote
  cleanup fails or the daemon cannot update the local key file.

## Why it works this way

- **The OS user is the boundary.** Any process running as that user can connect as a Shell client and read the run
  folders. Tokens distinguish runs so a nested session or stray relay does not act for the wrong agent. They provide no
  protection against code running as the same user.
- **Machines trust each other fully (SEC-39).** A saved connection allows an SSH login to the remote account. Facade
  Framework cannot restrict the commands that account can run over SSH.
- **An installed SSH key grants access to the account (SEC-32).** Facade Framework needs a normal SSH login to probe the
  machine, install and upgrade itself, and run `facade machine serve` and the SSH helper. A `command=` restriction
  replaces the requested command. Supporting these operations would require a dispatcher on each receiving machine and
  migration of existing keys.
- **SSH and the Windows desktop (SEC-46).** If Facade Framework is running on the desktop, agents started remotely
  already use that session. Starting the services there over SSH grants no additional access.

## Not done

- YOLO off is not a sandbox. A `facade` command typed in an agent's terminal acts as the person (SEC-16).
- With YOLO off, Facade Framework leaves startup questions and work approvals to you and the CLI, except that it still
  approves its own tools where supported (SEC-6). With YOLO on, it answers a startup question only as SEC-4 allows.
- With YOLO off, Oh My Pi asks for nothing unless the person sets its approval mode, because its own default is `yolo`
  (SEC-2).
- With YOLO on, some sandboxes stay on (SEC-2). A company's policy can force the sandbox of Copilot, Devin or Grok
  Build. Kiro has no option that turns its sandbox off for one run. Facade Framework leaves a `--sandbox` option that
  the person passes in place.
- Grok Build keeps the sandbox profile that a session started with (SEC-2). A session started with YOLO off keeps its
  sandbox after YOLO is turned on. A session started with YOLO on stays without one after YOLO is turned off. Grok Build
  then refuses to resume it while `GROK_SANDBOX` names another profile.
- Connected machines have no per-machine or per-agent permissions. The receiving daemon checks the route and trusts the
  caller identity supplied by the forwarding machine (SEC-39).
- On Windows, run files and the store inherit the Facade home's access control list.
- `facade machine remove` leaves any `known_hosts` entries added for the return connection in place.

## Inconsistencies and open questions

Known weaknesses of run tokens (SEC-18, SEC-21):

- **Run tokens on command lines.** Codex and Muse Code receive the run token as a command-line argument. The
  relay also receives it as an argument unless it starts on Windows with `--run-credential-from-env` (SEC-21). On
  systems that expose process arguments across accounts, other users can see the token. Only processes running
  under the daemon's account can connect to it (SEC-14).
- **Run tokens in the environment.** Antigravity, Devin, Grok Build, Kimi Code, Kiro and OpenCode receive the run
  token in `FACADE_RUN_TOKEN`. OpenCode's inline configuration contains no run token. On Unix, the shell launcher
  reads the token, unsets the variable and passes the token to the relay as the value of `--run-credential`. On
  Windows, the relay reads the token from the variable and removes the variable from its own environment
  (SEC-21).

  Other processes that the CLI starts can inherit `FACADE_RUN_TOKEN`. If an agent starts Devin, Grok Build or
  Kimi Code directly in the same project folder, the new session can use the shared server entry and pass the
  inherited token to its relay. The relay then acts on behalf of the original agent's run instead of joining as a
  Guest. We identified this possibility by reading the code and have not tested it.
- **Run tokens and MCP servers.** Kimi Code sends an HTTP or SSE server the value of the environment variable named in
  the server's `bearerTokenEnvVar` setting. If that setting names `FACADE_RUN_TOKEN`, the server receives the run token.
  The token is of no use on another computer or in another account, because only the daemon's account can connect
  (SEC-14).

## Change guide

- **YOLO.** Follow the [startup change guide](lifecycle.md#startup-change-guide). If the promise
  to the person changes, update [the product description](../../product.md) too.
- **Reach.** Check individual lookups, lists, watches and delivery together. A caller denied a
  lookup must not learn about the agent through a watch. Update the managed agent instructions
  in `framework/crates/base/src/texts/` and their golden files in the same commit.
- **Run tokens.** Exercise launch, MCP and Guest scenarios. Trace the token from the kernel's run
  preparation through the driver to verification by the daemon. Test a reconnect as well as a start.
- **A new CLI.** Use a shared entry only if the CLI reads MCP definitions exclusively from user
  and project files. Keep shared entries independent of any run (SEC-42). If the person's own
  entry can serve a run, verify the session evidence and every process between the CLI and relay
  (SEC-25).
- **SSH.** Check key installation and removal on both machines, including the Shell's trust text
  (SEC-35). The machine authorization scenarios run only on Unix. Check Windows by hand, including
  [desktop startup over SSH](network.md#change-guide).
