# Facade Framework connection

## Guide

The Facade Framework connection is the window's one link to the daemon of its Facade home: it starts Facade Framework
where nothing listens, says `hello`, sends every call and keeps every watch of the window, and comes back after a lost
connection or a takeover. Every other island reaches Facade Framework through it, so one place knows the socket, the
handshake, the catalog of what the daemon offers and which connection is current. It is an island of its own because
it is the extension's side of a published contract, the [Daemon API](../../framework/spec/interfaces/daemon-api.md),
and changes only with it.

Its two parts:

- **Connection and reconnect**: `extension/vscode/src/host/framework/connection.ts`, `daemonTypes.ts`, `rpc.ts`.
- **Typed queries and subscriptions**: `extension/vscode/src/base/frameworkProtocol.ts`,
  `extension/vscode/src/host/framework/types.ts`.

What it does for a window is in [window](../spec/window.md) ([WIN-2](../spec/window.md), [WIN-3](../spec/window.md),
[WIN-10](../spec/window.md) to [WIN-15](../spec/window.md)) and the
[Facade Framework interface](../spec/interfaces/framework.md) ([CALL-1](../spec/interfaces/framework.md) to
[CALL-14](../spec/interfaces/framework.md)).

```mermaid
flowchart LR
    R["root: activateFramework"] -->|"startDaemon --takeover, connectFramework"| L
    A["Workspace agents"] -->|"call, watch agents"| L
    T["Terminal view"] -->|"watchAttach, notify agent.type"| L
    P["Pickers and locations, through the root"] -->|"call"| L
    L["Link: one connection at a time"] -->|"hello, call, watch, unwatch"| D[("Daemon")]
    L -.->|"facade daemon --detach, --await-startup"| F["facade program"]
    D -->|"responses, changed, watch_ended, closing"| L
```

### What it owns

- The current connection, its hello and the count of connections installed (`Link`): which operations and topics
  the daemon offers, its machine ID and its build.
- The watches the window holds, each with the connection and watch ID it is bound to now.
- The calls waiting for a connection, and the requests waiting for an answer on each connection (`Connection`).
- The start of Facade Framework for the editor: `facade daemon --takeover`, `--detach` and `--await-startup`, and the
  startup report each prints.
- The reasons a failed call or start gives (`DaemonError`, `responseTimeout`, `connectionClosed`, `errorOf`), and the
  kind of a failed start (`startupFailureOf`).

It keeps nothing on disk.

### Boundaries

It never does these:

- Decide what a failure says to the person. It gives a reason and a kind; the root words a failed start
  ([WIN-15](../spec/window.md), [WIN-16](../spec/window.md)), and each caller words its own operation
  ([CALL-13](../spec/interfaces/framework.md)).
- Show anything: no notification, no panel, no tab.
- Know agents, Pins, locations or the workspace. It carries calls and changes as Facade Framework typed them.
- Edit `extension/vscode/src/base/frameworkProtocol.ts`, which Facade Framework's protocol test generates.
- Read `facade.home`. It takes the Facade home it is given.

### Who it talks to

| Who | How | Defined in |
| --- | --- | --- |
| The root, `extension/vscode/src/host/framework/index.ts` | `startDaemon` with `--takeover`, `connectFramework`, `startupFailureOf`, `FACADE_PROGRAM` | [Interface](#interface) |
| Workspace agents | `FrameworkLink`: calls, the `agents` watch; `errorOf`, `isConnectionError` | [Interface](#interface) |
| Terminal view | `FrameworkLink.watchAttach`, `FrameworkLink.notify` for raw input | [Interface](#interface) |
| Launch and locations, Panel and pickers | `location.list`, `cli.list`, `agent.resume_list`, `daemon.status`, `machine.rename`, `machine.remove`, through the root's wiring | [Facade Framework interface](../spec/interfaces/framework.md) |
| The daemon | Daemon API v1, `kind` `ide` | [Daemon API](../../framework/spec/interfaces/daemon-api.md) |
| The `facade` program | `facade daemon` with `--takeover`, `--detach` or `--await-startup` | [Facade Framework's `facade` island](../../framework/islands/facade.md) |

It uses the shared `extension/vscode/src/base/connect.ts` `connectWithin`, `extension/vscode/src/base/lines.ts` `lineReader`,
`extension/vscode/src/base/async.ts` `timeout` and `extension/vscode/src/base/errors.ts` `clauseOf`, `messageOf`.

### How it works

| File | What it does |
| --- | --- |
| `connection.ts` | `connectFramework` and `Link`: reaching the daemon, the hello and its checks, calls, watches, `closing`, losing and reconnecting. |
| `rpc.ts` | `Connection`: one socket and its requests. `startDaemon`, `waitForStartup`: the `facade daemon` commands. `daemonSocketPath`: the socket. The reasons and `startupFailureOf`. |
| `daemonTypes.ts` | `FACADE_PROGRAM`, `DaemonError`, `WatchListener`, `encodeTerminalInput`. |
| `types.ts` | `FrameworkLink`, what the window may call (`EditorCalls`) and watch (`EditorTopic`), the Attach types. |
| `base/frameworkProtocol.ts` | The Daemon API's types, generated from Facade Framework's protocol crate. |

**Reaching the daemon** (`Link.reach`). Each attempt opens the socket within 2 seconds (`connectDaemonSocket`; on
macOS and Linux it first checks the socket folder's owner) and says `hello` (`Link.attempt`). Where nothing listens
and it has not done so yet, it runs the home launcher's `facade daemon --detach` and reads the startup ticket it
prints (`facade-startup-locked`), then follows that startup with the bundled program's `facade daemon
--await-startup` (`waitForStartup`), which prints the daemon's PID and the startup's deadline (`facade-startup-ready`).
From then on only a hello from that PID is taken, before that deadline. Otherwise it tries again every half second:
for 10 seconds as the window activates (`Link.open`), and without a limit when it reconnects.

**The hello** (`verifyHello`) is checked before the connection is installed, for its version alone: it must be one
the window offered. A refusal as `unavailable` or `upgrading` is a reason to try again; `-32602` `invalid_argument`
and `protocol_incompatible` are a different version.

**Installing a connection** (`Link.install`) counts it, takes its machine ID, tells the `onDidConnect` listeners, logs
`Connected to Facade Framework {build}.` and asks for every watch the window holds (`Link.startWatch`).

**A call** (`Link.call`) waits up to 30 seconds for an installed connection (`Link.until`), fails where the machine ID
changed meanwhile, fails where the hello does not list the operation, and sends `call`. A refusal as `upgrading`
waits for a later connection and sends again. `Connection.ask` waits for the answer as long as the connection lasts.

**A refusal** (`errorOf`) becomes a `DaemonError` with Facade Framework's reason, details and message, or
`Facade Code returned an error` where it has no message. Where its `details.command` is a list of words, the command
that repairs it ([DAPI-38](../../framework/spec/interfaces/daemon-api.md)), the message ends with `Run '{0}'.` and
that command: its words joined by spaces, one with a space or a quote in it written as JSON writes a string. Its
`english` says the same in English.

**A watch** (`Link.addWatch`) is a request the link asks again on every new connection. Its answer binds it to that
connection's watch ID (`byNumber`); `changed` and `watch_ended` reach it only through `Link.currentWatch`, which checks
the connection, the ID and that the watch is still held. An Attach watch also gets a `resize` function bound to its
watch, which sends `attach.resize` as a notification while that watch is current.

**Losing a connection** (`Link.lose`), on a close or on `closing`, forgets the hello and every binding, tells each
watch it is disconnected, and reconnects (`Link.reconnect`). On `closing` it first answers `closing` and logs
`A newer Facade Framework is taking over.` Where reconnecting fails, the link is lost for good: it logs
`Facade Framework cannot be reached again: {0}`, and every waiting and later call fails with that reason.

**Lines** (`Connection.line`) are read whole with `lineReader`, up to the Daemon API's frame limit
(`MAX_JSON_LINE_BYTES`). A line that is not JSON or not JSON-RPC 2.0 is logged and skipped; a response settles its
request at once; `changed`, `watch_ended` and `closing` go to the link. A closed socket fails every request still
waiting with `the connection to Facade Code closed`.

**Starting Facade Framework** (`startDaemon`, `startupCommand`) runs `facade daemon` with `FACADE_HOME` set to the home
and `FACADE_EDITOR_STARTUP_REPORT=1`, so that Facade Framework prints a typed refusal on a
`facade-editor-daemon-error` line, which becomes a `DaemonError`. Another failure keeps the program's exit code and
standard error, and `launcherFailure` turns Facade Framework's startup deadlines into
`Facade Code did not respond in {0} seconds`. `startupFailureOf` walks a failed start's `cause` chain for its
kind: another user's socket folder, a different version, Windows Security, a missing program, or any other reason.

## Reference

### Interface

The names other islands may import, as `extension/vscode/islands.json` grants them:

| File | Name | Granted to |
| --- | --- | --- |
| `host/framework/connection.ts` | `connectFramework` | Root |
| `host/framework/rpc.ts` | `startDaemon`, `startupFailureOf` | Root |
| `host/framework/rpc.ts` | `errorOf`, `isConnectionError` | Agent operations |
| `host/framework/daemonTypes.ts` | `FACADE_PROGRAM` | Root |
| `host/framework/types.ts` | `FrameworkLink`, `DaemonError` | Agent operations, Pin recovery, Root (`DaemonError`) |
| `host/framework/types.ts` | `FrameworkLink`, `ResizeAttach`, `encodeTerminalInput` | Editor tabs |
| `base/frameworkProtocol.ts` | `AgentRef`, `AgentState`, `LocationKind` | Shared contracts |
| `base/frameworkProtocol.ts` | `AgentRef`, `AgentInfo`, `DaemonOperations`, `DaemonTopics`, `MachineInfo`, `MachineState`, `ResumeCandidate`, `ResumeCandidateTarget` | The islands that use them, as `extension/vscode/islands.json` lists |

`FrameworkLink`:

| Member | What it does |
| --- | --- |
| `machineId` | The machine ID of the last checked hello |
| `connected` | Whether a connection is installed and open |
| `onDidConnect` | Fires as a connection is installed, before its watches are asked again |
| `call(op, args)` | One operation of `EditorCalls`; rejects with a `DaemonError` |
| `notify('agent.type', args)` | Raw input as a notification; true once handed to the current connection |
| `watch(topic, args, listener)` | `agents` or `machines`; the listener gets `snapshot`, `change`, `disconnected` and `ended` |
| `watchAttach(args, listener)` | One agent tab's `attach` watch; `args` is read again for each connection, and `snapshot` comes with its `resize` |
| `dispose()` | Ends the link: closes the connection and fails every waiting call |

### Invariants

- One installed connection at a time; only its answers, changes and endings act on the window.
- No request before a checked hello, and no call or watch the hello does not list.
- A watch the window holds is asked again on every new connection, from a new snapshot.
- A call refused as `upgrading` is sent again; no other failed call is.
- The link starts Facade Framework only where nothing listens, once per attempt to reach it, and follows only the
  startup it ran.

### Change guide

- **Files.** The table in [How it works](#how-it-works). The window's behavior is in [window](../spec/window.md); the
  calls and reasons in the [Facade Framework interface](../spec/interfaces/framework.md).
- **Compatibility.** The extension is a client of a published API: a change to what it sends or expects follows
  Facade Framework's [compatibility review](../../framework/islands/engineering.md#compatibility-contracts).
  `base/frameworkProtocol.ts` changes only by regeneration from `framework/crates/base`.
- **Tests.** `npm test` from `extension/vscode/`: `frameworkConnection.test.ts` drives a fake daemon on a real socket,
  `windowsSecurity.test.ts` a fake `child_process`. The `lifetime` and `shared-attach` integration journeys run a real
  Facade Framework (`npm run test:integration` with `FACADE_IT_ONLY`).
- **Docs.** This page, and the two spec pages above.

Read the code in this order:

1. `types.ts`: `FrameworkLink`.
2. `connection.ts`: `connectFramework`, `Link.reach`, `Link.attempt`, `verifyHello`, `Link.install`, `Link.call`,
   `Link.startWatch`, `Link.closing`, `Link.lose`.
3. `rpc.ts`: `Connection`, `startDaemon`, `waitForStartup`, `startupFailureOf`.

### Pitfalls

- `Link.reach` without a limit retries for as long as something holds the socket; only a startup it ran sets a
  deadline.
- `Connection.ask` has a limit only where a wait is given, as for the hello; a call waits as long as its connection
  lasts.
- A watch Facade Framework refuses or ends is dropped from the held watches, so a reconnect does not ask for it again;
  its listener's `ended` is the one notice ([WIN-20](../spec/window.md)).
- `startupFailureOf` needs the `cause` chain intact: wrap a startup error with `{ cause }`, or its kind is lost.
- `notify` answering true means the input reached the socket's buffer, not the CLI.
- The fake daemons of `frameworkConnection.test.ts` answer only what each test sends; a new request in the link needs
  each test's fake to answer it.
