# Facade Framework interface

## Guide

Facade Extension runs no CLI itself: it asks Facade Framework, as a client of the daemon of the window's Facade home,
through one connection per window ([WIN-10](../window.md)). This document says which part of the
[Daemon API](../../../framework/spec/interfaces/daemon-api.md) the extension uses and how: the hello and the versions
it offers, its answer to `closing`, each operation it calls and each topic it watches, with its caller and what it
sends, the exact targets it names, and how a failure becomes the words the person reads. The wire itself - frames,
methods, types and error reasons - is the Daemon API's and is not repeated here.

The extension is an editor client, `kind` `ide`. It serves no MCP tools and sends no messages: agents reach Facade
Framework through its own MCP relay ([MCP-1](../../../framework/spec/interfaces/mcp.md)). What the window does with
the connection - starting Facade Framework, reconnecting, a takeover, a failed start - is in [window](../window.md).
A change to anything here changes a published contract, and follows Facade Framework's
[compatibility review](../../../framework/islands/engineering.md#compatibility-contracts).

```mermaid
flowchart LR
  P["Pickers: Filter Agents, New Agent, Resume Agent, Manage Machines"] --> L
  A["Workspace agents: start, stop, rename, open, Pin restoration"] --> L
  T["Terminal view: agent tabs"] --> L
  S["Edit in facade.json"] --> L
  U["The upgrade from 0.1.5"] --> L
  L["Facade Framework connection, one per window"] -->|"hello kind ide, call, watch, unwatch"| D[("Daemon of the window's Facade home")]
  D -->|"responses, changed, watch_ended, start_queued, closing"| L
```

### Rules

1. **CALL-1** The window connects to the daemon socket that
   [DAPI-1](../../../framework/spec/interfaces/daemon-api.md) and
   [DAPI-2](../../../framework/spec/interfaces/daemon-api.md) name for its Facade home. On macOS and Linux it first
   checks that the socket folder is a directory owned by this user and is not a symbolic link ([SEC-14](../../../framework/spec/security.md)); on Windows it
   relies on the pipe's access list ([DAPI-3](../../../framework/spec/interfaces/daemon-api.md)). Each attempt to open
   the socket waits up to 2 seconds.
2. **CALL-2** Its first request is `hello` with `api_versions` `[1]`, `build` the extension's `facadeFrameworkVersion`
   and `kind` `ide`. It waits up to 10 seconds for the answer, or what is left of a startup's deadline, then closes
   that connection and tries again.
3. **CALL-3** The answer must select a version the window offered; the window checks nothing else in it. A version
   the window did not offer, or a `protocol_incompatible` or `invalid_argument` refusal
   ([DAPI-7](../../../framework/spec/interfaces/daemon-api.md)), makes the start fail as a different version
   ([WIN-16](../window.md)). A hello refused as `unavailable` or `upgrading` is tried again within the wait.
4. **CALL-4** The window calls an operation only where its connection's hello lists it, and watches a topic only where
   the hello lists the topic; `attach` also needs the operation `attach.resize`. Otherwise the call or watch fails
   with `the installed version of Facade Framework does not support this action`, a refused watch also goes to the
   log, and keys typed in an agent tab are not sent ([TAB-20](../terminals.md)).
5. **CALL-5** The window calls the operations of the operations table below, each for the callers it names, and no
   other: never `agent.send`, `agent.remove`, `machine.connect`, `daemon.log` or `daemon.upgrade`. A machine is added
   and signed in to through Shell's `facade machine add` in a terminal ([PICK-53](../pickers.md)), and locations and
   worktrees come from Facade Framework alone: the extension runs no Git ([EXT-17](../overview.md)).
6. **CALL-6** The window watches `agents` and `machines`, one watch each, for as long as it runs, and `attach`, one
   watch for each open agent tab. After each new connection it asks for every watch it still holds again, each
   starting from its new snapshot, and it releases a watch it no longer needs with `unwatch`. Only the current
   connection's responses, changes and endings count, and only for a watch the window still holds under that ID.
7. **CALL-7** Every call about one agent names it by its exact `{machine_id, agent_id}`
   ([DAPI-10](../../../framework/spec/interfaces/daemon-api.md)), never by a name or a short reference, and a resume
   sends the `target` Resume Agent's list gave, unchanged
   ([DAPI-22](../../../framework/spec/interfaces/daemon-api.md)).
8. **CALL-8** A start sends a `request_id`, so that a repeat cannot start a second agent
   ([DAPI-28](../../../framework/spec/interfaces/daemon-api.md)). New Agent's is new each time: `start-` and 32 hex
   digits. A Pin restart's also records when it was first sent: `start-`, that time in milliseconds since 1970, `-`
   and 32 hex digits. The Pin saves it before the start ([AGENT-26](../workspace-agents.md)), and a restart whose
   answer was lost sends the saved ID again, only within DAPI-28's hour from the time it records and never an ID that
   records none. A start, a resume and New Agent's CLI list on this machine send this machine's terminal environment
   as `env` ([TAB-39](../terminals.md)); on another machine they send none
   ([DAPI-20](../../../framework/spec/interfaces/daemon-api.md)). A start and a resume send the size `80` by `24`,
   which the agent's first tab replaces.
9. **CALL-9** Each line the window reads is one message. A line that is not JSON, or not JSON-RPC 2.0, is logged and
   skipped; a line over the Daemon API's frame limit closes the connection
   ([DAPI-5](../../../framework/spec/interfaces/daemon-api.md)). A response settles its request before any later
   line is read.
10. **CALL-10** On `closing`, the window acknowledges it on that connection as
    [DAPI-42](../../../framework/spec/interfaces/daemon-api.md) asks, then closes it and sends nothing more on it.
11. **CALL-11** A call refused as `upgrading` did not run ([NET-39](../../../framework/spec/network.md)): the window
    sends it again once it is connected to the new build.
12. **CALL-12** A call made while the connection is away waits up to 30 seconds for it to come back. Where it comes
    back to a daemon with another `machine_id` than when the call was made, the call fails with
    `Facade Code restarted. Try again.`. A call then waits for the answer Facade Framework gives it
    ([DAPI-6](../../../framework/spec/interfaces/daemon-api.md)) as long as its connection lasts; when the connection
    closes, every call waiting on it fails with `the connection to Facade Code closed`.
13. **CALL-13** A failed call becomes one plain reason, which ends the sentence of the operation that failed:
    `Facade Code could not {action} {target}: {reason}.` ([EXT-13](../overview.md)). The extension words the reasons of the table
    below. Any other reason is Facade Framework's own message, as it gave it
    ([DAPI-39](../../../framework/spec/interfaces/daemon-api.md)). Where Facade Framework also gives the command that
    repairs it, as for a sign-in ([DAPI-38](../../../framework/spec/interfaces/daemon-api.md)), `Run '{0}' in a terminal.` follows
    with that command; a word with a space or a quote in it is written in double quotes, as JSON writes a string. The
    person reads the reasons in the editor's language; the log's language is [WIN-36](../window.md)'s.
14. **CALL-14** A call that failed in its connection - closed, or no answer in time - or that Facade Framework answered
    `unavailable` with `details.execution` `outcome_unknown`
    ([DAPI-40](../../../framework/spec/interfaces/daemon-api.md)) may have run. A caller that would repeat it checks
    first what happened ([AGENT-25](../workspace-agents.md)), or repeats a start with its `request_id` (CALL-8); any
    other failure did not run.
15. **CALL-15** A `start_queued` notification applies to the matching foreground start or resume
    that is still pending on this connection. The operation shows the destination limit and
    closes its progress when the call finishes. The roster follows the ordinary agents watch.

### Hello

The window sends its manifest's `facadeFrameworkVersion` as `build` in the hello request.

```json
{"jsonrpc":"2.0","id":1,"method":"hello","params":{"api_versions":[1],"build":"<facadeFrameworkVersion>","kind":"ide"}}
```

| Field of the answer | It uses it for |
| --- | --- |
| `api_version` | The connection's version, one the window offered (CALL-3) |
| `build` | The log: `Connected to Facade Framework {0}.` |
| `machine_id` | This machine's ID: the `Local` machine in pickers, local starts, CALL-12 |
| `pid` | Matching the daemon a startup reported ([WIN-3](../window.md)) |
| `ops`, `topics` | Which calls and watches the connection allows (CALL-4) |

### Operations

| Operation | Called by | What the window sends | What it takes from the answer |
| --- | --- | --- | --- |
| `agent.start` | New Agent ([PICK-21](../pickers.md)); Pin restoration ([AGENT-24](../workspace-agents.md)) | `cli`, `folder`, `scope` for another machine, `worktree` for one to make, `name` where one was given, `args`, `model` and `effort` of a Pin, `size`, `env` on this machine, `request_id` (CALL-8) | `agent`, for its card and tab ([AGENT-4](../workspace-agents.md)); `outside_desktop`, which it warns of ([START-65](../../../framework/spec/startup.md)) |
| `agent.resume` | Resume Agent ([PICK-39](../pickers.md)); an ended agent's Resume ([AGENT-16](../workspace-agents.md)); Pin restoration ([AGENT-24](../workspace-agents.md)); the upgrade from 0.1.5 ([WIN-28](../window.md)) | `target`, `size`, `env` on this machine | `agent`; `outside_desktop`, which it warns of ([START-65](../../../framework/spec/startup.md)) |
| `agent.resume_list` | Resume Agent ([PICK-31](../pickers.md)), Resume Agent Here ([PICK-59](../pickers.md)); a 0.1.5 Pin's saved session ([AGENT-31](../workspace-agents.md)) | `scope`, `folder_scope`, `folder` | `items`: ended agents and saved sessions |
| `agent.stop` | Stop Agent ([AGENT-12](../workspace-agents.md)) and window close ([WIN-21](../window.md)) | `selection` of `kind` `targets` with one target for Stop Agent or the selected window-close batch | Stop Agent waits for the final items. Window close accepts a complete `stop_accepted` for its request or the final reply from a v1 peer. Each failed target keeps its reported reason |
| `agent.rename` | Rename Agent ([AGENT-10](../workspace-agents.md)); a 0.1.5 Pin's name ([AGENT-31](../workspace-agents.md)) | `target`, `name` | `agent` |
| `agent.inspect` | Opening an agent, from its card or Go to Agent ([TAB-20](../terminals.md), [PICK-45](../pickers.md)); Pin restoration ([AGENT-24](../workspace-agents.md)) | `target` | `agent` |
| `agent.list` | A 0.1.5 Pin's running agent ([AGENT-31](../workspace-agents.md)) | `scope` `local` | `agents` |
| `agent.screen` | View Output of an agent that ended unexpectedly ([AGENT-16](../workspace-agents.md)) | `target` | `text` |
| `location.list` | The workspace's folders and each agent's folder ([PICK-17](../pickers.md), [PICK-25](../pickers.md), [PICK-27](../pickers.md), [PICK-41](../pickers.md), [PICK-54](../pickers.md), [PICK-55](../pickers.md)) | `folders`, `scope` for another machine | `locations` |
| `cli.list` | New Agent, and the window's ask for the list New Agent will draw, once the workspace has loaded and when this machine's `facade.json` changes ([PICK-18](../pickers.md)); Edit in facade.json where the file is missing, so that Facade Framework writes it ([CMD-12](commands.md), [SET-2](../../../framework/spec/interfaces/settings.md)) | New Agent: `folder`, `scope` for another machine, `env` on this machine; Edit in facade.json: `scope` `local` alone | New Agent: the usable CLIs and any problem of the settings file; Edit in facade.json: nothing |
| `daemon.status` | Edit in facade.json, first, for the file's path ([CMD-11](commands.md)); a 0.1.5 Pin's CLI type ([AGENT-32](../workspace-agents.md)) | Nothing | `settings_file` |
| `machine.rename` | Manage Machines' Rename... ([PICK-51](../pickers.md)) | `machine`, the machine's `selector` from the `machines` watch, and `name`, as typed and trimmed | Nothing |
| `machine.remove` | Manage Machines' Remove... ([PICK-52](../pickers.md)) | `machine`, the machine's `selector` from the `machines` watch, and `scope`, `plain` or `bidirectional` | `machine_id`, `there` and `authorization` |
| `agent.type`, as a notification | Keys typed in an agent tab ([TAB-15](../terminals.md)) | `target`, `input` of `kind` `raw` in base64 | No answer |
| `attach.resize`, as a notification | An agent tab's size and colors ([TAB-20](../terminals.md)) | `watch`, `size`, `colors` | No answer |

### Topics

| Topic | Watched by | Arguments | What it keeps |
| --- | --- | --- | --- |
| `agents` | Workspace agents, once per window ([AGENT-1](../workspace-agents.md)) | None | Every running agent the window can see, and each change; its end is [WIN-20](../window.md) |
| `machines` | The pickers and agent tabs, once per window ([PICK-3](../pickers.md), [PICK-26](../pickers.md), [PICK-47](../pickers.md)) | None | Each machine's name and state |
| `attach` | Each open agent tab ([TAB-20](../terminals.md)) | `target`, `viewer` (the workspace's name, else the editor's), `keep_scrollback`, `size` | The tab's screen: a snapshot, then output and redraws |

### Failures in words

| Failure | Reason | Where it comes from |
| --- | --- | --- |
| No answer in time: a startup that did not finish, or a connection not back within 30 seconds | `Facade Code did not respond within {0} seconds` | The connection (CALL-12) |
| The connection closed while the call waited | `the connection to Facade Code closed` | The connection (CALL-12) |
| The connection came back to another machine ID | `Facade Code restarted. Try again.` | The connection (CALL-12) |
| The operation or topic is not in the hello | `the installed version of Facade Framework does not support this action` | CALL-4 |
| An error without a message | `no error details were provided` | Any call |
| A stop answered neither `stopped` nor `failed` | `Facade Code could not confirm whether {0} stopped. Check whether the agent is still running before trying again.` | `agent.stop` ([AGENT-13](../workspace-agents.md)) |
| Another window holds the workspace's roster lock past its wait | `another window is updating this workspace. Try again in a moment.` | The roster ([DATA-4](storage.md)) |
| An agent tab's machine cannot be reached | `unable to reach {0}`, the machine's name | `attach` ([TAB-20](../terminals.md)) |
| A refusal that gives the command to repair it (`details.command`), such as a sign-in ([DAPI-38](../../../framework/spec/interfaces/daemon-api.md)) | Facade Framework's message, then `Run '{0}' in a terminal.` with the command | Any call |
| Anything else | Facade Framework's message, as it gave it | Any call |

For example, a rename while Facade Framework restarts says
`Facade Code could not rename Ada: the connection to Facade Code closed. Fix the reported problem and try again.`

### Scenarios

- The window connects and sends its hello. The daemon answers with API version 1, its build, machine and catalog.
  The window watches `agents` and `machines` and logs the daemon's build (`Connected to Facade Framework {0}.`).
- You choose Codex in New Agent. The window sends one `agent.start` with the CLI, the folder, this machine's terminal
  environment and a new `request_id`, and takes the agent's card from the answer.
- You stop an agent whose CLI exited a moment before. Facade Framework answers `failed` with `ended`; the window
  counts the agent stopped.
- A newer build takes over. The window answers `closing`, connects to the new build, and asks for its watches again;
  a rename sent meanwhile, refused as `upgrading`, is sent again and succeeds.
- Facade Framework on this machine shares no daemon API version with the window. The window says
  `Facade Code cannot connect to this version of its background service. Update the Facade Code extension, then reload the window.`

### Why it works this way

- Exact references, never names: what a name or number selects is Facade Framework's to resolve when the call
  arrives ([DAPI-10](../../../framework/spec/interfaces/daemon-api.md),
  [DAPI-11](../../../framework/spec/interfaces/daemon-api.md)); only the reference names one agent for sure.
- The hello checks only the version it selected: Facade Framework's protocol types fix the rest of the answer
  ([Daemon API](../../../framework/spec/interfaces/daemon-api.md)).
- The hello's catalog decides what the window calls, so a window and a daemon of different builds work together where
  they share an API version, and a missing operation reads as a missing feature, not as a broken call.
- One connection per window keeps every call and watch in order and lets one reconnect bring everything back.
- Only the current connection's answers count, so a late answer from a connection already replaced cannot change a
  card or a tab.
- A start's `request_id` makes it safe to repeat when its answer is lost
  ([DAPI-28](../../../framework/spec/interfaces/daemon-api.md)).
- The window's own reasons are few and plain; every other reason is Facade Framework's, which says what went wrong in
  its own words better than a translation of it could. Where it gives the command that repairs it, the window says
  that command, so that the person knows what to run.

### Not done

- No MCP: the extension serves no tools and uses none ([EXT-19](../overview.md)).
- No messages: no `agent.send`, and no 🔔 notices of its own.
- No `agent.remove`: the extension never removes an agent's record.
- No machine added or signed in to through the API: Add Machine and Sign In run Shell's `facade machine add` in a
  terminal ([PICK-53](../pickers.md)).
- No Facade Framework log read through the API: the window's own log is [WIN-36](../window.md)'s.
- No call by name or short reference, and no call without the hello's catalog listing it.

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| CALL-1 | WHEN the window connects, THE extension MUST connect to the socket that DAPI-1 and DAPI-2 name for the home, MUST on macOS and Linux verify that the socket folder is a directory owned by this user and is not a symbolic link (SEC-14), and MUST wait up to 2 s for each attempt. | `extension/vscode/src/host/framework/rpc.ts` `daemonSocketPath`, `connectDaemonSocket`, `socketFolderIsOurs`; `extension/vscode/src/base/connect.ts` `connectWithin`; `extension/vscode/src/host/framework/connection.ts` `CONNECT_WAIT_MS` | `extension/vscode/src/test/frameworkConnection.test.ts` `uses the exact daemon socket name` | implemented |
| CALL-2 | WHEN a socket is open, THE extension MUST send `hello` with `api_versions` `[1]`, `build` set to `facadeFrameworkVersion` and `kind` `ide` before any other request, and MUST close the connection where no answer comes within 10 s or the startup's remaining time. | `extension/vscode/src/host/framework/connection.ts` `Link.attempt`, `HELLO_WAIT_MS`; `extension/vscode/src/base/frameworkProtocol.ts` `DAEMON_API_VERSIONS` | `extension/vscode/src/test/frameworkConnection.test.ts` `uses the same monotonic deadline for editor hello across wall-clock changes` | implemented |
| CALL-3 | WHEN the hello is answered, THE extension MUST require that it selects an offered `api_version` and MUST check no other field, and IF it does not or the hello is refused as `protocol_incompatible` or `invalid_argument` with code -32602, THEN MUST fail as a different version; IF it is refused as `unavailable` or `upgrading`, THEN it MUST try again. | `extension/vscode/src/host/framework/connection.ts` `verifyHello`, `Link.attempt` | `extension/vscode/src/test/frameworkConnection.test.ts` `accepts the offered API independently of the software build and tolerates future catalog entries`, `rejects a daemon selecting an API the editor never offered`, `retains the incompatible hello refusal and sends no legacy takeover request` | implemented |
| CALL-4 | IF the connection's hello does not list an operation, THEN THE extension MUST fail its call with `the installed version of Facade Framework does not support this action` and MUST NOT send raw input; IF it does not list a topic, or `attach.resize` for `attach`, THEN it MUST end that watch with the same reason and log the refusal. | `extension/vscode/src/host/framework/connection.ts` `Link.call`, `Link.notify`, `Link.startWatch`, `Link.watchRefused`, `unsupported` | none | implemented |
| CALL-5 | THE extension MUST call only `agent.start`, `agent.resume`, `agent.resume_list`, `agent.stop`, `agent.rename`, `agent.inspect`, `agent.list`, `agent.screen`, `location.list`, `cli.list`, `daemon.status`, `machine.rename` and `machine.remove`, and send only `agent.type` and `attach.resize` as notifications. | `extension/vscode/src/host/framework/types.ts` `EditorCalls`, `EditorTopic`, `FrameworkLink` | none | implemented |
| CALL-6 | THE extension MUST hold one `agents` and one `machines` watch per window and one `attach` watch per open agent tab, MUST ask for each held watch again on every new connection, MUST `unwatch` a released one, and MUST act only on responses, changes and endings of the current connection for a watch it holds under that ID. | `extension/vscode/src/host/framework/connection.ts` `Link.addWatch`, `Link.startWatch`, `Link.currentWatch`, `Link.changed`, `Link.watchEnded` | `extension/vscode/src/test/frameworkConnection.test.ts` `reconnects Attach when the new daemon reuses a watch ID` | implemented |
| CALL-7 | WHEN the extension calls about one agent, IT MUST name it by its exact `{machine_id, agent_id}`, and WHEN it resumes a listed item, IT MUST send that item's `target` unchanged. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.stopReference`, `FrameworkAgents.rename`, `FrameworkAgents.inspect`, `FrameworkAgents.requestResume`; `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.watchAttach`; `extension/vscode/src/base/frameworkProtocol.ts` `AgentRef` | `extension/vscode/src/test/pickers.test.ts` `…named ended-record reads precede the saved scan and batches preserve rows and cursor` | implemented |
| CALL-8 | WHEN the extension starts an agent for New Agent, IT MUST send a new `request_id` of `start-` and 32 hex digits; WHEN it restarts a Pin, IT MUST send `start-`, the first sending's time in milliseconds, `-` and 32 hex digits, and IF that restart's answer was lost, THEN it MUST send the saved ID again only within an hour of that time and never an ID without a time; WHEN it starts or resumes an agent, or lists CLIs for New Agent, on this machine, IT MUST send this machine's terminal environment as `env`, and on another machine none; a start and a resume MUST send the size 80 by 24. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.start`, `FrameworkAgents.startRecord`, `FrameworkAgents.startPinned`, `START_REQUEST_WINDOW_MS`, `FrameworkAgents.requestResume`, `INITIAL_TERMINAL_SIZE`; `extension/vscode/src/host/framework/pinRestore.ts` `restoreFrameworkPins`; `extension/vscode/src/ui/pickers/newAgent.ts` `newAgent`; `extension/vscode/src/host/framework/index.ts` `activateFramework` (`listClis`) | `extension/vscode/src/test/host.frameworkPinRestore.test.ts` `…a lost Pin restart reuses its request ID and an expired restart sends nothing` | implemented |
| CALL-9 | WHEN the extension reads a line, IT MUST log and skip one that is not JSON or not JSON-RPC 2.0, MUST close the connection for one longer than DAPI-5's frame limit, and MUST settle a response's request before it reads the next line. | `extension/vscode/src/host/framework/rpc.ts` `Connection`; `extension/vscode/src/base/lines.ts` `lineReader`, `MAX_JSON_LINE_BYTES` | none | implemented |
| CALL-10 | WHEN the installed connection receives `closing`, THE extension MUST acknowledge it as DAPI-42 asks, close that connection and send nothing more on it. | `extension/vscode/src/host/framework/connection.ts` `Link.closing` | `extension/vscode/src/test/frameworkConnection.test.ts` `reconnects Attach when the new daemon reuses a watch ID` | implemented |
| CALL-11 | IF a call is refused as `upgrading`, THEN THE extension MUST send it again on a later connection. | `extension/vscode/src/host/framework/connection.ts` `Link.call` | none | implemented |
| CALL-12 | WHILE the connection is away, a call MUST wait up to 30 s for it, then fail with `Facade Code did not respond within 30 seconds`; IF the connection comes back with another `machine_id`, THEN the call MUST fail with `Facade Code restarted. Try again.`; WHEN a connection closes, every call waiting on it MUST fail with `the connection to Facade Code closed`. | `extension/vscode/src/host/framework/connection.ts` `Link.call`, `Link.until`, `RECONNECT_WAIT_MS`; `extension/vscode/src/host/framework/rpc.ts` `Connection`, `connectionClosed`, `responseTimeout` | none | implemented |
| CALL-13 | WHEN a call fails, THE extension MUST give the reason of the failure table where it applies, ELSE Facade Framework's message as given, followed by `Run '{0}' in a terminal.` with the command where the refusal's `details.command` gives one, each word that holds a space or a quote written as a JSON string, and MUST put it in the localized operation failure, with any recovery instruction as its second sentence. | `extension/vscode/src/host/framework/rpc.ts` `errorOf`, `responseTimeout`, `connectionClosed`; `extension/vscode/src/host/framework/connection.ts` `unsupported`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.stopReference`; `extension/vscode/src/host/framework/workspace.ts` `withWorkspaceLock`; `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.unreachable`; `extension/vscode/src/host/framework/daemonTypes.ts` `DaemonError` | `extension/vscode/src/test/frameworkConnection.test.ts` `carries typed startup refusal and planned restart details through the editor adapter`, `…a refusal that gives the command to repair it says that command, quoted where a word needs it; others say Facade Framework's message alone` | implemented |
| CALL-14 | THE extension MUST treat a call that failed in its connection, or that Facade Framework answered `unavailable` with `details.execution` `outcome_unknown`, as one that may have run, and every other failed call as one that did not. | `extension/vscode/src/host/framework/agents.ts` `mayHaveRun`; `extension/vscode/src/host/framework/rpc.ts` `isConnectionError` | none | implemented |
| CALL-15 | WHEN the current connection tells a pending foreground start or resume that its destination had no slot, THE extension MUST show `Waiting to start. This machine is already starting {0} agents.` in that operation's progress until the call resolves or fails. The notification MUST apply only to the matching request ID. | `extension/vscode/src/host/framework/rpc.ts` `Connection`, `extension/vscode/src/host/framework/agents.ts` `waitingToStart()` | `extension/vscode/src/test/frameworkConnection.test.ts` `CALL-15, START-63 notifies only the pending call named by the daemon`, `extension/vscode/src/test/host.frameworkStart.test.ts` `CALL-15: the launch progress lasts until its original start succeeds` | implemented |

### Invariants

- One connection per window; every call and watch of the window goes through it.
- No request before the hello, and no call or watch the hello does not list.
- Every call about an agent names its exact reference; a resume sends the listed target unchanged.
- Only the installed connection's responses, changes and endings act on the window.
- The window's own reasons are those of the failure table; every other reason is Facade Framework's message as given.

### Change guide

| To change | Touch | Run | Update |
| --- | --- | --- | --- |
| The hello and its checks | `extension/vscode/src/host/framework/connection.ts` `Link.attempt`, `verifyHello` | `npm run compile`, `npm test` (`frameworkConnection.test.ts`) | This file; the compatibility review for a new API version |
| An operation or topic used | `extension/vscode/src/host/framework/types.ts` `EditorCalls`, `EditorTopic`; the caller | `npm test` | This file's tables; the caller's page |
| The wire types | `framework/crates/base/src/protocol/api_v1/`, regenerated into `extension/vscode/src/base/frameworkProtocol.ts` by Facade Framework's protocol test, never edited by hand | Facade Framework's `FACADE_REGENERATE=1 cargo test -p facade-base --test protocol_files`, then `npm run compile` | [Daemon API](../../../framework/spec/interfaces/daemon-api.md) |
| A reason's words | `extension/vscode/src/host/framework/rpc.ts`, `connection.ts`, or the caller | `node scripts/l10n.mjs export`, then `node scripts/l10n.mjs check` | This file's failure table; EXT-13 |

Run the commands from `extension/vscode/`, and the Facade Framework one from `framework/`. A change to a rule's behavior
renames the tests that cover it to cite its CALL-n.

### Pitfalls

- `extension/vscode/src/base/frameworkProtocol.ts` is generated from Facade Framework's protocol crate; an edit by hand is
  lost at the next generation and hides a contract change.
- `Connection.ask` without a wait waits for as long as the connection lasts: only the hello and the wait for a
  connection have limits.
- `Link.notify` answers whether the input was handed to a usable connection, not whether it reached the CLI: a
  notification gets no reply ([DAPI-6](../../../framework/spec/interfaces/daemon-api.md)).
- `startDaemon` reads Facade Framework's typed refusals from a `facade-editor-daemon-error` line on standard output;
  any other failure of the program keeps its exit code and standard error as the reason.

### Inconsistencies and open questions

1. **Rules without a test:** CALL-4, CALL-5, CALL-9, CALL-11, CALL-12 and CALL-14. CALL-8's test covers only a Pin
   restart's request ID.
