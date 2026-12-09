# Daemon API types

## Guide

Every object, union and enum that the [daemon API](daemon-api.md) names, with its fields. A type row gives the
type's name and, for a union or an enum, its definition; the rows below an object give its fields. A field type
written as `A | B` is either; `T[]` is a list; `?` is never used, because the Required column says it. Links from
the operation and topic tables of the daemon API land on these rows. The same Rust definitions produce
[`protocol.schema.json`](../../../../framework/protocol/protocol.schema.json) and
[`protocol.ts`](../../../../framework/protocol/protocol.ts).

## Reference

The table is generated from `framework/crates/base/src/protocol/api_v1/` by
`framework/crates/base/tests/protocol_files.rs`; change the Rust types and regenerate, as the daemon API's change
guide says.

<!-- generated: types -->

| Type | Field | Definition | Required | Description |
|---|---|---|---|---|
| <a id="advertiseparams"></a>`AdvertiseParams` | | object | |  |
| | `machines` | `MachineInfo[]` | yes |  |
| <a id="agentcreator"></a>`AgentCreator` | | `{ readonly kind: 'agent'; readonly address: string } \| { readonly kind: 'command_line' } \| { readonly kind: 'vs_code' }` | | The source of an agent's start, as displayed to the caller. |
| <a id="agentinfo"></a>`AgentInfo` | | object | |  |
| | `reference` | `AgentRef` | yes |  |
| | `address` | `string` | yes |  |
| | `type` | `AgentKind` | yes |  |
| | `label` | `string` | no |  |
| | `unreachable` | `boolean` | no |  |
| | `name` | `string` | yes |  |
| | `cli` | `string` | yes |  |
| | `args` | `string[]` | yes |  |
| | `model` | `string` | no |  |
| | `effort` | `string` | no |  |
| | `title` | `string` | no |  |
| | `cwd` | `string` | yes |  |
| | `pid` | `number` | no |  |
| | `process` | `ProcessState` | yes |  |
| | `size` | `Size` | no |  |
| | `created_at` | `string` | yes |  |
| | `started_at` | `string` | yes |  |
| | `creator_kind` | `CreatorKind` | no |  |
| | `creator` | `AgentRef` | no |  |
| | `root` | `AgentRef` | yes |  |
| | `yolo` | `boolean` | yes |  |
| | `exit` | `ProcessExit` | no |  |
| | `session` | `string` | no |  |
| | `state` | `AgentState` | yes |  |
| | `state_detail` | `StateDetail` | no |  |
| | `said` | `Said` | no |  |
| | `tools_state` | `ToolsState` | yes |  |
| | `tools_reason` | `ToolsReason` | no |  |
| | `session_name` | `string` | no | The native session name its record holds (DAPI-17). Absent before Facade read one. |
| <a id="agentkind"></a>`AgentKind` | | `'managed' \| 'guest'` | |  |
| <a id="agentlabel"></a>`AgentLabel` | | object | |  |
| | `reference` | `AgentRef` | yes |  |
| | `address` | `string` | yes |  |
| | `type` | `AgentKind` | yes |  |
| | `name` | `string` | yes |  |
| | `cli` | `string` | yes |  |
| | `state` | `AgentState` | yes |  |
| | `resumable` | `boolean` | yes |  |
| <a id="agentlistargs"></a>`AgentListArgs` | | object | |  |
| | `scope` | `Scope` | no |  |
| <a id="agentlistentry"></a>`AgentListEntry` | | object | |  |
| | `reference` | `AgentRef` | yes |  |
| | `address` | `string` | yes |  |
| | `name` | `string` | yes |  |
| | `type` | `AgentKind` | yes |  |
| | `state` | `AgentState` | yes |  |
| | `cli` | `string` | yes |  |
| | `folder` | `string` | yes |  |
| | `started_at` | `string` | yes |  |
| | `title` | `string` | no |  |
| | `session_name` | `string` | no |  |
| <a id="agentlistresult"></a>`AgentListResult` | | object | |  |
| | `agents` | `AgentListEntry[]` | yes |  |
| | `machines` | `MachineQuery[]` | yes |  |
| <a id="agentlookupcandidate"></a>`AgentLookupCandidate` | | object | |  |
| | `agent` | `AgentInfo` | yes |  |
| | `has_rule` | `boolean` | yes |  |
| | `session_name` | `string` | no |  |
| | `stop_pending` | `boolean` | no | DAPI-11, DAPI-13: The holder has accepted a stop of this run. |
| <a id="agentmachinestate"></a>`AgentMachineState` | | object | |  |
| | `machine_id` | `string` | yes |  |
| | `state` | `AgentSyncState` | yes |  |
| | `agents` | `AgentInfo[]` | no |  |
| <a id="agentref"></a>`AgentRef` | | object | |  |
| | `machine_id` | `string` | yes |  |
| | `agent_id` | `string` | yes |  |
| <a id="agentremoval"></a>`AgentRemoval` | | `'expired' \| 'removed'` | | The recorded cause of an agent record's removal. |
| <a id="agentstate"></a>`AgentState` | | `'starting' \| 'working' \| 'waiting_for_you' \| 'just_done' \| 'idle' \| 'error' \| 'ended' \| 'unknown' \| 'online'` | | The agent's current state. |
| <a id="agentstopper"></a>`AgentStopper` | | `{ readonly kind: 'agent'; readonly address: string } \| { readonly kind: 'command_line' } \| { readonly kind: 'vs_code' }` | | Who asked for an agent's stop, as displayed to the caller. |
| <a id="agentsyncstate"></a>`AgentSyncState` | | `'synced' \| 'pending' \| 'unreachable'` | |  |
| <a id="agenttarget"></a>`AgentTarget` | | `string \| { readonly machine_id: string; readonly agent_id: string }` | |  |
| <a id="agenttargetargs"></a>`AgentTargetArgs` | | object | |  |
| | `target` | `AgentTarget` | yes |  |
| <a id="agenttypeargs"></a>`AgentTypeArgs` | | object | |  |
| | `target` | `AgentTarget` | yes |  |
| | `input` | `TerminalInput` | yes |  |
| <a id="agentschange"></a>`AgentsChange` | | `{ readonly kind: 'updated'; readonly agent: AgentInfo } \| { readonly kind: 'removed'; readonly machine_id: string; readonly agent_id: string; readonly cause: AgentRemoval } \| { readonly kind: 'machine_state'; readonly machine: AgentMachineState }` | |  |
| <a id="agentssnapshot"></a>`AgentsSnapshot` | | object | |  |
| | `agents` | `AgentInfo[]` | yes |  |
| | `machines` | `AgentMachineState[]` | yes |  |
| <a id="apiversions"></a>`ApiVersions` | | `number[]` | |  |
| <a id="attachargs"></a>`AttachArgs` | | object | |  |
| | `target` | `AgentTarget` | yes |  |
| | `size` | `{ readonly cols: number; readonly rows: number }` | no |  |
| | `viewer` | `string` | no |  |
| | `keep_scrollback` | `boolean` | no |  |
| | `include_scrollback` | `boolean` | no |  |
| | `allow_ended` | `boolean` | no |  |
| | `report_activity` | `boolean` | no |  |
| <a id="attachbinding"></a>`AttachBinding` | | object | |  |
| | `viewer` | `number` | yes |  |
| | `boot_id` | `string` | yes |  |
| <a id="attachresizeargs"></a>`AttachResizeArgs` | | object | |  |
| | `watch` | `number` | yes |  |
| | `size` | `{ readonly cols: number; readonly rows: number }` | yes |  |
| | `colors` | `TerminalColors` | no |  |
| <a id="attachmentinfo"></a>`AttachmentInfo` | | object | |  |
| | `kind` | `AttachmentKind` | yes |  |
| | `machine_id` | `string` | yes |  |
| <a id="attachmentkind"></a>`AttachmentKind` | | `'shell' \| 'vs_code'` | |  |
| <a id="batchstopaccepted"></a>`BatchStopAccepted` | | object | | DAPI-21: The complete admission result, including exits already confirmed by older peers. |
| | `items` | `StopAcceptedItem[]` | yes |  |
| | `machines` | `MachineQuery[]` | no |  |
| <a id="batchstopresult"></a>`BatchStopResult` | | object | |  |
| | `items` | `StopItem[]` | yes |  |
| | `machines` | `MachineQuery[]` | no |  |
| <a id="callparams"></a>`CallParams` | | `{ readonly op: 'agent.list'; readonly args: AgentListArgs } \| { readonly op: 'agent.start'; readonly args: StartArgs } \| { readonly op: 'agent.stop'; readonly args: StopArgs } \| { readonly op: 'agent.resume_list'; readonly args: ResumeListArgs } \| { readonly op: 'agent.resume'; readonly args: ResumeArgs } \| { readonly op: 'agent.inspect'; readonly args: AgentTargetArgs } \| { readonly op: 'agent.screen'; readonly args: ScreenArgs } \| { readonly op: 'agent.type'; readonly args: AgentTypeArgs } \| { readonly op: 'agent.send'; readonly args: SendArgs } \| { readonly op: 'agent.remove'; readonly args: AgentTargetArgs } \| { readonly op: 'agent.rename'; readonly args: RenameArgs } \| { readonly op: 'attach.resize'; readonly args: AttachResizeArgs } \| { readonly op: 'cli.list'; readonly args: CliListArgs } \| { readonly op: 'location.list'; readonly args: LocationListArgs } \| { readonly op: 'machine.list'; readonly args: NoArgs } \| { readonly op: 'machine.connect'; readonly args: MachineConnectArgs } \| { readonly op: 'machine.remove'; readonly args: MachineRemoveArgs } \| { readonly op: 'machine.rename'; readonly args: MachineRenameArgs } \| { readonly op: 'daemon.status'; readonly args: StatusArgs } \| { readonly op: 'daemon.log'; readonly args: LogArgs } \| { readonly op: 'daemon.upgrade'; readonly args: DaemonUpgradeArgs } \| { readonly op: 'internal.agent_records'; readonly args: InternalAgentRecordsArgs } \| { readonly op: 'internal.resume_records'; readonly args: NoArgs } \| { readonly op: 'internal.ensure_route'; readonly args: InternalEnsureRouteArgs } \| { readonly op: 'internal.attach_resize'; readonly args: InternalAttachResizeArgs } \| { readonly op: 'internal.deliver_start_result'; readonly args: InternalDeliverStartResultArgs } \| { readonly op: 'internal.deliver_wait_notice'; readonly args: InternalDeliverWaitNoticeArgs } \| { readonly op: 'internal.deliver_notice'; readonly args: InternalDeliverNoticeArgs } \| { readonly op: 'internal.command_reply'; readonly args: CommandReplyArgs }` | |  |
| <a id="caller"></a>`Caller` | | `{ readonly kind: 'terminal'; readonly machine_id: string } \| { readonly kind: 'ide'; readonly machine_id: string } \| { readonly kind: 'agent'; readonly agent: { readonly machine_id: string; readonly agent_id: string }; readonly root: { readonly machine_id: string; readonly agent_id: string }; readonly yolo: boolean }` | |  |
| <a id="cancelparams"></a>`CancelParams` | | object | |  |
| | `id` | `number` | yes |  |
| <a id="changedparams"></a>`ChangedParams` | | object | |  |
| | `watch` | `number` | yes |  |
| | `change` | `AgentsChange \| MachinesChange \| ScreenChange` | yes |  |
| <a id="cliinfo"></a>`CliInfo` | | object | | A CLI a start can run: an entry of Facade Framework's settings file (SET-6, SET-8, SET-17). |
| | `cli` | `string` | yes | The name a start gives: a built-in's, such as `claude`, or the name of a CLI the settings file adds. |
| | `display_name` | `string` | yes | The name people know it by: a built-in's, such as `Claude Code`, or an added CLI's own. |
| | `available` | `boolean` | yes | Whether it can be started: its entry is right and its program is found. |
| | `problem` | `string` | no | Why it cannot be started: what is wrong with its entry, or that its program cannot run where it would start, each said by its setting. Omitted where it can. |
| | `not_installed` | `boolean` | no | A built-in CLI whose entry has no problem and names no program of its own, and whose program is not found where the start would run: not installed. Only with `available` false. A client may leave it out of its list instead of showing it as one that cannot start. Omitted otherwise. |
| | `overrides` | `Overrides` | yes | Whether a start can choose its model and its effort (SET-12). |
| <a id="clilistargs"></a>`CliListArgs` | | object | |  |
| | `scope` | `SingleMachineScope` | no |  |
| | `folder` | `string` | no |  |
| | `env` | `{ readonly [key: string]: string }` | no |  |
| <a id="clilistresult"></a>`CliListResult` | | object | |  |
| | `clis` | `CliInfo[]` | yes |  |
| | `settings_problem` | `string` | no |  |
| <a id="clientkind"></a>`ClientKind` | | `'terminal' \| 'ide' \| 'mcp' \| 'machine'` | |  |
| <a id="closingparams"></a>`ClosingParams` | | object | |  |
| | `build` | `string` | yes |  |
| <a id="commandreply"></a>`CommandReply` | | object | |  |
| | `reference` | `MessageRef` | yes |  |
| | `text` | `string` | yes |  |
| <a id="commandreplyargs"></a>`CommandReplyArgs` | | object | |  |
| | `request_id` | `string` | yes |  |
| | `original` | `{ readonly machine_id: string; readonly message_id: string }` | yes |  |
| | `reply` | `CommandReplyInput` | yes |  |
| <a id="commandreplyinput"></a>`CommandReplyInput` | | object | |  |
| | `reference` | `{ readonly machine_id: string; readonly message_id: string }` | yes |  |
| | `text` | `string` | yes |  |
| <a id="connectfailedparams"></a>`ConnectFailedParams` | | object | |  |
| | `error` | `ErrorBody` | yes |  |
| <a id="connectedmachine"></a>`ConnectedMachine` | | object | |  |
| | `machine_id` | `string` | yes |  |
| | `boot_id` | `string` | yes |  |
| | `name` | `string` | yes |  |
| | `build` | `string` | yes |  |
| | `ssh_cleans_processes` | `boolean` | no |  |
| <a id="connectedparams"></a>`ConnectedParams` | | object | |  |
| | `machine` | `ConnectedMachine` | yes |  |
| | `first_connection` | `boolean` | yes |  |
| <a id="connectionkind"></a>`ConnectionKind` | | `'saved' \| 'temporary'` | |  |
| <a id="connectionstate"></a>`ConnectionState` | | `'connected' \| 'disconnected' \| 'ssh_interaction_required'` | |  |
| <a id="creatorkind"></a>`CreatorKind` | | `'agent' \| 'command_line' \| 'vs_code'` | |  |
| <a id="daemonhelloparams"></a>`DaemonHelloParams` | | `HelloParams` | |  |
| <a id="daemonhelloresult"></a>`DaemonHelloResult` | | `HelloResult` | |  |
| <a id="daemonupgradeargs"></a>`DaemonUpgradeArgs` | | object | |  |
| | `program` | `string` | yes |  |
| | `build` | `string` | yes |  |
| | `daemon_api_versions` | `ApiVersions` | yes |  |
| | `keeper_api_versions` | `ApiVersions` | yes |  |
| <a id="daemonupgraderesult"></a>`DaemonUpgradeResult` | | object | |  |
| | `from` | `string` | yes |  |
| | `agent_count` | `number` | yes |  |
| <a id="deliveredvia"></a>`DeliveredVia` | | `'terminal' \| 'read' \| 'notified' \| 'returned_to_request'` | | How a message was delivered. |
| <a id="delivery"></a>`Delivery` | | object | | What became of a message. |
| | `status` | `DeliveryStatus` | yes | `pending` while the message is being delivered, then `success` or `failure`. |
| | `reason` | `DeliveryFailure` | no | Why it was not delivered. Omitted unless it failed. |
| | `seen` | `DeliverySeen` | no | What Facade Framework saw of the recipient's input: why it could not recognize the input, or what the input showed after Enter. Omitted when there is nothing to add. |
| | `text_written` | `TextWritten` | yes | How much of the message reached the recipient's terminal. |
| | `enter_written` | `boolean` | no | Whether the message's submission key (Enter or Tab) reached the recipient's terminal. Omitted when the write outcome is unknown, for example when the key was still queued at the deadline or a restart interrupted delivery. |
| | `deadline` | `string` | no | When a pending delivery fails if the message is not delivered by then. Omitted once it is settled. |
| | `delivered_via` | `DeliveredVia` | no | How the message was delivered. Omitted unless it was. |
| | `delivered_at` | `string` | no | When the message was delivered. Omitted unless it was. |
| <a id="deliveryfailure"></a>`DeliveryFailure` | | `'ended' \| 'input_draft' \| 'input_interaction' \| 'input_unknown' \| 'timeout' \| 'submission_unconfirmed' \| 'interaction_after_write' \| 'unsupported'` | | Why a message was not delivered. |
| <a id="deliveryseen"></a>`DeliverySeen` | | `'cli_starting' \| 'redrawing' \| 'no_cursor' \| 'hint_or_draft' \| 'unknown_layout' \| 'line_break' \| 'draft_kept'` | | What Facade Framework saw of a recipient's input when a delivery failed or waits. |
| <a id="deliverystatus"></a>`DeliveryStatus` | | `'pending' \| 'success' \| 'failure'` | | The state of a message's delivery. |
| <a id="emptyresult"></a>`EmptyResult` | | `Record<string, never>` | | An empty success result: `{}`. |
| <a id="endreason"></a>`EndReason` | | `'terminal_closed'` | | Why an exit has no code or signal. |
| <a id="errorbody"></a>`ErrorBody` | | object | |  |
| | `code` | `number` | yes |  |
| | `message` | `string` | yes |  |
| | `data` | `ErrorData` | yes |  |
| <a id="errordata"></a>`ErrorData` | | object | |  |
| | `reason` | `string` | yes |  |
| | `details` | `{ readonly [key: string]: unknown }` | no |  |
| <a id="folderscope"></a>`FolderScope` | | `'cwd' \| 'all'` | |  |
| <a id="forwardparams"></a>`ForwardParams` | | `{ readonly route: string[]; readonly caller: Caller; readonly time_left_ms?: number; readonly from_name?: string; readonly start_result?: { readonly machine_id: string; readonly message_id: string } } & ({ readonly method: 'call'; readonly params: CallParams } \| { readonly method: 'watch'; readonly params: WatchParams })` | |  |
| <a id="forwardwatchresult"></a>`ForwardWatchResult` | | object | |  |
| | `watch` | `number` | yes |  |
| | `snapshot` | `AgentsSnapshot \| MachineInfo[] \| ScreenSnapshot` | yes |  |
| | `view` | `AttachBinding` | no |  |
| <a id="helloparams"></a>`HelloParams` | | object | |  |
| | `api_versions` | `ApiVersions` | yes |  |
| | `build` | `string` | yes |  |
| | `kind` | `ClientKind` | yes |  |
| | `machine` | `MachineHelloParams` | no |  |
| | `foreground` | `boolean` | no |  |
| <a id="helloresult"></a>`HelloResult` | | object | |  |
| | `api_version` | `number` | yes |  |
| | `build` | `string` | yes |  |
| | `machine_id` | `string` | yes |  |
| | `pid` | `number` | yes |  |
| | `agent_count` | `number` | yes |  |
| | `ops` | `string[]` | yes |  |
| | `topics` | `string[]` | yes |  |
| | `keeper` | `KeeperInfo` | no |  |
| | `machine` | `MachineHelloResult` | no |  |
| | `project_restore_warnings` | `string[]` | no |  |
| <a id="hiddenrows"></a>`HiddenRows` | | object | | Rows of a draft scrolled out of the CLI's input, as the CLI marks them. |
| | `above` | `number` | yes | Rows hidden above the visible input, or 1 where the CLI marks hidden rows without counting them. |
| | `below` | `number` | yes | Rows hidden below the visible input, or 1 where the CLI marks hidden rows without counting them. |
| <a id="howended"></a>`HowEnded` | | `'normal' \| 'stopped' \| 'crashed'` | | How an agent's process ended. |
| <a id="inputinfo"></a>`InputInfo` | | object | | An agent's message input as its screen shows it now. |
| | `state` | `InputState` | yes |  |
| | `evidence` | `string` | yes | What on the screen the state rests on, such as `the input frame at row 22 is empty`. Never the draft's text. |
| | `mechanism` | `InputMechanism` | no | The layout the agent's CLI rule reads. Omitted without a rule. |
| | `hidden` | `HiddenRows` | no | Draft rows scrolled out of the input. Omitted unless the CLI marks such rows. |
| <a id="inputmechanism"></a>`InputMechanism` | | `'frame' \| 'prompt' \| 'editor' \| 'box' \| 'prompt_row'` | | The layout a CLI's rule reads its input from. |
| <a id="inputstate"></a>`InputState` | | `'usable' \| 'draft' \| 'interaction' \| 'unknown'` | | How an agent's message input reads on its screen. A reading never means input may be typed. |
| <a id="inputstep"></a>`InputStep` | | `{ readonly kind: 'text'; readonly text: string } \| { readonly kind: 'key'; readonly key: string }` | |  |
| <a id="inspectresult"></a>`InspectResult` | | object | |  |
| | `agent` | `AgentInfo` | yes |  |
| | `input` | `InputInfo` | yes |  |
| | `session_tracking` | `boolean` | yes |  |
| | `viewers` | `string[]` | yes |  |
| | `rule` | `string` | no |  |
| | `started_by` | `AgentCreator` | no |  |
| | `stopped_by` | `AgentStopper` | no | Who asked for the stop that ended the agent, as `started_by` shows its start. Omitted unless `agent.state_detail.stopped_by` names it (LIFE-15). |
| | `attachments` | `AttachmentInfo[]` | no |  |
| | `launch_command` | `string` | no |  |
| | `launch_notes` | `string[]` | no | Facade's launch changes and configuration notices for this run, one item per line. |
| | `session_name` | `string` | no |  |
| <a id="internalagentrecordsargs"></a>`InternalAgentRecordsArgs` | | object | |  |
| | `active` | `boolean` | yes |  |
| <a id="internalattachresizeargs"></a>`InternalAttachResizeArgs` | | object | |  |
| | `viewer` | `number` | yes |  |
| | `boot_id` | `string` | yes |  |
| | `size` | `{ readonly cols: number; readonly rows: number }` | yes |  |
| | `colors` | `TerminalColors` | no |  |
| <a id="internaldelivernoticeargs"></a>`InternalDeliverNoticeArgs` | | object | |  |
| | `recipient` | `{ readonly machine_id: string; readonly agent_id: string }` | yes |  |
| | `notice` | `Notice` | yes |  |
| <a id="internaldeliverstartresultargs"></a>`InternalDeliverStartResultArgs` | | object | |  |
| | `recipient` | `{ readonly machine_id: string; readonly agent_id: string }` | yes |  |
| | `message` | `{ readonly message_id: string; readonly message_ref?: { readonly machine_id: string; readonly message_id: string }; readonly from: string; readonly from_machine_id?: string; readonly from_name?: string; readonly to: string; readonly text: string; readonly reply_to?: string; readonly reply_to_machine_id?: string; readonly call_id?: string; readonly result?: { readonly agent: { readonly reference: { readonly machine_id: string; readonly agent_id: string }; readonly address: string; readonly type: AgentKind; readonly label?: string; readonly unreachable?: boolean; readonly name: string; readonly cli: string; readonly args: string[]; readonly model?: string; readonly effort?: string; readonly title?: string; readonly cwd: string; readonly pid?: number; readonly process: ProcessState; readonly size?: { readonly cols: number; readonly rows: number }; readonly created_at: string; readonly started_at: string; readonly creator_kind?: CreatorKind; readonly creator?: { readonly machine_id: string; readonly agent_id: string }; readonly root: { readonly machine_id: string; readonly agent_id: string }; readonly yolo: boolean; readonly exit?: ProcessExit; readonly session?: string; readonly state: AgentState; readonly state_detail?: StateDetail; readonly said?: Said; readonly tools_state: ToolsState; readonly tools_reason?: ToolsReason; readonly session_name?: string }; readonly prompt: PromptOutcome }; readonly at: string; readonly delivery: Delivery }` | yes |  |
| <a id="internaldeliverwaitnoticeargs"></a>`InternalDeliverWaitNoticeArgs` | | object | |  |
| | `recipient` | `{ readonly machine_id: string; readonly agent_id: string }` | yes |  |
| | `waiting` | `{ readonly machine_id: string; readonly agent_id: string }` | yes |  |
| | `name` | `string` | yes |  |
| | `kind` | `WaitKind` | yes |  |
| <a id="internalensurerouteargs"></a>`InternalEnsureRouteArgs` | | object | |  |
| | `wake` | `boolean` | yes |  |
| <a id="jsonrpc"></a>`JsonRpc` | | `'2.0'` | |  |
| <a id="keeperinfo"></a>`KeeperInfo` | | object | |  |
| | `pid` | `number` | yes |  |
| | `build` | `string` | yes |  |
| <a id="locationinfo"></a>`LocationInfo` | | object | |  |
| | `location_id` | `string` | yes | `loc-` followed by 16 hexadecimal digits of the SHA-256 of the location's path: the same in every window that lists it. |
| | `label` | `string` | yes | The checkout's branch, or else the folder's name. |
| | `path` | `string` | yes | The absolute path, with symbolic links resolved. |
| | `kind` | `LocationKind` | yes | What the location is: a folder, a repository's main checkout, or a linked worktree. |
| | `source_folder` | `string` | no | The requested workspace folder that produced this local result. |
| <a id="locationkind"></a>`LocationKind` | | `'folder' \| 'main' \| 'worktree'` | | What a location is. |
| <a id="locationlistargs"></a>`LocationListArgs` | | object | |  |
| | `scope` | `SingleMachineScope` | no |  |
| | `folders` | `string[]` | no |  |
| <a id="locationlistresult"></a>`LocationListResult` | | object | |  |
| | `locations` | `LocationInfo[]` | yes |  |
| <a id="logargs"></a>`LogArgs` | | object | |  |
| | `lines` | `number` | no |  |
| <a id="logresult"></a>`LogResult` | | object | |  |
| | `lines` | `string[]` | yes |  |
| <a id="machineconnectargs"></a>`MachineConnectArgs` | | object | |  |
| | `transport` | `MachineTransportInput` | yes |  |
| | `kind` | `ConnectionKind` | yes |  |
| | `expected_machine_id` | `string` | no |  |
| <a id="machineconnectresult"></a>`MachineConnectResult` | | object | |  |
| | `transport` | `MachineTransport` | yes |  |
| | `expected_machine_id` | `string` | no |  |
| <a id="machineconnection"></a>`MachineConnection` | | object | |  |
| | `machine_id` | `string` | yes |  |
| | `initiator_machine_id` | `string` | yes |  |
| | `kind` | `ConnectionKind` | yes |  |
| | `state` | `ConnectionState` | yes |  |
| | `transport` | `SshTransport` | no |  |
| | `ssh_interaction` | `SshInteraction` | no |  |
| <a id="machinehelloparams"></a>`MachineHelloParams` | | object | |  |
| | `machine_id` | `string` | yes |  |
| | `boot_id` | `string` | yes |  |
| | `name` | `string` | yes |  |
| | `ssh_cleans_processes` | `boolean` | no |  |
| <a id="machinehelloresult"></a>`MachineHelloResult` | | object | |  |
| | `boot_id` | `string` | yes |  |
| | `name` | `string` | yes |  |
| | `ssh_cleans_processes` | `boolean` | no |  |
| <a id="machineinfo"></a>`MachineInfo` | | object | |  |
| | `machine_id` | `string` | yes |  |
| | `short_id` | `string` | yes |  |
| | `name` | `string` | yes |  |
| | `selector` | `string` | yes |  |
| | `state` | `MachineState` | yes |  |
| | `boot_id` | `string` | no |  |
| | `build` | `string` | no |  |
| | `last_seen` | `string` | no |  |
| | `ssh_error` | `string` | no |  |
| | `route` | `string[]` | no |  |
| | `connections` | `MachineConnection[]` | yes |  |
| <a id="machinelistresult"></a>`MachineListResult` | | object | |  |
| | `machines` | `MachineInfo[]` | yes |  |
| <a id="machinequery"></a>`MachineQuery` | | object | |  |
| | `machine_id` | `string` | yes |  |
| | `short_id` | `string` | yes |  |
| | `name` | `string` | yes |  |
| | `selector` | `string` | yes |  |
| | `state` | `MachineState` | yes |  |
| | `status` | `QueryStatus` | yes |  |
| | `build` | `string` | no |  |
| | `last_seen` | `string` | no |  |
| | `ssh_error` | `string` | no |  |
| | `error` | `string` | no |  |
| <a id="machineremoveargs"></a>`MachineRemoveArgs` | | object | |  |
| | `machine` | `string` | yes |  |
| | `expected_machine_id` | `string` | no |  |
| | `keep_authorization` | `boolean` | no | Leaves this account's SSH authorization of the machine as it is, for a caller that handles it itself (SEC-36). |
| | `scope` | `RemovalScope` | no | Takes the other machine's side too, over the saved connection. Without it, no SSH is used. |
| <a id="machineremoveresult"></a>`MachineRemoveResult` | | object | |  |
| | `machine_id` | `string` | yes |  |
| | `reachable` | `boolean` | yes |  |
| | `transport` | `SshTransport` | no |  |
| | `name` | `string` | no |  |
| | `via` | `string` | no |  |
| | `there` | `RemovalThere` | no | With a scope, the other machine's side, where a connection to it was saved. |
| | `authorization` | `RemovalStep` | no | With the `bidirectional` scope, its SSH key in this account's authorized_keys. |
| <a id="machinerenameargs"></a>`MachineRenameArgs` | | object | |  |
| | `machine` | `string` | yes |  |
| | `name` | `string` | yes |  |
| <a id="machinerenameresult"></a>`MachineRenameResult` | | object | |  |
| | `machine_id` | `string` | yes |  |
| | `name` | `string` | yes |  |
| | `previous_name` | `string` | no |  |
| <a id="machinesleepingparams"></a>`MachineSleepingParams` | | `Record<string, never>` | |  |
| <a id="machinestate"></a>`MachineState` | | `'online' \| 'connecting' \| 'disconnected' \| 'sleeping' \| 'unreachable' \| 'ssh_interaction_required'` | |  |
| <a id="machinetransport"></a>`MachineTransport` | | `{ readonly kind: 'bridge' } \| SshTransport` | |  |
| <a id="machinetransportinput"></a>`MachineTransportInput` | | `{ readonly kind: 'ssh'; readonly ssh_destination: string; readonly ssh_args?: string[]; readonly remote_home?: string } \| { readonly kind: 'bridge' }` | |  |
| <a id="machineschange"></a>`MachinesChange` | | `{ readonly kind: 'updated'; readonly machine: MachineInfo } \| { readonly kind: 'removed'; readonly machine_id: string }` | |  |
| <a id="message"></a>`Message` | | object | |  |
| | `message_id` | `string` | yes |  |
| | `message_ref` | `MessageRef` | no |  |
| | `from` | `string` | yes |  |
| | `from_machine_id` | `string` | no |  |
| | `from_name` | `string` | no |  |
| | `to` | `string` | yes |  |
| | `text` | `string` | yes |  |
| | `reply_to` | `string` | no |  |
| | `reply_to_machine_id` | `string` | no |  |
| | `call_id` | `string` | no |  |
| | `result` | `StartOutcome` | no |  |
| | `at` | `string` | yes |  |
| | `delivery` | `Delivery` | yes |  |
| <a id="messageref"></a>`MessageRef` | | object | |  |
| | `machine_id` | `string` | yes |  |
| | `message_id` | `string` | yes |  |
| <a id="noargs"></a>`NoArgs` | | `Record<string, never>` | |  |
| <a id="notice"></a>`Notice` | | `{ readonly kind: 'agent_error'; readonly agent: { readonly machine_id: string; readonly agent_id: string }; readonly name: string; readonly state_detail?: StateDetail; readonly tools_reason?: ToolsReason } \| { readonly kind: 'agent_ended'; readonly agent: { readonly machine_id: string; readonly agent_id: string }; readonly name: string; readonly exit: ProcessExit; readonly how?: HowEnded; readonly resumable: boolean } \| { readonly kind: 'send_failed'; readonly target: { readonly machine_id: string; readonly agent_id: string }; readonly message: { readonly machine_id: string; readonly message_id: string }; readonly delivery: Delivery; readonly withdrawn: boolean }` | |  |
| <a id="notification"></a>`Notification` | | object | |  |
| | `jsonrpc` | `JsonRpc` | yes |  |
| | `method` | `string` | yes |  |
| | `params` | `unknown` | yes |  |
| <a id="outsidedesktop"></a>`OutsideDesktop` | | `'signed_out' \| 'task_failed'` | | Why Facade Framework on the agent's machine runs on Windows in a login without a desktop, where some CLIs cannot find their programs or sign-ins (START-65). |
| <a id="overrides"></a>`Overrides` | | object | | Whether a start can choose a CLI's model and its effort. |
| | `model` | `boolean` | yes |  |
| | `effort` | `boolean` | yes |  |
| <a id="processexit"></a>`ProcessExit` | | object | | A recorded CLI exit. Without a code or signal, its status is unavailable; do not treat it as exit code zero. |
| | `code` | `number` | no | The exit code, if the CLI exited normally and its status is known. On Windows every exit has one: the process's 32-bit exit code carried as an `i32`, so that 0xC000013A is -1073741510. |
| | `signal` | `string` | no | The terminating signal name, such as `SIGKILL`. Signal numbers vary by system. Never on Windows. |
| | `reason` | `EndReason` | no | Why no code or signal is available, if known. If all three fields are absent, the exit status is unavailable. |
| | `at` | `string` | yes | The exit time in UTC ISO 8601 format with milliseconds. For an exit without a code or signal, the time Facade Framework noticed it. |
| <a id="processstate"></a>`ProcessState` | | `'running' \| 'ended' \| 'unknown'` | |  |
| <a id="promptoutcome"></a>`PromptOutcome` | | object | | A start prompt's message ID and what became of it. |
| | `message_id` | `string` | yes |  |
| | `delivery` | `Delivery` | yes |  |
| <a id="protocolmismatchdetails"></a>`ProtocolMismatchDetails` | | object | |  |
| | `offered_api_versions` | `ApiVersions` | no |  |
| | `supported_api_versions` | `ApiVersions` | yes |  |
| | `agents` | `AgentLabel[]` | no |  |
| <a id="querystatus"></a>`QueryStatus` | | `'answered' \| 'unavailable' \| 'timed_out' \| 'error'` | |  |
| <a id="removalscope"></a>`RemovalScope` | | `'plain' \| 'bidirectional'` | | What a `machine.remove` with a scope removes (SEC-36, SEC-37). |
| <a id="removalstatus"></a>`RemovalStatus` | | `'removed' \| 'failed' \| 'unknown' \| 'absent' \| 'requires_administrator'` | | What became of one thing a removal takes. |
| <a id="removalstep"></a>`RemovalStep` | | object | |  |
| | `status` | `RemovalStatus` | yes |  |
| | `reason` | `string` | no | Why it failed. |
| <a id="removalthere"></a>`RemovalThere` | | object | | The other machine's side of a removal. |
| | `status` | `RemovalThereStatus` | yes |  |
| | `reason` | `string` | no |  |
| | `key` | `RemovalStep` | no | This machine's SSH key there. |
| | `return_connection` | `RemovalStep` | no | The connection it saved back to this machine, with the `bidirectional` scope. |
| <a id="removaltherestatus"></a>`RemovalThereStatus` | | `'unknown' \| 'answered' \| 'refused' \| 'unconfirmed'` | | How the other machine took a removal asked over the saved connection. |
| <a id="removeresult"></a>`RemoveResult` | | object | |  |
| | `reference` | `AgentRef` | yes |  |
| | `address` | `string` | yes |  |
| <a id="renameargs"></a>`RenameArgs` | | object | |  |
| | `target` | `AgentTarget` | yes |  |
| | `name` | `string` | yes |  |
| <a id="renameresult"></a>`RenameResult` | | object | |  |
| | `agent` | `AgentInfo` | yes |  |
| | `previous_name` | `string` | no |  |
| <a id="replyto"></a>`ReplyTo` | | `string \| { readonly machine_id: string; readonly message_id: string }` | |  |
| <a id="request"></a>`Request` | | object | |  |
| | `jsonrpc` | `JsonRpc` | yes |  |
| | `id` | `number` | no |  |
| | `method` | `string` | yes |  |
| | `params` | `unknown` | yes |  |
| <a id="response"></a>`Response` | | `{ readonly jsonrpc: JsonRpc; readonly id: number; readonly result: unknown } \| { readonly jsonrpc: JsonRpc; readonly id: number \| null; readonly error: ErrorBody }` | |  |
| <a id="resumeargs"></a>`ResumeArgs` | | object | |  |
| | `target` | `ResumeTarget` | yes |  |
| | `size` | `{ readonly cols: number; readonly rows: number }` | yes |  |
| | `env` | `{ readonly [key: string]: string }` | no |  |
| <a id="resumecandidate"></a>`ResumeCandidate` | | object | |  |
| | `target` | `ResumeCandidateTarget` | yes |  |
| | `machine_id` | `string` | yes |  |
| | `cli` | `string` | yes |  |
| | `folder` | `string` | yes |  |
| | `session` | `string` | yes |  |
| | `agent` | `AgentRef` | no |  |
| | `name` | `string` | no |  |
| | `stopped` | `boolean` | no |  |
| | `title` | `string` | no |  |
| | `at` | `string` | no |  |
| | `session_name` | `string` | no |  |
| | `session_selector` | `string` | no |  |
| <a id="resumecandidatetarget"></a>`ResumeCandidateTarget` | | `{ readonly kind: 'agent'; readonly reference: AgentRef } \| { readonly kind: 'session'; readonly machine_id: string; readonly cli: string; readonly session: string; readonly folder: string }` | |  |
| <a id="resumelistargs"></a>`ResumeListArgs` | | object | |  |
| | `scope` | `Scope` | no |  |
| | `folder` | `string` | no |  |
| | `folder_scope` | `FolderScope` | no |  |
| <a id="resumelistresult"></a>`ResumeListResult` | | object | |  |
| | `items` | `ResumeCandidate[]` | yes |  |
| | `machines` | `MachineQuery[]` | yes |  |
| <a id="resumeresult"></a>`ResumeResult` | | object | |  |
| | `agent` | `AgentInfo` | yes |  |
| | `from_saved_session` | `boolean` | no |  |
| | `outside_desktop` | `OutsideDesktop` | no |  |
| <a id="resumetarget"></a>`ResumeTarget` | | `{ readonly kind: 'agent'; readonly reference: { readonly machine_id: string; readonly agent_id: string } } \| { readonly kind: 'session'; readonly machine_id: string; readonly cli: string; readonly session: string; readonly folder: string } \| { readonly kind: 'selector'; readonly selector: string; readonly scope?: SingleMachineScope; readonly folder?: string }` | |  |
| <a id="said"></a>`Said` | | object | | The latest submission through an agent's terminal, from a person, an `agent.type` call with `enter`, or a message Facade Framework delivered. |
| | `text` | `string` | yes | The text on one line, at most 1,024 characters. |
| | `from` | `string` | yes | Who said it: an agent ID, or `human` for the person. |
| | `from_name` | `string` | no | The agent's name when it said it. Omitted for the person. |
| | `at` | `string` | yes | When, in UTC ISO 8601 format with milliseconds. |
| <a id="scope"></a>`Scope` | | `{ readonly kind: 'local' } \| { readonly kind: 'machine'; readonly machine: string } \| { readonly kind: 'reachable' }` | |  |
| <a id="screenargs"></a>`ScreenArgs` | | object | |  |
| | `target` | `AgentTarget` | yes |  |
| | `lines` | `number` | no |  |
| <a id="screenbuffer"></a>`ScreenBuffer` | | `'normal' \| 'alternate'` | | The screen buffer a CLI shows. |
| <a id="screenchange"></a>`ScreenChange` | | `{ readonly kind: 'output'; readonly data: string } \| { readonly kind: 'redraw'; readonly size: Size; readonly data: string } \| { readonly kind: 'activity'; readonly working: boolean } \| { readonly kind: 'exit'; readonly exit: ProcessExit; readonly exit_status?: number; readonly resume_hint?: string } \| { readonly kind: 'removed' }` | |  |
| <a id="screensnapshot"></a>`ScreenSnapshot` | | object | |  |
| | `reference` | `AgentRef` | yes |  |
| | `address` | `string` | yes |  |
| | `size` | `Size` | yes |  |
| | `redraw` | `string` | yes |  |
| | `name` | `string` | no |  |
| | `exit` | `ProcessExit` | no |  |
| | `exit_status` | `number` | no |  |
| | `resume_hint` | `string` | no |  |
| | `process` | `ProcessState` | no |  |
| | `working` | `boolean` | no |  |
| | `narrow_selector` | `boolean` | no | TERM-45: the daemon's screen keeps an emoji with U+FE0F one column wide and a flag's two letters in one cell. A client that draws from `redraw` and the output after it with a screen of its own counts the same way. |
| <a id="screentext"></a>`ScreenText` | | object | |  |
| | `reference` | `AgentRef` | yes |  |
| | `address` | `string` | yes |  |
| | `name` | `string` | no |  |
| | `process` | `ProcessState` | yes |  |
| | `observed_at` | `string` | yes |  |
| | `buffer` | `ScreenBuffer` | yes |  |
| | `text` | `string` | yes |  |
| | `line_count` | `number` | yes |  |
| | `older_lines` | `boolean` | yes |  |
| | `trimmed` | `boolean` | yes |  |
| <a id="sendargs"></a>`SendArgs` | | object | |  |
| | `to` | `AgentTarget` | yes |  |
| | `text` | `string` | yes |  |
| | `reply_to` | `ReplyTo` | no |  |
| | `request_id` | `string` | no |  |
| | `time_left_ms` | `number` | no |  |
| | `allow_unsupported_receipt` | `boolean` | no |  |
| | `wait_for` | `SendWait` | no |  |
| <a id="sendresult"></a>`SendResult` | | object | |  |
| | `id` | `string` | yes |  |
| | `message` | `Message` | yes |  |
| | `recipient` | `AgentLabel` | no |  |
| | `repeated` | `boolean` | no |  |
| | `withdrawn` | `boolean` | no |  |
| | `expected_reply_to` | `MessageRef` | no |  |
| | `reply` | `CommandReply` | no |  |
| <a id="sendwait"></a>`SendWait` | | `'inbox' \| 'delivery' \| 'result'` | |  |
| <a id="singlemachinescope"></a>`SingleMachineScope` | | `{ readonly kind: 'local' } \| { readonly kind: 'machine'; readonly machine: string }` | |  |
| <a id="size"></a>`Size` | | object | |  |
| | `cols` | `number` | yes |  |
| | `rows` | `number` | yes |  |
| <a id="sshinteraction"></a>`SshInteraction` | | object | | A diagnostic and the command that repairs the saved SSH connection. |
| | `message` | `string` | yes |  |
| | `command` | `string[]` | yes |  |
| <a id="sshtransport"></a>`SshTransport` | | object | | Normalized SSH arguments, including an empty argv when no options are required. |
| | `ssh_destination` | `string` | yes |  |
| | `ssh_args` | `string[]` | yes |  |
| | `remote_home` | `string` | no |  |
| | `kind` | `'ssh'` | yes |  |
| <a id="startargs"></a>`StartArgs` | | object | |  |
| | `cli` | `string` | yes |  |
| | `size` | `{ readonly cols: number; readonly rows: number }` | yes |  |
| | `args` | `string[]` | no |  |
| | `scope` | `SingleMachineScope` | no |  |
| | `folder` | `string` | no |  |
| | `folder_is_default` | `boolean` | no |  |
| | `worktree` | `string` | no |  |
| | `model` | `string` | no |  |
| | `effort` | `string` | no |  |
| | `name` | `string` | no |  |
| | `prompt` | `string` | no |  |
| | `env` | `{ readonly [key: string]: string }` | no |  |
| | `request_id` | `string` | no |  |
| | `call_id` | `string` | no |  |
| <a id="startoutcome"></a>`StartOutcome` | | object | |  |
| | `agent` | `AgentInfo` | yes |  |
| | `prompt` | `PromptOutcome` | yes |  |
| <a id="startqueuedparams"></a>`StartQueuedParams` | | object | | START-63: the pending launch with this RPC ID is waiting for a slot on its destination. |
| | `id` | `number` | yes | The pending start or resume's ID on this connection. |
| | `limit` | `number` | yes | The simultaneous startup limit on its destination machine. |
| <a id="startresult"></a>`StartResult` | | object | |  |
| | `agent` | `AgentInfo` | yes |  |
| | `prompt` | `Message` | no |  |
| | `result_message_id` | `string` | no |  |
| | `result_message_machine_id` | `string` | no |  |
| | `repeated` | `boolean` | no |  |
| | `outside_desktop` | `OutsideDesktop` | no |  |
| <a id="statedetail"></a>`StateDetail` | | object | | More about an agent's state. |
| | `kind` | `WaitKind` | no | What the CLI waits for, on `waiting_for_you`. |
| | `text` | `string` | no | The CLI's words on a wait or error, or Facade's explanation of its startup error. Untrusted text on one line. |
| | `how` | `HowEnded` | no | How the process ended, on `ended`. Omitted when its exit status is unavailable and no stop ended it; `exit.reason` says what is known. |
| | `stopped_by` | `Stopper` | no | Who asked for the stop, with `how` `stopped`. Omitted when the daemon does not know: a stop accepted before the daemon was replaced, or one saved by an earlier build (LIFE-15). |
| | `reason` | `StateReason` | no | Why nothing shows what the CLI is doing, on `unknown`, or what Facade Framework found wrong, on an `error` it found: a start that showed nothing, or tools the CLI cannot use. |
| <a id="statereason"></a>`StateReason` | | `'not_shown' \| 'asked' \| 'taken_back' \| 'unrecognized' \| 'not_ready' \| 'tools_unavailable'` | | Why nothing shows what an agent's CLI is doing, or what Facade Framework found wrong with it. |
| <a id="statusargs"></a>`StatusArgs` | | object | |  |
| | `scope` | `SingleMachineScope` | no |  |
| <a id="statusresult"></a>`StatusResult` | | object | |  |
| | `home` | `string` | yes |  |
| | `settings_file` | `string` | yes |  |
| | `build` | `string` | yes |  |
| | `daemon_pid` | `number` | yes |  |
| | `keeper_pid` | `number` | no |  |
| | `agent_count` | `number` | yes |  |
| | `machines` | `MachineQuery[]` | yes |  |
| <a id="stopaccepteditem"></a>`StopAcceptedItem` | | `{ readonly target: string \| AgentRef; readonly agent?: AgentLabel } & ({ readonly status: 'accepted' } \| { readonly status: 'ended'; readonly exit: ProcessExit } \| { readonly status: 'failed'; readonly error: ErrorBody } \| { readonly status: 'skipped' })` | |  |
| <a id="stopacceptedparams"></a>`StopAcceptedParams` | | object | | DAPI-6, DAPI-21: Every target of this outstanding stop has an admission result. |
| | `id` | `number` | yes | The original stop's ID on this connection. |
| | `result` | `BatchStopAccepted` | yes |  |
| <a id="stopargs"></a>`StopArgs` | | object | |  |
| | `selection` | `StopSelection` | yes |  |
| <a id="stopitem"></a>`StopItem` | | `{ readonly target: string \| AgentRef; readonly agent?: AgentLabel } & ({ readonly status: 'stopped'; readonly exit: ProcessExit } \| { readonly status: 'failed'; readonly error: ErrorBody } \| { readonly status: 'skipped' })` | |  |
| <a id="stopselection"></a>`StopSelection` | | `{ readonly kind: 'targets'; readonly targets: AgentTarget[] } \| { readonly kind: 'all'; readonly scope: Scope }` | |  |
| <a id="stopper"></a>`Stopper` | | `{ readonly kind: 'agent'; readonly machine_id: string; readonly agent_id: string } \| { readonly kind: 'command_line' } \| { readonly kind: 'vs_code' }` | | Who asked for the stop that ended an agent: an agent, or a person in the Shell or in the Facade Extension (LIFE-15). |
| <a id="terminalcolors"></a>`TerminalColors` | | object | |  |
| | `foreground` | `string` | no |  |
| | `background` | `string` | no |  |
| | `cursor` | `string` | no |  |
| <a id="terminalinput"></a>`TerminalInput` | | `{ readonly kind: 'text'; readonly text: string; readonly enter?: boolean } \| { readonly kind: 'keys'; readonly keys: string[] } \| { readonly kind: 'raw'; readonly raw: string } \| { readonly kind: 'sequence'; readonly steps: InputStep[] }` | |  |
| <a id="textwritten"></a>`TextWritten` | | `'none' \| 'partial' \| 'full' \| 'unknown'` | | How much of a message reached the recipient's terminal. |
| <a id="toolsreason"></a>`ToolsReason` | | `'not_given' \| 'not_connected' \| 'not_started' \| 'disconnected' \| 'ended'` | | Why an agent's CLI cannot use the Facade Framework tools it was given. |
| <a id="toolsstate"></a>`ToolsState` | | `'not_injected' \| 'connecting' \| 'available' \| 'unavailable'` | | Whether an agent's CLI can use Facade Framework's tools: `facade-mcp`, the MCP server that a CLI started by its rule is given for its run. |
| <a id="typeresult"></a>`TypeResult` | | object | |  |
| | `agent` | `AgentLabel` | no |  |
| <a id="unwatchparams"></a>`UnwatchParams` | | object | |  |
| | `watch` | `number` | yes |  |
| <a id="waitkind"></a>`WaitKind` | | `'permission' \| 'question' \| 'auth' \| 'unknown'` | | What a CLI waits for. |
| <a id="watchendedparams"></a>`WatchEndedParams` | | object | |  |
| | `watch` | `number` | yes |  |
| | `error` | `ErrorBody` | yes |  |
| <a id="watchparams"></a>`WatchParams` | | `{ readonly topic: 'agents'; readonly args: NoArgs } \| { readonly topic: 'machines'; readonly args: NoArgs } \| { readonly topic: 'attach'; readonly args: AttachArgs } \| { readonly topic: 'attach.shell'; readonly args: AttachArgs }` | |  |
| <a id="watchresult"></a>`WatchResult` | | object | |  |
| | `watch` | `number` | yes |  |
| | `snapshot` | `AgentsSnapshot \| MachineInfo[] \| ScreenSnapshot` | yes |  |

<!-- end generated: types -->
