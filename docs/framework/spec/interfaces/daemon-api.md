# Daemon API

## Guide

The daemon API is the JSON-RPC 2.0 contract every client of a Facade Framework daemon speaks: the Shell
(`facade`), Facade Extension and other editors, the MCP relay `facade-mcp` after its own handshake, and another
machine's daemon over SSH. It covers how a client finds and wakes the daemon, the versioned handshake, the
operations and watches, agent addresses, messages, terminal input and views, machine sessions, errors and the
compatibility rules for a build that takes over a running daemon. The keeper link has its own
[keeper API](keeper-api.md). Every type named here is listed in the [daemon API types](daemon-api-types.md). The
machine-readable contract is [`protocol.schema.json`](../../../../framework/protocol/protocol.schema.json), with
TypeScript in [`protocol.ts`](../../../../framework/protocol/protocol.ts).

```mermaid
flowchart LR
  Shell["Shell: facade (terminal)"] -->|hello kind terminal| D[(Daemon)]
  Editor["Facade Extension (ide)"] -->|hello kind ide| D
  Relay["facade-mcp relay"] -->|relay hello, then MCP lines| D
  D <-->|machine hello, advertise, forward over SSH| P[(Daemon on another machine)]
  D -->|keeper API| K[Keeper]
  K --> CLI[CLI processes and terminals]
```

A client connects to the socket or named pipe of its Facade home, sends `hello`, and then uses `call` for
operations and `watch` for topics. The daemon answers each request by its ID and pushes `changed` for each watch.
A call for an agent on another machine travels as `forward` along a route of machine sessions; the daemon holding
the agent checks permissions and runs it.

### Rules

1. **DAPI-1** The home comes from `FACADE_HOME`, or the installation's own home, or `.facade` in the user's home
   folder. Its socket is `/tmp/facade-framework-<uid>/daemon-<key>.sock`, or the pipe
   `\\.\pipe\facade-framework-daemon-<key>` on Windows.
2. **DAPI-2** `key` is the first five bytes of the SHA-256 of the home path, as given and encoded as UTF-8 with
   invalid bytes replaced by U+FFFD, written as ten lowercase hex digits.
3. **DAPI-3** Only the owning user's processes can connect. Facade Framework's Windows clients also check the
   user of the pipe's server process; the editor relies on the pipe's access list.
4. **DAPI-4** A client wakes a sleeping daemon with `facade daemon --detach` for the same home. The daemon accepts
   connections after it has recovered its agents and screens, and exits after 30 seconds with no agent, client,
   open machine session or other work. An open machine session keeps the daemons at both ends running, even with
   no agents, until it closes; their 30 seconds start then.
5. **DAPI-5** Each frame is one UTF-8 JSON-RPC 2.0 object on one line of at most 64 MiB with its newline. An
   oversized request gets `capacity_exceeded` with a null ID, and the connection closes.
6. **DAPI-6** Outstanding requests have distinct IDs from 0 to the largest unsigned 64-bit integer. Each response
   echoes its ID and has `result` or `error`. Notifications have no ID and get no reply.
   For a Shell or editor `agent.start` or `agent.resume` that waits for a startup slot (START-63),
   the daemon sends one `start_queued` notification to the requesting connection. Its params carry
   the original call's `id` and the destination's simultaneous startup `limit`. The final reply is
   the ordinary call response. An older daemon can finish the call without a progress notification.
   Between machines, each hop sends the same progress as a `start_queued` request with a separate
   RPC ID. The next hop acknowledges it with an empty result and relays it only for the named
   outstanding call. A hop that answers `method_not_found` can still finish the original start.
   For `agent.stop`, the daemon sends one `stop_accepted` notification after the entire batch has an
   admission result. Its params carry the original call's `id` and the complete `result` (DAPI-21).
   Between machines it is a request with a separate RPC ID. A compatible hop answers with an empty result
   and forwards progress for the named outstanding stop. An older hop can answer `method_not_found` and
   continue to the original final response.

7. **DAPI-7** `hello` comes first. The daemon picks the highest version in the client's `api_versions` that it
   supports. A malformed offer gets `-32602 invalid_argument`; an offer with nothing in common gets `-32000
   protocol_incompatible` with `details.supported_api_versions`. The selected version holds for the connection.
8. **DAPI-8** `hello.result.ops` and `topics` list what this client kind may call and watch. A local Terminal
   hello can include `project_restore_warnings`, the diagnostics for failed project configuration restores
   with recovery copies (STORE-16). A request before `hello`, or an unknown method, operation or topic, is refused.
9. **DAPI-9** `args` is always an object (`{}` when empty). Unknown input fields and discriminants fail before
   the operation runs. Clients ignore output fields and event kinds they do not know.
10. **DAPI-10** A target is a selector string or an exact `{machine_id, agent_id}`. A selector is a name, an agent
    number such as `a2`, an address such as `a2@devbox`, or the legacy `#a2`. Agent numbers win over names; a bare
    decimal is not an agent number. A machine selector can be a name or `id:` with 8 to 32 hex digits.
11. **DAPI-11** A name or an unqualified number searches the reachable machines. Running agents win over ended
    ones; several matches are `ambiguous_reference` with candidates; no match names the machines not searched.
    Name searches find runs whose stops the holder accepted and count them as ended. Peer records can carry the
    holder's optional `stop_pending` field for this and for DAPI-13.
12. **DAPI-12** The daemon where a request enters establishes the caller; the daemon holding the agent checks
    permissions before it acts. With YOLO off an agent reaches its own creation tree; with YOLO on, every agent.
    A managed agent reads YOLO at start and resume; a Guest keeps the value it read when it joined.
13. **DAPI-13** `agent.list` defaults to the reachable scope. `local` uses no SSH; `machine` asks one machine, can
    wake it, and fails the call when that machine fails; reachable asks the machines it can reach together and
    lists each failed machine beside the records. The Shell and MCP lists hide runs whose holder accepted a
    stop, and `agent.inspect` shows such a run to them as ended by that stop, with its `stopped_by` (LIFE-15).
    The `agents` watch shows it so to every watcher, until the run's exit follows. The editor's `agent.list` and
    `agent.inspect` still give the run as it is, which restoring Pins needs.
14. **DAPI-14** Only some queries wake sleeping machines: a person's status, CLI list and resume list, a model's
    agent list, and any query that names one machine. A person's or an editor's agent list leaves them asleep.
15. **DAPI-15** Only a saved `machine.connect` (the Shell's `machine add`), `agent.start` on a machine and
    `agent.resume` onto a machine install or upgrade Facade Framework there, over the direct connection.
    Everything else only wakes the build a machine has, a temporary `machine.connect` (the Shell's
    `machine connect`) included; a machine without Facade Framework fails as `not_found` with
    `unreached: not_installed`.
16. **DAPI-16** A Terminal's waits for another machine's answer last up to 10 seconds once the machine is awake:
    `cli.list` then fails as `unavailable`, and the resume list names the machine that did not answer. Waking has
    no time limit.
17. **DAPI-17** `agent.inspect` gives the agent, its input observation, session tracking, viewers and, for a
    managed run, the launch command with the run credential redacted. The daemon reads the native session name at
    capture, each turn end and agent exit. It also tries to fill a missing name once after the CLI accepts the first
    recorded submission and once each time the agent enters Error. A name is saved only for the session read.
    `agent.list` rows, `AgentInfo` in the agents subscription's snapshot and changes, and inspect results give
    `session_name` from that record to every caller, also one forwarded from another machine; it is absent until
    the daemon has read a name. A rename in the CLI shows at the next regular refresh.
18. **DAPI-18** `agent.screen` returns the last 1–2,000 logical lines (50 by default) of screen and scrollback,
    also for ended agents. `[[…]]` marks inverse text, `{{…}}` dim text, and a backslash escapes those marks
    when they are on the screen itself.
19. **DAPI-19** An active managed agent is `starting`, `working`, `waiting_for_you`, `just_done`, `idle`,
    `error` or `unknown`. An ended one is `ended`. A connected Guest is `online`. Waits, errors, accepted stops
    and failed stops are published at once on an established watch, other changes coalesced. `watch agents`
    sends a snapshot, then ordered changes. A remote machine can appear `pending` while its first watch waits
    for a foreground reply or the activation grace (NET-55). Its `synced` records include all visible ended
    agents. When the machine view changes a selector, the watch publishes the affected local and remote
    records with their current addresses (LIFE-2).
20. **DAPI-20** `agent.start` checks settings, permissions, the CLI and the folder before it creates a worktree
    or a process. A forwarded start uses the executing machine's environment and default folder.
21. **DAPI-21** `agent.stop` takes targets or one scope, deduplicates by exact reference in first-seen order and
    reports each target. Scope stops never wake a machine and skip Guests; an explicit Guest is `unsupported`. A
    stopped agent keeps its record and final screen. `agent.remove` stops first and keeps the record if that fails.
    Each holder checks reach, the target and its run before it accepts a stop. The complete `stop_accepted`
    notice gives an `accepted`, `ended`, `failed` or `skipped` item for each target, plus scope machine outcomes.
    `ended` includes an exit already confirmed by a branch that sends only the final response. The original
    `stopped` or `failed` final response still follows actual exits and failures. Its label describes the same
    run at settlement. The acceptance notice uses the label at admission. Closing a connection,
    cancelling or timing out on a route stops the wait, and the holder still owns its accepted stops (LIFE-12).
22. **DAPI-22** `agent.resume_list` defaults to local. Its `target` goes unchanged to `agent.resume`. A saved
    session's `session_selector` is the first eight characters of its ID when they select it alone in that
    folder, and the full ID otherwise. An ended agent's row gives `session_name` from the agent's record
    (DAPI-17) to every caller; the list reads no CLI's files for it.
23. **DAPI-23** `agent.send` saves a message for a managed agent or Guest and returns an address such as
    `m42@devbox`. A reply names its original as `m42`, `m42@devbox`, a full reference or legacy `#m42`.
24. **DAPI-24** A native report of work after Enter confirms delivery only if the CLI was not reporting work
    when the typist pressed Enter. A frame read after Enter can also confirm delivery if it shows the same input
    box without the message (MSG-35). `delivery.enter_written` records the key write separately.
25. **DAPI-25** `wait_for` absent keeps the released delivery wait with its 30-second cap; `inbox` returns once
    the message is saved, `delivery` once the terminal submitted it or the Guest read it, and `result` once the
    recipient's first linked reply arrives.
26. **DAPI-26** An explicit wait spends `time_left_ms`, capped at 300 seconds for a Terminal and 30 seconds for an
    MCP actor. This time runs from receipt of the decoded local call or machine forward, including the wait
    for admission. MCP keeps its deadline from receipt at the relay. Each forward carries only what is left
    of the peer exchange budget, and a forwarded send's inner budget is also capped by that exchange deadline.
    When a paste begins, MSG-55 may move the delivery deadline past the exchange deadline.
    The exchange deadline then bounds only how long the sender waits. An older decoder refuses `wait_for`; the daemon never
    downgrades the request.
27. **DAPI-27** A Shell result wait gives the recipient a command address such as `c42@devbox`. The recipient
    replies with `to` set to that address and `reply_to` to the original `m42`; the first linked reply returns to
    the waiting command (`returned_to_request`), and a reply after the wait ends gets `ended`.
28. **DAPI-28** `agent.start` and `agent.send` repeat safely with the same `request_id` (1–200 Unicode code
    points), arguments and destination for one hour. `cancel` withdraws an `agent.send` only before its paste
    starts.
29. **DAPI-29** A start answers once its launch is recorded. Its first message reserves a result number for a
    failure notice. An agent's creator gets one notice for 30 seconds of waiting or error, or for an unexpected end.
30. **DAPI-30** The relay connects with its own `hello` (`relay: 1`) before daemon API admission, then carries MCP
    lines. A direct `kind: "mcp"` hello is refused.
31. **DAPI-31** `agent.type` takes text (with optional Enter), named keys, raw Base64 bytes for an exact
    reference, or a `sequence` of text and key steps checked and admitted as one batch of at most 1 MiB. A run
    whose stop was accepted refuses terminal input as `ended` (LIFE-7).
32. **DAPI-32** `watch attach` gives a snapshot and then ordered `output` and `redraw` changes; `allow_ended` with
    an exact reference reads a final snapshot. `attach.shell` dedicates a fresh Terminal connection to one view.
    An accepted stop refuses new Shell Attach views as `ended`. Editor Attach and resize keep using the real
    terminal until the run ends.
33. **DAPI-33** Views share one grid: the smallest columns and rows among active views. `unwatch` releases a view;
    `watch_ended` reports a lost remote subscription.
34. **DAPI-34** A connection runs at most 16 calls at once and buffers 8 MiB of output; each view queues 1 MiB of
    output and falls back to a full redraw; each agent has a 1 MiB input budget, and a call that cannot fit gets
    `capacity_exceeded`.
35. **DAPI-35** A machine session is a two-way daemon API connection over SSH. Each side numbers its own requests,
    introduces its stable machine ID and boot ID, and acknowledges the first `advertise` before using its routes.
36. **DAPI-36** `forward` carries the remaining route, the verified caller and one inner call or watch. Each hop
    checks the next machine and the time left. Facade notices travel as `internal.deliver_*` calls that each hop
    decodes.
37. **DAPI-37** `machine.connect` authorizes the SSH stream, then hands it to the machine handshake; an expected
    machine ID is checked against the verified peer, and a saved connection is committed before `connected`. A
    temporary connect installs nothing: an older build connects as it is, a newer one is refused, and a home without
    Facade Framework fails with the `facade machine add` command that installs it.
38. **DAPI-38** `machine.list` uses no SSH, and `machine.remove` only with a `scope`. Saved SSH details go only to the local person,
    including in an error receipt after revocation fails. An SSH entry that needs a login gives the local person a
    reason and names the repair command.
39. **DAPI-39** Every error is `{code, message, data: {reason, details?}}`. Clients branch on reasons they know and
    keep the message and details of others.
40. **DAPI-40** A failed send can carry `details.message_ref`, `delivered_via` and `message_address`; a failed
    route can carry `details.execution` (`not_executed` or `outcome_unknown`). Terminal input is never replayed.
41. **DAPI-41** The daemon and keeper APIs are versioned independently. A breaking change needs a new version of
    that endpoint; a replaced version keeps working for at least three months; added fields are optional.
42. **DAPI-42** `daemon.upgrade` declares the new build's daemon and keeper API sets. The daemon refuses a takeover
    without a common daemon version, or without the keeper's version while it holds agents, and changes nothing.
43. **DAPI-43** If the keeper ends, the daemon keeps its clients and terminals and gives them to a replacement keeper
    with `agent.sync`. If both end, the next daemon restores the screens with the exit reason `terminal_closed`.
44. **DAPI-44** A start or resume onto a machine that is already connected over its saved connection but runs an
    older build upgrades it first: the saved connection reopens through the install path and the installer takes
    over that machine's services, so its agents keep running. If the upgrade fails, or leaves the build older, the
    start or resume fails with the install's error; the open session keeps serving queries, sends and Attach, and a
    later start tries again.

### API versions

<!-- generated: versions -->

| API | Versions this build supports |
|---|---|
| Daemon API | `[1]` |
| Keeper API | `[1]` |

<!-- end generated: versions -->

### Clients

| Client | `hello.kind` | Reaches the daemon through | What it can use |
| --- | --- | --- | --- |
| Shell `facade` | `terminal` | the home's socket or pipe | the operations and topics marked terminal below |
| Facade Extension or another editor | `ide` | the home's socket or pipe | those marked ide |
| MCP relay `facade-mcp` | none: relay hello `relay: 1` | the same socket, before admission | MCP tool calls run for its verified actor (marked MCP actor) |
| Another daemon | `machine` | `facade machine serve` over SSH | `advertise`, `forward` and the operations marked machine forward |

### Details by area

Each detail below belongs to the rule named at its end.

**Connecting**

- Offer a nonempty array of the versions the client enables; repeated values count once. A client that wakes the
  daemon waits for a successful `hello` and reports a decoded refusal or permission failure. (DAPI-4, DAPI-7)
- Keep request IDs within the integers JavaScript represents exactly. A Terminal or editor gives its own `kind` and
  `build`; the relay's calls run as its verified actor. (DAPI-6, DAPI-8)

**Addresses and queries**

- `Pixel@gpu` can select `Pixel` on `gpu` or a reachable agent named `Pixel@gpu`; both readings follow the
  operation's eligibility and reach. A lookup can find ended agents for operations that accept them. A name or
  number alone probes saved routes without waking their daemons. (DAPI-10, DAPI-11)
- Keep the full exact reference for a Pin, a terminal reconnect and a forwarded request against an agent already
  resolved; show people the returned address. Machine selectors printed in results and errors can be copied back as
  input. (DAPI-10)
- In `agent.list`, `machines[].status` is the outcome of this query and `state` the observed connection state. A
  holder gives `session_name` from its records through `internal.agent_records` with `active: true`; an older
  holder gives it to a Terminal only, after a live read, and `title` still describes the terminal. (DAPI-13,
  DAPI-17)
- `internal.agent_records` carries optional `stop_pending` on an accepted run. A newer caller uses it to omit
  the run from public lists and to count it as ended in name lookups. A 0.0.2 or 0.0.3 holder omits the hint
  and a list requested at an older daemon still shows the run through exit. An older intermediary can forward
  the hint to a newer caller. The editor keeps the real run record. A 0.0.4 holder refuses a resume of a run
  whose stop it accepted, and the Shell says the agent is stopping; a newer holder waits for that stop and then
  resumes the agent. (DAPI-11, DAPI-13, SHELL-14)
- `AgentInfo.session_name` is a new optional field: it is left out while the record has no name, and decoders of
  Facade Framework 0.0.1 and 0.0.2 ignore it. Every other shape is unchanged; `AgentListEntry`,
  `AgentLookupCandidate`, `ResumeCandidate` and `InspectResult` already had the field. The holder
  fills these fields from the same committed launch details it uses to project each agent.
  Active peer records still carry the outer `AgentLookupCandidate.session_name` used by released peers.
  (DAPI-17, DAPI-22)
- `StateDetail.stopped_by` and `InspectResult.stopped_by` are new optional fields. With `how: stopped`,
  `stopped_by` names the stop's caller: `{kind: agent, machine_id, agent_id}`, `{kind: command_line}` or
  `{kind: vs_code}`. `InspectResult.stopped_by` shows it as `started_by` shows the start, an agent by its address
  as the answering machine shows it. Both are left out when the caller is not known: a stop that a replaced daemon
  accepted, or one that Facade Framework 0.0.4 or earlier saved. Decoders of Facade Framework 0.0.1 to 0.0.4 and
  the Facade Extension ignore them. (LIFE-15)
- State can come from the CLI's own Program Status Protocol reports (OSC 7501) or from recognized screens. A wait's
  detail can name a permission, a question or authentication. `said` records the latest observed submission with
  its sender. (DAPI-19)
- `watch agents` changes include `machine_state` (sync state, possibly with records) and `removed` (`machine_id`,
  `agent_id`, `cause`). A fresh remote route can report `pending` until its first snapshot arrives. When it
  reports `synced`, the view includes visible active and ended records for that machine. A client checking
  a pinned record also accepts `not_found` with
  `details.record_removal` of `expired` or `removed`. (DAPI-19)
- `location.list`, `cli.list` and `daemon.status` select one machine and default to local. Locations are known work
  folders. CLI discovery uses the given folder and environment. A Unix lookup without an environment uses the
  same login defaults and background refresh as [MCP discovery](mcp.md#rules) (MCP-9). Status gives the home,
  settings path, build, process IDs and local agent count, and for a Terminal every saved machine it tried, with
  the reason for each that did not answer. (DAPI-14, DAPI-16)

**Starts, stops and resumes**

- `worktree` names a new branch created from `HEAD`. Set `folder_is_default` for an implicit folder, so a remote
  start uses the executing machine's default. The result gives the agent and any prompt receipt; a worktree error
  can name a surviving branch or path in `details.kept`. (DAPI-20)
- A start or resume result sets `outside_desktop` while the agent's machine runs Facade Framework on Windows in a
  login without a desktop: `signed_out` where its account had no signed-in desktop session as the services
  started, `task_failed` where the desktop task of NET-56 failed. The Shell and `start_agent` then warn
  (START-65). A client gives no warning for a value it does not know; earlier builds leave the field out.
- A scoped stop also reports each machine's outcome. A new Shell can return on `stop_accepted`. Older Shells
  and the editor's explicit Stop Agent command wait for the final response. On window close, Facade Extension
  waits on that connection for the complete admission result of its one request or its final response, within the
  host’s deactivation deadline ([WIN-21](../../../extension/spec/window.md#rules)). (DAPI-21)
- A keyed start repeated after its deadline only reads the original start's receipt: it wakes the machine and
  installs nothing. (DAPI-15, DAPI-28)
- `folder_scope` chooses the current folder or all managed record folders; it does not widen the CLI's saved-session
  folder. A saved session's target holds the machine, CLI, session ID and absolute folder; pass it to
  `agent.resume` with the runtime `size` and optional environment. Resume rows can carry `session_name`: an
  ended agent's from its record, a saved session's from the CLI's files, as before. (DAPI-22)
- The resume list offers only sessions whose CLI program starts on that machine, but `agent.resume` still finds a
  session whose program is missing and fails with `not_found` and `details.program_not_on_path` (`program`, and
  `login_shell` when PATH came from the login shell, naming the file it reads). A saved session or an ended agent
  resumed from another machine takes that machine's login environment, as a start does. (DAPI-22)

**Messages**

- Managed delivery presses Enter once the message's box changed with the message and stood still, including while
  the CLI works and on the first prompt (MSG-34). After a restart it leaves any paste already begun alone (MSG-41). A
  Guest reads complete messages inline. (DAPI-24)
- A delivery failure after inbox admission is reported as a Facade Framework message to a live, authenticated agent
  sender. A replay, and a pending send across a takeover, keep the original send's notification decision.
  A forwarding hop that only relays keeps `wait_for`. (DAPI-25, DAPI-26)
- A command address can also be written `c42` on the recipient's machine, or with the legacy `#c` prefix; for a new
  send a numbered command address wins over an agent name. The holder checks the original request and the replying
  actor; an authenticated peer hands the reply to the origin with `internal.command_reply`. The reply's receipt shows
  the canonical address in `message.to`. The waiting Shell gets `reply: {reference, text}` after confirmed
  delivery; a wait that expires after delivery returns `reply_timeout`. A verified MCP actor waits in its own inbox
  instead. (DAPI-27)
- `from` is `command_line` or `facade` for those senders, and `from_name` shows `command line` or `Facade` where a
  display name is given; neither takes a reply. (DAPI-27)
- A request ID outside its hour, or a different one, may run again. The Shell gives an explicit wait call the same
  absolute deadline as its connection, uses one exchange and drops the connection on a transport timeout; a replay
  or takeover cannot reopen the original waiter. `cancel {id}` names the original request on the same connection;
  once that request finishes it reports its real outcome. (DAPI-28)
- A failed first prompt uses its reserved number and carries the agent's observed state and the input facts; a
  delivered one leaves the number unused. A creator's own effective stop is reported in its stop call instead. A
  Facade notice keeps its number after its delivery deadline: `read_messages` can take a notice that was never
  submitted, and `last` or `after` show one whose submission is unconfirmed. (DAPI-29)

**The relay**

- The daemon can offer `request_context: true` in the relay hello result. A relay using it wraps each request as
  `{"relay_request":{"first_line_ns":0,"replay":"first","cancelled":false},"request":{...}}`: the monotonic time it
  first read the request, `replay` as `first`, `planned` (after a confirmed `closing`) or `interrupted` (after an
  unconfirmed disconnect), and any pending cancellation. Older relays send plain MCP lines. Responses keep the
  request's ID token exactly, escapes included. (DAPI-30)
- Before `closing`, the daemon queues the replies for inbox pages and terminal input it has committed; the relay
  writes them before it acknowledges, and the daemon settles the cancellations it received first. The daemon can
  refuse the handover if the relay does not confirm in time. After an unexpected disconnect, an interrupted inbox read
  reports that its result is unknown; read recent history with `last`. (DAPI-30, DAPI-42)

**Terminal input and views**

- Text uses bracketed paste when the terminal enabled it; keys use the active terminal modes. A success means the
  input reached the terminal; `partial_input` gives `details.text_written` with optional `enter_written`, or
  `keys_sent`. Raw bytes are standard Base64 with padding; a raw call may be a notification, and one with an ID is
  acknowledged when it enters the daemon's memory queue. (DAPI-31)
- Other input waits until a sequence finishes. An older v1 decoder refuses a sequence with `invalid_argument`
  before any input reaches the terminal; a transparent forward keeps it whole. The Shell's check and the daemon's
  admission count each paste's UTF-8 bytes and delimiters and each key's terminal bytes against the same 1 MiB.
  (DAPI-31)
- Apply the snapshot's `size` before decoding `redraw`; feed `output` and `redraw` bytes to one parser in arrival
  order. Where the snapshot has `narrow_selector`, a parser of your own counts columns as TERM-45 says, or its rows
  drift from the daemon's. A `redraw` replaces the visible screen and can change the size. `report_activity` asks for the `working`
  flag and activity changes. Give the view's capacity in the watch and later through `attach.resize`. Start a new
  watch for a new snapshot; the last view to leave leaves the grid at its size. (DAPI-32, DAPI-33)
- Send `attach.shell` as the first operation after a Terminal hello that lists it. After a foreground start or
  resume, release the command connection, open a fresh one, keep the exact target and `allow_ended`, and choose the
  watch from the new hello; without the topic, use `attach`, reusing the command connection if it is open. The
  dedicated connection accepts raw input to its target, resize or unwatch of its view, and connection controls; a
  failed watch can be retried on a fresh connection. An already-ended exact snapshot is final. Remote holders are
  watched through `attach`, which editors, older Shells and peers keep using. (DAPI-32)
- A frame larger than the outbox is sent alone once the queue drains. Notifications wait behind the agent's pending
  input instead of failing. (DAPI-34)
- A verified editor can report foreground, background and cursor colors on `attach.resize`; they answer OSC 10, 11
  and 12. After a reconnect, render the new snapshot before sending input, and discard keys typed while
  disconnected. (DAPI-33)

**Machines**

- `foreground: true` in a machine hello registers a foreground connection while it stays open. Route updates after
  the first can arrive as id-less `advertise` notifications; an id-less `machine.sleeping` comes from a verified
  peer whose daemon is going idle. (DAPI-35)
- An open session is work for the daemons at both ends, the one that dialed and the one serving it, from activation
  until it closes. A saved session closes after 10 idle minutes, which restart when its last work ends; each
  daemon's 30 idle seconds start when the session closes. (DAPI-4, DAPI-35)
- While an older machine hands over to its upgrade, calls its old daemon admitted finish, an Attach over the old
  session ends with its lost-connection message and can attach again, and a request that arrives meanwhile is
  refused before admission. (DAPI-44)
- Use exact references for agents already resolved. A forwarded Attach can return `view: {viewer, boot_id}` for the
  holder's live view; the entry daemon uses it, with the original caller, for `internal.attach_resize`. The public
  watch result carries only `watch` and `snapshot`. (DAPI-36)
- The machine hello result lists the receiving daemon's operations. `internal.deliver_notice` carries error, exit
  and failed-send facts; an older build answers it with its unknown-operation error and keeps serving the link. Its
  caller is a verified Terminal of the source machine, the recipient belongs to the receiving daemon, and the source
  agent (or the failed message and its target) belongs to the source machine; the receiving daemon checks that the
  recipient is live and writes addresses in its own machine view. (DAPI-36)
- A remote installation is first tried with its own `machine serve`, which negotiates the API; passive queries add
  `--no-start`, and an authenticated exit 3 means its daemon sleeps. Only a saved connect installs a missing
  installation; a temporary connect fails instead. The expected machine ID, given or inferred from a matching saved
  configuration, is checked on
  the authenticated stream; with neither, a saved connection takes the verified peer ID. `connected` can carry
  `machine.ssh_cleans_processes`, the peer's observed logout cleanup, which the Shell uses for its warning. (DAPI-37)
- `machine.remove` can return the full saved configuration; with `expected_machine_id` it removes only that record
  and answers `not_found` when it is missing. With a `scope` of `plain` or `bidirectional` it also asks the other
  machine over the saved connection, and `there` and `authorization` in the result say what became of each side; a
  failure of one side is no error. With `keep_authorization`, which a `scope` does not take, it leaves the SSH key
  files as they are. A two-way removal gives the authenticated peer ID on each side.
  `ssh_interaction.command` names the repair command without its saved SSH arguments. (DAPI-38)

**Errors, retries and takeover**

- Codes: `-32700` parse error, `-32600` invalid request, `-32601` unknown method, `-32602` invalid arguments or
  unknown operation, `-32000` a Facade Framework failure. (DAPI-39)
- When only the message's assignment is known, an error gives the original reference alone; an MCP inbox
  continuation can report `reply_timeout` with just the original message ID. With `execution: not_executed`, retry
  within the original permissions and wake policy; with `outcome_unknown`, read the current state first. Retry a
  start or send with its original request ID inside its hour, and only batch items known not to have run.
  (DAPI-40)
- On a successful takeover the same keeper keeps the CLIs and terminal handles; each client acknowledges `closing`
  with an id-less `closing` and reconnects, starting its watches again with new snapshots. (DAPI-42)
- A replacement keeper on Unix may see a CLI end without its code or signal; on Windows it reads the code from the
  process handle. Screens restored with `terminal_closed` have no exit status. (DAPI-43)

### Scenarios

- You run `facade list`. The Shell connects, says `hello` as a Terminal and calls `agent.list`. You see the
  agents and every machine's answer.

```jsonl daemon-local
{"jsonrpc":"2.0","id":1,"method":"hello","params":{"api_versions":[1],"build":"1.0.0+example","kind":"terminal"}}
{"jsonrpc":"2.0","id":1,"result":{"api_version":1,"build":"1.0.0+example","machine_id":"11111111-1111-4111-8111-111111111111","pid":4321,"agent_count":1,"ops":["agent.list","agent.start","agent.stop","agent.resume_list","agent.resume","agent.inspect","agent.screen","agent.type","agent.send","agent.remove","agent.rename","attach.resize","cli.list","location.list","machine.list","machine.connect","machine.remove","machine.rename","daemon.status","daemon.log","daemon.upgrade"],"topics":["agents","machines","attach","attach.shell"],"keeper":{"pid":4320,"build":"1.0.0+example"}}}
{"jsonrpc":"2.0","id":2,"method":"call","params":{"op":"agent.list","args":{"scope":{"kind":"local"}}}}
{"jsonrpc":"2.0","id":2,"result":{"agents":[],"machines":[{"machine_id":"11111111-1111-4111-8111-111111111111","short_id":"11111111","name":"laptop","selector":"laptop","state":"online","status":"answered"}]}}
```

- An editor watches the roster. It gets a snapshot, then a change per machine and per removed record.

```jsonl daemon-local
{"jsonrpc":"2.0","id":15,"method":"watch","params":{"topic":"agents","args":{}}}
{"jsonrpc":"2.0","id":15,"result":{"watch":2,"snapshot":{"agents":[],"machines":[]}}}
{"jsonrpc":"2.0","method":"changed","params":{"watch":2,"change":{"kind":"machine_state","machine":{"machine_id":"22222222-2222-4222-8222-222222222222","state":"synced","agents":[]}}}}
{"jsonrpc":"2.0","method":"changed","params":{"watch":2,"change":{"kind":"removed","machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2","cause":"removed"}}}
```

- You stop two targets. One stops; the other is not found. The command keeps the receipt of the first.

```jsonl daemon-local
{"jsonrpc":"2.0","id":50,"method":"call","params":{"op":"agent.stop","args":{"selection":{"kind":"targets","targets":["a2@devbox","missing"]}}}}
{"jsonrpc":"2.0","method":"stop_accepted","params":{"id":50,"result":{"items":[{"target":"a2@devbox","agent":{"reference":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"address":"a2@devbox","type":"managed","name":"Nova","cli":"codex","state":"idle","resumable":true},"status":"accepted"},{"target":"missing","status":"failed","error":{"code":-32000,"message":"No active agent matches missing.","data":{"reason":"not_found"}}}]}}}
{"jsonrpc":"2.0","id":50,"result":{"items":[{"target":"a2@devbox","agent":{"reference":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"address":"a2@devbox","type":"managed","name":"Nova","cli":"codex","state":"ended","resumable":true},"status":"stopped","exit":{"signal":"SIGHUP","at":"2026-11-20T17:03:00.000Z"}},{"target":"missing","status":"failed","error":{"code":-32000,"message":"No active agent matches missing.","data":{"reason":"not_found"}}}]}}
```

- You run `facade send -r a2 "Run the checks and reply."`. Facade Framework saves the message, types it into a2's
  input, and returns a2's first linked reply with the receipt.

```jsonl daemon-local
{"jsonrpc":"2.0","id":20,"method":"call","params":{"op":"agent.send","args":{"to":"a2","text":"Run the checks and reply.","wait_for":"result","request_id":"send-20","time_left_ms":29900}}}
{"jsonrpc":"2.0","id":20,"result":{"id":"m42@devbox","message":{"message_id":"m42","message_ref":{"machine_id":"11111111-1111-4111-8111-111111111111","message_id":"m42"},"from":"command_line","from_name":"command line","to":"a2","text":"Run the checks and reply.","at":"2026-11-20T17:00:00.000Z","delivery":{"status":"success","text_written":"full","enter_written":true,"delivered_via":"terminal"}},"reply":{"reference":{"machine_id":"11111111-1111-4111-8111-111111111111","message_id":"m43"},"text":"Checks passed.\n"}}}
```

- A CLI starts `facade-mcp`. The relay introduces itself, and later a newer build takes over with `closing`.

```jsonl relay
{"jsonrpc":"2.0","id":1,"method":"hello","params":{"relay":1,"args":["--guest","codex"],"env":{},"cwd":null,"reconnect":false}}
{"jsonrpc":"2.0","id":1,"result":{"relay":1}}
{"jsonrpc":"2.0","method":"closing","params":{"build":"1.0.1+example"}}
{"jsonrpc":"2.0","method":"closing","params":{}}
```

- You run `facade type a2 "hello" -k Enter`. The Shell sends one sequence; the daemon admits it whole.

```jsonl daemon-local
{"jsonrpc":"2.0","id":21,"method":"call","params":{"op":"agent.type","args":{"target":"a2","input":{"kind":"sequence","steps":[{"kind":"text","text":"hello"},{"kind":"key","key":"Enter"}]}}}}
{"jsonrpc":"2.0","id":21,"result":{}}
```

- You attach from the Shell. It opens a fresh connection for `attach.shell`, renders the snapshot and streams output
  until the CLI exits.

```jsonl daemon-local
{"jsonrpc":"2.0","id":44,"method":"watch","params":{"topic":"attach.shell","args":{"target":{"machine_id":"11111111-1111-4111-8111-111111111111","agent_id":"a2"}}}}
{"jsonrpc":"2.0","id":44,"result":{"watch":8,"snapshot":{"reference":{"machine_id":"11111111-1111-4111-8111-111111111111","agent_id":"a2"},"address":"a2","size":{"cols":100,"rows":30},"redraw":"G1sySg=="}}}
{"jsonrpc":"2.0","method":"changed","params":{"watch":8,"change":{"kind":"output","data":"ZG9uZQ=="}}}
{"jsonrpc":"2.0","method":"changed","params":{"watch":8,"change":{"kind":"exit","exit":{"code":0,"at":"2026-11-20T17:01:00.000Z"},"exit_status":0}}}
```

- An editor attaches to an agent on `devbox`, types raw bytes, resizes and closes its view.

```jsonl daemon-local
{"jsonrpc":"2.0","id":40,"method":"watch","params":{"topic":"attach","args":{"target":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"viewer":"editor","size":{"cols":120,"rows":40}}}}
{"jsonrpc":"2.0","id":40,"result":{"watch":7,"snapshot":{"reference":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"address":"a2@devbox","name":"Nova","size":{"cols":80,"rows":24},"redraw":"G1sySg==","process":"running"}}}
{"jsonrpc":"2.0","method":"call","params":{"op":"agent.type","args":{"target":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"input":{"kind":"raw","raw":"aGk="}}}}
{"jsonrpc":"2.0","method":"call","params":{"op":"attach.resize","args":{"watch":7,"size":{"cols":100,"rows":30}}}}
{"jsonrpc":"2.0","method":"changed","params":{"watch":7,"change":{"kind":"redraw","size":{"cols":100,"rows":30},"data":"G1sySmhp"}}}
{"jsonrpc":"2.0","id":42,"method":"unwatch","params":{"watch":7}}
{"jsonrpc":"2.0","id":42,"result":{}}
```

- Two machines open a session, exchange routes, forward a resize and one goes to sleep.

```jsonl daemon-machine
{"jsonrpc":"2.0","id":1,"method":"hello","params":{"api_versions":[1],"build":"1.0.0+example","kind":"machine","machine":{"machine_id":"11111111-1111-4111-8111-111111111111","boot_id":"33333333-3333-4333-8333-333333333333","name":"laptop"}}}
{"jsonrpc":"2.0","id":1,"result":{"api_version":1,"build":"1.0.1+example","machine_id":"22222222-2222-4222-8222-222222222222","pid":4322,"agent_count":1,"ops":["agent.start","agent.stop","agent.resume_list","agent.resume","agent.inspect","agent.screen","agent.type","agent.send","agent.remove","agent.rename","cli.list","location.list","machine.rename","daemon.status","internal.agent_records","internal.resume_records","internal.ensure_route","internal.attach_resize","internal.deliver_start_result","internal.deliver_wait_notice","internal.deliver_notice","internal.command_reply"],"topics":["agents","attach"],"machine":{"boot_id":"55555555-5555-4555-8555-555555555555","name":"devbox","ssh_cleans_processes":true}}}
{"jsonrpc":"2.0","id":2,"method":"advertise","params":{"machines":[]}}
{"jsonrpc":"2.0","id":2,"result":{}}
{"jsonrpc":"2.0","method":"advertise","params":{"machines":[]}}
{"jsonrpc":"2.0","id":73,"method":"forward","params":{"route":["22222222-2222-4222-8222-222222222222"],"caller":{"kind":"ide","machine_id":"11111111-1111-4111-8111-111111111111"},"method":"call","params":{"op":"internal.attach_resize","args":{"viewer":81,"boot_id":"55555555-5555-4555-8555-555555555555","size":{"cols":100,"rows":30}}}}}
{"jsonrpc":"2.0","id":73,"result":{}}
{"jsonrpc":"2.0","method":"machine.sleeping","params":{}}
```

- An agent on another machine answers a Shell request through `internal.command_reply`.

```jsonl daemon-machine
{"jsonrpc":"2.0","id":74,"method":"forward","params":{"route":["22222222-2222-4222-8222-222222222222"],"caller":{"kind":"agent","agent":{"machine_id":"11111111-1111-4111-8111-111111111111","agent_id":"a2"},"root":{"machine_id":"11111111-1111-4111-8111-111111111111","agent_id":"a2"},"yolo":true},"method":"call","params":{"op":"internal.command_reply","args":{"request_id":"send-20","original":{"machine_id":"11111111-1111-4111-8111-111111111111","message_id":"m42"},"reply":{"reference":{"machine_id":"11111111-1111-4111-8111-111111111111","message_id":"m43"},"text":"Checks passed."}}}}}
{"jsonrpc":"2.0","id":74,"result":{}}
```

- A forwarded stop sends its admission on a separate request ID and later returns its final response.

```jsonl daemon-machine
{"jsonrpc":"2.0","id":75,"method":"forward","params":{"route":["22222222-2222-4222-8222-222222222222"],"caller":{"kind":"terminal","machine_id":"11111111-1111-4111-8111-111111111111"},"method":"call","params":{"op":"agent.stop","args":{"selection":{"kind":"targets","targets":[{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"}]}}}}}
{"jsonrpc":"2.0","id":101,"method":"stop_accepted","params":{"id":75,"result":{"items":[{"target":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"agent":{"reference":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"address":"a2@devbox","type":"managed","name":"Nova","cli":"codex","state":"idle","resumable":true},"status":"accepted"}]}}}
{"jsonrpc":"2.0","id":101,"result":{}}
{"jsonrpc":"2.0","id":75,"result":{"items":[{"target":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"agent":{"reference":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"address":"a2@devbox","type":"managed","name":"Nova","cli":"codex","state":"ended","resumable":true},"status":"stopped","exit":{"signal":"SIGHUP","at":"2026-11-20T17:03:00.000Z"}}]}}
```

- An older intermediary refuses the progress request and continues waiting for the original stop.

```jsonl daemon-machine
{"jsonrpc":"2.0","id":76,"method":"forward","params":{"route":["22222222-2222-4222-8222-222222222222"],"caller":{"kind":"terminal","machine_id":"11111111-1111-4111-8111-111111111111"},"method":"call","params":{"op":"agent.stop","args":{"selection":{"kind":"targets","targets":[{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"}]}}}}}
{"jsonrpc":"2.0","id":102,"method":"stop_accepted","params":{"id":76,"result":{"items":[{"target":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"agent":{"reference":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"address":"a2@devbox","type":"managed","name":"Nova","cli":"codex","state":"idle","resumable":true},"status":"accepted"}]}}}
{"jsonrpc":"2.0","id":102,"error":{"code":-32601,"message":"Unexpected machine request.","data":{"reason":"method_not_found"}}}
{"jsonrpc":"2.0","id":76,"result":{"items":[{"target":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"agent":{"reference":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"address":"a2@devbox","type":"managed","name":"Nova","cli":"codex","state":"ended","resumable":true},"status":"stopped","exit":{"signal":"SIGHUP","at":"2026-11-20T17:03:00.000Z"}}]}}
```

- You run `facade machine add alice@devbox`. The Shell authorizes the stream and saves it.

```jsonl daemon-local
{"jsonrpc":"2.0","id":30,"method":"call","params":{"op":"machine.connect","args":{"transport":{"kind":"ssh","ssh_destination":"alice@devbox","ssh_args":["alice@devbox"],"remote_home":"/home/alice/.facade"},"kind":"saved","expected_machine_id":"22222222-2222-4222-8222-222222222222"}}}
{"jsonrpc":"2.0","id":30,"result":{"transport":{"kind":"ssh","ssh_destination":"alice@devbox","ssh_args":["alice@devbox"],"remote_home":"/home/alice/.facade"},"expected_machine_id":"22222222-2222-4222-8222-222222222222"}}
{"jsonrpc":"2.0","method":"connected","params":{"machine":{"machine_id":"22222222-2222-4222-8222-222222222222","boot_id":"55555555-5555-4555-8555-555555555555","name":"devbox","build":"1.0.1+example","ssh_cleans_processes":true},"first_connection":true}}
```

- A saved machine needs an interactive login. The local person's `machine.list` names the repair command.

```jsonl daemon-local
{"jsonrpc":"2.0","id":32,"method":"call","params":{"op":"machine.list","args":{}}}
{"jsonrpc":"2.0","id":32,"result":{"machines":[{"machine_id":"22222222-2222-4222-8222-222222222222","short_id":"22222222","name":"devbox","selector":"devbox","state":"ssh_interaction_required","connections":[{"machine_id":"22222222-2222-4222-8222-222222222222","initiator_machine_id":"11111111-1111-4111-8111-111111111111","kind":"saved","state":"ssh_interaction_required","ssh_interaction":{"message":"The SSH host key could not be verified.","command":["facade","machine","add"]}}]}]}}
```

- You remove a machine. The daemon uses the local table and returns the saved connection it removed. If revocation
  fails, the daemon returns an `unavailable` error. For the local person, `error.data.details.removed` contains a
  `MachineRemoveResult` with the completed route operation and a transport only if a saved connection was removed.
  The editor and the Shell pass a `scope` instead, and read the outcome of each side from the result. On Windows,
  where the Administrators file needs elevation, `authorization.status` is then `requires_administrator`; without a
  `scope` the error gives the command to run from an Administrator terminal.

```jsonl daemon-local
{"jsonrpc":"2.0","id":31,"method":"call","params":{"op":"machine.remove","args":{"machine":"devbox"}}}
{"jsonrpc":"2.0","id":31,"result":{"machine_id":"22222222-2222-4222-8222-222222222222","name":"devbox","reachable":false,"transport":{"kind":"ssh","ssh_destination":"alice@devbox","ssh_args":["alice@devbox"],"remote_home":"/home/alice/.facade"}}}
```

- An older client offers only version 2.

```jsonl daemon-local
{"jsonrpc":"2.0","id":3,"method":"hello","params":{"api_versions":[2],"build":"example","kind":"terminal"}}
{"jsonrpc":"2.0","id":3,"error":{"code":-32000,"message":"No common daemon API version.","data":{"reason":"protocol_incompatible","details":{"supported_api_versions":[1]}}}}
```

- A request is too long to parse; its ID is lost.

```jsonl daemon-local
{"jsonrpc":"2.0","id":null,"error":{"code":-32000,"message":"The request exceeds the 64 MiB line limit.","data":{"reason":"capacity_exceeded"}}}
```

- `facade upgrade` installs a compatible build, which takes over. Clients acknowledge `closing` and reconnect.

```jsonl daemon-local
{"jsonrpc":"2.0","id":70,"method":"call","params":{"op":"daemon.upgrade","args":{"program":"/opt/facade/1.0.1/facade","build":"1.0.1+example","daemon_api_versions":[1],"keeper_api_versions":[1]}}}
{"jsonrpc":"2.0","id":70,"result":{"from":"1.0.0+example","agent_count":1}}
{"jsonrpc":"2.0","method":"closing","params":{"build":"1.0.1+example"}}
{"jsonrpc":"2.0","method":"closing","params":{}}
```

### Why it works this way

- One line-delimited JSON-RPC stream serves every client, so the Shell, editors, the relay and other machines share
  one set of operations and one schema, generated from the Rust types.
- The holder of an agent checks permissions, because only it knows the agent's creation tree and YOLO for that run.
- A query or a temporary connect does not install software: only `machine add`, a start on a machine or a resume onto
  it needs Facade Framework there, and a start or resume needs the current build.
- `attach.shell` has its own connection so a stalled terminal view cannot hold up commands on the same connection.

### Not done

- No automatic downgrade: a request an older peer cannot decode fails with its reason.
- No replay of terminal input, and no resend of a message after its paste began.
- No direct MCP clients on the daemon socket; MCP goes through the relay.
- No network listener: other machines reach the daemon only through SSH.

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| DAPI-1 | WHEN `FACADE_HOME` is unset or empty, THE Shell and relay MUST use their installation's home, else `.facade` in `HOME` or `USERPROFILE`; THE daemon MUST listen on the socket or pipe named by the home key. | `framework/crates/base/src/platform/paths/mod.rs` `facade_home`; `framework/crates/base/src/platform/service/mod.rs` `installed_facade_home`; `framework/crates/base/src/platform/paths/mod.rs` `daemon_socket_for` | `framework/tests/tests/guests.rs` `the_installed_shell_and_relay_select_their_own_facade_home` | implemented |
| DAPI-2 | THE home key MUST be the first five bytes of SHA-256 of the home path's UTF-8 (invalid bytes as U+FFFD), as ten lowercase hex digits. | `framework/crates/base/src/platform/paths/mod.rs` `home_key` | `framework/tests/tests/guests.rs` `an_installed_relay_reaches_an_existing_home_with_repeated_separators` | implemented |
| DAPI-3 | IF a peer of another user connects, THEN THE daemon MUST refuse it; WHEN a Facade Framework Windows client opens the pipe, THE client MUST refuse a server process of another user. | `framework/crates/base/src/platform/paths/mod.rs` `socket_dir`; `framework/crates/base/src/platform/sockets/windows.rs` `owner_only_pipe`; `framework/crates/base/src/platform/sockets/client/windows.rs` `refuse_other_user` | `framework/crates/base/src/platform/paths/mod.rs` `tests::dapi_3_the_socket_folder_lets_in_its_own_user_alone`; Windows: `framework/crates/base/src/platform/sockets/windows.rs` `tests::sec_14_service_pipe_admits_the_account_sid_alone`, `framework/crates/base/src/platform/sockets/client/windows.rs` `tests::dapi_3_a_client_refuses_a_pipe_another_user_serves` | implemented |
| DAPI-4 | WHEN a client starts the daemon with `facade daemon --detach`, THE daemon MUST accept connections only after recovery; WHILE no agent, client, open machine session or other work remains for 30 seconds, THE daemon MUST exit; WHILE a machine session is open, THE daemons at both ends MUST count it as work. | `framework/crates/facade/src/daemon_client.rs` `detach`; `framework/crates/daemon/src/records/lifecycle/mod.rs` `IDLE_EXIT_DELAY`, `Work::MachineSession`; `framework/crates/daemon/src/network/session.rs` `Peer::open`, `Peer::close` | `framework/tests/tests/lifecycle.rs` `the_services_exit_when_idle_and_the_records_survive`; `framework/crates/daemon/src/network/session.rs` `an_open_session_is_its_daemons_work_until_its_idle_close`; `framework/tests/tests/machines_sessions.rs` `dapi_4_net_16_34_a_foreground_connection_keeps_both_daemons_awake_until_it_closes` | implemented |
| DAPI-5 | IF a request line exceeds 64 MiB with its newline, THEN THE daemon MUST answer `capacity_exceeded` with a null ID and close the connection. | `framework/crates/base/src/line.rs` `MAX_LINE_BYTES` | `framework/tests/tests/protocol.rs` `malformed_requests_get_json_rpc_errors_and_oversized_lines_close_connection` | implemented |
| DAPI-6 | WHEN a request carries an ID, THE daemon MUST answer once with that ID and exactly one of `result` or `error`; THE daemon MUST NOT answer a notification. WHEN a stop has a complete admission result, THE daemon MUST send one `stop_accepted` notice for the outstanding call. | `framework/crates/base/src/protocol/api_v1/frame.rs` `parse_request`; `framework/crates/daemon/src/access/server/connection.rs` `request`; `framework/crates/daemon/src/network/session.rs` | `framework/tests/tests/protocol.rs` `calls_return_only_the_correlated_result_or_error`; `framework/crates/daemon/src/network/session.rs` `dapi_6_stop_progress_only_reaches_its_outstanding_call` | implemented |
| DAPI-7 | WHEN a client sends `hello`, THE daemon MUST select the highest common API version, answer `invalid_argument` for a malformed offer and `protocol_incompatible` with `supported_api_versions` for a disjoint one; THE client MUST refuse a selection outside its offer. | `framework/crates/base/src/protocol/api_v1/versions.rs` `highest_common`; `framework/crates/daemon/src/access/server/connection.rs` `hello` | `framework/tests/tests/protocol.rs` `hello_selects_api_version_and_advertises_the_session_catalog`; `framework/crates/base/tests/daemon_client.rs` `api_v1_client_refuses_a_selected_version_outside_its_offer` | implemented |
| DAPI-8 | WHEN `hello` succeeds, THE daemon MUST list the operations and topics of the client kind. IF failed project configuration restores have recovery copies, THE daemon MUST report them as `project_restore_warnings` only in the local Terminal hello (STORE-16). IF a request precedes `hello` or names an unknown method, operation or topic, THEN THE daemon MUST refuse it. | `framework/crates/base/src/protocol/api_v1/daemon/registry.rs` `operation_names`, `topic_names`; `framework/crates/daemon/src/access/calls.rs` `Daemon::hello` | `framework/tests/tests/protocol.rs` `requests_require_hello_and_reject_unknown_methods_operations_and_topics`; `framework/tests/tests/providers.rs` `project_configuration_is_kept_until_startup_can_restore_it` | implemented |
| DAPI-9 | IF arguments hold an unknown field or discriminant, THEN THE daemon MUST answer `invalid_argument` before the operation runs. | `framework/crates/base/src/protocol/api_v1/daemon/registry.rs` `decode_call` | `framework/crates/base/tests/guide_examples.rs` `forwarded_start_receipt_has_strict_references_and_size`; `framework/tests/tests/protocol.rs` `a_start_with_no_cli_or_no_terminal_size_is_an_invalid_argument` | implemented |
| DAPI-10 | WHEN a target is a selector, THE daemon MUST read it as an agent number before a name, MUST accept the legacy `#` prefix and MUST NOT read a bare decimal as an agent number. | `framework/crates/base/src/protocol/address/selector.rs` `parse_agent_address` | `framework/tests/tests/commands.rs` `commands_resolve_agent_ids_numbers_and_names`; `framework/crates/base/src/protocol/address/mod.rs` `public_agent_and_message_numbers_accept_the_legacy_hash` | implemented |
| DAPI-11 | WHEN a name or unqualified number matches no single eligible agent, THE daemon MUST answer `ambiguous_reference` with candidates or `not_found` naming the machines it did not search; running agents MUST win over ended ones and over runs whose stop was accepted. | `framework/crates/daemon/src/network/directory.rs` `addressed_agent`, `name_unsearched`; `framework/crates/daemon/src/network/lookup.rs` `lookup_matches`, `LookupCandidate::running` | `framework/crates/daemon/src/network/directory.rs` `a_name_not_found_names_the_sleeping_machines_it_skipped` | implemented |
| DAPI-12 | WHEN an operation reaches the agent's holder, THE holder MUST check the caller's creation-tree root and YOLO before acting; THE daemon MUST read YOLO at each managed launch and at a Guest's first tool call. | `framework/crates/daemon/src/network/machines.rs` `agent_caller`; `framework/crates/daemon/src/access/calls.rs` `agent_operation` | `framework/tests/tests/yolo.rs` `an_agent_whose_run_has_yolo_off_reaches_only_its_creation_tree`, `yolo_is_captured_at_each_launch_and_at_the_guests_first_tool_call` | implemented |
| DAPI-13 | WHEN `agent.list` has no scope, THE daemon MUST query reachable machines in parallel and return their statuses; WHEN the scope is `local`, THE daemon MUST NOT use SSH; WHEN the named machine fails, THE call MUST fail. Shell and MCP lists omit accepted stops, `agent.inspect` shows them to Shell and MCP callers as ended by that stop, with its `stopped_by`, and the `agents` watch shows them so to every watcher until the exit; the editor's `agent.list` and `agent.inspect` keep actual run states. | `framework/crates/daemon/src/network/directory.rs` `list_active_agents`, `list_scoped_agents`; `framework/crates/daemon/src/access/calls.rs` `Daemon::inspect`; `framework/crates/daemon/src/records/agents.rs` `Record::published`, `ended_by_stop`; `framework/crates/daemon/src/access/topics.rs` `watched_local_agents` | `framework/tests/tests/machines_sessions.rs` `dapi_13_life_11_net_7_28_reachable_list_and_stop_query_awake_peers_without_waking_sleeping_ones`; `framework/tests/tests/cli.rs` `stop_confirms_each_explicit_target_once`; `framework/tests/tests/resume.rs` `dapi_13_life_4_23_24_shell_14_a_resume_right_after_a_stop_waits_for_it_and_resumes`; `framework/tests/tests/states.rs` `an_accepted_stop_shows_the_agent_ended_until_its_exit`, `status_shows_a_stop_that_settles_while_it_reads` | implemented |
| DAPI-14 | WHEN a query runs, THE daemon MUST wake sleeping machines only for a Terminal's status, CLI list and resume list, an MCP actor's agent list, and a query naming one machine. | `framework/crates/daemon/src/network/directory.rs` `Query::wakes` | `framework/crates/daemon/src/network/directory.rs` `a_query_wakes_the_machines_for_a_person_or_a_model_s_list` | implemented |
| DAPI-15 | THE daemon MUST install or upgrade Facade Framework on a machine only for a saved `machine.connect`, `agent.start` there and `agent.resume` onto it, over the direct connection; a temporary `machine.connect`, a query and a repeated start's receipt read MUST only wake; IF a woken machine has no installation, THEN THE daemon MUST answer `not_found` with `unreached: not_installed`. | `framework/crates/daemon/src/network/machines.rs` `ensure_machine_route`, `ensure_route_to_run`; `framework/crates/daemon/src/network/directory.rs` `forward_start_receipt` | `framework/tests/tests/machines_versions.rs` `dapi_15_net_8_25_status_wakes_saved_machines_without_installing`, `dapi_15_net_9_11_25_42_ovr_7_sec_40_a_query_that_names_a_machine_installs_nothing`, `dapi_15_life_6_net_29_ovr_7_operations_on_an_older_machine_s_agent_do_not_upgrade_it`, `dapi_15_37_net_34_ovr_7_shell_19_a_foreground_connection_installs_nothing` | implemented |
| DAPI-16 | WHILE an awake machine has not answered a Terminal's `cli.list` or resume list for 10 seconds, THE daemon MUST answer `unavailable` or name the machine as unanswered. | `framework/crates/daemon/src/network/directory.rs` `LIST_DEADLINE` | `framework/tests/tests/machines_sessions.rs` `dapi_16_life_23_net_26_resume_lists_other_machines_when_one_session_stops_answering` | implemented |
| DAPI-17 | WHEN a managed agent's session is captured, a turn ends or the agent ends, THE daemon MUST read the native session name. WHEN the CLI accepts the first recorded submission or the agent enters Error, THE daemon MUST try once to fill a missing name. THE daemon MUST save a name only while its record still holds the same session. WHEN any caller lists, inspects or subscribes to agents, THE daemon MUST give each managed agent's `session_name` from its record without reading the CLI's files. THE daemon MUST redact the run credential from the launch command. | `framework/crates/daemon/src/control/resume.rs` `learn_session_name`; `framework/crates/daemon/src/records/agents.rs` `save_session`, `take_events`; `framework/crates/daemon/src/lib.rs` `follow_session_names`; `framework/crates/daemon/src/records/store/mod.rs` `record_session_name`; `framework/crates/daemon/src/network/directory.rs` `local_agent_records`, `agent_list_result`; `framework/crates/daemon/src/access/calls.rs` `inspect`, `public_agent`, `agent_projection` | `framework/tests/tests/resume.rs` `dapi_17_the_first_accepted_message_fills_the_name_before_the_turn_ends`, `dapi_17_entering_error_fills_the_missing_name`, `dapi_17_22_every_caller_reads_the_session_name_kept_in_the_agent_s_record`, `dapi_17_claude_and_pi_show_current_native_names_through_resume`; `framework/crates/daemon/src/network/directory.rs` `record_projections_use_one_launch_snapshot_for_every_nonempty_batch`, `a_roster_accepts_a_released_peers_outer_session_name`; `framework/crates/base/src/protocol/api_v1/daemon/agents.rs` `a_released_decoder_reads_an_agent_carrying_its_session_name`; `framework/crates/facade/src/commands.rs` `inspect_shows_the_agents_process_and_launch_facts` | implemented |
| DAPI-18 | WHEN `agent.screen` runs, THE daemon MUST return 1–2,000 logical lines (default 50), mark inverse and dim text and escape the marks' own characters, and MUST serve ended agents' final screens. | `framework/crates/screen/src/read.rs` `read`; `framework/crates/daemon/src/access/calls.rs` `read_screen_of` | `framework/crates/screen/src/read.rs` `a_read_marks_styles_and_escapes_the_screen_s_own_marks` | implemented |
| DAPI-19 | WHEN an agent enters a wait or error state on an established watch, or its holder accepts a stop of its run or settles that stop's failure, THE daemon MUST publish it at once. THE daemon MAY coalesce other state changes. WHEN a record goes, THE daemon MUST send `removed` with its cause. WHEN a remote machine becomes `synced`, THE view MUST include all its visible agent records, including ended ones. WHEN the machine view changes an agent's displayed address, THE daemon MUST publish its current address to the watch (LIFE-2). | `framework/crates/daemon/src/access/topics.rs` `watch_agent_records`, `framework/crates/daemon/src/network/remote_agents.rs` `follow_remote_agents`, `watch_remote_agents`, `framework/crates/daemon/src/records/agents.rs` `AgentHandle::accept_stop`, `AgentHandle::finish_stop` | `framework/tests/tests/states.rs` `a_wait_for_the_person_is_published_at_once`, `an_accepted_stop_shows_the_agent_ended_until_its_exit`, `framework/crates/daemon/src/control/stop.rs` `start_46_a_keeper_refusal_releases_the_previous_tools_reading`, `framework/tests/tests/machines_sessions.rs` `dapi_19_net_55_an_idle_route_syncs_active_and_ended_agent_records`, `dapi_19_agent_watches_refresh_addresses_after_a_machine_rename_or_collision` | implemented |
| DAPI-20 | WHEN `agent.start` runs, THE daemon MUST check settings, permissions, the CLI and the folder before it creates a worktree or a process. | `framework/crates/daemon/src/control/start.rs` `start`, `check_local_start` | `framework/tests/tests/configuration.rs` `a_start_its_settings_refuse_makes_no_worktree` | implemented |
| DAPI-21 | WHEN `agent.stop` runs, THE daemon MUST settle every distinct target once in first-seen order and send one complete admission notice; scoped stops MUST skip Guests and MUST NOT wake a machine. Accepted stops continue after the caller quits waiting. | `framework/crates/daemon/src/control/stop.rs` `stop_selection`; `framework/crates/daemon/src/control/start.rs` `remove` | `framework/tests/tests/cli.rs` `stop_confirms_each_explicit_target_once`, `stop_keeps_successful_receipts_when_other_targets_fail_and_scopes_skip_guests`, `dapi_21_accepted_stops_survive_cancel_and_eof` | implemented |
| DAPI-22 | WHEN the resume list offers a saved session, THE daemon MUST give its shortest unique `session_selector` of eight characters, else its full ID; WHEN it offers an ended agent, THE daemon MUST give the `session_name` the agent's record holds, to every caller, without reading the CLI's files; WHEN `agent.resume` gets a listed `target`, THE daemon MUST resume exactly that record or session; IF the program of the resumed session or agent is not on PATH, THEN THE daemon MUST answer `not_found` with `program_not_on_path`, naming the login shell's file where PATH came from it. | `framework/crates/daemon/src/control/resume.rs` `saved_candidates`, `local_resume_candidates`, `resume_environment`; `framework/crates/daemon/src/control/start.rs` `resume`; `framework/crates/kernel/src/interface/entries.rs` `Entry::resolve_program_from_login_shell` | `framework/tests/tests/resume.rs` `dapi_22_life_23_25_shell_14_start_48_53_resume_lists_a_stopped_agent_and_reuses_its_launch_choices`, `dapi_17_22_every_caller_reads_the_session_name_kept_in_the_agent_s_record`; `framework/tests/tests/machines_agents.rs` `dapi_22_life_24_27_28_net_52_start_59_a_resume_from_another_machine_says_its_cli_is_missing_from_the_login_shell_s_path` | implemented |
| DAPI-23 | WHEN `agent.send` saves a message, THE daemon MUST return the message address assigned by the recipient's machine and MUST verify each reply target where the request enters. | `framework/crates/daemon/src/bus/delivery/mod.rs` `route_send`, `reply_reference`; `framework/crates/base/src/protocol/address/selector.rs` `format_message_address` | `framework/tests/tests/messages.rs` `dapi_23_msg_2_shell_17_shell_send_saves_behind_a_draft_and_waits_for_delivery_when_requested` | implemented |
| DAPI-24 | WHEN Facade Framework submits a message in a terminal, THE daemon MUST report `enter_written`. THE daemon MUST confirm delivery only under MSG-35, either from a frame read after Enter that shows the box cleared or from a new report of work if the CLI was not reporting work at Enter. | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` | `framework/tests/tests/messages.rs` `dapi_24_a_send_fails_when_its_cli_keeps_the_draft_after_enter`, `dapi_24_a_message_waits_while_a_draft_holds_the_input_and_never_types_over_it` | implemented |
| DAPI-25 | WHEN `wait_for` is `inbox`, `delivery` or `result`, THE daemon MUST answer at that point and report the outcome in the call; WHEN it is absent, THE daemon MUST keep the released 30-second delivery wait and receipt replay. | `framework/crates/daemon/src/bus/delivery/mod.rs` `send_to_agent`, `deliver_message` | `framework/tests/tests/messages.rs` `dapi_25_a_result_wait_that_times_out_after_delivery_reports_both_facts` | implemented |
| DAPI-26 | WHEN a decoded send with `time_left_ms` arrives, THE daemon MUST spend that budget from receipt, including admission, and MUST cap an explicit wait at 300 seconds for a Terminal and 30 seconds for an MCP actor. Each forward MUST carry only the time left for the peer exchange, and its deadline MUST cap the receiver's send, except where MSG-55 moves a paste's deadline past it; there the forward's deadline MUST bound only how long the sender waits. | `framework/crates/daemon/src/bus/delivery/mod.rs` `admit_send`, `terminal_send_window`; `framework/crates/daemon/src/network/session.rs` `accept_forward`; `framework/crates/daemon/src/access/mcp/message_tools.rs` `send_verified` | `framework/tests/tests/messages.rs` `dapi_26_a_local_send_uses_its_budget_while_waiting_for_admission`; `framework/tests/tests/machines_messages.rs` `dapi_26_a_forwarded_send_uses_its_budget_while_waiting_for_admission` | implemented |
| DAPI-27 | WHEN a recipient replies to a waiting command address, THE holder MUST check the original request and the replying actor, return the first linked reply to the waiter, and answer later replies `ended`. | `framework/crates/daemon/src/bus/delivery/mod.rs` `send_command_reply`, `accept_command_reply`; `framework/crates/daemon/src/bus/command_replies.rs` | `framework/tests/tests/machines_versions.rs` `dapi_27_shell_command_reply_addresses_work_between_old_and_new_daemons`; `framework/crates/base/src/protocol/address/mod.rs` `command_reply_addresses_round_trip_with_or_without_the_legacy_prefix` | implemented |
| DAPI-28 | WHEN `agent.start` or `agent.send` repeats a `request_id` within an hour, THE daemon MUST answer the original outcome and MUST NOT act twice; WHEN `cancel` names a send whose paste has not started, THE daemon MUST withdraw it. | `framework/crates/daemon/src/records/api.rs` `check_request_id`; `framework/crates/daemon/src/control/start.rs` `started_before`; `framework/crates/daemon/src/records/time_limits.rs` `REQUEST_HOUR`; `framework/crates/daemon/src/bus/delivery/mod.rs` `repeat_send` | `framework/tests/tests/reliability.rs` `a_request_id_of_1_to_200_characters_is_taken_and_any_other_refused`, `a_send_repeated_by_its_request_id_answers_its_message_and_types_it_once`; `framework/tests/tests/messages.rs` `dapi_28_an_explicit_send_cancelled_before_paste_keeps_its_assigned_reference` | implemented |
| DAPI-29 | WHEN a managed agent with an agent creator waits or errs for 30 seconds or ends unasked, THE daemon MUST post one notice to the live creator; a startup failure and its first-prompt failure MUST share one notice. | `framework/crates/daemon/src/bus/notices.rs` `WAIT_REPORT_DELAY`, `deliver_notice`; `framework/crates/daemon/src/bus/delivery/mod.rs` `send_start_prompt` | `framework/tests/tests/notices.rs` `a_startup_permission_wait_and_prompt_failure_share_the_reserved_notice`, `a_creator_stop_is_silent_and_another_agents_stop_reports_the_end_once` | implemented |
| DAPI-30 | WHEN a connection starts with a relay hello, THE daemon MUST verify the local process before admission; IF a client sends `hello` with `kind: "mcp"`, THEN THE daemon MUST refuse it. | `framework/crates/daemon/src/access/relays/mod.rs` `accept_relay`; `framework/crates/daemon/src/access/mcp/mod.rs` `RELAY_CONTRACT` | `framework/tests/tests/protocol.rs` `invalid_offers_and_external_mcp_are_refused_before_admission`; `framework/crates/relay/src/daemon.rs` `a_relay_sends_the_v1_hello_and_reconnect_frames` | implemented |
| DAPI-31 | WHEN `agent.type` carries a sequence, THE daemon MUST check the whole batch against the 1 MiB input limit and key limits and admit it once, ahead of later input. | `framework/crates/base/src/key_input.rs` `MAX_INPUT_BYTES`; `framework/crates/daemon/src/access/calls.rs` `type_into_agent` | `framework/tests/tests/input.rs` `mixed_typing_keeps_all_five_steps_ahead_of_following_input`, `one_typed_call_carries_at_most_1_mib`, `raw_keys_sent_after_text_follow_its_enter` | implemented |
| DAPI-32 | WHEN `attach.shell` is the first operation after a Terminal hello, THE daemon MUST dedicate the connection to that view, send final output before `exit` and close after at most one second of drain; IF the connection already carried another operation, THEN THE daemon MUST refuse the watch. | `framework/crates/daemon/src/access/topics.rs` `start_shell_watch`; `framework/crates/daemon/src/access/server/connection.rs` `check_shell_call`, `supervise_shell_exit` | `framework/tests/tests/lifecycle.rs` `unread_dedicated_shell_attach_closes_and_allows_natural_idle_exit` | implemented |
| DAPI-33 | WHILE several views are active, THE daemon MUST size the agent's terminal to the smallest columns and rows among them; WHEN a remote subscription is lost, THE daemon MUST send `watch_ended`. | `framework/crates/kernel/src/runtime/agent/viewers.rs` `shared_size`, `update_capacity` | `framework/tests/tests/attach.rs` `dapi_33_term_20_24_25_attach_views_share_the_smallest_grid_and_resize_only_owned_watches`; `framework/tests/tests/machines_agents.rs` `dapi_33_term_25_a_forwarded_attach_maps_live_peer_changes_and_watch_end` | implemented |
| DAPI-34 | IF a call with an ID cannot fit the connection's 16 calls, its 8 MiB outbox or the agent's 1 MiB input budget, THEN THE daemon MUST answer `capacity_exceeded`; WHEN a view falls behind 1 MiB, THE daemon MUST send a full redraw. | `framework/crates/daemon/src/access/server/connection.rs` `MAX_CALLS_IN_FLIGHT`; `framework/crates/daemon/src/access/server/outbox.rs` `MAX_OUTBOX_BYTES`; `framework/crates/daemon/src/access/server/lanes.rs` `MAX_LANE_BYTES`; `framework/crates/kernel/src/runtime/agent/viewers.rs` `MAX_VIEWER_OUTPUT_BYTES` | `framework/tests/tests/protocol.rs` `unread_responses_backpressure_the_connection`; `framework/tests/tests/input.rs` `input_limit_rejects_overflow_and_recovers_after_drain` | implemented |
| DAPI-35 | WHEN two daemons open a machine session, EACH MUST introduce its machine ID and boot ID and MUST acknowledge the initial `advertise` before routing over it. | `framework/crates/daemon/src/network/wire.rs` `introduce`; `framework/crates/daemon/src/access/calls.rs` `machine_hello` | `framework/tests/tests/machines_routes.rs` `dapi_35_net_5_initial_and_live_machine_advertisements_route_exact_calls` | implemented |
| DAPI-36 | WHEN a daemon receives `forward`, IT MUST check the next machine and the remaining time budget and decode the inner call with its own registry. | `framework/crates/daemon/src/network/directory.rs` `forward_call`; `framework/crates/daemon/src/access/server/connection.rs` `forward` | `framework/crates/base/tests/guide_examples.rs` `flattened_forward_rejects_unevaluated_fields`; `framework/tests/tests/machines_versions.rs` `dapi_36_net_9_10_ovr_7_sec_40_a_start_through_another_machine_installs_nothing_behind_it` | implemented |
| DAPI-37 | WHEN `machine.connect` names or implies an expected machine ID, THE daemon MUST refuse a different verified peer; WHEN the mode is saved, THE daemon MUST commit the normalized SSH arguments before `connected`; WHEN the mode is temporary, THE Shell MUST NOT install, and IF the home has no Facade Framework, THEN the connect MUST fail naming `facade machine add`. | `framework/crates/daemon/src/network/machines.rs` `machine_connect_plan`, `checked_ssh_args`; `framework/crates/facade/src/machine/mod.rs` `serve_stdio`, `bootstrap_ssh` | `framework/crates/daemon/src/records/store/machines.rs` `a_saved_connection_changes_only_with_the_expected_machine_id`; `framework/tests/tests/machines_add.rs` `dapi_37_machine_serve_passes_only_machine_hello_to_the_daemon`, `framework/tests/tests/machines_versions.rs` `dapi_15_37_net_34_ovr_7_shell_19_a_foreground_connection_installs_nothing` | implemented |
| DAPI-38 | WHEN `machine.list` runs, or `machine.remove` without a `scope`, THE daemon MUST NOT use SSH; WHEN `machine.list` or `machine.remove` runs, THE daemon MUST give saved SSH details only to a local person, including in `error.data.details.removed` after revocation fails. | `framework/crates/daemon/src/network/machines.rs` `public_machines`, `remove_machine`; `framework/crates/daemon/src/access/calls.rs` `run_api_call` | `framework/tests/tests/cli.rs` `machine_list_and_remove_on_a_lone_machine`; `framework/tests/tests/machines_add.rs` `authorization::dapi_38_sec_36_37_remove_reports_a_failed_revocation_with_the_completed_route`, `authorization::dapi_38_sec_36_37_a_removal_with_a_scope_takes_each_side_and_says_what_became_of_it` | implemented |
| DAPI-39 | WHEN a request fails, THE daemon MUST answer `{code, message, data: {reason, details?}}` with code -32700, -32600, -32601, -32602 or -32000. | `framework/crates/base/src/model/error.rs` `ErrorBody` | `framework/tests/tests/protocol.rs` `malformed_requests_get_json_rpc_errors_and_oversized_lines_close_connection` | implemented |
| DAPI-40 | WHEN an authorized send fails after its message was assigned, THE daemon MUST include `message_ref` and, where confirmed, `delivered_via` and `message_address`; WHEN a route fails, THE daemon MUST say whether the operation ran. | `framework/crates/daemon/src/bus/notices.rs` `report_send_failure`; `framework/crates/daemon/src/network/wire.rs` `unavailable` | `framework/tests/tests/messages.rs` `dapi_40_a_result_wait_interrupted_after_delivery_reports_both_facts`; `framework/tests/tests/machines_agents.rs` `dapi_40_net_21_raw_input_on_a_cut_peer_link_reports_unknown_and_arrives_once` | implemented |
| DAPI-41 | WHEN a change breaks the published contract of an operation, topic, field, default, permission or effect, THE change MUST take a new API version of that endpoint, and the replaced version MUST keep working for at least three months. | `framework/crates/base/src/protocol/api_v1/daemon/mod.rs` `SUPPORTED_API_VERSIONS` | none | decided |
| DAPI-42 | WHEN `daemon.upgrade` runs, THE daemon MUST refuse the takeover without a common daemon version, or, WHILE the keeper holds agents, without the keeper's selected version, and MUST leave the services as they were. | `framework/crates/daemon/src/records/lifecycle/takeover.rs` `prepare_takeover`, `take_over` | `framework/tests/tests/takeover.rs` `dapi_42_net_38_v1_takeover_refuses_disjoint_daemon_and_keeper_sets_before_installing`, `dapi_42_closing_notification_names_the_live_replacement_and_acknowledgement_releases_the_stream` | implemented |
| DAPI-43 | IF the keeper ends, THEN THE daemon MUST keep its clients, watches and terminals and give the terminals to a replacement keeper with `agent.sync`. | `framework/crates/kernel/src/runtime/runs/keeper_link/mod.rs`; `framework/crates/daemon/src/control/runs.rs` | `framework/tests/tests/keeper.rs` `a_dead_keeper_is_replaced_and_the_daemon_keeps_every_terminal` | implemented |
| DAPI-44 | WHEN a start or resume targets a machine connected directly over its saved connection whose build ranks lower, THE daemon MUST reopen the saved connection through the install path before the agent runs; IF the install fails or leaves the build older, THEN THE start or resume MUST fail with the install's error and THE open session MUST keep serving. | `framework/crates/daemon/src/network/connections/topology.rs` `Topology::runs_older`; `framework/crates/daemon/src/network/connections/wake.rs` `open_route`; `framework/crates/daemon/src/network/connections/saved.rs` `saved_failed`, `Saved::seen` | `framework/tests/tests/machines_versions.rs` `dapi_44_net_9_48_ovr_7_start_58_a_start_upgrades_an_older_machine_it_is_already_connected_to`, `dapi_44_net_49_ovr_7_a_start_whose_upgrade_fails_says_why_and_the_open_session_still_serves`, `dapi_44_net_13_50_ovr_7_a_start_behind_a_query_s_connection_still_upgrades_the_older_machine` | implemented |

### Methods

<!-- generated: methods -->

| Name | Description |
|---|---|
| `hello` | Negotiate a daemon API version and discover this connection's operations and topics. |
| `call` | Invoke a registered operation. Raw agent.type and attach.resize also accept notifications. |
| `watch` | Subscribe to a registered topic and return a connection-local watch ID and snapshot. |
| `unwatch` | Release a watch and acknowledge the request. |
| `cancel` | Request cancellation of an agent.send before the paste starts or end an agent.stop wait. |
| `changed` | Deliver a change to a watch. |
| `start_queued` | Report that a pending start or resume is waiting for a slot. |
| `stop_accepted` | Report the complete admission result of an outstanding stop. |
| `watch_ended` | Report that a watch lost its subscription. |
| `closing` | Announce a replacement build, or acknowledge the announcement with empty params. |
| `advertise` | Exchange machine routing information on an authenticated peer connection. |
| `forward` | Route a registered call or watch on an authenticated machine connection. |
| `machine.sleeping` | Report an authenticated peer's idle exit. |
| `connected` | Confirm an authorized foreground machine handoff. |
| `connect_failed` | Report a foreground machine handoff failure. |

<!-- end generated: methods -->

### Topics

Topics available to `watch`. Types link to the [daemon API types](daemon-api-types.md).

<!-- generated: topics -->

| Name | Arguments | Snapshot | Change | Audience | Description |
|---|---|---|---|---|---|
| `agents` | [`NoArgs`](daemon-api-types.md#noargs) | [`AgentsSnapshot`](daemon-api-types.md#agentssnapshot) | [`AgentsChange`](daemon-api-types.md#agentschange) | terminal, ide, MCP actor, machine forward | Watch visible agent records. |
| `machines` | [`NoArgs`](daemon-api-types.md#noargs) | `MachineInfo[]` | [`MachinesChange`](daemon-api-types.md#machineschange) | terminal, ide, MCP actor | Watch the local machine roster. |
| `attach` | [`AttachArgs`](daemon-api-types.md#attachargs) | [`ScreenSnapshot`](daemon-api-types.md#screensnapshot) | [`ScreenChange`](daemon-api-types.md#screenchange) | terminal, ide, machine forward | Watch an agent's live or final terminal screen. |
| `attach.shell` | [`AttachArgs`](daemon-api-types.md#attachargs) | [`ScreenSnapshot`](daemon-api-types.md#screensnapshot) | [`ScreenChange`](daemon-api-types.md#screenchange) | terminal | Watch an agent's terminal screen on a dedicated Shell connection. |

<!-- end generated: topics -->

### Operations

Operations available to `call`. Set `op` to the name and `args` to its arguments.

<!-- generated: operations -->

| Name | Arguments | Result | Audience | Description |
|---|---|---|---|---|
| `agent.list` | [`AgentListArgs`](daemon-api-types.md#agentlistargs) | [`AgentListResult`](daemon-api-types.md#agentlistresult) | terminal, ide, MCP actor | List active agents and Guests. |
| `agent.start` | [`StartArgs`](daemon-api-types.md#startargs) | [`StartResult`](daemon-api-types.md#startresult) | terminal, ide, MCP actor, machine forward | Start an agent. |
| `agent.stop` | [`StopArgs`](daemon-api-types.md#stopargs) | [`BatchStopResult`](daemon-api-types.md#batchstopresult) | terminal, ide, MCP actor, machine forward | Stop selected agents and report each outcome. |
| `agent.resume_list` | [`ResumeListArgs`](daemon-api-types.md#resumelistargs) | [`ResumeListResult`](daemon-api-types.md#resumelistresult) | terminal, ide, machine forward | Find agents and sessions that can be resumed. |
| `agent.resume` | [`ResumeArgs`](daemon-api-types.md#resumeargs) | [`ResumeResult`](daemon-api-types.md#resumeresult) | terminal, ide, machine forward | Resume an agent or a saved CLI session. |
| `agent.inspect` | [`AgentTargetArgs`](daemon-api-types.md#agenttargetargs) | [`InspectResult`](daemon-api-types.md#inspectresult) | terminal, ide, MCP actor, machine forward | Read an agent's status and attachments. |
| `agent.screen` | [`ScreenArgs`](daemon-api-types.md#screenargs) | [`ScreenText`](daemon-api-types.md#screentext) | terminal, ide, MCP actor, machine forward | Read logical lines from an agent's screen. |
| `agent.type` | [`AgentTypeArgs`](daemon-api-types.md#agenttypeargs) | [`TypeResult`](daemon-api-types.md#typeresult) | terminal, ide, MCP actor, machine forward | Send terminal input to an agent. |
| `agent.send` | [`SendArgs`](daemon-api-types.md#sendargs) | [`SendResult`](daemon-api-types.md#sendresult) | terminal, ide, MCP actor, machine forward | Send a message and report delivery. |
| `agent.remove` | [`AgentTargetArgs`](daemon-api-types.md#agenttargetargs) | [`RemoveResult`](daemon-api-types.md#removeresult) | terminal, ide, MCP actor, machine forward | Stop an agent and remove its records. |
| `agent.rename` | [`RenameArgs`](daemon-api-types.md#renameargs) | [`RenameResult`](daemon-api-types.md#renameresult) | terminal, ide, MCP actor, machine forward | Change an agent's name. |
| `attach.resize` | [`AttachResizeArgs`](daemon-api-types.md#attachresizeargs) | [`EmptyResult`](daemon-api-types.md#emptyresult) | terminal, ide | Set the capacity of an attached view. |
| `cli.list` | [`CliListArgs`](daemon-api-types.md#clilistargs) | [`CliListResult`](daemon-api-types.md#clilistresult) | terminal, ide, MCP actor, machine forward | List CLIs available on a machine. |
| `location.list` | [`LocationListArgs`](daemon-api-types.md#locationlistargs) | [`LocationListResult`](daemon-api-types.md#locationlistresult) | terminal, ide, MCP actor, machine forward | List working locations on a machine. |
| `machine.list` | [`NoArgs`](daemon-api-types.md#noargs) | [`MachineListResult`](daemon-api-types.md#machinelistresult) | terminal, ide, MCP actor | Read the local roster of known machines. |
| `machine.connect` | [`MachineConnectArgs`](daemon-api-types.md#machineconnectargs) | [`MachineConnectResult`](daemon-api-types.md#machineconnectresult) | terminal | Authorize a foreground machine connection. |
| `machine.remove` | [`MachineRemoveArgs`](daemon-api-types.md#machineremoveargs) | [`MachineRemoveResult`](daemon-api-types.md#machineremoveresult) | terminal, ide | Remove a saved connection. |
| `machine.rename` | [`MachineRenameArgs`](daemon-api-types.md#machinerenameargs) | [`MachineRenameResult`](daemon-api-types.md#machinerenameresult) | terminal, ide, machine forward | Change the name of a machine. |
| `daemon.status` | [`StatusArgs`](daemon-api-types.md#statusargs) | [`StatusResult`](daemon-api-types.md#statusresult) | terminal, ide, machine forward | Read a daemon's status. |
| `daemon.log` | [`LogArgs`](daemon-api-types.md#logargs) | [`LogResult`](daemon-api-types.md#logresult) | terminal, ide | Read the last lines of the local daemon log. |
| `daemon.upgrade` | [`DaemonUpgradeArgs`](daemon-api-types.md#daemonupgradeargs) | [`DaemonUpgradeResult`](daemon-api-types.md#daemonupgraderesult) | terminal | Arrange for a compatible build to take over. |
| `internal.agent_records` | [`InternalAgentRecordsArgs`](daemon-api-types.md#internalagentrecordsargs) | `AgentLookupCandidate[]` | machine forward | Read visible agent records at their holder. |
| `internal.resume_records` | [`NoArgs`](daemon-api-types.md#noargs) | `ResumeCandidate[]` | machine forward | Read the holder's resumable agent records. |
| `internal.ensure_route` | [`InternalEnsureRouteArgs`](daemon-api-types.md#internalensurerouteargs) | [`EmptyResult`](daemon-api-types.md#emptyresult) | machine forward | Open saved connections along a machine route. |
| `internal.attach_resize` | [`InternalAttachResizeArgs`](daemon-api-types.md#internalattachresizeargs) | [`EmptyResult`](daemon-api-types.md#emptyresult) | machine forward | Set the capacity of a forwarded view at its holder. |
| `internal.deliver_start_result` | [`InternalDeliverStartResultArgs`](daemon-api-types.md#internaldeliverstartresultargs) | [`EmptyResult`](daemon-api-types.md#emptyresult) | machine forward | Deliver a start receipt to its recipient. |
| `internal.deliver_wait_notice` | [`InternalDeliverWaitNoticeArgs`](daemon-api-types.md#internaldeliverwaitnoticeargs) | [`EmptyResult`](daemon-api-types.md#emptyresult) | machine forward | Deliver a wait notice to its recipient. |
| `internal.deliver_notice` | [`InternalDeliverNoticeArgs`](daemon-api-types.md#internaldelivernoticeargs) | [`EmptyResult`](daemon-api-types.md#emptyresult) | machine forward | Deliver an error, exit, or failed-send notice to its recipient. |
| `internal.command_reply` | [`CommandReplyArgs`](daemon-api-types.md#commandreplyargs) | [`EmptyResult`](daemon-api-types.md#emptyresult) | machine forward | Return a reply to the daemon waiting for it. |

<!-- end generated: operations -->

### Error reasons

<!-- generated: reasons -->

| Reason | When |
|---|---|
| `invalid_argument` | A malformed request or invalid parameters. Details may include available_clis. |
| `not_found` | No matching record. Details may include agents, record_removal (expired or removed), program_not_on_path (a start's program and, where PATH came from the login shell, what to change), `unreached` set to `not_installed` where a request that only wakes found no Facade Framework on a machine and installed nothing, and, for a name or number alone, the machines it could not search. |
| `session_not_found` | No matching saved session. Details may include sessions. |
| `ambiguous_reference` | Several objects match. Details may include candidates, agents, machines or sessions. |
| `ended` | The agent ended. Details may include agents. |
| `partial_input` | Some terminal input was written. Details give text_written and optional enter_written, or keys_sent. |
| `unavailable` | The operation or route is unavailable. Details can describe the execution state and affected targets, and `unreached` says why a machine that is not connected could not be reached: `no_saved_connection` or `saved_hop`. The optional `agents: AgentLabel[]` lists only agents already resolved and authorized. An authorized Terminal resume of a resolved agent number may carry `stop_pending: true` and that agent's label when its holder confirms an accepted stop for the same live run (SHELL-14). |
| `protocol_incompatible` | No usable API version. Details include supported_api_versions and may include offered_api_versions and agents. |
| `machine_id_conflict` | The same machine ID is in use at different paths. Details give machine_id and paths. |
| `machine_id_mismatch` | The authenticated machine ID differs from the expected one. Details give both IDs. |
| `ssh_interaction_required` | SSH needs an interactive repair. The local person receives the message and the repair command's name. An agent receives the fixed cause (SEC-13). |
| `capacity_exceeded` | The line or a connection budget was exceeded. |
| `internal` | The daemon encountered an internal error. |
| `refused` | The operation was refused. Details may include a settings entry and `agents: AgentLabel[]` for agents already resolved and authorized. Denials outside the caller's creation tree omit agent labels. |
| `configuration_invalid` | The settings are invalid. Details may name an entry. |
| `cancelled` | The send was cancelled before paste started. |
| `worktree_failed` | Worktree creation failed. Details may identify the surviving branch or path under kept. |
| `upgrading` | The daemon is handing over and did not begin the operation. |
| `unsupported` | The target or parameter lacks a required capability. Details may include agents. |

<!-- end generated: reasons -->

### Invariants

- A selected API version holds for the whole connection; the daemon and keeper APIs version independently.
- The same Rust registry produces the schema, `protocol.ts`, the generated tables here and each hello catalog.
- Input that fails validation changes nothing.
- An operation on another machine's agent runs at the holder, after the holder's permission check.
- A query or a temporary connect never installs or upgrades Facade Framework; an agent never runs on an older
  build that its start or resume meant to upgrade.
- A request ID answers its first outcome for one hour; terminal input has no replay.

### Change guide

- Wire types, operations, topics, methods and reasons live in `framework/crates/base/src/protocol/api_v1/` and the
  method and reason tables in `framework/crates/base/tests/support/codegen.rs`. After a change, run
  `FACADE_REGENERATE=1 cargo test -p facade-base --test protocol_files`. It rewrites `protocol.schema.json`,
  `protocol.ts` and its extension copy, the regions between `<!-- generated: NAME -->` and
  `<!-- end generated: NAME -->` in this file and in [daemon API types](daemon-api-types.md). The text outside
  those regions is written by hand and kept.
- Every fenced `jsonl` block here is checked by `cargo test -p facade-base --test guide_examples` against the
  schema: requests, responses, watches and the hello catalog. The info string names the lane:
  `daemon-local`, `daemon-machine` or `relay`.
- A breaking change follows DAPI-41 and the compatibility review in [engineering](../../islands/engineering.md).
- Run `cargo test -p facade-scenarios --test protocol --test 'machines_*' --test 'takeover*'` for behavior changes.

### Pitfalls

- The earlier guide said a reachable `agent.list` never wakes machines. That is true for a Terminal or an editor,
  but an MCP actor's list wakes them (DAPI-14, `Query::wakes`).
- Example values such as the hello catalog are checked against the registry, so an example must be updated with a
  new operation or topic.
- A temporary connect used to install or upgrade the other machine; since d6e02007d it only wakes it (DAPI-15,
  DAPI-37).
- A start onto an older machine that was already connected ran on the old build (fixed in 46bf81a6b), and a failed
  or raced upgrade still ran there (fixed in 0edc59821); DAPI-44 now fails the start instead.
- A daemon with no agents could exit while a machine session was open, before a reply over a one-way connection came
  back (fixed in 0c954b4e7, DAPI-4).

### Inconsistencies and open questions

- DAPI-26 has no direct test of the 300 and 30 second caps. Options: a scenario with a fake clock, or a unit test of
  `terminal_send_window`.
- DAPI-41 is a policy, not code: nothing checks the three-month window. Options: record each replaced version and
  its release date beside `SUPPORTED_API_VERSIONS`, or leave it to release review.
