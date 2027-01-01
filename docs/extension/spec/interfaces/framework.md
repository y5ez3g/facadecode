# Framework interface

Use CALL to change the operations and events the VS Code client uses. Check the [daemon contract](../../../framework/spec/interfaces/daemon-api.md)
for wire details and [JetBrains](../jetbrains/rules.md) for the Kotlin client.

Use one editor connection per extension host (WIN-10). Agent tools go through MCP (MCP-1).
Changes to the published contract require the
[compatibility review](../../../framework/engineering.md#compatibility-contracts).

## Rules

| ID | Rule |
| --- | --- |
| CALL-1 | WHEN the window connects, THE extension MUST connect to the socket that DAPI-1 and DAPI-2 name for the home, MUST on macOS and Linux verify that the socket folder is a directory owned by this user and is not a symbolic link (SEC-14), and MUST wait up to 2 s for each attempt. |
| CALL-2 | WHEN a socket is open, THE extension MUST send `hello` with `api_versions` `[1]`, `build` set to `facadeFrameworkVersion` and `kind` `ide` before any other request, and MUST close the connection where no answer comes within 10 s or the startup's remaining time. |
| CALL-3 | WHEN the hello is answered, THE extension MUST require that it selects an offered `api_version` and MUST check no other field, and IF it does not or the hello is refused as `protocol_incompatible` or `invalid_argument` with code -32602, THEN MUST fail as a different version; IF it is refused as `unavailable` or `upgrading`, THEN it MUST try again. |
| CALL-4 | IF the connection's hello does not list an operation, THEN THE extension MUST fail its call with `the installed version of Facade Framework does not support this action` and MUST NOT send raw input; IF it does not list a topic, or `attach.resize` for `attach`, THEN it MUST end that watch with the same reason and log the refusal. |
| CALL-5 | THE extension MUST call only `agent.start`, `agent.resume`, `agent.resume_list`, `agent.stop`, `agent.rename`, `agent.inspect`, `agent.list`, `agent.screen`, `location.list`, `cli.list`, `daemon.status`, `machine.rename` and `machine.remove`, and send only `agent.type` and `attach.resize` as notifications. |
| CALL-6 | THE extension MUST hold one `agents` and one `machines` watch per window and one `attach` watch per open agent tab, MUST ask for each held watch again on every new connection, MUST `unwatch` a released one, and MUST act only on responses, changes and endings of the current connection for a watch it holds under that ID. |
| CALL-7 | WHEN the extension calls about one agent, IT MUST name it by its exact `{machine_id, agent_id}`, and WHEN it resumes a listed item, IT MUST send that item's `target` unchanged. |
| CALL-8 | WHEN the extension starts an agent for New Agent, IT MUST send a new `request_id` of `start-` and 32 hex digits; WHEN it restarts a Pin, IT MUST send `start-`, the first sending's time in milliseconds, `-` and 32 hex digits, and IF that restart's answer was lost, THEN it MUST send the saved ID again only within an hour of that time and never an ID without a time; WHEN it starts or resumes an agent, or lists CLIs for New Agent, on this machine, IT MUST send this machine's terminal environment as `env`, and on another machine none; a start and a resume MUST send the size 80 by 24. |
| CALL-9 | WHEN the extension reads a line, IT MUST log and skip one that is not JSON or not JSON-RPC 2.0, MUST close the connection for one longer than DAPI-5's frame limit, and MUST settle a response's request before it reads the next line. |
| CALL-10 | WHEN the installed connection receives `closing`, THE extension MUST acknowledge it as DAPI-42 asks, close that connection and send nothing more on it. |
| CALL-11 | IF a call is refused as `upgrading`, THEN THE extension MUST send it again on a later connection. |
| CALL-12 | WHILE the connection is away, a call MUST wait up to 30 s for it, then fail with `Facade Code did not respond within 30 seconds`; IF the connection comes back with another `machine_id`, THEN the call MUST fail with `Facade Code restarted. Try again.`; WHEN a connection closes, every call waiting on it MUST fail with `the connection to Facade Code closed`. |
| CALL-13 | WHEN a call fails, THE extension MUST give the reason of the failure table where it applies, ELSE Facade Framework's message as given, followed by `Run '{0}' in a terminal.` with the command where the refusal's `details.command` gives one, each word that holds a space or a quote written as a JSON string, and MUST put it in the localized operation failure, with any recovery instruction as its second sentence. |
| CALL-14 | THE extension MUST treat a call that failed in its connection, or that Facade Framework answered `unavailable` with `details.execution` `outcome_unknown`, as one that may have run, and every other failed call as one that did not. |
| CALL-15 | WHEN the current connection tells a pending foreground start or resume that its destination had no slot, THE extension MUST show `Waiting to start. This machine is already starting {0} agents.` in that operation's progress until the call resolves or fails. The notification MUST apply only to the matching request ID. |

### Hello

Use CALL-1, CALL-2 and CALL-12 for socket, hello and call deadlines. For startup and
reconnection see WIN-11 through WIN-13.

The window sends its manifest's `facadeFrameworkVersion` as `build` in the hello request.

```json
{"jsonrpc":"2.0","id":1,"method":"hello","params":{"api_versions":[1],"build":"<facadeFrameworkVersion>","kind":"ide"}}
```

| Field of the answer | It uses it for |
| --- | --- |
| `api_version` | The connection's version, one the window offered (CALL-3) |
| `build` | The log: `Connected to Facade Framework {0}.` |
| `machine_id` | This machine's ID: the `Local` machine in pickers, local starts, CALL-12 |
| `pid` | Matching the daemon a startup reported (WIN-3) |
| `ops`, `topics` | Which calls and watches the connection allows (CALL-4) |

## Operations

| Operation | Called by | What the window sends | What it takes from the answer |
| --- | --- | --- | --- |
| `agent.start` | New Agent (PICK-21); Pin restoration (AGENT-24) | `cli`, `folder`, `scope` for another machine, `worktree` for one to make, `name` where one was given, `args`, `model` and `effort` of a Pin, `size`, `env` on this machine, `request_id` (CALL-8) | `agent`, for its card and tab (AGENT-4); `outside_desktop`, which it warns of (START-65) |
| `agent.resume` | Resume Agent (PICK-39); an ended agent's Resume (AGENT-16); Pin restoration (AGENT-24); the upgrade from 0.1.5 (WIN-28) | `target`, `size`, `env` on this machine | `agent`; `outside_desktop`, which it warns of (START-65) |
| `agent.resume_list` | Resume Agent (PICK-31), Resume Agent Here (PICK-59); a 0.1.5 Pin's saved session (AGENT-31) | `scope`, `folder_scope`, `folder` | `items`: ended agents and saved sessions |
| `agent.stop` | Stop Agent (AGENT-12) and window close (WIN-21) | `selection` of `kind` `targets` with one target for Stop Agent or the selected window-close batch | Stop Agent waits for the final items. Window close accepts a complete `stop_accepted` for its request or the final reply from a v1 peer. Each failed target keeps its reported reason |
| `agent.rename` | Rename Agent (AGENT-10); a 0.1.5 Pin's name (AGENT-31) | `target`, `name` | `agent` |
| `agent.inspect` | Opening an agent, from its card or Go to Agent (TAB-20, PICK-45); Pin restoration (AGENT-24) | `target` | `agent` |
| `agent.list` | A 0.1.5 Pin's running agent (AGENT-31) | `scope` `local` | `agents` |
| `agent.screen` | View Output of an agent that ended unexpectedly (AGENT-16) | `target` | `text` |
| `location.list` | The workspace's folders and each agent's folder (PICK-17, PICK-25, PICK-27, PICK-41, PICK-54, PICK-55) | `folders`, `scope` for another machine | `locations` |
| `cli.list` | New Agent, and the window's ask for the list New Agent will draw, once the workspace has loaded and when this machine's `facade.json` changes (PICK-18); Edit in facade.json where the file is missing, so that Facade Framework writes it (CMD-12, SET-2) | New Agent: `folder`, `scope` for another machine, `env` on this machine; Edit in facade.json: `scope` `local` alone | New Agent: the usable CLIs and any problem of the settings file; Edit in facade.json: nothing |
| `daemon.status` | Edit in facade.json, first, for the file's path (CMD-11); a 0.1.5 Pin's CLI type (AGENT-32) | Nothing | `settings_file` |
| `machine.rename` | Manage Machines' Rename... (PICK-51) | `machine`, the machine's `selector` from the `machines` watch, and `name`, as typed and trimmed | Nothing |
| `machine.remove` | Manage Machines' Remove... (PICK-52) | `machine`, the machine's `selector` from the `machines` watch, and `scope`, `plain` or `bidirectional` | `machine_id`, `there` and `authorization` |
| `agent.type`, as a notification | Keys typed in an agent tab (TAB-15) | `target`, `input` of `kind` `raw` in base64 | No answer |
| `attach.resize`, as a notification | An agent tab's size and colors (TAB-20) | `watch`, `size`, `colors` | No answer |

## Topics

| Topic | Watched by | Arguments | What it keeps |
| --- | --- | --- | --- |
| `agents` | Workspace agents, once per window (AGENT-1) | None | Every running agent the window can see, and each change; its end is WIN-20 |
| `machines` | The pickers and agent tabs, once per window (PICK-3, PICK-26, PICK-47) | None | Each machine's name and state |
| `attach` | Each open agent tab (TAB-20) | `target`, `viewer` (the workspace's name, else the editor's), `keep_scrollback`, `size` | The tab's screen: a snapshot, then output and redraws |

## Failures in words

| Failure | Reason | Where it comes from |
| --- | --- | --- |
| No answer in time: a startup that did not finish, or a connection not back within 30 seconds | `Facade Code did not respond within {0} seconds` | The connection (CALL-12) |
| The connection closed while the call waited | `the connection to Facade Code closed` | The connection (CALL-12) |
| The connection came back to another machine ID | `Facade Code restarted. Try again.` | The connection (CALL-12) |
| The operation or topic is not in the hello | `the installed version of Facade Framework does not support this action` | CALL-4 |
| An error without a message | `no error details were provided` | Any call |
| A stop answered neither `stopped` nor `failed` | `Facade Code could not confirm whether {0} stopped. Check whether the agent is still running before trying again.` | `agent.stop` (AGENT-13) |
| Another window holds the workspace's roster lock past its wait | `another window is updating this workspace. Try again in a moment.` | The roster (DATA-4) |
| An agent tab's machine cannot be reached | `unable to reach {0}`, the machine's name | `attach` (TAB-20) |
| A refusal that gives the command to repair it (`details.command`), such as a sign-in (DAPI-38) | Facade Framework's message, then `Run '{0}' in a terminal.` with the command | Any call |
| Anything else | Facade Framework's message, as it gave it | Any call |

For example, a rename while Facade Framework restarts says
`Facade Code could not rename Ada: the connection to Facade Code closed. Fix the reported problem and try again.`

## Why it works this way

- Exact references, never names: what a name or number selects is Facade Framework's to resolve when the call
  arrives (DAPI-10,
  DAPI-11); only the reference names one agent for sure.
- During `hello`, the client checks only the selected version. The protocol types define the rest of the reply.
- The hello's catalog decides what the window calls, so a window and a daemon of different builds work together where
  they share an API version, and a missing operation reads as a missing feature, not as a broken call.
- One connection per window keeps every call and watch in order and lets one reconnect bring everything back.
- Only the current connection's answers count, so a late answer from a connection already replaced cannot change a
  card or a tab.
- A start's `request_id` makes it safe to repeat when its answer is lost
  (DAPI-28).
- The window's own reasons are few and plain; every other reason is Facade Framework's, which says what went wrong in
  its own words better than a translation of it could. Where it gives the command that repairs it, the window says
  that command, so that the person knows what to run.

## Not done

- No MCP: the extension serves no tools and uses none (EXT-19).
- No messages: no `agent.send`, and no 🔔 notices of its own.
- No `agent.remove`: the extension never removes an agent's record.
- No machine added or signed in to through the API: Add Machine and Sign In run Shell's `facade machine add` in a
  terminal (PICK-53).
- No Facade Framework log read through the API: the window's own log is WIN-36's.
- No call by name or short reference, and no call without the hello's catalog listing it.

## Pitfalls

- `extension/vscode/src/base/frameworkProtocol.ts` is generated from Facade Framework's protocol crate; an edit by hand is
  lost at the next generation and hides a contract change.
- `Connection.ask` without a wait waits for as long as the connection lasts: only the hello and the wait for a
  connection have limits.
- `Link.notify` answers whether the input was handed to a usable connection, not whether it reached the CLI: a
  notification gets no reply (DAPI-6).
- `startDaemon` reads Facade Framework's typed refusals from a `facade-editor-daemon-error` line on standard output;
  any other failure of the program keeps its exit code and standard error as the reason.
