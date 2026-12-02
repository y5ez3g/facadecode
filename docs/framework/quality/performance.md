# Performance

## Guide

How fast Facade Framework is and what it costs, measured the same way on macOS, Linux and Windows: the primary
numbers, how each is taken, the machines and networks, what changed in this version, and how to reproduce them.
Real-device acceptance, which runs these measurements on a candidate, is in [acceptance](acceptance.md); the test
layers are in [testing](testing.md).

### What is measured

Facade's own time is what a measurement takes minus what Facade cannot avoid: the network's round trips, the CLI's
own work, starting a process, the wait before Enter that a CLI is measured to need, and the commits that Facade's
delivery guarantees require. Each sample is paired with a control that measures that floor on the same machine at
the same time.

| Metric | What | Reported as |
| --- | --- | --- |
| S1 Local send | `facade send -w` and MCP `send_message` to an agent on the same machine: Facade's own time; and the time until each real CLI has taken and submitted the message | Facade's own time p95; each CLI's median |
| S2 Remote send | The same to an agent on another machine with the connection open | Round trips over the local send, plus the residual ms |
| S3 Keystroke echo | A key typed through `facade attach` until the CLI's echo shows | Local p95; remote: round trips plus residual ms |
| S4 Cold connect | The first operation on a machine whose SSH session has closed | Extra time over the system `ssh` logging in and running one command, with the same options |
| S5 Agent start | `facade start -d` until the agent is Idle | Extra time over the same CLI started alone in a terminal |
| R1 Idle | Keeper and daemon memory with one idle agent, and their CPU | Median over 60 s |
| R2 Per agent | Memory added by each agent: the daemon's share, its relay, and on Windows its OpenConsole | Slope from 1 to 100 agents |
| R3 Many agents | 100 agents printing continuously for 10 minutes | Total memory; echo and message p95 |
| R4 Accelerated load | One hour of messages, echo, starts and stops far above everyday rates, then 20 minutes idle | Growth per 10,000 operations and per hour idle |

A cell passes when 95% of its samples have Facade's own time within max(10 ms, 10% of the total) and every message
was delivered exactly once with the right text.

### Results

Medians unless stated; p95 where the metric says so. 0.0.2 is the released package; the candidate is this version.

<!-- RESULTS: filled from the acceptance run -->

Linux figures compare the released musl packages (0.0.2 and the candidate's CI package); Windows figures compare
signed packages. Facade's own time counts Grok Build's measured 80 ms wait before Enter as the CLI's need.

| Metric | Machine | 0.0.2 | Candidate |
| --- | --- | --- | --- |
| S1 Facade's own time, p50 / p95 (fake CLI) | Linux reference | 26.2 / 30.5 ms | 19.2 / 22.0 ms |
| S1 Facade's own time, p50 / p95 (fake CLI) | Windows | 45.3 / 77.4 ms | 21.6 / 35.2 ms |
| S1 delivered and submitted, real CLIs, p50 | Linux | Claude Code 205, Codex 123, Pi 110, OpenCode 192, Antigravity 222, Muse 279, Devin 146, Kiro 188, Oh My Pi 180, Qoder 176, Grok Build 127, Copilot 296 ms | Claude Code 134, Pi 25, OpenCode 110, Antigravity 47, Muse 144, Devin 42, Kiro 64, Oh My Pi 70, Qoder 149, Copilot 289 ms; Codex and Grok Build TBD |
| S2 Remote send, connection open | Linux to Linux, 150 ms | 263.5 ms | 255.4 ms |
| S3 Echo, p95 | Linux reference / Windows | 4.1 / 13.2 ms | 4.3 / 4.2 ms |
| S3 Echo, remote | Linux to Linux, 150 ms | 1.01 round trips + 1.6 ms | 1.01 round trips + 1.6 ms |
| S4 Cold connect, `list --machine`, 150 ms | Linux to Linux | ssh + 779 ms (explicit home), ssh + 1538 ms (default home) | ssh + 192 ms, ssh + 194 ms |
| S4 Cold connect, real route of about 100 ms | Linux to Linux | ssh + 579 / 971 ms | ssh + 303 / 226 ms |
| S5 Agent start, Facade's extra, p50 | Linux reference / Windows | 227 / 263 ms | 31 / 273 ms |
| Queries `list` / `status` / `screen`, p50 | Linux reference / Windows | 7.0 / 7.3 / 5.6 ms; 33.2 / 36.4 / 31.9 ms | 3.9 / 5.6 / 4.1 ms; 14.5 / 20.0 / 14.7 ms |
| R1 Idle, one agent | Linux reference / Windows | 22.2 MB (PSS), CPU 0.0% / 9.1 MB (private working set) | 22.2 MB, CPU 0.0% / 9.1 MB |
| R2 Per agent | Linux reference / Windows | daemon +0.3 MB, relay 0.2-0.8 MB / daemon +0.3, relay 0.8, OpenConsole 1.6 MB | unchanged |
| R3 100 printing agents, 12 minutes: message p95 / p99 / max | Linux reference | 173.5 / 1,516 / 3,602 ms | 159.7 / 167.6 / 186.8 ms |
| R3 peak memory / threads; 30 s after the flood | Linux reference | 365.8 MB / 302; 34.5 MB | 206.4 MB / 71; 37.1 MB |
| R3 message p95 / max; peak / after | Windows | 145.5 / 300.2 ms; 224 / 15 MB | 178.1 / 326.9 ms; 197 / 14.5 MB |
| R4 Accelerated load | three systems | not measured | TBD |

### What changed in this version

- **Wait before Enter.** Facade waited 80-250 ms after a draft showed before pressing Enter, by rule, never
  measured. Each real CLI was measured on Linux, macOS and Windows, 50 sends per value, with zero swallowed Enters
  and one Enter per message required, on quiet and on busy machines: Claude Code, Codex, OpenCode, Pi, Antigravity,
  Devin, Kiro and Oh My Pi need no wait; Qoder 80 ms; Muse 120 ms (Windows needs more than 80); Grok Build keeps
  80 ms (its stable build on Windows swallowed or repeated a submission at 40 ms or less).
- **Cold connect.** The bootstrap and the first machine-protocol frames go with the first SSH input; a peer
  running the same build serves at once; the remote login reader is remembered, so a machine added without
  `--home` no longer needs a separate SSH connection to identify its system.
- **Agent start.** A CLI whose state is read from its screen is Idle as soon as its rule sees a usable input,
  instead of 200 ms later.
- **Local send.** Four commits per message instead of six: a draft's revocation joins the next paste grant, and a
  Shell send's route joins its inbox entry. The commits the guarantees need stay.
- **Cold connect on machines with history.** A new route's agents watch starts after the first foreground reply,
  or after 500 ms when nothing is waiting, so a large snapshot of ended agents no longer delays the first command;
  with a reply still pending, the watch waits for it, at most 3 seconds.
- **Many printing agents.** At most two screen checkpoints are written at once, and the daemon's blocking pool is
  64 threads with idle threads retired after a second on every platform. 0.0.2's Linux package fell to about a
  dozen messages a minute, each 1.5-3.6 s, when 100 printing agents checkpointed together; the candidate kept
  message p99 under 170 ms with 71 threads instead of 302.
- **Resuming saved sessions.** `facade resume --local` reads a Claude Code transcript's title records without
  parsing every line: 58% faster on a 200 MB project on Windows, the same output.
- **Deliveries under load.** Found by the real-CLI ramps and fixed: Codex's and OpenCode's submissions confirmed
  across the console's lost paints on Windows; Muse Code's Enter taken as a newline; Grok Build 1.0.97 on Windows
  typed key by key with Alt+Enter line breaks instead of a paste it could split; a failed delivery whose input box
  is already empty releases the next message, and Facade's own unsent text no longer blocks the next one.

### Known limits

- A cold connect is still about 0.3 round trips over the target of ssh + one round trip, spread over the remote
  shell's start and process starts.
- `list_agents` from MCP takes about 18 ms on Linux: each call reads the CLI inventory through a login shell. It is
  not on a core flow and stays as it is.
- On Windows the candidate's R3 message p95 was 178 ms against 0.0.2's 145 ms in one run each, with no spike at the
  checkpoints; repeated alternating runs decide whether the shared thread limit costs anything there.
- Grok Build 1.0.97 on Windows reads typed keys about 50 ms apart on a fully loaded machine, so a message longer
  than about 500 characters cannot be typed within the 29.5-second delivery limit there; the delivery fails clearly
  and Facade clears its own unsent text.
- Under heavy load Facade sometimes cannot read a recipient's input line (one Oh My Pi agent of 100 on a busy
  6 vCPU machine). It then types nothing and withdraws the message at its deadline, so the sender is told it was
  not delivered and nothing is duplicated; the sender is not told why.
- Agent start on Windows stays about 270 ms over the CLI's own start: most of it passes before the CLI starts
  Facade's relay, in Windows process creation.
- **Linux file-watch limit.** Each Linux user may open 128 inotify instances by default
  (`fs.inotify.max_user_instances`). Idle real CLIs hold 0-6 each (Antigravity 6, Copilot 4, OpenCode 3, Grok
  Build 3, Codex 2, Kiro 2, Claude Code 1, Qoder 1; Pi, Oh My Pi, Devin and Muse Code none), so about 78 agents of
  the mix used here fit on a default system. Past that, a CLI that cannot open one may never draw; Facade reports
  that its tools did not connect within 30 seconds of its start. To run more, raise the limit, for example
  `sysctl fs.inotify.max_user_instances=1024`.
- **Oh My Pi started many at once.** Oh My Pi keeps its own SQLite database in the user's home. When several of
  its agents start in the same moment, it can report "database is locked" while loading its MCP servers, so it runs
  without Facade's tools; Facade then shows the agent in Error because its tools did not connect. Restarting that
  agent is enough.

## Reference

### Machines and networks

| Role | Machine |
| --- | --- |
| Linux reference | Cloud VM, 4 vCPU (shared-core family), 16 GB, Ubuntu 24.04 |
| Remote initiator and fixed-delay routes | Cloud VM, 6 vCPU, 32 GB, Ubuntu 24.04; a network namespace with its own sshd and netem delays of 30, 120 and 150 ms round trip |
| Remote target, real network | Cloud VM, 2 vCPU, 8 GB, CentOS Stream 10, about 100 ms from the initiator |
| Windows | Windows 11, 8 cores and 16 threads, 40 GB, on the LAN, signed packages |
| macOS | Apple M5, 32 GB |

Machines are named by role only. Round trips are ping medians in the same period; on public routes the TCP path
the SSH session uses can be several ms faster than ping, so both are recorded.

### Method

- **Builds.** Public numbers come from release packages (signed on Windows). Breakdowns come from measurement
  builds: `cargo build --release -p facade -p facade-relay --features facade/perf,facade-relay/perf`, whose totals
  must match the release package's within noise.
- **The fake CLI.** `facade-fakecli` stands in for a real CLI under that CLI's program name and rule (release
  packages carry no rule for the fake CLI); it logs when it reads input and draws frames, on the same clock as
  Facade's records, so its own time can be subtracted.
- **Controls.** Process start: the same executable's `--version`. Local IPC: a hello on a new daemon connection.
  Echo: the fake CLI alone in a terminal. Start: the CLI alone until its input draws. Cold connect: `ssh` with the
  saved options, the same login shell, printing a marker. Remote cells subtract the paired local cell and the
  route's round trip.
- **Samples.** 100-200 per cell where the spread is small, more where p95 is noisy; three interleaved batches;
  failures and timeouts kept. Percentiles are nearest rank with exact order-statistic 95% intervals.
- **Real CLIs.** Each CLI's cheapest model, one-word prompts, in isolated Facade homes; configuration files are
  compared before and after, and only what the run added is removed.

### Running them

```sh
# Local suites against an installed build, from framework/
cargo run --release -p facade-scenarios --bin facade-stress -- --suite core --bin-dir <install>/framework/bin --out <dir>
cargo run --release -p facade-scenarios --bin facade-stress -- --suite scale --bin-dir <install>/framework/bin --out <dir> --r3-cooldown 600
cargo run --release -p facade-scenarios --bin facade-stress -- --suite stress --bin-dir <install>/framework/bin --out <dir>
# Remote and cold-connect cells, from a manifest of routes
cargo run --release -p facade-scenarios --bin facade-perf-remote -- <manifest.json> --out <dir>
# Lab machines: users, builds, installs, fixed-delay routes
sh scripts/perf/lab.sh <lab.env> <command>
```

Each run writes `samples.jsonl`, `summary.json`, `table.md` and `manifest.json` (build, package hash, machine
role, hardware, load, round trips, CLI versions). `--summarize <dir>` and `--compare <summary> <baseline>`
recompute and compare.

### Measurement records

The breakdowns cited on this page (commits per message, where start and cold-connect time goes, threads under
load) come from measurement builds' marks and counters, summarized in each run's `summary.json`.

### Earlier baseline: the 0.0.2 acceptance round

Measured in the PR3 acceptance round on 2026-11-30, on the fleet [acceptance](acceptance.md#the-fleet) describes,
with 0.0.2's CI packages; how R5 takes the numbers is in
[R5 performance and stability](acceptance.md#r5-performance-and-stability). It is kept for comparison: its cold
connect (about 20 round trips) and its missing Windows numbers are answered by the results above.

```mermaid
flowchart LR
    M["Mac<br/>Shell commands"] -->|"one-way, held machine connect<br/>RTT 28-148 ms"| U["US VM"]
    M --> E["EU VM"]
    M --> A["Asia VM"]
    U <-->|bidirectional| E
    U <-->|bidirectional| A
    E <-->|bidirectional| A
```

#### Builds

| Build | Source | Used for |
| --- | --- | --- |
| `0.0.2+framework.1796043275.62b1636a1` (CI package) | tree of `16b44e42b` | Fleet setup, R1 launch, latency sets, soak to T+90 minutes |
| `0.0.2+framework.1796047808.d84993cb0` (CI package) | tree of `cad731cb1` | The takeover at T+90 minutes and the soak from T+90 to T+120 minutes |
| `0.0.2+framework.1796050954.5c84e2af4` (CI package) | `08ed1ec22` and docs | The final R1 launch |

#### Network

Round-trip times (ICMP) between the fleet's machines: Mac to US 28 ms, to Asia 118 ms, to EU 148 ms; US to Asia
93 ms, US to EU 147 ms, EU to Asia 264 ms. The latency sets' medians were US 29.9 ms, Asia 119.3 ms and EU 149.5 ms.

#### Latency

Medians over latency sets 2 and 3: warm, with each `machine connect` held, Shell on the Mac.

| Operation | Mac | US | Asia | EU | Remote minus local |
| --- | --- | --- | --- | --- | --- |
| `send -w` | 100 ms | 133 ms | 236 ms | 262 ms | 1.08-1.14 RTT, residual 3-17 ms |
| Attach echo | 3.3 ms | 35.5 ms | 124.9 ms | 153.2 ms | 1.00-1.07 RTT, residual 0.4-2.3 ms |
| `list --machine` | 14 ms | 43 ms | 141 ms | 169 ms | 0.97-1.06 RTT, residual -1 to +8 ms |
| `list` (all machines) | 169 ms | | | | the slowest RTT plus 20 ms |
| `start -d` (the command) | 17 ms | 67 ms | 255 ms | 189 ms | 1-2 RTT |
| `start -d` to Idle | 0.55 s | 0.70 s | 1.55 s | 1.19 s | includes each machine's own CLI start, not separated |

**Cold connect.** After the idle connection closed (measured when sessions closed after 30 idle seconds; they now
stay 10 minutes) and with the remote daemon running, the first
`send -w` took 0.78 s to US, 2.6 s to Asia and 2.95 s to EU: about 20 round trips plus 0.2 s. This cost is accepted for
0.0.2.

**Launch.** All 12 CLIs started with Shell `start -d` from the home directory, remote ones with `--machine`, and
were Idle within 0.7-10 s on the first build and 0.6-7.6 s on the final one. One Claude Code agent started one agent
per machine with MCP `start_agent` and asked 15 agents "1+1"; all 15 replied in 41 s.

#### Resources

| What | Measured |
| --- | --- |
| Daemon CPU, 15-minute quiet window after the last agent stopped working | 0.05 % Mac, 0.00 % US, 0.11 % Asia, 0.00 % EU |
| Keeper CPU | about 0 % on every machine |
| Keeper RSS | 4.3-5.0 MiB, flat |
| Daemon RSS | about 12 MiB, rising to 26-30 MiB when agents start, then flat |
| Daemon RSS after a restart or takeover | settles at 23-27 MiB |

#### Soak and faults

A two-hour soak (7,380 s) ran every CLI on every machine, with these faults:

| When | Fault | Result |
| --- | --- | --- |
| T+30 min | The EU VM isolated for 120 s | `list` returned in 10.4 s with a warning for EU while the other machines answered at once; a send during the cut failed clearly ("result unknown", not saved, so no ghost delivery); the send after the cut was delivered in 3.3 s; the held `machine connect` ended with a reconnect hint; no agent's process changed. Replies from EU then failed for about 9 minutes, fixed in `08ed1ec22` |
| T+60 min | The US daemon killed with SIGKILL | The keeper started a new daemon within 1 s; no agent's process changed; `list` took 0.64 s and a send 0.57 s. Idle Muse Code stopped taking messages, fixed in `be1f47d1c` |
| T+90 min | All four machines taken over by a newer build | Mac 1.0 s, VMs 0.7-5.6 s including upload; every agent kept its process; an Attach stayed open through it; sends during it were delivered; held connects ended and were reopened |

Messaging rounds, with Shell `send -r` to every agent, returned 11/12, 9/12, 15/16, 15/16 and 14/16 replies. Every
message was delivered; the missing replies were the routing and Muse Code findings above, and model mistakes. A ring
of 12 agents across all machine pairs returned 10/12; both misses were on the models' side.

#### After the fixes

| Fix | Measured on the fleet |
| --- | --- |
| Replies after a reconnect (`08ed1ec22`) | Cut 60 s and reconnect: the EU reply arrived in 4.9 s; a second session check took 2.6 s |
| Muse Code after a restart or takeover (`be1f47d1c`) | Delivered 0.28 s after a takeover and 0.28 s after a daemon kill |
| Oh My Pi after a restart or takeover (`28479902e`) | Delivered 0.53 s after a takeover and 0.54 s after another kill |

#### Where the numbers come from

- **Latency.** Each operation was sampled in warm sets from the Mac's Shell; the table gives the medians of sets 2 and
  3. Remote minus local is expressed in the measured RTT of that path, with the residual left over.
- **Resources.** CPU and RSS of the daemon and keeper were sampled on every machine through the soak; fault windows
  are kept apart from quiet windows.
- **Raw data.** The samples, launch logs and fault timelines are kept with the round's evidence, outside the
  repository.

### Updating this page

1. Run the local suites on the Linux reference, macOS and Windows, and the remote cells, on the candidate's
   packages, with the 0.0.2 numbers above as the baseline.
2. Replace the candidate column; keep each change's cause in "What changed".
3. Name machines by role only; never write their addresses, host names or accounts.
