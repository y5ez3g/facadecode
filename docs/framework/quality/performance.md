# Performance

This page describes how to measure Facade Framework's latency and resource use, where to run each measurement and how to
record the results. It also lists the known limits. Past results are in [Performance records](performance-records.md).

Read this page before you measure performance, change a measuring program (`facade-stress`, `facade-perf-remote`,
`facade-memory-replay` or `framework/scripts/perf/`) or change the daemon's threads or SQLite cache. Real-device
acceptance, which runs these measurements on a candidate, is in [acceptance](acceptance.md). The test layers are in
[testing](testing.md).

## What is measured

The S-series measures ordinary send, attach, connect and start operations. To calculate Facade Framework's own time,
subtract the time spent on network round trips, CLI work, process startup, the measured wait before Enter and the
database commits that delivery requires. A paired control measures this baseline on the same machine at the same time.
The R-series measures resource use when idle, for each agent and under sustained load. The real-CLI ramps and soaks
measure elapsed time and resource use under load.

| Metric | What | Reported as |
| --- | --- | --- |
| S1 Local send | `facade send -w` and MCP `send_message` to an agent on the same machine: Facade Framework's own time; and the time until each real CLI has taken and submitted the message | p95 of Facade Framework's own time; each CLI's median |
| S2 Remote send | The same to an agent on another machine with the connection open | Additional round trips compared with a local send, plus the remaining delay in ms |
| S3 Keystroke echo | Time from a keystroke in `facade attach` until the CLI's echo shows | Local p95; remote: round trips plus the remaining delay in ms |
| S4 Cold connect | The first operation on a machine whose SSH session has closed | Extra time over the system `ssh` logging in and running one command, with the same options |
| S5 Agent start | `facade start -d` until the agent is Idle | Extra time over the same CLI started alone in a terminal |
| R1 Idle | Keeper and daemon memory and CPU use with one idle agent | Median over 60 s |
| R2 Per agent | Memory added by each agent: the daemon's share, its relay, and on Windows its OpenConsole | Slope from 1 to 100 agents |
| R3 Many agents | 100 agents printing continuously for 10 minutes | Total memory; p95 echo and message latency |
| R4 Accelerated load | One hour of messages, echo, starts and stops far above everyday rates, then 20 minutes idle | Growth per 10,000 operations and per idle hour |

A latency cell passes if every message was delivered exactly once with the correct text and, in at least 95% of the
samples, Facade Framework's own time is at most 10 ms or 10% of the sample's total time, whichever is greater.

## Latest measurements

| What | Version | Record |
| --- | --- | --- |
| S1 to S5, `list`, `status`, `screen` and R1 to R3, compared with 0.0.2 | 0.0.3 | [Results](performance-records.md#003-compared-with-002) |
| S4 on a route with a fixed delay | 0.0.5 | [Cold connections](performance-records.md#cold-connections-to-saved-unix-machines-in-005) |
| S4 on a public route | 0.0.4 | [Cold connections](performance-records.md#cold-connections-to-saved-unix-machines-in-004) |
| 100 agents starting at once | 0.0.5 | [Starts](performance-records.md#100-agents-starting-at-once-in-005) |
| Agents per machine | 0.0.5 | [Agents per machine](performance-records.md#agents-per-machine-in-005) |
| The daemon's memory over an hour | 0.0.5 | [Memory](performance-records.md#daemon-memory-over-an-hour-of-real-cli-load-in-005) |
| Real-CLI ramps and soaks | 0.0.3 | [Ramps and soaks](performance-records.md#real-cli-ramps-and-soaks-in-003) |
| R4 | none | not recorded |

## Daemon sizing in 0.0.4

The daemon uses two Tokio workers on macOS, Linux and Windows. In a 720-second Linux scale test with 100 agents
printing, the workers were busy for 14.73% and 14.78% of the steady interval. A linear extrapolation of the busier
worker reaches saturation at about 677 agents at the same work per agent. Total daemon CPU includes terminal I/O and
blocking work.

To recheck, run `facade-stress --suite scale --only r3 --flooders 100 --flood-seconds 720`. For each worker, sample
Tokio's `RuntimeMetrics::worker_total_busy_duration` after the first 15 seconds of the flood and again at its end.
Divide the difference by elapsed wall time. Record total daemon CPU, memory, and the send and echo tails in the same
window.

The daemon uses a 2,000 KiB SQLite page-cache target on macOS, Linux and Windows. Each daemon has one write connection
and one cache shared by its agents. The paired scale trials change the cache target with the worker count and blocking
policy held fixed. [Storage](../spec/interfaces/storage.md#rules)

Each platform's sizing trials held its native I/O and startup mechanisms fixed. The architecture records the parameters
for those mechanisms. [Native process and I/O parameters](../islands/architecture.md#native-process-and-io-parameters)

## Known limits

- An exact-build saved Unix cold connect includes a round trip for the first forwarded query after both peers confirm
  their initial tables (NET-53). At 150 ms, the measurement build spent 4.6 ms from local command start to SSH spawn,
  3.7 ms from bootstrap `ready` to the machine hello answer, and 0.3 ms confirming the tables and activating the route.
  The list returned 154.3 ms after activation, including the query round trip and the work to handle and return it.
- The first Unix CLI inventory lookup in a daemon waits for the login shell. Warm lookups check executable files and
  settings using the saved environment, triggering a background refresh on demand at most once per second per daemon. An
  install or removal on the current search path appears on the next lookup. Changes to the login configuration appear
  after the refresh reads them. Windows discovery uses the daemon process environment.
- Grok Build 1.0.97 on Windows reads typed keys about 50 ms apart on a fully loaded machine, so a message longer than
  about 500 characters cannot be typed within the 29.5-second delivery limit there; the delivery fails clearly and
  Facade clears its own unsent text.
- The PR4 Linux ramp and soak each withdrew one Oh My Pi message whose input remained ambiguous. A waiting Shell send
  and an MCP failure notice explain when Facade cannot recognize the input (MSG-19, MSG-23). The stress driver now
  includes the receipt's reason, text written and Enter written when it records a withdrawal.
- **Windows shared MCP startup.** With signed 0.0.3 packages, PowerShell took 189.5 ms p50 from its own creation to the
  relay's creation across 16 Grok stand-in starts. The same interval was 201.7 ms p50 in two real Devin starts. In 12
  paired component trials on the same host, the signed relay took 187.2 ms to return the tool list through PowerShell
  and 21.8 ms when started directly. This version starts the Windows shared relay directly (SEC-21, SEC-43).
- **Linux file-watch limit.** Each Linux user may open 128 inotify instances by default
  (`fs.inotify.max_user_instances`). Idle real CLIs hold 0-6 each (Antigravity 6, Copilot 4, OpenCode 3, Grok Build 3,
  Codex 2, Kiro 2, Claude Code 1, Qoder 1; Pi, Oh My Pi, Devin and Muse Code none), so about 78 agents of the mix used
  here fit on a default system. Past that, a CLI that cannot open one may never draw. At its startup deadline Facade
  asks the kernel whether the account has room for another instance. When the limit is full, the startup error gives the
  limit and the number of visible inotify file descriptors. Duplicated descriptors and restricted processes can make
  that count differ from the kernel's instance count. To run more, an administrator can run
  `sudo sysctl -w fs.inotify.max_user_instances=1024`. To keep the setting after reboot, run
  `sudoedit /etc/sysctl.d/90-facade-inotify.conf` and set `fs.inotify.max_user_instances = 1024`.
- **Oh My Pi started many at once.** Oh My Pi keeps its own SQLite database in the user's home. When several of its
  agents start in the same moment, it can report "database is locked" while loading its MCP servers, so it runs without
  Facade's tools; Facade then shows the agent in Error because its tools did not connect. Restarting that agent is
  enough.

## Machines and networks

| Role | Machine |
| --- | --- |
| Linux reference | Cloud VM, 4 vCPU (shared-core family), 16 GB, Ubuntu 24.04 |
| Remote initiator and PR4 fixed-delay routes | Cloud VM, 6 vCPU, 32 GB, Ubuntu 24.04; a network namespace with its own sshd and netem delays of 30, 120 and 150 ms round trip |
| Remote target and 0.0.4 S4 fixed-delay comparison | Cloud VM, 2 vCPU, 8 GB, CentOS Stream 10, about 100 ms from the initiator; a separate sshd and netem in the local fixed-delay test |
| Windows | Windows 11, 8 cores and 16 threads, 40 GB, on the LAN, signed packages |
| macOS | Apple M5, 32 GB |

Machines are named by role only. Round trips are ping medians in the same period; on public routes the TCP path the SSH
session uses can be several ms faster than ping, so both are recorded.

## Method

- **Builds.** Public numbers come from release packages (signed on Windows). Breakdowns come from measurement builds:
  `cargo build --release -p facade -p facade-relay --features facade/perf,facade-relay/perf`, whose totals must match
  the release package's within noise. Their marks and counters are summarized in each run's `summary.json`.
- **The fake CLI.** `facade-fakecli` stands in for a real CLI under that CLI's program name and rule (release packages
  carry no rule for the fake CLI); it logs when it reads input and draws frames, on the same clock as Facade's records,
  so its own time can be subtracted.
- **Controls.** Process start: the same executable's `--version`. Local IPC: a hello on a new daemon connection. Echo:
  the fake CLI alone in a terminal. Start: the CLI alone until its input draws. Cold connect: `ssh` with the saved
  options, the same login shell, printing a marker. Remote cells subtract the paired local cell and the route's round
  trip.
- **Samples.** 100-200 per cell where the spread is small, more where p95 is noisy; three interleaved batches; failures
  and timeouts kept. Percentiles are nearest rank with exact order-statistic 95% intervals.
- **Process resources.** Each machine samples its own process table during real-CLI load and idle. The sampler assigns
  each process once to the daemon, keeper, relays, Windows console hosts, a CLI's process trees, or other processes.
  `facade_mb` covers the daemon, keeper and relays. `cli_<name>_mb` is a CLI's total and `agent_<name>_mb` is its median
  per-agent memory. The memory measure is physical footprint on macOS, PSS on Linux and private working set with private
  commit on Windows. macOS host memory uses active, wired and compressor pages. The Mach reply must include those
  counters and the paging counters and fit the supplied buffer. Process CPU counters are converted from Mach ticks using
  the macOS timebase, from ticks at `_SC_CLK_TCK` on Linux, and from 100 ns units on Windows. Each interval matches the
  PID and creation time at both ends. `*_cpu_percent` is relative to one logical core, and `*_cpu_host_percent` divides
  that result by the number of online logical cores. The whole-machine CPU reading uses the newest baseline at least 1.5
  seconds earlier and reports the window in `host_cpu_window_s`. Linux counts iowait as idle and checks every CPU field
  for a decrease. An invalid host window records a null percentage and a `host_cpu_error` reason. Before sampling, read
  each service identity from its lock and every agent identity, including the echo probe, from the daemon's launch
  record. Verify the PID and birth value at registration and from the first snapshot. The probe contributes resources
  and the load level counts the agents that carry the workload. A missing, shared or reused root PID makes its group's
  resources null and records the reason in `*_root_errors`. Group CPU needs every registered root at both ends of the
  interval. Ramp cooldown registers the daemon and keeper again after stopping the agents. It continues reporting host
  counters after the services exit on idle (LIFE-39, LIFE-40). A failed table read is a failed sample. The process
  counts show the coverage of the other-process totals. The summary and table report p50, p95, peak and the number of
  complete and attempted samples for each resource. CPU baseline samples supply no CPU attempt.
  [Native counter verification](../../../framework/tests/tests/tools.rs)
- **Real CLIs.** Normal-path cells send one-word prompts to the cheapest available models in isolated Facade homes. The
  stress ramp starts agents in waves of ten, sends counting prompts to make them busy, then measures one-to-all fanout
  and simultaneous senders. Configuration files are compared before and after, and only what the run added is removed.

## Running them

```sh
# Local suites against an installed build, from framework/
cargo run --release -p facade-scenarios --bin facade-stress -- --suite core --bin-dir <install>/framework/bin --out <dir>
cargo run --release -p facade-scenarios --bin facade-stress -- --suite scale --bin-dir <install>/framework/bin --out <dir> --r3-cooldown 600
cargo run --release -p facade-scenarios --bin facade-stress -- --suite stress --bin-dir <install>/framework/bin --out <dir>
# Remote and cold-connect cells, from a manifest of routes
cargo run --release -p facade-scenarios --bin facade-perf-remote -- --manifest <manifest.json> --out <dir> --cells <cells>
# Lab machines: users, builds, installs, fixed-delay routes
sh scripts/perf/lab.sh <lab.env> <command>
```

Each run writes `samples.jsonl`, `summary.json`, `table.md` and `manifest.json` (build, package hash, machine role,
hardware, load, round trips, CLI versions). `--summarize <dir>` and `--compare <summary> <baseline>` recompute and
compare.

### Cold connect against a baseline

`facade-perf-remote --cells s4-empty` repeats the
[0.0.4 comparison](performance-records.md#cold-connections-to-saved-unix-machines-in-004). Each route of the manifest
runs one build, and the first route is the baseline; `framework/scripts/perf/cold-connect.example.json` compares two. A
route's initiating home and the remote home it reaches run the same build and no agent: install each build in its own
test home with `lab.sh install` or `lab.sh install-release`, then save the route in it with
`facade machine add --home <remote home>`, which installs that build there (SHELL-19). The cell runs alone. Each round
takes one pair on every route, and every other round reverses their order, so the builds share each period of the
network.

On the fixed-delay route, `lab.sh delay setup` creates the namespace and `lab.sh delay <rtt>` sets each round trip. The
routes give the same value as `delay_rtt_ms`, and the run refuses to start unless the measured round trip matches it. A
public route uses the same manifest without `delay_rtt_ms`, run once from each end.

The run writes `cold.json` and `cold.md` beside its samples. For each build they give the extra time over the control at
p50 and p95 with their 95% intervals, the extra less the session's TCP round trip, and the medians of the control and
the listing. For each later build they give the saving against the baseline over the pairs of the same round, as the
median and its 95% interval. These are the columns of the 0.0.4 tables. `facade-perf-remote --summarize <dir>` writes
both files again from a finished run.

### Real-CLI relay

Build `facade-stress` and `facade-fakecli` from `facade-scenarios` and keep them together. Supply the release package
under test and an exclusive prepared test home with YOLO enabled (ENG-23, SEC-8). Configure `relay-claude`,
`relay-codex`, `relay-opencode` and `relay-pi` as built-in CLI entries with their test accounts and models.
`--relay-profiles` can select four other configured names in the same order. The Pi entry also runs a separate attach
probe on the same daemon.

```sh
facade-stress --suite relay --role local --bin-dir <package> --home <test-home> \
  --workdir <workspace> --out <new-results-directory> --levels 10,25,50,100
```

The default ramp starts at 10, 25 and 50 and adds 50 per level after 50. It starts agents in waves of ten, distributes
the four profiles as evenly as possible and sends one baton per ring member. Every forwarding turn increments the
carried number and calls MCP `send_message`. The default loaded interval is 1,800 seconds and the same processes are
sampled idle for 600 seconds after the stop controls. Set `--relay-seconds`, `--relay-idle-seconds` and
`--relay-stall-seconds` to change those intervals or the default 120-second model stall period. `--relay-batons` caps
concurrent baton slots. `--relay-fresh-sessions` starts new agents at each level. `--relay-step-ms` adds a pacing
instruction to the agents. The timestamps show what the agents actually did. For the idle delivery distribution, start
with one baton per four ring members. Keep the actual sample count with the result.

MCP acknowledges admission to the inbox (MCP-11). The receiving daemon's stored `at` and `delivered_at` give the
interval through confirmed terminal submission. To report the idle distribution, use samples whose preceding native turn
ended before admission, or whose receiving station observed completion (DAPI-19) earlier than admission by more than the
reviewed p99 observation delay. Their delivery time is the full interval.

The busy distribution gives the full interval for arrivals during a known native turn. The split uses that turn's
calibrated native end. Facade time runs from the native end through confirmation, including the time Facade takes to
detect completion. The level report gives idle, busy, busy split and unclassified counts by direction.
`--relay-calibration <file.json>` takes reviewed entries keyed by station role and CLI profile. Each entry can provide
`idle_observer_p99_ms` and `native_turn_end`, using the signal name from the calibration file. Without approved evidence
the harness retains the total and counts the arrival as unclassified. The harness uses each timestamp's recorded
precision as a half-open interval. Native evidence proves the recipient was idle if admission starts at or after the
turn end interval's upper bound. Overlapping intervals and a recipient's stop control arriving before confirmation leave
the sample unclassified. Timing samples include the duration bounds and midpoint estimates.
`relay-L<n>.turn-calibration.json` gives pairs, sample counts and signed delay distributions per station and CLI, with
the native signal and timestamp precision for each pair. The model step runs from a confirmed receipt to the same
agent's onward `send_routes.at`, joined by the request ID on the two sides of the send (MSG-9, MSG-44). Unmatched or
unordered times have no step sample. The table includes p50, p95, p99 and maximum. Resource cells give median, p95, peak
and an idle slope when the observation window is long enough. The resource sampler registers both services, every ring
member and the dedicated probe for the level. The probe is included in process resources and reported separately from
ring size.

`relay-L<n>.receipts.jsonl` preserves incremental inbox, route and agent subscription records. The level's JSON report
gives confirmed, failed, withdrawn and outstanding receipts, stall replacements and each agent's observed onward sends.
A clean level includes a confirmed forwarding hop. A pending receipt keeps its baton slot while Facade is delivering it.
A stalled baton is replaced after saving its last confirmed receipt for a native-session audit. A native user turn with
the receipt records a model stall where no onward tool failure is evidenced. An explicit `send_message` error for the
next baton in Claude, Codex, OpenCode or Pi records a Facade send failure. A recorded call with no readable result has a
separate count, even when a different call for the same baton was accepted. A readable native session with no matching
user turn records `confirmed_not_received`. Missing or unreadable evidence has a separate count. Confirmed loss, failed
sends and unresolved audits prevent a clean level. Duplicate baton numbers use the same audit. The expected isolated
stores sit beside the Facade home in `claude/projects`, `codex/sessions`, `opencode/data/opencode/opencode.db` and
`pi/sessions`. The report separates repeated terminal submissions, separate sends and cases with incomplete transcript
evidence.

Add `--relay-zigzag <plan.json>` to interleave the local site with one or two remote sites. The levels are per site.
Half of the batons move in each direction, with one extra forward baton for odd counts. Each site's observer reads the
test inbox and samples the processes locally. A wall records the level, site and reason. With three sites, the two
remaining sites can continue after scoped cleanup when the coordinator still reaches them.

The coordinator plan has an ordered `sites` array. Each remote entry supplies `role`, `machine` (the selector in the
coordinator's test roster), `workdir` and `worker`. The `worker` array is an executable and its arguments and must
invoke `facade-stress --relay-station <site.json>` on that station, forwarding the remaining words and the station's
stdout. The site file supplies `role`, `home`, `workdir` and `bin_dir` with paths on that station. The coordinator
verifies that the worker's database identity matches the selected Facade machine route before starting agents. Keep the
configured Facade connections open through the measurement.

An `ssh_rtt` map in the plan or site file supplies an SSH command array for each destination that site dials. Each
command opens a bidirectional stream to the destination's `facade-stress --relay-ssh-echo`. Use approved test routes and
noninteractive authentication. The default measures one physical link per pair, dialed by the earlier site in the plan.
Both logical directions share that physical RTT. Set the plan's `ssh_links` to explicit `[source, destination]` pairs
for a routed comparison. A direction through a third site reports both physical legs and the sum of their medians.

The first exchange warms the stream. Eight subsequent exchanges provide same-source-clock RTT observations.
`relay-network.json` gives three source-local and three cross-site Shell `send -w` samples per logical direction on the
same source clock (SHELL-17). It reports the cross-site time above the source-local median plus the measured SSH path.
Real baton delivery uses the recipient's clock.

### Real-CLI flower

`--suite flower` has real agents pass messages to random peers and reports Facade's side of each pass. Build
`facade-stress` and `facade-fakecli` as for the relay and keep them together; Python 3.12 runs the model gateway,
`framework/scripts/perf/flower_gateway.py`. Put the provider key in a file only the operator can read and name it in
`FACADE_FLOWER_KEY_FILE`, or give the key itself in `FACADE_FLOWER_KEY`, which wins when both are set. Only the gateway
gets the key: `facade-stress` takes `FACADE_FLOWER_KEY` out of its own environment as it starts, so neither Facade nor
the CLIs inherit it, and the CLIs get a placeholder.

```sh
FACADE_FLOWER_KEY_FILE=<key file> facade-stress --suite flower --role local --bin-dir <package> \
  --flower <plan.json> --out <new-results-directory>
```

The plan is a JSON object, such as `framework/scripts/perf/flower.example.json`. `model`, `upstreams` and `request_cap`
have no default.

| Field | Default | Meaning |
| --- | --- | --- |
| `agents` | `[100]` | The seats of each level, increasing: at least two, or one with `start_only` |
| `flowers` | 10 | Flowers put into random seats from the command line |
| `seconds` | 600 | The load |
| `drain_seconds` | 60 | Time after the load for accepted messages to be delivered |
| `sample_seconds` | 5 | How often the processes are sampled |
| `ready_seconds` | 300 | The limit for the seats to be ready, then for their opening turn |
| `stop_seconds` | 120 | The limit for the seats' processes to end after the stop, then for the services |
| `min_available_mb` | 3072 | The memory guard: the level stops early below this much available host memory; 0 turns the guard off |
| `mix` | one each | The shares of `claude`, `codex`, `opencode` and `pi` |
| `model` | | The one model every seat uses |
| `upstreams` | | `anthropic`, a base as `ANTHROPIC_BASE_URL` takes it; `openai`, a base that ends in its version |
| `request_cap` | | The most model calls the gateway forwards in the whole run |
| `root` | `<out>/homes` | A new or empty folder for the levels' homes |
| `python` | `python3` | The gateway's interpreter |
| `seed` | the start time | Chooses the seats that get the flowers |
| `clis` | | Replaces a CLI's `facade.json` entry, as the tests do with the test CLI |
| `start_only` | false | Ends each level once its seats are ready, with no opening and no flowers |
| `codex_home` | absent | A folder each Codex seat's home starts as a copy of, before its settings are written |
| `hour_observation` | false | Linux service observation, CPU and handoff stop lines, and the fixed one-hour memory analysis below |
| `sites` | absent | Two explicit station configurations and one shared gateway; described below |

#### What a level does

Each level runs in a new Facade home with YOLO on and the entries `flower-claude`, `flower-codex`, `flower-opencode` and
`flower-pi`. Each seat starts with `facade start -d` from its own `HOME`, which holds its CLI's settings and sessions,
and the CLI gets that environment (START-1) with the operator's `PATH`, user, shell, locale and `TZ`. The controller,
version probes, gateway and seats each get isolated home and temporary folders. On Windows, `USERPROFILE`, `APPDATA`,
`LOCALAPPDATA` and `ProgramData` also name folders inside that profile; the system's launch variables are preserved. The
plan's `python` may name the absolute installed Python executable. A CLI whose launcher looks for its runtime under its
profile, as Pi's managed install does for Node under `HOME` or `LOCALAPPDATA`, needs that native runtime on the
operator's `PATH`. The runtime is not copied from a profile, and isolating CLI state does not restore the operator's
settings. Fake plans disable the built-in entries and start only their explicit fake aliases. The settings turn off each
CLI's web tools: Claude Code's `WebFetch` and `WebSearch`, Codex's web search, and OpenCode's `webfetch` and
`websearch`; Pi has none. All seats start at once; the daemon queues the excess (START-63). A seat is ready once it is
idle with Facade's tools available, and a seat whose CLI ends before then fails the level. A question or an error on its
screen can pass: the daemon answers supported native startup questions during these unattended launches (SEC-4), a CLI
can recover from an error, and `ready_seconds` bounds the wait. The gateway gives each seat its own route: Claude Code
uses Anthropic Messages, Codex uses Responses, and OpenCode and Pi use Chat Completions. It refuses any other model,
records every request, and stops the round at the request cap or at the provider's first rate limit or refusal. Each
request's outcome says how its stream ended: `complete`, `incomplete` with the provider's reason, `stream_error` for an
error event, `invalid_stream`, `client_closed` when the CLI closed the connection first, as Codex does when a message
arrives during its turn and it sends the request again with it, or `stream_interrupted` without an end. The first time a
CLI offers the model a list of tools, `events.jsonl` keeps that list as the CLI sent it, with the CLI's whole first
request, and `summary.json` keeps its names, so a run shows the tools each model could call.

A level checks that `agent.list` holds the seats alone, asks each seat to call `list_agents` and waits until that turn
ends (MSG-49). The text gives the rule for flowers first, says that each message arrives by itself once the turn has
ended, so a model does not wait or poll for one, and asks for no message now; a seat that sends one starts flowers the
level did not put in, as a model may, so the level stops at once as inconclusive, and the outcome names the seat, its
CLI and the text. A turn that ends on the CLI's error, such as a provider's incomplete reply, has ended too, and the
report counts it. Then the level puts the flowers `FLOWER <run> <n>` into random seats. A seat that receives one sends
the same text to another seat with MCP `send_message`. After `seconds`, or when the gateway stops, the gateway refuses
new calls, the accepted messages get `drain_seconds`, and one `facade stop --all` ends the seats (SHELL-12). Each
process of the home is watched by PID and birth until it ends. The daemon and the keeper end on their own (LIFE-39,
LIFE-40); what still runs after `stop_seconds` is ended by its recorded identity and counted. On Windows, the
termination handle's creation time must match the recorded birth before that same handle is used to terminate; the
original observation handle confirms exit. While the seats start, open, pass flowers and drain, the host's memory is
checked several times a second. The level adds no more load and goes straight to the stop when the available memory, as
the samples measure it, falls below `min_available_mb`, when macOS reports memory pressure at its warning level, or when
the machine has swapped out more than 256 MB since the level began, by the swap-out counters of macOS and Linux; on
Windows, only the available memory counts. So the system never has to end processes for memory, and no level goes on
while the machine swaps; the outcome gives the reason, the time and the phase. A `min_available_mb` of 0 turns the whole
guard off.

#### What the report counts

Facade's counts cover every message of the load: the flowers put in from the command line and the seats' sends. Each
message ID is matched between the receiving daemon's `sent m<n>` log line and its store receipt (MCP-11, MSG-9).
Confirmed means a terminal submission with a `delivered_at`; lost means withdrawn, or failed before Enter was written;
the rest is unconfirmed. The handoff runs from `at` to `delivered_at` on the recipient's clock, with p50, p95 and the
maximum, and passes per minute count confirmed flowers by the minute of their confirmation. Each recipient's own session
shows how many inputs carried each receipt header (MSG-11), which finds double deliveries and messages not seen, and a
header in the inputs of a seat it was not sent to counts as delivered to another agent; a session that cannot be read
counts as unknown. The table names each CLI's kinds of input record, such as Claude Code's `user`, and its
`attachment/queued_command` for an input that waited while it worked. A message whose header is only in records that are
not inputs, such as Claude Code's `queue-operation`, is counted apart, which shows an input record the reader does not
know. Sends that were not a flower, sends to oneself, sends of a flower never sent to the seat and how many flowers
moved at all are the model's behaviour and are reported apart. So are flowers that stopped: a flower confirmed at a seat
that never sent it on, more than 30 s before the load ended. The report lists each with the seat's CLI, the end of that
seat's next model call that did not end cleanly, and the daemon's Error line for it, and counts the turns that ended on
a CLI's error. A stop whose message is not in the seat's session never reached its model and counts as not seen;
Facade's counts do not include the other stops. A flower moves from the load's start until it stops; when the flowers
kept moving for less than 80% of the load's flower time, the level is inconclusive instead of complete. Resources sum
the daemon, the keeper and every seat's `facade-mcp` in the same sample, with service replacements, the lowest available
memory and, on Linux, CPU pressure. Windows console hosts are a separate group, not part of `facade_*`; the
machine-readable resource summary also keeps their CPU and private working set and the sampled Windows private commit
values. Missing native input evidence stays unknown and does not establish exactly-once delivery.

The results folder holds `manifest.json` (the build, the package's hash, the plan without local paths and the versions
of the CLIs with seats), `events.jsonl` (each sample, model call, delivery and process), `summary.json`, `summary.txt`
(four lines: what ran, what it looked for, when it finished, and the result) and `table.md` (environment, scenario,
metric and value). Published numbers come from the release package CI built.

#### One hour under observation

`hour_observation` samples the original daemon and keeper from outside those processes until the normal stop finishes.
It records PID/birth, PSS, RSS, anonymous and file-backed PSS when available, private dirty pages, swap, threads,
descriptors, actual sample intervals and phase boundaries. It never restarts a service. Host CPU at or above 95% for 60
consecutive observed seconds ends the load. After the fixed first 600 seconds, each complete, non-overlapping 60-second
window of terminal confirmations needs at least 100 messages before its nearest-rank handoff p95 is compared with the
one-second stop line. Insufficient samples are reported. The report records the trigger, when the driver notices it, the
stop command and process exits; a delayed sample is not silently treated as several on-time samples. A gap above 2.5
seconds breaks observed CPU continuity and makes full-hour memory coverage inconclusive.

The memory analysis always keeps the first ten minutes as warm-up and examines the final 30 minutes of a full
3600-second load. It reports raw slopes and ten-minute medians. The daemon's detection tolerance is the greater of 2 MiB
and 1% of its PSS at minute 30; the keeper's is 0.5 MiB. A result within that tolerance says only that no trend was
detected within the tolerance. Sustained growth fails, and incomplete duration or sampling is inconclusive. PSS is
resident proportional memory, not live heap: intended history and freed allocator pages must be distinguished from
leaked objects before choosing a fix. Token totals and billing remain unknown where the provider supplies no complete
usage; the approved request cap and provider-limit stops still apply. The load and drain each retain admission, terminal
and native-session audit totals. OpenCode `session_inbox` entries are reported as pending CLI inputs, separately from
consumed user messages. Body/part copies of a single native message count once. Native store copies, including WAL/SHM,
are inspected after the CLI stops. Unknown native evidence is inconclusive; losses, unconfirmed deliveries, duplicates
or missing consumed native inputs fail the hour audit even when the terminal receipt said success.

#### Replaying one recording's memory

`facade-memory-replay --checkpoint <copy> --log <copy> --out <new-jsonl>` reads one preserved screen checkpoint and its
following log once, without a daemon or model request. It uses the production 10,000-row history and streams output,
resize and forced-sync records. It reports successful allocations, frees, retained bytes, scrollback rows/bytes, the
work's allocation peak and the balance after dropping the screen. Input buffers and report formatting are outside the
measured screen operations. This accounts for that recording only, not for other seats or for the daemon's other
allocations. When the preserved checkpoint is missing, `--empty-size 120x30` explicitly labels an assumed empty initial
screen; such a replay cannot reconstruct missing initial state and rejects a log requiring its own checkpoint. Originals
stay untouched.

#### Two-machine flower

`framework/scripts/perf/flower-sites.example.json` selects the two-station path. Run the controller on the `local`
machine. Each station has a role, a new or empty absolute `root`, an isolated absolute `home`, an absolute `bin_dir` for
its installed package, and its seat count. The single value in `agents` must equal their sum; `start_only`,
`hour_observation` and `codex_home` are not supported with `sites`. The shared `mix` is apportioned within each station:
80 and 20 seats with equal shares mean 20 and 5 seats per CLI. An optional station `min_available_mb` overrides the
common line. Real runs keep the guard enabled.

Stage the approved package, `facade-stress` and `facade-fakecli` on both machines before running. Verify the native
CLI/runtime paths, the actual capacity for each assigned share, and sufficient disk for the package and both original
and copied evidence. A memory estimate or an earlier hardware snapshot does not prove that a share fits. The workers
record build identities, package hashes and CLI versions. They start only their local seats, check that the normal
Facade route reaches the other worker's machine ID, and require the same complete global roster before opening turns or
seeding flowers. All other built-in CLI entries are disabled in these test homes. The model's random-peer instruction is
unchanged.

`sites.worker` is an argv array ending in the remote `facade-stress --flower-worker` command. The example uses an
ordinary SSH connection with a reverse forward bound to `127.0.0.1` on both ends and `ExitOnForwardFailure=yes`. Reserve
`sites.gateway_port` on the remote machine; `{gateway_port}` in the forward is replaced by the controller gateway's
port. Each seat has a globally unique `seat-NNN` route, so both stations share one request counter and cap. Only the
controller gateway uses the existing key reference; the remote worker and seats receive no provider key. There is no
second gateway or quota redistribution. The optional absent port is for same-host fake station fixtures, not a remote
model path.

`sites.connect` supplies the SSH arguments for the held, ordinary `facade machine connect --home <remote.home>` link
(SHELL-19). Worker transport and this Facade link are separate connections to the same assigned peer. Setup failure ends
the run. A guard failure on either station stops the whole round. At load end the controller seals the gateway, drains
the receiving inboxes, closes the held Facade connection and asks each station for `stop --local` (SHELL-12). Each
station watches only its own test home's processes by PID and birth; unconfirmed cleanup prevents a pass.

The evidence reader keys agents by machine and agent ID, and receipts by receiving machine and message number (MSG-9).
It joins source `send_routes` to destination store receipts by both full identities and `request_id`, then checks the
receiving daemon log and recipient native inputs. A source route alone does not prove admission: without its destination
receipt the result is unknown, and the copied source native tool result and logs need inspection. It is not
automatically counted as lost. Load and drain audit totals remain separate, including OpenCode pending inbox inputs.
Missing, queued-only or unreadable native evidence prevents an exactly-once conclusion. Both cross-machine flower
directions must actually occur; local passes cannot stand in for either direction.

Handoff percentiles use each receiver's `delivered_at - at`; pooled percentiles use raw samples. These times exclude
forwarding before admission and are not end-to-end network latency. Received-before-send checks compare an incoming
receipt and an outgoing route on the same source machine. The moving fraction requires an unambiguous terminal holder
for each flower, and uses that holder's local load-end time and duration for its stopped tail. The 30-second allowance
and 80% line remain. Ambiguous histories are unknown; the tool never orders different machines by message number or
subtracts their wall clocks. Both local windows and controller monotonic duration are retained. CPU and memory remain
separate per station.

Each stopped station copies its store, WAL/SHM, daemon and screen logs and native sessions into its new `evidence`
folder before analysis. `files.json` records matching source/copy SHA-256 values, computed before opening the copies.
Original evidence remains in place. Configuration and credential files are excluded. The controller's summary includes
directional counts, route gaps, per-site native coverage, resources and cleanup. A fake CLI without a recognized native
session can validate transport while leaving the overall result inconclusive. This harness does not collect a continuous
wait history or establish human-needed waits from a plain state observation.

### Many agents starting at once

A flower plan with `"start_only": true` times the cold start alone. Each level starts its seats as above and, once all
are ready, stops them, with no opening and no flowers. `framework/scripts/perf/start.example.json` is the level of the
[0.0.4 measurement](performance-records.md#100-agents-starting-at-once-in-004): 100 seats, 25 of each CLI. `--bin-dir`
names the package, so two builds take turns with the same plan:

```sh
FACADE_FLOWER_KEY_FILE=<key file> facade-stress --suite flower --role local --bin-dir <package> \
  --flower framework/scripts/perf/start.example.json --out <new-results-directory>
```

The seats get no prompt. A CLI that calls the model while it starts goes through the gateway, and the level's gateway
count shows it.

Codex migrates its databases the first time it starts in a new home, with nothing on its screen. With 32 CLIs starting
at once on Windows, that took longer than START-44's 30 seconds. A person's Codex agents share a home that Codex has
already migrated, and `codex_home` gives the seats one: a folder made by one earlier start of the same Codex version,
without its sessions, logs and settings. Each Codex seat's home starts as its own copy of it.

Every level times its start this way. The clock starts just before the first `facade start -d`. A queued start
(START-63) returns only once its CLI runs, so the seats are watched from the first start on: each round lists the home's
agents once with `agent.list` and inspects the seats that list as idle, and a seat is ready at the round that finds it
idle with Facade's tools available. Rounds are 200 ms apart. `summary.json` gives, for the level and for each CLI, the
time to ready from the request and from the CLI's start, the agent's `started_at`, which leaves out the wait in the
queue. It also gives the seats ready within 30 seconds on each clock, the most seats between their CLI's start and ready
at the same time, and the seats that went into Error before they were ready (START-44, START-46), each with the time and
words of its first daemon log line in Error.

### The attach probe's samples

The real-CLI attach probe records the key's monotonic time in `at_ns` and the time the complete draft first appears in
`parts.echo.shown_ns`. The matching frame index points into the `frames_ns` array in the probe's `.echo.frames` sample.
The probe observes for two more seconds after its deadline. A late echo retains its time and counts as a deadline
failure. An echo with no observed match retains the last observation time.
[Terminal frame rules](../spec/terminals.md#rules)

## Recording a measurement

1. Use the candidate's packages for the local suites on the Linux reference machine, macOS and Windows, and for the
   remote cells. Measure the previous release in the same period for comparison.
2. Add a section to [Performance records](performance-records.md). Give the date, versions, packages and machine roles,
   and explain each difference. Then link the row in [Latest measurements](#latest-measurements) to the new section.
3. Identify machines by role only. Leave out addresses, host names and account names.
