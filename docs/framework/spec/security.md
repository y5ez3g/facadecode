# Security

## Guide

This document says who can act through Facade Framework and how far. It covers what YOLO changes in each CLI
and in an agent's Facade tools, what a managed agent and a Guest can do through the MCP tools, how a run's
credential reaches its relay, and how the daemon keeps one process from acting as another. It also covers what
`facade machine add` and `facade machine remove` do to SSH authorization on each machine, and which machines an
agent can then reach. The OS user is the boundary. Facade Framework keeps other users out of the daemon. Within one
user it tells the person, each managed run and each Guest apart. Connected machines trust each other as fully as
their SSH logins do. Startup, messaging and the network's own mechanics are in `startup.md`, `messaging.md` and
`network.md`.

```mermaid
flowchart LR
  subgraph A["Machine A, one OS user"]
    CLI["CLI run"] -->|"stdio MCP"| R["facade-mcp relay"]
    R -->|"1. checks the daemon end is the same user"| S[("daemon socket: 0700 folder or owner-only pipe")]
    S --> D["daemon"]
    D -->|"2. actor: run token digest, or process chain + session, else Guest"| ACT{"actor"}
    ACT -->|"3. reach: person or YOLO on = every agent; YOLO off = creation tree"| OP["operation"]
    D <-->|"lock holder PID + birth, both ways"| K["keeper"]
  end
  P["Person: Shell or Facade Extension"] -->|"hello terminal / ide: the person's reach"| S
  OP -->|"forwarded call carries the caller and its YOLO"| N["machine session over SSH"]
  N --> D2["daemon on machine B applies the same reach"]
  ADD["facade machine add"] -.->|"only when sign-in needs a password: this home's key into B's authorized_keys"| D2
```

### Rules

1. **SEC-1** Each start and resume reads YOLO from the `facade.json` of the machine that runs the agent. YOLO is on
   when the file is missing or empty. A file that cannot be read refuses the launch. The run keeps the value it read.
2. **SEC-2** With YOLO on, every launch gets the rule's work options, whoever started it. With YOLO off, the CLI's
   normal approvals and sandbox apply, Oh My Pi gets its explicit ask mode, and Grok Build its default mode with only
   Facade's tools allowed.
3. **SEC-3** Startup trust options need YOLO on and an unattended launch: MCP `start_agent`, `facade start -d` or
   `facade resume -d`. A start forwarded to another machine uses that machine's setting, within SEC-9.
4. **SEC-4** The daemon answers a CLI's folder trust question only for such a launch. It answers only while the
   question, the trusting answer and its selection are all on screen, and it logs the answer.
5. **SEC-5** A `clis` entry in `facade.json` cannot set the approval, sandbox, trust or MCP options Facade Framework
   sets itself.
6. **SEC-6** Facade's own tools are allowed in the run's configuration in both YOLO modes, where the CLI's wiring
   writes an allowance.
7. **SEC-7** A Guest takes YOLO from the settings when it joins and keeps it for its connection, across a daemon
   restart too. If the settings cannot be read, the Guest gets YOLO off.
8. **SEC-8** The person and agents with YOLO on reach every agent. An agent with YOLO off reaches only the agents of
   its creation tree. An ID outside its reach is refused, and a name outside it names nothing.
9. **SEC-9** An agent's start joins its creator's tree, and a person's start begins a new tree. A child that an
   agent starts has YOLO on only when both its machine's setting and its creator's run have it on. Its launch notes
   say when the creator kept it off. A person's start takes the machine's setting.
10. **SEC-10** The daemon that holds an agent's record enforces reach, using the caller the call carries.
11. **SEC-11** Reach limits only finding and acting on existing agents. It does not limit which machine an agent
    starts on, or which machines, CLIs and locations it lists.
12. **SEC-12** MCP callers get eight tools. People-only operations are refused to them: resume, attach, machine
    changes, status, the log, upgrade and stopping everything.
13. **SEC-13** A machine list for an agent shows the connection state and a fixed SSH failure cause. The person
    on the dialing machine also sees the saved destination and repair guidance (NET-14, NET-15). A daemon accepts
    a fixed cause from the saved-route replies of peers and discards the original diagnostic.
14. **SEC-14** Only the same OS user can open the daemon's socket. On Windows this includes the same account
    in another logon session.
15. **SEC-15** The relay checks that the daemon end runs as its own user before it sends its hello and environment.
    On Windows, Facade Framework's client socket makes the same check.
16. **SEC-16** The daemon refuses an `mcp` hello that does not come through the relay. A `terminal` or `ide` hello
    acts as the person.
17. **SEC-17** The daemon binds each relay connection to the relay's process, by PID and start time, and refuses a
    relay whose process it cannot read.
18. **SEC-18** Each start or resume that gives Facade's tools makes a new 256-bit run token. The daemon keeps only
    its SHA-256 digest.
19. **SEC-19** A relay with a token acts for the running run whose digest matches. For a run still starting, it
    waits up to 10 seconds. For an ended run, it is refused. A token that matches no run is refused at every tool
    call, logged once without the token, and never joins as a Guest. Its handshake and tool list still answer.
20. **SEC-20** After a daemon restart, a run's digest is restored only for the same process and run number.
21. **SEC-21** The token reaches the relay in a file in the run's private folder, on the CLI's command line or in
    its environment, as each CLI needs. Antigravity's plugin reads the token in its launcher. For the shared entries
    of Devin, Grok Build and Kiro the Windows relay or the Unix launcher reads it.
22. **SEC-22** The daemon never keeps `FACADE_RUN_TOKEN` from a relay's environment. A launch from inside a run drops
    the run's identity variables and wiring.
23. **SEC-23** The shown launch command and launch notes redact the token. A Windows batch refusal reports an
    argument's position. If Muse cannot start through a batch wrapper, the caller, launch notes and service logs
    receive no token.
24. **SEC-24** Each run's private folder is new and random. On Unix its folders are 0700 and its files 0600.
25. **SEC-25** A relay without a token acts for a managed run only when its process ancestry, host executables and
    session evidence match that run. Each request must match again. A verified relay process is bound durably
    to its original CLI process and agent on this machine. An unknown reconnect can establish a binding only
    for a relay and original run that both predate the migration from schema 8. The recovered run's committed
    process must agree with the keeper and the relay's live ancestry. The same-user socket check still applies.
26. **SEC-26** A relay that connects for the first time with no token and proves no run joins as a Guest at its
    first tool call. The Guest is known by its relay process and leaves when the relay does.
27. **SEC-27** Each tool call acts only for the actor its relay connection proved, and only while that run or Guest
    is current.
28. **SEC-28** A Guest has the same eight tools as a managed agent. Others can inspect it, rename it and message it
    while online. They cannot type into it, read its screen, stop it, remove it or resume it.
29. **SEC-29** An agent's start takes its creator's environment: a managed run's CLI environment, or a Guest's relay
    environment, which stays in memory. What the creator's entry `env` set or removed, such as a key, a service
    address or a home folder, is not part of it (START-57). A start sent to another machine carries only colors and
    the unattended flag. That machine uses its own login environment.
30. **SEC-30** The keeper and the daemon accept each other only as this user's process holding the other's lock.
31. **SEC-31** `machine add` first uses SSH credentials that already work without a prompt, and then writes no
    authorized_keys.
32. **SEC-32** When sign-in needs a password, `machine add` installs this Facade home's own key on the other machine
    and proves it. If the proof fails, the key is removed.
33. **SEC-33** On Windows, an Administrators account's key goes into `administrators_authorized_keys`, which only an
    elevated process writes. A login over SSH is one. Where `add --bidirectional` or `remove --bidirectional` edits
    that file on this machine from a terminal without those rights, the Shell asks Windows for the person's
    permission (SEC-47).
34. **SEC-34** `--bidirectional` has the other machine dial back on the default SSH port. It may install that
    machine's key here, and a failed return removes it again.
35. **SEC-35** Add and connect show what the connection allows: the trust note, the one-way note, each installed key
    and the logout warning.
36. **SEC-36** `machine remove` takes this machine's key back from the other machine: over the saved connection it
    has the lines marked with this machine's ID removed there, then removes the saved connection, saying each as it
    is done. It leaves this machine's key files alone. A machine with no such line is reported as such. When the
    other machine cannot be reached or its build cannot make the removal, the saved connection goes all the same, and
    the Shell warns that the other machine may still accept the key, gives the commands that take it back later and
    exits 1. Without a saved connection nothing changes on the other side, and the Shell names `machine remove
    --bidirectional`, which revokes that machine's key here. The daemon's `machine.remove` keeps this order for the Shell and Facade
    Extension: with a `scope` it asks the other machine over the saved connection, removes the saved connection whatever
    the answer and says what became of each side. It ends that SSH exchange 120 seconds after it began, and a machine
    that had not answered by then counts as not answered. Once begun it runs to its end, also where the caller leaves.
    Without a `scope` it uses no SSH: unless `keep_authorization` is set, it removes the saved connection and revokes the other
    machine's key lines here, also for a known machine with no saved connection; if that fails, it reports the error and
    gives the local caller the completed route result. On Windows, an error that requires elevation gives the command to
    run from an Administrator terminal.
37. **SEC-37** `machine remove --bidirectional` cleans both sides: it has the other machine's daemon remove its
    return connection and revoke this machine's key there, then removes the saved connection and revokes the other
    machine's key here. It confirms that machine's ID first and reports each side. When the other machine refuses
    this machine's own key, as after it removed this machine itself, the Shell says its side could not be checked,
    removes this machine's side and succeeds. Without a saved connection it cleans this machine alone, and a full
    machine ID that no machine here has still gets its key lines revoked here. The Shell does this through
    `machine.remove` with the `bidirectional` scope, as Facade Extension does. The daemon does not ask Windows for
    administrator permission: it says that the file needs it, and the caller asks (SEC-47).
38. **SEC-38** Revocation and rollback remove only Facade's own marked lines, never the person's.
39. **SEC-39** A connected machine can act for any caller from itself or from machines it routes to. The daemon
    checks only the route.
40. **SEC-40** An agent reaches the machines that are connected now, those reachable through them and those with
    a remembered route. Only a direct connection installs Facade Framework.
41. **SEC-41** The managed instructions tell the model its reach.
42. **SEC-42** Runs in a folder share one `facade` entry for each of Devin, Grok Build and Kiro. Devin uses
    `.devin/mcp_config.local.json` and Grok Build uses `[mcp_servers.facade]` in `.grok/config.toml`. Kiro uses
    the whole `.kiro/agents/facade.json` file, which Facade recognizes by its JSON value. The entries hold no
    token or agent ID. Facade adds its entry while runs use it, then removes what it added when the last one ends.
    Grok Build's table is Facade's by its values, however the file lays them out, as Grok Build writes the whole
    file again when it saves a setting; it does so with `~/.grok/config.toml`, the project file of a run in the
    home folder. A file or same-name entry of the person's own that prevents adding Facade's entry stays in place.
    The run starts without Facade tools and its launch notes say why.
43. **SEC-43** A shared entry offers a relay connection only with a run token of the right form. A `${…}` that the CLI
    passed on unexpanded counts as none. A Devin, Grok Build or Kiro session that the person starts in that folder
    therefore gets no Facade tools.
44. **SEC-44** Where `~/.claude.json` or a Cursor `mcp.json` names a `facade` server, a Grok Build run turns off
    Grok Build's import of it, so that no second relay starts beside the run's.
45. **SEC-45** A settings problem shows a string it received only for a setting with fixed choices: `yolo`, and a
    CLI entry's `type`, `icon` and `enabled`. Any other string shows as "a string", because the problem can reach a
    model through `start_agent` and the string can be a key.
46. **SEC-46** On Windows, the scheduled task that starts the services in a desktop session (NET-56) runs as the
    same account, named by its SID, only while that account is signed in, with the session's limited token, at
    normal priority and with no stored password. It is named `Facade Framework start <16 hex>` and deleted after
    the start. A desktop session of another account is never used. Agents started there get what a start on that
    desktop gets: the account's Credential Manager sign-ins and the desktop session, including its clipboard and
    screen.
47. **SEC-47** The edit that needs administrator permission is a hidden command of the Shell's own, `facade machine
    authorized-keys`, which adds or removes the lines of one machine, named by its full ID, in the Administrators key
    file and does nothing else. It names that file itself, from the ProgramData folder Windows reports, writes it as
    any key edit does (SEC-33), and opens no connection. It cannot tell who runs it: what keeps it to a person is
    Windows' own prompt, which someone at the desktop has to accept, and the daemon's rule that only a person adds or
    removes machines. Without a desktop, or when the person declines, nothing is edited.

### What YOLO adds, per CLI

The `launch.yolo` section of `framework/crates/drivers/src/<cli>/<cli>.json` lists the arguments that the kernel adds in
`framework/crates/kernel/src/interface/launch.rs`. The CLI's driver in `framework/crates/drivers/src/<cli>/` applies the
YOLO settings when YOLO is on. With YOLO off, only the Grok Build and Oh My Pi drivers add arguments to set the approval
mode. "Every launch" applies to attended and unattended launches alike (SEC-2). "Unattended" also needs YOLO on (SEC-3).

| CLI (rule) | YOLO on, every launch | YOLO on, unattended only | Trust question the daemon answers | YOLO off adds | Facade tools allowed by |
| --- | --- | --- | --- | --- | --- |
| Claude Code (`claude`) | `--dangerously-skip-permissions`; setting `sandbox.enabled: false` | setting `skipDangerousModePermissionPrompt: true` | "Quick safety check": `Yes, I trust this folder` | nothing | `--allowedTools mcp__facade` |
| Codex (`codex`) | `--dangerously-bypass-approvals-and-sandbox` | `-c projects={<folder> = {trust_level = "trusted"}}` and a model notice setting | none | nothing | `default_tools_approval_mode = "approve"` |
| Antigravity (`agy`) | `--mode accept-edits --dangerously-skip-permissions`; setting `enableTerminalSandbox: false` | setting `trustedWorkspaces: [<folder>]` | none | nothing | setting `permissions.allow` |
| GitHub Copilot CLI (`copilot`) | `--allow-all` | none | "Do you trust the files in this folder?": `1. Yes` | nothing | `--allow-tool=facade` |
| Devin (`devin`) | `--permission-mode dangerous` | `--respect-workspace-trust=false` | none | nothing | setting `permissions.allow: mcp__facade__*` |
| Grok Build (`grok`) | `--always-approve` | `--trust` | none | `--permission-mode default --allow MCPTool(facade__*)` | with YOLO off, `--allow MCPTool(facade__*)`; with YOLO on, `--always-approve` |
| Kiro (`kiro-cli`) | `--trust-all-tools` | `--trust-workspace` | trust-all-tools warning: `Yes, I accept` | nothing | shared agent rule allowing `facade/*` |
| Muse Code (`muse`) | `--disable-approval --disable-sandbox` | `--trust-workspace` | none | nothing | `PermissionRequest` hook allows the run's Facade tools |
| Oh My Pi (`omp`) | `--approval-mode yolo` | none | none | `--approval-mode always-ask` | setting `tools.approval` per Facade tool |
| OpenCode (`opencode`) | `--auto` | none | none | nothing | `permission` `facade_*: allow`, after the person's rules |
| Pi (`pi`) | none | `--approve` | none | nothing | none written (open question 1) |
| Qoder (`qoder`) | `--permission-mode bypass_permissions` | setting `permissions.trustDirectories: [<folder>]` | none | nothing | entry `trust: true` |

### Reach, per caller

| Caller | How the daemon knows it | Reaches existing agents | Can start agents | Notes |
| --- | --- | --- | --- | --- |
| Person in Shell or Facade Extension | `terminal` or `ide` hello on the same-user socket | every agent on every reachable machine | yes, on any reachable machine | people-only operations too (SEC-12) |
| `facade` typed inside an agent's terminal | a Shell hello, like the person's | every agent | yes | only the CLI's own approvals stand in the way |
| Managed agent, YOLO on | run token or native proof | every agent on every reachable machine | yes | instructions say "you can reach agents on all reachable machines" |
| Managed agent, YOLO off | run token or native proof | its creation tree, across machines | yes, on any reachable machine | its children run with YOLO off (SEC-9) |
| Guest, YOLO on | relay process, first tool call | every agent | yes, with its relay's environment | YOLO is the snapshot from when it joined |
| Guest, YOLO off | relay process, first tool call | the tree it heads | yes | a Guest heads its own tree; its children run with YOLO off |
| Another machine | SSH-authenticated machine session | as the caller it forwards | as the caller it forwards | SEC-39: trusted as a whole |

### Where a run's token travels

| CLI | Carrier of `--run-credential <token>` |
| --- | --- |
| Claude Code | `mcp.json` in the run's private folder, named by `--mcp-config` |
| Codex | `-c mcp_servers.facade.args=[...]` on the CLI's command line |
| Muse Code | `-c mcpServers.facade=...` on the command line. There is none when Muse Code's own settings already name Facade's server: the run is then proved natively (SEC-25) |
| OpenCode | `OPENCODE_CONFIG_CONTENT` in the CLI's environment |
| Antigravity | `FACADE_RUN_TOKEN` in the CLI's environment. The `/bin/sh` or PowerShell launcher of the run's private plugin passes it on |
| Devin | `FACADE_RUN_TOKEN` in the CLI's environment. The project's shared `.devin/mcp_config.local.json` entry passes it to its launcher (SEC-42, SEC-43), unless a Facade entry Devin already has serves the run and proves it natively |
| Grok Build | `FACADE_RUN_TOKEN` in the CLI's environment. The project's shared `[mcp_servers.facade]` table in `.grok/config.toml` passes it to its launcher as a `${…}` reference and names the Facade home (SEC-42, SEC-43, START-67) |
| Kiro | `FACADE_RUN_TOKEN` in Kiro's environment, passed on by the launcher in the shared `.kiro/agents/facade.json` agent (SEC-42, SEC-43) |
| GitHub Copilot CLI, Pi, Oh My Pi, Qoder | a file in the run's private folder |
| any run with a token | the relay's own command line: `facade-mcp --run-credential <token>` |

### Machine commands and SSH authorization

| Command | On this machine | On the other machine | Shown |
| --- | --- | --- | --- |
| `machine add X`, working credentials | saves the connection | nothing written | trust note on a first save, one-way note |
| `machine add X`, password sign-in | saves the connection after the key proof | appends this home's key `ssh-ed25519 ... # facade:<this name>:<this ID>` | "Installed the Facade Framework SSH key on X. This allows ... without a password.", trust note on a first save, one-way note |
| `machine add --bidirectional X` | as above. If X cannot log in here with its own credentials, appends X's key `# facade:<X name>:<X ID>` | as above. Saves a return connection to `<account>@<source address>` on the default SSH port, and may trust this machine's host keys for that address | both "Installed ..." lines, "Saved return connection ...". A failed return exits 1 |
| `machine connect X` | nothing written | nothing written | trust note on the first connection |
| `machine remove X` | removes the saved connection; its key files stay as they are | removes the lines marked with this machine's ID, over the saved connection | "Removed the Facade Framework SSH key from X." or "No Facade Framework SSH key from this machine was found on X.", then "Removed the saved connection to X."; exit 1 with a warning and the commands to run later if X cannot be asked. With no saved connection: "No saved connection to X was found." and the `--bidirectional` command |
| removal from Facade Extension | the daemon removes the saved connection and the lines marked with X's ID. No SSH | nothing: this machine's key stays | the daemon's result or error |
| `machine remove --bidirectional X` | removes the saved connection and the lines marked with X's ID, asking Windows for permission where the file needs it | X's daemon removes its return connection and the lines marked with this machine's ID | each side's outcome; exit 1 if either is unconfirmed. If X refuses this machine's own key: "X no longer accepts this machine's Facade Framework SSH key. Its connection and authorization settings could not be checked." and, once this side is clean, "The local connection and SSH authorization have been removed.", exit 0 |

### Scenarios

For a failed SSH return (SEC-34), failure to update or locate the configured user known_hosts file
retains the complete cause, including its punctuation and lines. The Shell keeps the return direction
and any reported host-trust cleanup or key-rollback failure, then gives one final instruction to verify
the return host in the SSH trust configuration. Other return failures keep their existing connection
advice. A new caller accepts the two previous known_hosts context forms; an older caller keeps its
older first-line rendering. These display choices do not change trust checks, writes or rollback.

- You leave YOLO on and an agent starts Claude Code with `start_agent`. Facade Framework adds
  `--dangerously-skip-permissions`, turns Claude Code's sandbox off for the run and answers its folder trust question.
  You see an agent that works without approval prompts. The daemon log says the trust question was answered because
  YOLO is on.
- You run `facade start claude` in your own terminal with YOLO on. The work options apply, but the trust question
  waits for you, as with any attended launch.
- You set `"yolo": false`. Later runs get no YOLO options, and their tools reach only their creation tree. A
  `send_message` to a7, outside the tree, returns "a7 is out of reach: with YOLO off you reach only your creation
  tree; nothing was done".
- An agent with YOLO off starts an agent on machine B, where YOLO is on. The child runs with YOLO off, and its launch
  notes say "Kept YOLO off for this run, though this machine's setting is on, because the agent that started it has
  YOLO off." Both reach only their tree.
- You register `facade-mcp` in an external app. Its first tool call joins it as a Guest with this machine's YOLO at
  that moment. It keeps that value until its relay ends.
- An agent in a managed Claude Code run starts `claude -p` with a session of its own. That session's relay proves no
  managed run, so it joins as a separate Guest and never acts as the agent.
- You run `facade machine add devbox`, and SSH asks for your password. Facade Framework installs this home's key on
  devbox, logs in again with only that key, and saves the connection. You see "Installed the Facade Framework SSH key
  on devbox. This allows ... to log in to ... without a password.", followed by "Note: While connected, devbox and any
  machine with a route from it can control agents on this machine and start new ones, even with YOLO off."
- Your laptop has a saved connection to devbox, and devbox has one to gpu. An agent on the laptop with YOLO on lists
  agents and sees gpu's too, reached through devbox. A start on gpu through devbox only wakes gpu. If gpu has no
  Facade Framework, the start fails with "Facade Framework is not installed on gpu; nothing was installed."
- You added devbox with a password, as above, and run `facade machine remove devbox`. Facade Framework logs in with
  that key and has devbox remove its line, then removes the saved connection, and you see "Removed the Facade
  Framework SSH key from devbox." and "Removed the saved connection to devbox." Your own key files do not change.
- gpu once added your machine with a password, and you never saved a connection to gpu. You run
  `facade machine remove gpu` and see "No saved connection to gpu was found." and the command that revokes gpu's
  access, `facade machine remove --bidirectional gpu`. Running it takes gpu's key out of your authorized_keys; on a
  Windows Administrators account without elevation, Windows first asks for your permission.
- You run `grok` yourself in a folder where an agent runs Grok Build. Your session reads the same `facade` table in
  `.grok/config.toml`, but your environment holds no run token, so the entry opens no relay connection and your session
  has no Facade tools.

### Why it works this way

- **The OS user is the boundary.** Any process of the user can read the run folders and open the daemon socket as a
  Shell. The run token tells runs apart, so a nested session or a stray relay does not act as the wrong agent where
  the token travels in the run's own files or arguments (open question 8 covers a token in the environment). It does
  not guard against code that runs as the same user.
- **The relay checks the user before it speaks.** Its hello carries the CLI's whole environment, which may hold API
  keys. It goes only to the user's own daemon.
- **Only digests are kept.** The store and launch notes never hold a token that would work.
- **Shared entries carry no token.** The project entry of Devin, Grok Build or Kiro serves each of its runs in the folder, so
  each run's token comes from its own environment, and a person's own session there gets no tools. Antigravity's
  plugin works the same way, though each run loads its own copy (open question 8).
- **Machines trust each other fully.** A saved connection is an SSH login to the account, which can already run any
  command there. A limit inside Facade Framework would not stop it, so the trust note says "even with YOLO off".
- **An installed SSH key signs in as the account (SEC-32, SEC-38).** Facade appends a public key and
  a marker, like a plain key installed with `ssh-copy-id`. Subject to the account's SSH policy, that key
  permits a shell and commands until revoked. Facade uses the account's normal SSH login for platform
  and login probes, installation and upgrades, `machine serve`, `ssh-admin` and the Windows bootstrap.
  A `command=` restriction would replace the requested shell or command. Supporting those operations
  through a forced command would require a command dispatcher on every receiving machine and migration
  of existing key entries. [OpenSSH authorized keys](https://man.openbsd.org/sshd.8#AUTHORIZED_KEYS_FILE_FORMAT)
  [OpenSSH ssh-copy-id](https://github.com/openssh/openssh-portable/blob/master/contrib/ssh-copy-id.1)
- **A start over SSH on Windows runs in the desktop (SEC-46).** When the desktop already runs Facade, agents that
  other machines start there run in the desktop session (SEC-14). A start woken over SSH now does the same, so the
  other machines gain nothing new. Their agents get the desktop's limited token instead of the SSH login's full
  administrator token, and the task cannot run in another account's session.
- **One marked key per Facade home.** The marker names the machine ID, so removal and rollback touch only Facade's
  lines. Credentials that already work are used first, so often nothing is written at all.
- **The daemon revokes.** Every client removes a machine through the daemon. It reports revocation failures and
  logs the cause. On Windows, a failure requiring elevation to update `administrators_authorized_keys` gives the
  command to run from an Administrator terminal. The Shell uses the machine ID to retry the local key update.

### Not done

- YOLO off is not a sandbox. A `facade` command typed in an agent's terminal acts as the person.
- No per-machine or per-agent permissions exist between connected machines. A forwarded caller is not checked beyond
  its route.
- With YOLO off, Facade Framework approves none of the CLI's own work prompts. They wait for the person. It answers a
  folder trust question only as SEC-4 allows.
- On Windows, run files get no access list of their own. They inherit the Facade home's.
- A default `machine remove` does not touch the other machine. No `remove` deletes known_hosts records that a return
  connection added.
- A start that reaches a machine still running Facade Framework 0.0.1 through another machine does not upgrade it
  first (SEC-40), so that machine gives the child its own YOLO setting alone. A start over a direct connection upgrades
  it first, and SEC-9 then applies.

### Known issues

- **Windows revocation with a standalone 0.0.3 Shell.** A 0.0.3 Shell can use the same Facade home as a 0.0.4
  daemon. When the daemon needs elevation to revoke an SSH key, the old Shell exits with status 1 before it
  can revoke the key, even in an Administrator terminal. Upgrade the Shell, confirm `facade --version` reports
  0.0.4, then retry the removal with the same full machine ID from the Administrator terminal. The owner confirmed
  this known issue for 0.0.4 on 2026-12-03 (m19356).

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| SEC-1 | WHEN a start or resume is prepared, THE daemon MUST read YOLO from the executing home's `facade.json` (true when the file is missing or holds only spaces and comments), MUST refuse the launch when the file cannot be read, and MUST record the value for the run. | `framework/crates/daemon/src/control/start.rs` `Control::check_local_start`, `Control::start_in`; `framework/crates/daemon/src/control/resume.rs` `Control::resume_agent`; `framework/crates/base/src/settings.rs` `read` | `framework/tests/tests/yolo.rs` `each_launch_reads_yolo_from_the_settings_file_and_keeps_it_for_its_run`, `a_settings_file_that_cannot_be_read_refuses_every_start`, `a_resume_reads_yolo_from_the_settings_file_as_a_start_does` | implemented |
| SEC-2 | WHILE YOLO is on for the run, THE kernel MUST add the arguments listed in `launch.yolo.work` to every launch, and THE CLI's driver MUST apply the CLI's YOLO settings to every launch. WHILE YOLO is off, THE kernel MUST NOT add the rule's `work` arguments, and THE CLI's driver MUST NOT apply the CLI's YOLO settings. WHILE YOLO is off, THE drivers for Grok Build and Oh My Pi MUST each set the approval mode explicitly on the command line, and THE other drivers MUST NOT add an option to set it. | `framework/crates/kernel/src/interface/launch.rs` `rule_args`; `framework/crates/drivers/src/claude/launch.rs` `prepare`; `framework/crates/drivers/src/agy/launch.rs` `prepare`; `framework/crates/drivers/src/grok/launch.rs` `prepare`; `framework/crates/drivers/src/omp/launch.rs` `prepare` | `framework/crates/drivers/src/claude/launch.rs` `person_yolo_adds_the_work_arguments_and_settings`, and the same test in the `launch.rs` of agy, codex, muse, opencode and pi; `framework/crates/drivers/src/grok/launch.rs` `grok_keeps_its_normal_approvals_with_yolo_off`; `framework/crates/drivers/src/omp/launch.rs` `start_11_the_approval_mode_follows_yolo`; `framework/tests/tests/yolo/launch.rs` `mcp_starts_apply_updater_policy_in_both_yolo_modes_and_gate_startup` | implemented |
| SEC-3 | WHEN a launch is unattended (MCP `start_agent`, Shell `start -d` or `resume -d`) AND YOLO is on in the executing home, THE kernel MUST add the arguments listed in `launch.yolo.startup` and THE CLI's driver MUST apply the CLI's startup settings. Otherwise, THE kernel and the CLI's driver MUST NOT make these additions. | `framework/crates/kernel/src/interface/launch.rs` `startup_args`; `framework/crates/drivers/src/codex/launch.rs` `unattended_overrides`; `framework/crates/drivers/src/claude/launch.rs` `prepare`; `framework/crates/drivers/src/agy/launch.rs` `prepare`; `framework/crates/drivers/src/qoder/launch.rs` `prepare`; `framework/crates/daemon/src/control/start.rs` `Control::start` | `framework/tests/tests/yolo/launch.rs` `attended_shell_starts_leave_trust_and_updates_to_the_person`, `a_forwarded_mcp_start_keeps_agent_policy_and_uses_the_destination_yolo` | implemented |
| SEC-4 | WHEN a run may answer trust (YOLO on and unattended) AND the rule's question, trusting answer and its selection are on a still screen, THE daemon MUST press the rule's keys once and log it; IF the run may not, THEN THE daemon MUST NOT answer. | `framework/crates/kernel/src/runtime/agent/readiness.rs` `Readiness::begin`, `TrustStart::advance`; `framework/crates/daemon/src/control/start.rs` `Control::start_in` | `framework/crates/kernel/src/runtime/agent/actor/start.rs` `only_an_allowed_run_answers_and_only_the_trust_question_with_its_selection_on_yes`; `framework/tests/tests/yolo.rs` `an_agent_start_answers_claude_s_trust_question_once_when_the_target_home_permits_it` | implemented |
| SEC-5 | IF `args` in a `clis` entry includes an option reserved by the rule or a `-c` key managed by the CLI's driver, THEN THE settings check MUST report "…, which Facade Framework manages. Remove this argument". | `framework/crates/kernel/src/interface/launch.rs` `Cli::problems_at` | `framework/crates/drivers/src/codex/launch.rs` `an_option_facade_sets_or_decides_is_refused_in_every_spelling_its_cli_takes`, and the same test in the `launch.rs` of agy, claude, muse, opencode and pi | implemented |
| SEC-6 | WHEN a run gets Facade Framework's tools, THE CLI's driver MUST include any permissions the CLI's wiring specifies for those tools, whether YOLO is on or off. | `framework/crates/drivers/src/claude/launch.rs` `prepare`, `framework/crates/drivers/src/agy/launch.rs` `prepare`; `framework/crates/drivers/src/codex/launch.rs` `server_overrides`, `framework/crates/drivers/src/opencode/launch.rs` `allow`; `framework/crates/drivers/src/muse/tools.rs` `approval`; `framework/crates/drivers/src/grok/launch.rs` `prepare` | `framework/crates/drivers/src/claude/launch.rs` `claude_gets_a_server_file_of_the_run_its_tools_allowed_and_no_project_facade_server`, `framework/crates/drivers/src/codex/launch.rs` `codex_gets_overrides_with_its_tools_approved_and_a_longer_wait_for_the_server` | implemented |
| SEC-7 | WHEN a relay joins as a Guest, THE daemon MUST commit this machine's YOLO as the Guest's snapshot (false when the settings cannot be read) and MUST keep an existing snapshot for that Guest. | `framework/crates/daemon/src/control/guests/mod.rs` `guest_yolo`, `Guests::keep_member`; `framework/crates/daemon/src/records/store/guests.rs` `GuestTable::keep_guest` | `framework/tests/tests/yolo.rs` `a_guest_takes_yolo_from_the_settings_file_as_it_joins_for_its_reach`, `yolo_is_captured_at_each_launch_and_at_the_guests_first_tool_call` | implemented |
| SEC-8 | WHEN a caller names an agent, THE daemon MUST resolve it within reach (person or YOLO on: all; YOLO off: same root agent and root machine), MUST refuse an ID outside reach with "<id> is outside your creation tree; YOLO is off, so the request was not executed", and MUST NOT match a name outside reach. | `framework/crates/daemon/src/network/lookup.rs` `Reach::from`, `Reach::reaches`, `Reach::refusal`, `lookup` | `framework/crates/daemon/src/network/lookup.rs` `yolo_off_reaches_the_creation_tree_and_yolo_on_and_the_person_reach_every_agent`, `a_reference_resolves_within_reach`; `framework/tests/tests/yolo.rs` `an_agent_whose_run_has_yolo_off_reaches_only_its_creation_tree` | implemented |
| SEC-9 | WHEN an agent starts an agent, THE daemon MUST record the caller as creator and its root as the new root, and MUST give the child YOLO on only if both the executing home's setting and the caller's YOLO are on, adding a launch note when the caller kept it off; WHEN a person starts one, THE daemon MUST make it its own root and take the setting. | `framework/crates/daemon/src/control/start.rs` `Control::start_in`; `framework/crates/kernel/src/runtime/runs/preparation/mod.rs` `Preparation::compose` | `framework/tests/tests/yolo.rs` `a_run_with_yolo_off_starts_its_children_with_yolo_off`, `a_child_joins_its_creator_s_tree_and_the_person_s_start_heads_its_own`; `framework/tests/tests/yolo/launch.rs` `a_forwarded_mcp_start_keeps_agent_policy_and_uses_the_destination_yolo` | implemented |
| SEC-10 | WHEN a call about an existing agent arrives, local or forwarded, THE holding daemon MUST apply the reach of the call's caller; WHILE the caller is an agent with YOLO off, THE daemon MUST NOT stream other machines' agent changes to it. | `framework/crates/daemon/src/network/directory.rs` `Network::local_target`, `Network::local_agent_records`; `framework/crates/daemon/src/access/topics.rs` `Access::watch_agent_records`; `framework/crates/daemon/src/bus/delivery/mod.rs` `Bus::send_to_agent` | `framework/tests/tests/yolo.rs` `a_refused_peer_action_preserves_the_run_inbox_files_and_saved_route` | implemented |
| SEC-11 | THE daemon MUST NOT apply reach to starts, machine lists, CLI lists or locations. | `framework/crates/daemon/src/network/lookup.rs` (module rule); `framework/crates/daemon/src/control/start.rs` `Control::start` | `framework/tests/tests/guests.rs` `a_guest_with_yolo_off_sees_the_agent_it_started` | implemented |
| SEC-12 | WHEN a relay calls the daemon, THE daemon MUST admit only operations open to client kind `mcp`; IF an agent caller, local or forwarded, asks for a people-only operation, THEN THE daemon MUST refuse it (an operation closed to `mcp` is refused as "<operation> is unavailable to this client"; a people-only operation checked by `require_person` is refused as "Only a person can change machine connections", whatever the operation). | `framework/crates/daemon/src/access/relays/mod.rs` `Access::relay` (`authorize(ClientKind::Mcp)`); `framework/crates/base/src/protocol/api_v1/daemon/registry.rs` `require_access`; `framework/crates/daemon/src/network/directory.rs` `require_person`; `framework/crates/daemon/src/access/mcp/verified_tools.rs` `dispatch` | `framework/crates/base/src/protocol/api_v1/daemon/registry.rs` `typed_calls_have_the_same_access_and_decoded_argument_checks`; `framework/tests/tests/machines_agents.rs` `sec_12_authenticated_peer_lists_exact_holder_records_and_local_access_is_refused` | implemented |
| SEC-13 | WHEN an agent caller lists or queries machines, THE daemon MUST limit SSH diagnostics to a fixed cause and remove each connection's SSH transport and SSH interaction. Only a local person MAY receive the saved destination and repair guidance. WHEN a peer reports a saved-route failure, THE receiving daemon MUST discard the peer's free-form diagnostic after deriving the fixed cause. | `framework/crates/daemon/src/network/ssh.rs` `FailedAttempt::for_caller`; `framework/crates/daemon/src/network/session.rs` `SshCause::classify_native`, `project_route_failure`; `framework/crates/daemon/src/records/api.rs` `project_machine` | `framework/tests/tests/machines_routes.rs` `sec_13_a_saved_ssh_failure_hides_the_destination_and_repair_from_agent_lists`, `net_15_sec_13_a_failed_first_hop_names_the_machine_and_the_machine_in_between`, `framework/tests/tests/machines_versions.rs` `sec_13_a_legacy_hop_cannot_publish_raw_ssh_details` | implemented |
| SEC-14 | THE daemon MUST listen on a Unix socket in `/tmp/facade-framework-<uid>/`, a folder owned by the user and made 0700 (refusing a folder another user owns), or on a named pipe owned by the daemon's account SID with an access list that admits only that SID. | `framework/crates/base/src/platform/paths/mod.rs` `socket_dir`; `framework/crates/base/src/platform/sockets/windows.rs` `owner_only_pipe` | `framework/crates/base/src/platform/paths/mod.rs` `tests::dapi_3_the_socket_folder_lets_in_its_own_user_alone`; Windows: `framework/crates/base/src/platform/sockets/windows.rs` `tests::sec_14_service_pipe_admits_the_account_sid_alone` | implemented |
| SEC-15 | WHEN the relay connects, THE relay MUST check that the daemon end runs as its own user before writing its hello. THE relay MUST match the Unix peer UID or the Windows server process's account SID. IF Windows denies opening the server process for query, THE relay MUST match the connected pipe's owner SID instead. THE Windows client socket MUST make the same check. | `framework/crates/relay/src/daemon.rs` `verify_peer_user`, `OpeningLink::open`, `OpeningLink::open_as`; `framework/crates/relay/src/windows.rs` `authenticate`; `framework/crates/base/src/platform/sockets/client/windows.rs` `refuse_other_user` | `framework/crates/relay/src/daemon.rs` `tests::sec_15_the_relay_says_nothing_to_another_user_s_daemon`; Windows: `framework/crates/relay/src/windows.rs` `tests::sec_15_the_relay_refuses_a_pipe_another_user_serves`, `framework/crates/base/src/platform/sockets/client/windows.rs` `tests::dapi_3_a_client_refuses_a_pipe_another_user_serves`; Windows pipe owner: `framework/crates/base/src/platform/windows_token.rs` `tests::sec_15_pipe_owner_must_match_the_account_sid` | implemented |
| SEC-16 | IF a hello of kind `mcp` arrives without the relay contract, THEN THE daemon MUST refuse it and end the connection; WHEN a `terminal` or `ide` hello arrives, THE daemon MUST act for the person. | `framework/crates/daemon/src/access/server/connection.rs` `Connection::hello`; `framework/crates/daemon/src/access/calls.rs` `Access::local_caller` | `framework/tests/tests/protocol.rs` `invalid_offers_and_external_mcp_are_refused_before_admission` | implemented |
| SEC-17 | WHEN a relay says hello, THE daemon MUST identify it by the socket's peer PID and that process's birth, and IF either cannot be read, THEN THE daemon MUST refuse with "The relay's process cannot be read". | `framework/crates/daemon/src/access/relays/mod.rs` `relay_process`, `Access::accept_relay` | none | implemented |
| SEC-18 | WHEN a start or resume gives a run Facade's tools, THE daemon MUST make a new token of 256 bits from the OS random source, pass it to the relay only as `--run-credential`, and keep for verification only its SHA-256 digest, in memory and in the store. | `framework/crates/kernel/src/runtime/runs/preparation/mod.rs` `new_credential`, `Preparation::compose`; `framework/crates/kernel/src/runtime/runs/mod.rs` `credential_digest`; `framework/crates/daemon/src/records/store/mod.rs` `write_launch`, `Store::record_restart` | `framework/tests/tests/protocol.rs` `sec_18_facade_mcp_serves_a_line_with_words_this_build_does_not_know`; `framework/crates/drivers/src/fake/launch.rs` `the_test_cli_runs_the_server_itself`; `framework/crates/kernel/src/runtime/runs/preparation/mod.rs` `sec_18_only_a_run_with_tools_has_the_digest_of_its_credential` | implemented |
| SEC-19 | WHEN a relay presents a token, THE daemon MUST act for the installed running run with that digest; WHILE that run is starting, THE daemon MUST wait up to 10 seconds, then refuse with "…still starting; try again"; IF the run ended, THEN THE daemon MUST refuse with "…no longer available"; IF no run has it, THEN THE daemon MUST answer `initialize` and the tool list as for a Guest, MUST refuse every tool call with "this relay's run credential matches no run…", MUST log that once for the relay without the token, and MUST NOT join the relay as a Guest. | `framework/crates/kernel/src/runtime/runs/keeper_link/registry.rs` `RunRegistry::verify_credential`, `RunRegistry::credential_state`; `framework/crates/daemon/src/access/relays/mod.rs` `Access::relay_run`, `unknown_credential` | `framework/tests/tests/guests.rs` `a_relay_whose_run_credential_matches_no_run_is_refused_and_never_a_guest`; `framework/crates/kernel/src/runtime/runs/mod.rs` `verifying_a_relay_credential_uses_the_daemon_runtime` | implemented |
| SEC-20 | WHEN a recovered daemon restores a run's digest, THE daemon MUST restore it only for the held agent whose PID, birth and run number match the stored record. | `framework/crates/kernel/src/runtime/runs/keeper_link/registry.rs` `RunRegistry::restore_credential`; `framework/crates/daemon/src/records/store/mod.rs` `Store::relay_run` | none | implemented |
| SEC-21 | WHERE a server entry holds no run identity (Antigravity's plugin; the project entry of Devin, Grok Build or Kiro, SEC-42), THE CLI's driver MUST keep the token out of the entry and in `FACADE_RUN_TOKEN`, and THE shell launcher MUST unset it and pass it as `--run-credential`. WHERE a Windows shared entry invokes `facade-mcp.exe --run-credential-from-env`, THE relay MUST remove the token from its process environment before opening the daemon pipe and pass it in the hello args as `--run-credential` (SEC-43). | `framework/crates/drivers/src/agy/launch.rs` `plugin_files`, `launcher`, `windows_launcher`; `framework/crates/kernel/src/interface/mcp.rs` `launcher`; `framework/crates/kernel/src/interface/launch.rs` `LaunchPlan::share_tools`; `framework/crates/drivers/src/devin/tools.rs` `shared_server`; `framework/crates/drivers/src/grok/tools.rs` `server_table`; `framework/crates/drivers/src/kiro-cli/tools.rs` `agent`; `framework/crates/relay/src/windows.rs` `launch_arguments` | `framework/tests/tests/protocol.rs` `sec_21_43_the_windows_shared_relay_clears_the_token_before_hello`; `framework/crates/drivers/src/devin/launch.rs` `runs_share_a_project_entry_without_the_run_s_identity`; `framework/crates/drivers/src/agy/launch.rs` `the_launcher_starts_the_relay_with_or_without_a_credential`; `framework/crates/drivers/src/grok/launch.rs` `a_run_carries_its_credential_and_its_instructions`; `framework/tests/tests/mcp_runs.rs` `sec_21_an_antigravity_run_gets_the_plugin_and_readies_its_tools_before_its_first_turn` | implemented |
| SEC-22 | WHEN a relay says hello, THE daemon MUST drop `FACADE_RUN_TOKEN` (any case) from the environment it keeps; WHEN a launch inherits a run's environment, THE daemon MUST remove the run's identity variables and the rule's wiring. | `framework/crates/daemon/src/access/relays/mod.rs` `Access::accept_relay`; `framework/crates/kernel/src/interface/environment.rs` `clean_inherited`, `keep`; `framework/crates/drivers/src/opencode/launch.rs` `leave_run` | `framework/crates/drivers/src/opencode/launch.rs` `opencode_child_launch_restores_the_original_inline_configuration`, `the_record_for_earlier_versions_names_the_run_s_folder_and_holds_no_credential`, `sec_22_an_edited_inline_configuration_keeps_no_server_of_the_run`; `framework/crates/kernel/src/runtime/runs/preparation/environment.rs` `agent_environment_removes_session_state_and_preserves_user_settings`, `framework/crates/kernel/src/runtime/runs/preparation/mod.rs` `sec_22_a_launch_from_a_shell_never_gets_the_run_s_credential`, `sec_22_a_daemon_started_inside_a_run_passes_on_none_of_its_changes` | implemented |
| SEC-23 | THE daemon MUST redact the run token in the shown and stored launch command and launch notes. THE kernel MUST omit the token from the command's debug representation. WHEN cmd.exe refuses an argument, THE diagnostic MUST use its position and omit its value. A Muse batch refusal MUST omit the credential from the caller error, launch notes, daemon log and keeper log. THE daemon MUST log failed tools-presence checks without details. | `framework/crates/kernel/src/interface/launch.rs` `shown_command`, `redacted`, `framework/crates/drivers/src/muse/launch.rs` `check_wrapper`, `framework/crates/base/src/platform/programs/windows.rs` `quoted_command`, `framework/crates/kernel/src/interface/launch.rs` `CommandLine::fmt`, `framework/crates/daemon/src/access/mcp/verified.rs` `Verified::prepare_presence` | `framework/crates/kernel/src/runtime/runs/preparation/mod.rs` `muse_batch_refusal_keeps_the_run_credential_out_of_diagnostics`, `framework/tests/tests/configuration.rs` `a_muse_batch_refusal_keeps_credentials_out_of_errors_notes_and_logs` | implemented |
| SEC-24 | WHEN a run starts, THE daemon MUST create `<home>/framework/runs/<id>/<16 random hex>/` with folders 0700 and new files 0600 on Unix. | `framework/crates/kernel/src/runtime/runs/preparation/folder.rs` `RunFiles::new`, `RunFiles::create`; `framework/crates/base/src/platform/files/mod.rs` `private_options`, `create_private_folder_all` | `framework/crates/kernel/src/runtime/runs/preparation/folder.rs` `a_run_s_folder_is_new_and_private_and_only_one_counts` | implemented |
| SEC-25 | WHEN a relay without a token calls, THE daemon MUST check whether the CLI process recorded for a managed run is a live ancestor of the relay. IF it is, THEN THE CLI's driver MUST verify the session evidence and every process between the CLI and the relay. WHEN the daemon first verifies that the relay belongs to a managed run, THE daemon MUST commit a binding between the authenticated peer process and the original agent and CLI process before acting for that run. WHEN the relay reconnects, THE daemon MUST verify that the relay still belongs to the same run. IF a reconnecting relay has no saved binding, THEN THE daemon MUST accept proof of the original run only if the keeper still holds the committed run and both the relay and the run predate the migration from schema 8. IF the evidence differs or two runs match, THEN THE daemon MUST refuse the call. | `framework/crates/daemon/src/access/relays/mod.rs` `Access::prove_native_relay`, `Access::native_relay_run`, `Access::relay_ancestor`; `framework/crates/kernel/src/interface/tools.rs` `Tools::relay_owner` and its implementations in individual drivers; `framework/crates/daemon/src/access/relays/bindings.rs` `Bindings::legacy_candidates`; `framework/crates/daemon/src/records/store/native_relays.rs` `NativeRelayTable::keep` | `framework/tests/tests/mcp_relay.rs` `mcp_4_sec_25_start_4_a_native_relay_binds_only_to_the_cli_that_is_its_exact_parent`, `mcp_4_6_sec_25_only_a_proved_native_relay_from_schema_eight_recovers_without_a_saved_binding`, `sec_25_a_native_relay_waits_for_session_evidence_and_the_catalog_can_establish_its_run`; `framework/crates/daemon/src/records/store/native_relays.rs` `a_native_relay_key_keeps_its_original_run_until_that_relay_ends` | implemented |
| SEC-26 | WHEN a relay on its first connection presents no run token and proves no run at its first tool call, THE daemon MUST join it as a Guest known by its relay process, commit its number and YOLO before listing it, and end it when the relay disconnects without answering `closing`. | `framework/crates/daemon/src/access/relays/mod.rs` `RelayConnection::ended`; `framework/crates/daemon/src/control/guests/presence.rs` `Control::join_guest` | `framework/tests/tests/guests.rs` `an_mcp_client_joins_as_a_member_reads_its_messages_and_leaves_with_its_relay`, `a_guest_that_disconnects_while_it_joins_does_not_stay_listed`, `a_session_nested_in_a_run_of_its_own_cli_is_a_guest_of_its_own` | implemented |
| SEC-27 | WHEN a tool call runs, THE daemon MUST act only for the actor bound to that relay connection, and IF that run or Guest is no longer current, THEN THE daemon MUST answer "This relay's run has ended". | `framework/crates/daemon/src/access/relays/mod.rs` `attached_actor`, `BoundActor::current` | `framework/tests/tests/guests.rs` `a_started_agent_s_commands_act_for_it_not_for_the_guest_that_started_it`, `a_guest_cannot_fetch_another_guests_pending_reply` | implemented |
| SEC-28 | THE daemon MUST give Guests and managed agents the same eight tools, and IF a call would type into, read, stop, remove or resume a Guest, THEN THE daemon MUST refuse it. | `framework/crates/daemon/src/access/mcp/verified_tools.rs` `dispatch`; `framework/crates/daemon/src/network/lookup.rs` `OperationTarget::rejection` | `framework/tests/tests/mcp.rs` `sec_28_each_tool_responds_through_a_relay_connection_as_its_golden_file_records` | implemented |
| SEC-29 | WHEN a local agent starts an agent, THE daemon MUST launch it with the caller's CLI environment less what the rule added and what the caller's entry `env` set or removed (START-57), or with a Guest's relay environment, kept in memory only; WHEN a start goes to another machine, THE daemon MUST send only the launch context (terminal colors and the unattended flag), and THE executing daemon MUST use its login environment. | `framework/crates/daemon/src/control/start.rs` `Control::environment_of`, `Control::start`; `framework/crates/daemon/src/control/launch/mod.rs` `launch_environment` | `framework/tests/tests/guests.rs` `a_guest_starts_an_agent_with_its_cli_s_environment`; `framework/tests/tests/yolo/launch.rs` `a_managed_callers_environment_reuse_removes_its_generated_updater_switch` | implemented |
| SEC-30 | WHEN the keeper and the daemon connect, THE keeper and THE daemon MUST each accept the other only as this user's process holding the other's lock, by PID and birth. | `framework/crates/base/src/bootstrap/service/mod.rs` `authenticate_client`, `authenticate_server` | `framework/crates/base/src/bootstrap/service/mod.rs` `a_peer_is_this_user_s_process_holding_the_lock` | implemented |
| SEC-31 | WHEN `machine add` runs, THE Shell MUST first try the person's noninteractive SSH credentials, and IF they work (also after a host-key confirmation), THEN THE Shell MUST save the connection without changing any authorized_keys. | `framework/crates/facade/src/machine/admin.rs` `save_forward`, `ordinary_forward` | `framework/tests/tests/machines_add.rs` `net_33_sec_31_35_a_one_way_add_says_how_to_keep_a_connection_open` | implemented |
| SEC-32 | WHEN sign-in needs credentials, THE SSH helper on the other machine MUST append this home's Ed25519 key (`<home>/framework/ssh/id_ed25519`) as `<key> # facade:<name>:<machine ID>` unless that key is already there, THE helper MUST replace the file atomically, keeping an existing file's owner, mode and access list, THE Shell MUST prove a login with that key alone, and IF the proof fails or the stream ends first, THEN THE helper MUST remove the appended line. | `framework/crates/facade/src/machine/admin.rs` `save_forward`, `AdminState::handle`, `AdminState::finish_key`; `framework/crates/base/src/bootstrap/ssh/authorization.rs` `AuthorizationFile::authorize`, `AuthorizationChange::rollback`; `framework/crates/base/src/bootstrap/ssh/files.rs` `TextFile::write`; `framework/crates/base/src/bootstrap/ssh/keys.rs` `dedicated_identity`, `SshKeyProof::verify` | `framework/tests/tests/machines_add.rs` `authorization::net_33_sec_32_34_37_38_bidirectional_add_proves_each_key_then_removes_only_the_paired_authorizations` | implemented |
| SEC-33 | WHERE the account is in the Windows Administrators group, THE SSH code MUST use `%ProgramData%\ssh\administrators_authorized_keys`, creating it when missing with owner Administrators and access for Administrators and SYSTEM only, and MUST say "writing <path> requires an Administrator terminal" on access errors; otherwise it MUST use `~/.ssh/authorized_keys`, created with an owner-only list. WHERE a two-way add or removal needs to edit that file and the process may not, THE Shell MUST print "Asking Windows for administrator permission to edit <path>." and make the edit as SEC-47 says; IF permission is not given, THEN an add MUST warn as for any key it could not write, and a removal MUST report the error and name `facade machine remove --bidirectional <ID>` to run in an Administrator terminal. | `framework/crates/base/src/bootstrap/ssh/windows.rs` `authorization_path`, `descriptor`; `framework/crates/base/src/bootstrap/ssh/authorization.rs` `AuthorizationFile::with_path_context`; `framework/crates/facade/src/machine/admin.rs` `revoke_key_with_permission`; `framework/crates/facade/src/machine/roster.rs` `report_unrevoked`; `framework/crates/facade/src/machine/admin.rs` `install_return_key` | none | implemented |
| SEC-34 | WHEN `--bidirectional` follows a confirmed forward, THE other machine MUST dial `<account>@<source address>` on the default SSH port with its own credentials first, else send its key for this machine to append and prove; IF the return fails, THEN THE Shell MUST roll back the key it appended, THE SSH helper MUST roll back the host trust it added, and THE Shell MUST keep the forward connection and exit 1. | `framework/crates/facade/src/machine/admin.rs` `link`, `enroll_return`, `prepare_return`, `ReturnAttempt::try_batch`, `ReturnAttempt::save`; `framework/crates/base/src/bootstrap/ssh/keys.rs` `trust_host_keys` | `framework/tests/tests/machines_add.rs` `authorization::net_33_sec_32_34_37_38_bidirectional_add_proves_each_key_then_removes_only_the_paired_authorizations`, `authorization::sec_34_failed_return_proof_rolls_back_just_the_return_and_leaves_the_forward_saved` | implemented |
| SEC-35 | WHEN a connection is saved for the first time or a foreground connection meets a new machine, THE Shell MUST print the trust note; WHEN an add is one-way, THE Shell MUST print the one-way note with the `machine connect` command; WHEN a key is installed, THE Shell MUST say which account it lets log in where. | `framework/crates/facade/src/machine/connection.rs` `print_trust`, `print_logout_cleanup`; `framework/crates/facade/src/machine/admin.rs` `one_way_note`, `Receipt::print`, `AuthorizationScope::target`; `framework/crates/daemon/src/network/machines.rs` `Network::keep_ssh` | `framework/tests/tests/machines_add.rs` `net_33_sec_31_35_a_one_way_add_says_how_to_keep_a_connection_open` | implemented |
| SEC-36 | WHEN a person runs `machine remove` without `--bidirectional`, THE Shell MUST have the machine asked over the saved connection, through `machine.remove` with the `plain` scope, to remove the lines marked with this machine's ID, MUST have the saved connection removed whatever the answer, MUST say what became of each, and MUST NOT edit this machine's key files; IF the removal there is not confirmed, THEN THE Shell MUST warn, give the commands that take the key back and exit 1. WHEN `machine.remove` has a `scope`, THE daemon MUST ask the other machine over a saved connection before it removes that connection, MUST end that SSH exchange 120 seconds after it began, and MUST give the other side's outcome in `there`; with `plain` it MUST NOT edit this machine's key files; it MUST refuse `keep_authorization` with a `scope`. WHEN `machine.remove` without a `scope` names a machine known here, THE daemon MUST remove any saved connection to it, MUST NOT use SSH, and unless `keep_authorization` is set MUST revoke this account's authorized_keys lines marked with its ID, also when no connection was saved (answering then without a transport); it MUST refuse a machine never seen here. IF revocation fails, THE daemon MUST log the cause, return an `unavailable` error and give the local person the completed route result in `error.data.details.removed`. WHERE updating the Windows Administrators file requires elevation, THE error MUST name `facade machine remove --bidirectional <ID>` to run in an Administrator terminal. | `framework/crates/facade/src/machine/roster.rs` `remove`; `framework/crates/facade/src/machine/admin.rs` `remove_over_ssh`; `framework/crates/daemon/src/network/machines.rs` `Network::remove_machine_with_scope`, `Network::remove_machine`, `Network::revoke_ssh_authorization`, `RemoveOverSsh` | `framework/tests/tests/machines_add.rs` `authorization::net_35_sec_36_a_plain_remove_takes_this_machine_s_key_back_and_says_what_it_did`, `authorization::sec_36_a_plain_remove_without_a_saved_connection_leaves_the_keys_and_names_the_command`, `authorization::sec_36_37_a_remove_at_the_daemon_boundary_revokes_the_removed_machine_s_key`, `authorization::dapi_38_sec_36_37_remove_reports_a_failed_revocation_with_the_completed_route`, `authorization::dapi_38_sec_36_37_a_removal_with_a_scope_takes_each_side_and_says_what_became_of_it`; `framework/crates/facade/src/machine/login.rs` `sec_36_a_daemon_s_ssh_that_stalls_is_killed_at_its_end` | implemented |
| SEC-37 | WHEN `machine remove --bidirectional` runs over a saved connection, Facade Framework MUST confirm the remote machine ID, have the SSH helper ask its own daemon to remove the return connection and revoke this machine's lines (the helper revoking again itself), then clean up locally, and MUST exit 1 if either side is unconfirmed; IF the saved connection logs in with Facade Framework's own key alone and the other machine refuses that login, THEN THE Shell MUST report that the other machine's side could not be checked, clean up locally and exit 0. WHERE there is no saved connection, or no machine here has the full machine ID given, THE daemon MUST clean up this machine alone, and THE Shell MUST exit 0 once it is done. THE Shell MUST pass the words that name the machine to `machine.remove`, and MUST ask Windows for permission only where the result says that this machine's key file needs an administrator. WHEN `machine.remove` has the `bidirectional` scope, THE daemon MUST keep this order, MUST give this machine's key file outcome in `authorization`, and MUST NOT ask for administrator permission. | `framework/crates/facade/src/machine/roster.rs` `remove_both`; `framework/crates/facade/src/machine/admin.rs` `remove_over_ssh`, `ask_there`, `remove_exactly`, `AdminClient::confirm`; `framework/crates/daemon/src/network/machines.rs` `Network::remove_machine_with_scope`; `framework/crates/base/src/bootstrap/ssh/mod.rs` `uses_dedicated_key` | `framework/tests/tests/machines_add.rs` `authorization::net_33_sec_32_34_37_38_bidirectional_add_proves_each_key_then_removes_only_the_paired_authorizations`, `authorization::sec_36_37_a_remove_at_the_daemon_boundary_revokes_the_removed_machine_s_key`, `authorization::dapi_38_sec_36_37_remove_reports_a_failed_revocation_with_the_completed_route`, `authorization::net_35_sec_37_bidirectional_remove_confirms_peer_identity_before_revoking_remote_authorization`, `authorization::dapi_38_sec_36_37_a_removal_with_a_scope_takes_each_side_and_says_what_became_of_it`, `authorization::sec_37_a_known_machine_that_is_no_longer_listed_is_removed_by_its_name` | implemented |
| SEC-38 | WHEN revoking a peer, THE SSH code MUST remove only lines `ssh-ed25519 <key> # facade:<name>:<that ID>` in canonical form, and WHEN rolling back, only the lines that attempt appended. | `framework/crates/base/src/bootstrap/ssh/authorization.rs` `AuthorizationFile::revoke_peer`, `belongs_to`; `framework/crates/base/src/bootstrap/ssh/files.rs` `AppendedLines::remove` | `framework/tests/tests/machines_add.rs` `authorization::net_33_sec_32_34_37_38_bidirectional_add_proves_each_key_then_removes_only_the_paired_authorizations` | implemented |
| SEC-39 | WHEN a forwarded call arrives, THE daemon MUST accept it only if the caller's machine is the authenticated peer or one the peer routes to, the route starts here, and its hops are UUIDv4 IDs with no repeat and no return to the origin; THE daemon MUST then serve it as that caller. | `framework/crates/daemon/src/network/connections/mod.rs` `Connections::receive` | none | implemented |
| SEC-40 | THE daemon MUST treat as reachable the machines in its live table (direct sessions and advertised path vectors) and those with a remembered route, MUST open saved hops along a route on demand, and MUST install or upgrade only over a direct connection for `machine add`, a start or a resume onto that machine. | `framework/crates/daemon/src/network/connections/routes.rs` `through`; `framework/crates/daemon/src/network/connections/wake.rs` `passing_through`, `Connections::remember_route`; `framework/crates/daemon/src/network/machines.rs` `Network::open_route` | `framework/tests/tests/machines_versions.rs` `dapi_36_net_9_10_ovr_7_sec_40_a_start_through_another_machine_installs_nothing_behind_it`, `framework/tests/tests/machines_routes.rs` `net_4_sec_40_ensure_route_reopens_the_intermediates_saved_hop`, `framework/tests/tests/machines_versions.rs` `dapi_15_net_9_11_25_42_ovr_7_sec_40_a_query_that_names_a_machine_installs_nothing` | implemented |
| SEC-41 | WHEN a managed run starts, THE daemon MUST end its instructions with "YOLO is on: you can reach agents on all reachable machines." or "YOLO is off: you can reach only your start chain: its first agent and every agent started under it." | `framework/crates/base/src/texts/instructions.rs` `for_managed` | `framework/crates/base/src/texts/instructions.rs` `the_instructions_say_what_the_run_s_yolo_reaches` | implemented |
| SEC-42 | WHERE the CLI is Devin, Grok Build or Kiro, THE CLI's driver MUST provide one shared `facade` entry per folder for runs of that CLI. THE entry MUST contain no run token or agent ID. Devin uses `.devin/mcp_config.local.json`. Grok Build uses a `[mcp_servers.facade]` table in `.grok/config.toml`. The table references `FACADE_RUN_TOKEN` and sets `FACADE_HOME` to the path of the run's Facade home. Kiro uses the entire `.kiro/agents/facade.json` file, which the driver identifies by its JSON value. THE daemon MUST recognize Grok Build's table by its values even if Grok Build has reformatted the file. THE daemon MUST recognize entries that Facade Framework 0.1.1 wrote without an explicit Facade home path so it can reuse or remove those entries. WHEN the last run of that CLI in the folder ends, THE daemon MUST remove Facade Framework's entry and preserve the person's settings. IF the contents of the person's file prevent Facade Framework from adding its entry, THEN the run MUST start without Facade Framework's tools and its launch notes MUST explain why. | `framework/crates/drivers/src/devin/tools.rs` `add`, `take_out`, `is_shared`, `framework/crates/drivers/src/grok/tools.rs` `add_server`, `take_out_server`, `is_table`, `framework/crates/drivers/src/kiro-cli/tools.rs` `add`, `take_out`, `is_agent`, `framework/crates/kernel/src/runtime/runs/preparation/projects.rs` `Projects::started`, `Projects::released` | `framework/crates/drivers/src/devin/tools.rs` `the_server_goes_in_beside_the_person_s_and_comes_out`, `a_file_changed_meanwhile_loses_only_the_server`, `start_67_a_new_run_shares_the_server_that_0_1_1_wrote`, `a_file_that_cannot_take_the_server_stays_as_it_is`, `framework/crates/drivers/src/grok/tools.rs` `the_server_and_the_hook_go_in_and_come_out`, `the_table_that_grok_build_saved_in_its_own_layout_is_still_the_shared_one`, `the_table_goes_from_its_own_place_beside_a_string_that_repeats_it`, `start_67_a_new_run_shares_what_0_1_1_wrote`, `a_file_that_cannot_take_the_table_stays_as_it_is`, `framework/crates/drivers/src/kiro-cli/tools.rs` `the_shared_agent_goes_in_and_comes_out`, `start_67_a_new_run_shares_the_agent_that_0_1_1_wrote`, `an_agent_that_is_not_the_shared_one_stays_as_it_is`, `framework/crates/kernel/src/runtime/runs/preparation/mod.rs` `a_project_that_refuses_the_entries_gives_a_run_without_the_tools`, `framework/crates/drivers/src/devin/launch.rs` `sec_42_devin_leaves_the_entry_of_another_home_and_says_why`, `framework/tests/tests/homes.rs` `sec_42_a_second_home_in_a_folder_leaves_the_first_ones_entries_alone` | implemented |
| SEC-43 | WHEN the shared entry starts, THE shell launcher MUST start no relay and THE direct Windows relay MUST exit before opening the daemon pipe unless the CLI's environment gives `FACADE_RUN_TOKEN` as 64 lowercase hex digits (none, or a `${…}` passed on unexpanded, counts as no token), so that a Devin, Grok Build or Kiro session the person starts in that folder gets no Facade tools from the entry. | `framework/crates/kernel/src/interface/mcp.rs` `launcher`; `framework/crates/relay/src/windows.rs` `launch_arguments` | `framework/crates/kernel/src/interface/mcp.rs` `the_launcher_starts_no_relay_without_the_run_s_credential`; `framework/crates/drivers/src/devin/tools.rs` `sec_43_the_server_starts_only_with_a_run_s_credential`; `framework/crates/drivers/src/grok/tools.rs` `sec_43_the_server_starts_only_with_a_run_s_credential`; `framework/crates/drivers/src/kiro-cli/tools.rs` `sec_43_the_server_starts_only_with_a_run_s_credential`; `framework/tests/tests/protocol.rs` `sec_21_43_the_windows_shared_relay_clears_the_token_before_hello` | implemented |
| SEC-44 | WHEN a Grok Build run uses Facade Framework's shared entry, THE CLI's driver MUST disable each import source that names a `facade` server to prevent a second relay from starting. IF `.claude.json` names such a server for the run, THEN THE driver MUST set `GROK_CLAUDE_MCPS_ENABLED=0`. IF Cursor's user or project `mcp.json` names such a server, THEN THE driver MUST set `GROK_CURSOR_MCPS_ENABLED=0`. | `framework/crates/drivers/src/grok/launch.rs` `imports_off` | `framework/crates/drivers/src/grok/launch.rs` `imports_that_name_facade_are_turned_off_for_the_run` | implemented |
| SEC-45 | WHEN a settings problem says what it received, THE settings reader MUST show a string only for a setting with fixed choices (`yolo`; an entry's `type`, `icon` and `enabled`) and MUST show any other string as "a string". | `framework/crates/base/src/settings.rs` `Json::shown`, `Json::shown_choice`, `parse`; `framework/crates/kernel/src/interface/entries.rs` `Reader::fill`, `Reader::added_type` | `framework/crates/drivers/tests/entries.rs` `a_problem_never_shows_a_string_of_a_free_form_setting` | implemented |
| SEC-46 | WHERE the platform is Windows, WHEN the Shell starts the services through a scheduled task (NET-56), THE task MUST name the Shell's own account SID as its principal, MUST use the interactive token at the least privilege level, MUST store no password, MUST run at normal priority and MUST be named `Facade Framework start <16 hex>`; THE Shell MUST choose only a session whose user SID equals its own and MUST delete the task after the start. | `framework/crates/base/src/bootstrap/start/desktop.rs` `task_definition()`, `own_desktop_session()`, `start_in_desktop()` | `framework/crates/base/src/bootstrap/start/desktop.rs` `sec_46_the_task_runs_as_the_account_while_signed_in_without_a_password`, `net_56_only_a_signed_in_session_of_the_same_account_is_chosen`, `net_56_task_scheduler_takes_the_task_and_deletes_it` | implemented |
| SEC-47 | WHEN the Shell needs administrator permission to edit the Administrators key file, THE Shell MUST run `facade machine authorized-keys` through Windows' permission prompt. THE command MUST accept only `add <full machine ID> <marker name> <ed25519 key>` or `remove <full machine ID>`, the latter also with `--ask`, with which it raises that prompt itself for a caller that cannot, such as Facade Extension; it MUST name the file itself, MUST write it as SEC-33 says and MUST NOT connect to the daemon or the network. IF the permission is not given, THEN THE Shell MUST report the edit as not made. | `framework/crates/base/src/bootstrap/ssh/authorization.rs` `KeyEdit`; `framework/crates/base/src/bootstrap/ssh/windows.rs` `fixed_authorization_path`, `run_elevated`; `framework/crates/facade/src/machine/admin.rs` `revoke_key_with_permission` | `framework/tests/tests/machines_add.rs` `sec_47_the_key_edit_command_takes_one_machine_s_edit_and_nothing_else` | implemented |

### Invariants

1. The store holds only a token's digest, and launch notes and shown launch commands never hold the token
   (SEC-18, SEC-23).
2. A relay's hello, with its environment, reaches only a daemon end that runs as the relay's own OS user (SEC-15).
3. A relay connection acts for one actor at most, and never for another (SEC-25, SEC-27).
4. Reach is computed from the caller of each call, at the daemon that holds the record (SEC-8, SEC-10).
5. The daemon answers no trust question unless YOLO is on and the launch is unattended (SEC-4).
6. Facade Framework adds to authorized_keys only lines of the form `ssh-ed25519 <key> # facade:<name>:<machine ID>`.
   Revocation and rollback remove nothing else (SEC-32, SEC-38).
7. Facade Framework is installed on another machine only over a direct connection (SEC-40).
8. A Guest's YOLO does not change while its connection lasts (SEC-7).

### Change guide

- **A CLI's YOLO options:** edit the `launch.yolo` section of `framework/crates/drivers/src/<cli>/<cli>.json`. In
  `framework/crates/kernel/src/interface/launch.rs`, `LaunchRule::check` validates that section and `rule_args` and
  `startup_args` apply the arguments it lists. In `launch.rs`, the driver's `Launch::prepare` method applies the CLI's
  YOLO settings when YOLO is on. With YOLO off, only the Grok Build and Oh My Pi drivers add arguments there to set the
  approval mode. Run `cargo test -p facade-drivers`, then `framework/tests/tests/yolo.rs` and
  `framework/tests/tests/yolo/launch.rs`. Update the YOLO table here and "Permissions and YOLO" in `docs/product.md`.
- **Reach:** `framework/crates/daemon/src/network/lookup.rs` `Reach`. It is enforced in
  `framework/crates/daemon/src/network/directory.rs` `Network::local_target`, `framework/crates/daemon/src/network/directory.rs`
  `Network::local_agent_records`, `framework/crates/daemon/src/access/topics.rs` `Access::watch_agent_records`,
  `framework/crates/daemon/src/bus/delivery/mod.rs` `Bus::send_to_agent` and `framework/crates/daemon/src/control/resume.rs`. The
  model-facing text is `framework/crates/base/src/texts/instructions.rs` `for_managed`, and its golden files must
  follow.
- **Run tokens:** `framework/crates/kernel/src/runtime/runs/preparation/mod.rs`, the wiring in
  `framework/crates/kernel/src/interface/mcp.rs` and `framework/crates/kernel/src/interface/tools.rs`,
  `framework/crates/drivers/src/<cli>/`, `framework/crates/kernel/src/runtime/runs/keeper_link/registry.rs`,
  `framework/crates/daemon/src/access/relays/mod.rs` and `framework/crates/daemon/src/access/mcp/verified.rs`. Run
  `framework/crates/drivers/tests/launch.rs`, `framework/tests/tests/mcp.rs` and `framework/tests/tests/guests.rs`.
- **A new CLI.** If the CLI reads MCP server definitions only from its own configuration files and those in the project,
  its driver uses `Launch::on_start` to add a single server entry that all runs of that CLI in the project share. It
  uses `Launch::on_end` to remove the entry after the last run (`framework/crates/kernel/src/interface/launch.rs`). The
  server must not identify a run. The launcher on Unix and the relay on Windows read the token from `FACADE_RUN_TOKEN`
  (SEC-21, SEC-42, SEC-43). If the person's own entry can serve the run, the CLI's driver must verify the intervening
  processes and the session evidence in `relay_owner` (SEC-25).
- **authorized_keys:** `framework/crates/base/src/bootstrap/ssh/`, `framework/crates/facade/src/machine/` and
  `framework/crates/daemon/src/network/machines.rs` `Network::remove_machine`.
  Run the `authorization` module of `framework/tests/tests/machines_add.rs`, which is Unix only, and check Windows by
  hand (open question 11).
- **The desktop start on Windows:** `framework/crates/base/src/bootstrap/start/desktop.rs` `task_definition()`
  and `own_desktop_session()`. Keep the principal, logon type, run level, priority and deletion as SEC-46 says,
  and check over real SSH as the network page's change guide says.
- **Safety notes:** `framework/crates/facade/src/machine/connection.rs` and `framework/crates/facade/src/machine/admin.rs`.
  Update the tests that quote them (SEC-35) and "Machines" in `docs/product.md`.

### Pitfalls

- A new connection between machines already known through a third machine gave no safety warning, and the note named
  YOLO only. It now warns on every newly saved connection (#124 `8c8e78aae`, `da1c64815`).
- Oh My Pi started a second `facade` relay from the person's `.codex/config.toml` without the run's token. That relay
  joined as a Guest, so the run's work showed up under the wrong identity. The run's settings now disable that entry
  (#125 `9b25ad53a`).
- A native project relay for Muse Code or Qoder had no launch token. Native process and session ownership are now
  checked when the actor is set and on every request (#122 `24fe7d048`, `b178dc0cf`, `b98613dba`).
- Devin on Windows never got its tools. A shared entry without identity now reads the token from Devin's environment,
  so a person's own session there gets no tools (#125 `40bc8d087`, `25e738ed1`).
- An early relay could authenticate before its run was installed. Tokens are bound to the installed run, and a
  restored digest needs the matching keeper process (`dd783b71e`).
- Foreground and unattended starts could apply the wrong trust policy (#122 `d1b1b62c4`, `2ff8302a0`,
  `c1c606bca`). In a side-by-side install, a Guest relay could reach the default home (#122 `fbb5408d8`).

### Inconsistencies and open questions

1. **Pi gets no Facade tool allowance.** Pi's wiring in `framework/crates/drivers/src/pi/launch.rs`
   `prepare` writes none, while `docs/product.md` says Facade's tool prompts are waived in both modes. With YOLO off,
   Pi may ask the person before each Facade tool call, but the code cannot confirm it. Options: write an allowance, or
   document the exception.
2. **The Shell acts as the person inside an agent's terminal.**
   `framework/crates/base/src/protocol/api_v1/daemon_client.rs` `DaemonClient::connect` always says hello as
   `terminal`, and `framework/crates/daemon/src/access/server/connection.rs` `Connection::hello` accepts any declared
   kind. YOLO off therefore binds only the MCP tools. A CLI that may run commands can bypass it. This is documented in
   `docs/product.md`. Options: keep it; or mark Shell calls made with `FACADE_AGENT` set.
3. **Exit codes differ on an elevation failure.** On a Windows Administrators account without elevation, the default
   remove prints a note and exits 0 (`framework/crates/facade/src/machine/roster.rs` `remove`). `--bidirectional`
   exits 1 for the same failure (`framework/crates/facade/src/machine/roster.rs` `remove_both`). Options: make both exit
   1; or keep 0 for the default.
4. **Tokens appear on command lines.** Every relay's arguments hold `--run-credential <token>`, and so do Codex's and
   Muse Code's `-c` arguments. On systems that show other users' arguments, other users can read the token. It is
   useless without access to the same-user socket (SEC-14). Options: keep it; or move the token into files or the
   environment for every CLI.
5. **Windows run files have no access list of their own.** In `framework/crates/base/src/platform/files/mod.rs`,
   `private_options` and `make_private` do nothing on Windows, and `is_private` is always true there. Run files and
   the store inherit the Facade home's access list. Options: set an owner-only access list, as the SSH files already
   get.
6. **Tokens in the environment reach child processes.** Antigravity, Devin, Grok Build and Kiro runs carry the token in
   `FACADE_RUN_TOKEN` (`framework/crates/kernel/src/interface/mcp.rs` `RUN_TOKEN`), and OpenCode runs carry it in
   `OPENCODE_CONFIG_CONTENT`, so every process the CLI starts inherits it. A Devin or Grok Build session that an agent
   starts itself in its folder reads the same project entry and passes the parent's token on, so it acts as the
   parent run instead of joining as a Guest. This is read from the code, not tested. Options: keep the environment
   route; remove the variable from what the CLI's own commands inherit, where the CLI allows it; check that a relay
   with a token descends from its run's process.
7. **Rules with no test:** SEC-17 (an unreadable relay process), SEC-20 (restoring a digest after a
    restart), SEC-23 (redaction), SEC-33 (Windows Administrators authorization file creation), and SEC-39 (checks on forwarded
    routes). Options: add tests where a change would otherwise go
    unnoticed; keep the project's rule against tests written only to hunt for suspected problems.
