# Use the daemon API

The daemon API uses JSON-RPC 2.0 over a local socket or a Windows named pipe, one JSON object per line.
The VS Code and JetBrains plugins use it. You can write a client in any language to list and start agents,
open terminals and send messages.

For all methods and fields, see [API reference](spec/interfaces/daemon-api.md) and [data types](spec/interfaces/daemon-api-types.md).

## 1. Connect to the local daemon

Use the installation's absolute `FACADE_HOME`, usually `.facade` in the user's home directory. Hash that exact
UTF-8 path with SHA-256, preserving slashes and symlinks. Use the first ten lowercase hex digits as `<key>`.

- On Unix, connect to `/tmp/facade-framework-<uid>/daemon-<key>.sock` using the current user's numeric UID.
  First use `lstat` to check the directory, then the socket. Both must belong to this user. Reject symlinks.
- On Windows, open the named pipe `\\.\pipe\facade-framework-daemon-<key>`.

If the endpoint is missing or refuses the connection, run `facade daemon --detach` once with the same
`FACADE_HOME` and retry until a deadline. Report ownership and permission failures immediately. If no trusted
`facade` executable is available, [install Facade Framework](../../README.md#facade-framework).

## 2. Negotiate the API version

Send `hello` first. Use UTF-8 and end each line with LF. Buffer partial lines and process complete lines in order.

```jsonl
{"jsonrpc":"2.0","id":1,"method":"hello","params":{"kind":"ide","api_versions":[1],"build":"1.0.0+demo"}}
```

Check `result.api_version` against your offer. Use only operations in `result.ops` and topics in
`result.topics`. On `protocol_incompatible`, check `error.data.details.supported_api_versions`.
Give each pending request a unique numeric `id`. Match replies by that ID and handle either `result` or
`error` (`message` and `data.reason`). Notifications have no ID.

## 3. List agents and start one

Replace `/work/app` with an existing absolute project path. `agent.list` with local scope gives a one-time
list without contacting other machines. Watch `agents` and `machines` for updates.

```jsonl
{"jsonrpc":"2.0","id":2,"method":"call","params":{"op":"cli.list","args":{"folder":"/work/app"}}}
{"jsonrpc":"2.0","id":3,"method":"call","params":{"op":"agent.list","args":{"scope":{"kind":"local"}}}}
{"jsonrpc":"2.0","id":4,"method":"watch","params":{"topic":"agents","args":{}}}
{"jsonrpc":"2.0","id":5,"method":"watch","params":{"topic":"machines","args":{}}}
```

Register `result.watch` and load `result.snapshot` before processing the next line. For each `changed`
notification, route `params.change` to the watch named by `params.watch`.

| Topic | Initial state | When `change.kind` is `updated` |
| --- | --- | --- |
| `agents` | `snapshot.agents` plus remote sync states in `snapshot.machines` | Add or replace `change.agent` by `reference`. |
| `machines` | An array of machines, including the local one | Add or replace `change.machine` by `machine_id`. |

On `removed`, delete by `machine_id` and, for agents, `agent_id`. The remote sync list can be empty even
when the local machine is online. For each initial sync state or `machine_state` update (`change.machine`),
replace that machine's agent records if `state` is `synced` and `agents` is present. Treat unsynced records as stale.

Choose a `cli` with `available: true` in `result.clis`. Replace `demo` with that `cli` and each sample
`request_id` with a fresh UUID. Check the home's `yolo` setting before starting a real CLI. It defaults
to `true`, which disables tool approvals and sandboxing where supported.

```jsonl
{"jsonrpc":"2.0","id":6,"method":"call","params":{"op":"agent.start","args":{"cli":"demo","folder":"/work/app","size":{"cols":80,"rows":24},"request_id":"start-6"}}}
```

`start_queued` signals progress. The watch can report the agent before the start reply. Match the two
by `reference`. Substitute `result.agent.reference` for the sample ID pair below.

## 4. Open a terminal

```jsonl
{"jsonrpc":"2.0","id":7,"method":"watch","params":{"topic":"attach","args":{"target":{"machine_id":"11111111-1111-4111-8111-111111111111","agent_id":"a1"},"size":{"cols":80,"rows":24}}}}
```

1. Set the terminal parser to `snapshot.size` before processing the Base64-decoded `snapshot.redraw`.
2. For `output`, feed decoded `change.data` to the same parser. For `redraw`, apply `change.size` first.
   The decoded `data` replaces the screen. Keep parser state across chunks.
3. The sample `aGkN` encodes `hi` and Enter in Base64. A real CLI may open on an approval prompt.
   If forwarding user input, show the snapshot first and send only what the user types.
4. Use `result.watch` (here `3`) for `attach.resize` and `unwatch`. The agent keeps running after `unwatch`.

```jsonl
{"jsonrpc":"2.0","id":8,"method":"call","params":{"op":"agent.type","args":{"target":{"machine_id":"11111111-1111-4111-8111-111111111111","agent_id":"a1"},"input":{"kind":"raw","raw":"aGkN"}}}}
{"jsonrpc":"2.0","id":9,"method":"call","params":{"op":"attach.resize","args":{"watch":3,"size":{"cols":100,"rows":30}}}}
{"jsonrpc":"2.0","id":10,"method":"unwatch","params":{"watch":3}}
```

Stop sending input on `snapshot.exit` or an `exit` change. An `exit.code` of 0 means success.
Without a `code` or `signal` the status is unknown. On `removed`, discard the watch.

## 5. Send, rename, stop and resume

Run each action separately. Custom CLIs support neither messaging nor resume.
Delivery is confirmed only when `result.message.delivery.status` is `success`. An inbox
receipt alone confirms only storage.

```jsonl
{"jsonrpc":"2.0","id":11,"method":"call","params":{"op":"agent.send","args":{"to":{"machine_id":"11111111-1111-4111-8111-111111111111","agent_id":"a1"},"text":"Run the tests.","wait_for":"delivery","request_id":"send-11"}}}
{"jsonrpc":"2.0","id":12,"method":"call","params":{"op":"agent.rename","args":{"target":{"machine_id":"11111111-1111-4111-8111-111111111111","agent_id":"a1"},"name":"Scout"}}}
{"jsonrpc":"2.0","id":13,"method":"call","params":{"op":"agent.stop","args":{"selection":{"kind":"targets","targets":[{"machine_id":"11111111-1111-4111-8111-111111111111","agent_id":"a1"}]}}}}
```

`stop_accepted` signals progress. Check each final `result.items` entry. To resume, copy the selected
`result.items[].target` from `agent.resume_list` unchanged into `agent.resume`. Attach to `result.agent.reference`.

```jsonl
{"jsonrpc":"2.0","id":14,"method":"call","params":{"op":"agent.resume_list","args":{"scope":{"kind":"local"},"folder":"/work/app"}}}
{"jsonrpc":"2.0","id":15,"method":"call","params":{"op":"agent.resume","args":{"target":{"kind":"agent","reference":{"machine_id":"11111111-1111-4111-8111-111111111111","agent_id":"a1"}},"size":{"cols":80,"rows":24}}}}
```

## 6. Recover from a disconnect or upgrade

On `closing`, stop sending requests. Within 200 ms, send this acknowledgment, flush it and close the connection.

```jsonl
{"jsonrpc":"2.0","method":"closing","params":{}}
```

After a disconnect, retry with backoff, repeat `hello` and recreate all watches. Discard old watch IDs.
Show the new snapshot before forwarding user input. `watch_ended` affects only the named watch.

- Repeat reads. Never replay keystrokes. After a lost reply or `outcome_unknown`, check the current state
  before repeating a rename, stop or resume.
- Within one hour the daemon recognizes a repeated start or send by `request_id`, sender and, for a send,
  recipient. Shell and editors on the same machine share a sender. Retry the original action with the same
  `request_id`. Reusing a JSON-RPC `id` alone cannot prevent a duplicate.

## Current limits

- Connect locally. The daemon handles SSH to saved machines. Omitting `scope` from `agent.list` asks it to query peers.
- Facade shows VS Code as the creator of any agent started by a client using `kind: "ide"` (`creator_kind: "vs_code"`).
