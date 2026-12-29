# Performance

## Guide

How fast Facade Framework is and what it costs, measured the same way on macOS, Linux and Windows: the primary
numbers, how each is taken, the machines and networks, what changed in this version, and how to reproduce them.
Real-device acceptance, which runs these measurements on a candidate, is in [acceptance](acceptance.md); the test
layers are in [testing](testing.md).

### What is measured

The S-series measures ordinary send, attach, connect and start operations. Facade's own time subtracts the network
round trips, the CLI's own work, process start, the measured wait before Enter, and the commits that delivery
guarantees require. A paired control measures that floor on the same machine at the same time. The R-series floods
and the real-CLI ramps and soaks below report elapsed time and resources under sustained load.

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

Values are medians unless the metric specifies a different percentile. The 0.0.2 column uses the released package.
The candidate column reports the measured PR4 packages.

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
| R3 100 printing agents, 12 minutes, send p95 range across three runs | Windows | 125.1–126.2 ms | 124.4–124.6 ms |
| R4 Accelerated load | three systems | not measured | TBD |

### Saved Unix cold connect in 0.0.4

The released Linux x64 musl 0.0.3 package (`05c12ec94`) and the CI candidate from run `46962183480`
(`67a0a8468`) were checked against their package checksums and build stamps. Each pair compares a cold
`facade list --machine` with awake daemons and an empty roster against a fresh system SSH login using the
same options and login profile. The runs alternate which command starts first and compare the builds in the
same period. The extra time is the difference between commands within a pair.

The fixed-delay route ran between namespaces on a two-vCPU Linux host. Each build completed 24 pairs at each
delay. The measurement build used the candidate's source and musl target with `facade/perf,facade-relay/perf`.

| RTT setting | 0.0.3 extra p50 / p95 | Candidate extra p50 / p95 | Measurement build extra p50 / p95 | Candidate extra less TCP RTT, p50 |
| ---: | ---: | ---: | ---: | ---: |
| 30 ms | 54.9 / 60.0 ms | 50.6 / 57.3 ms | 53.0 / 56.7 ms | 20.6 ms |
| 120 ms | 191.3 / 195.6 ms | 131.1 / 134.8 ms | 133.0 / 137.0 ms | 11.0 ms |
| 150 ms | 220.5 / 227.4 ms | 161.3 / 166.2 ms | 162.7 / 168.9 ms | 11.1 ms |

The median savings across interleaved rounds were 3.7, 59.7 and 59.0 ms. Their 95% intervals were −1.1 to
6.7 ms, 57.9 to 61.3 ms and 57.4 to 62.5 ms. The shorter route gives the profile and version probe less time
to run before stdin arrives. In the measurement build, the bootstrap reported its version about 22 ms and
51 ms ahead of `ready` at 120 and 150 ms. At 30 ms, the version report and `ready` arrived together.

The public route completed 32 pairs per build in each direction at a ping median of 104–105 ms.

| Direction | 0.0.3 extra p50 / p95 | Candidate extra p50 / p95 | Candidate extra less TCP RTT p50 |
| --- | ---: | ---: | ---: |
| Toward the two-vCPU host | 169.9 / 282.2 ms | 115.3 / 220.2 ms | 13.9 ms |
| Reverse | 132.7 / 432.7 ms | 114.1 / 406.3 ms | 12.4 ms |

Wall-clock list medians were 1,591.7 and 1,573.1 ms in the first direction and 1,600.2 and 1,614.2 ms in
reverse. The 95% intervals for the median paired savings spanned zero in both directions.

### 100 agents starting at once in 0.0.4

On 2026-12-04 the final 0.0.4 package started 100 agents together, 25 each of Claude Code 2.1.335, Codex 0.172.0,
OpenCode 2.1.4 and Pi 1.6.1, on a six-core, 32 GB Linux VM in four runs. All 100 were ready in 44 to 52 seconds,
and 47 to 57 of them within 30 seconds. FW-196 in the [0.0.4 change register](../changes/0.0.4.md) records these
runs and the limiter trials that set the queue at 32 starts (START-63). A start-only flower plan repeats the
measurement: [Many agents starting at once](#many-agents-starting-at-once).

### Real-CLI ramps and soaks

The macOS, Windows and Asia ramps on 2026-12-02 used build `6013b95b7` in isolated Facade homes. The Windows
package was signed and came from CI run `46808347083`. The Windows mix was Claude Code and Codex, capped at five
each per level, plus Devin and Muse Code. The Asia retry used Devin and Muse Code. The counts below describe the
measured machines and CLI mixes.

MCP `send_message` returns when queued, so admission to confirmation measures user-facing delivery, and the
driver's burst timings also include waiting for one of 16 in-flight delivery calls on its single connection.
[Daemon API](../spec/interfaces/daemon-api.md)

| Machine and level | Initial sends confirmed | Admission-to-confirmation p95 s | Driver burst p95 s | Attach echo p95 ms |
| --- | ---: | ---: | ---: | ---: |
| macOS 50 | 48 | 2.37 | 2.96 | 12.5 |
| macOS 100, 102 started | 97 | 1.24 | 2.73 | 44.7 |
| macOS 150 | 141 | 5.96 | 8.78 | 79.1 |
| Windows 50 | 50 | 11.69 | 13.38 | 301 |
| Windows 100 | 100 | 20.60 | 45.94 | 83 |
| Windows 150 | 150 | 32.93 | 118.86 | 311 |

- **macOS.** The highest clean level was 102 load agents. At 150, the later simultaneous-sender phase failed to open
  14 connections at the test driver's 256-descriptor ceiling. The initial sends and one-to-all fanout settled.
  Facade used 321 MiB idle and peaked at 356 MiB, with 14 daemon threads at that level. The machine peaked at
  24.1 of 32 GiB with zero swap. The 30-minute hold at 102 recorded 36 account quota findings, five Qoder startup
  exits after refused connections to its model-list service, and one Facade delivery that remained unconfirmed
  after writing the Qoder draft and Enter.
- **Windows.** The highest clean level was 100. At 150, the driver's attach observer missed one of 2,613 echoes.
  The native screen journal shows the key rendered, and the attached redraw time is unknown. CPU reached 100%,
  the lowest available memory was 11.7 GiB, and Facade peaked at 248 MiB. The prior L50 run reached 63.9 of
  67.9 GiB committed. In this run, the 150-message burst filled the 16 call slots and took 112 s to admit the
  last send. The macOS run hit the same 16-call limit and admitted 141 messages in 8.4 s.
- **Asia Linux.** The 2-vCPU, 8 GB VM cleared 50 load agents. One Devin was waiting at its native approval prompt,
  and all 147 sends across the three phases for the other 49 agents succeeded. The initial burst p95 was 4.43 s,
  echo p95 was 62 ms, and Facade peaked at 74 MiB. The ramp stopped during the 100-agent startup after 90 load
  agents and the probe had started, with about 96–128 MiB available and zero swap.
- **EU Linux.** The 25-agent soak confirmed 6,882 sends. The 813 records the driver missed all appeared once in
  OpenCode's native SQLite store. All 2,695 Codex prompts were present, including those from the 11 agents that
  later hit account limits. One separate Oh My Pi send was withdrawn.

### Windows paired floods

Three pairs alternated the released `0.0.2` package with signed CI `46808347083` (`6013b95b7`). Each arm ran
100 synthetic flooders for 720 seconds with a quiet synthetic CLI using the Grok Build input rule, followed by
60 seconds of cooldown. The six arms recorded 10,162 sends and 50,810 echo samples with zero failures.

| Pair | 0.0.2 send p50 / p95 / p99 ms | 6013b95b7 send p50 / p95 / p99 ms | 0.0.2 echo p50 / p95 / p99 ms | 6013b95b7 echo p50 / p95 / p99 ms |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 115.4 / 125.7 / 128.3 | 113.3 / 124.4 / 127.6 | 2.6 / 4.2 / 4.8 | 2.7 / 4.3 / 5.0 |
| 2 | 115.2 / 125.1 / 128.3 | 113.7 / 124.6 / 128.0 | 2.6 / 4.2 / 4.9 | 2.9 / 4.5 / 5.1 |
| 3 | 116.3 / 126.2 / 129.4 | 113.0 / 124.6 / 127.2 | 2.7 / 4.3 / 5.0 | 2.7 / 4.4 / 5.0 |
| Range | 115.2–116.3 / 125.1–126.2 / 128.3–129.4 | 113.0–113.7 / 124.4–124.6 / 127.2–128.0 | 2.6–2.7 / 4.2–4.3 / 4.8–5.0 | 2.7–2.9 / 4.3–4.5 / 5.0–5.1 |

An earlier comparison of two signed revisions recorded send p95 and maximum of 145.5 and 300.2 ms in the first
run and 178.1 and 326.9 ms in the second. Their memory peaks were 224 and 197 MB, with 15 and 14.5 MB after the
flood. In the three pairs above, send p95 fell by 1.3, 0.5 and 1.6 ms.

### What changed in this version

- **Wait before Enter.** Facade waited 80-250 ms after a draft showed before pressing Enter, by rule, never
  measured. Each real CLI was measured on Linux, macOS and Windows, 50 sends per value, with zero swallowed Enters
  and one Enter per message required, on quiet and on busy machines: Claude Code, Codex, OpenCode, Pi, Antigravity,
  Devin, Kiro and Oh My Pi need no wait; Qoder 80 ms; Muse 120 ms (Windows needs more than 80); Grok Build keeps
  80 ms (its stable build on Windows swallowed or repeated a submission at 40 ms or less).
- **Cold connect.** The first SSH stdin carries the machine hello and initial table, and an exact-build peer
  serves immediately. The remembered login reader lets a saved machine added without `--home` use one SSH
  login. In 0.0.4 the saved Unix bootstrap goes in the SSH exec command. The remote login profile and
  version probe can run while OpenSSH waits for the channel window to allow stdin. In the 150 ms baseline,
  Facade queued stdin 0.64 ms after spawning SSH. OpenSSH started with a zero send window and received its
  update 151.5 ms after sending exec. The remote reader began the login profile after 152.0 ms, followed by
  14.7 ms in the profile and 7.2 ms from bootstrap start to the `machine serve` exec.
- **Agent start.** A CLI whose state is read from its screen is Idle as soon as its rule sees a usable input,
  instead of 200 ms later.
- **Local send.** Four commits per message instead of six: a draft's revocation joins the next paste grant, and a
  Shell send's route joins its inbox entry. The commits the guarantees need stay.
- **Cold connect on machines with history.** A new route's agents watch starts after the first foreground reply,
  or after 500 ms when nothing is waiting, so a large snapshot of ended agents no longer delays the first command;
  with a reply still pending, the watch waits for it, at most 3 seconds.
- **Many printing agents.** At most two optional screen checkpoints are written at once, and the daemon's blocking
  pool is 64 threads with idle threads retired after a second on every platform. 0.0.2's Linux package fell to about a
  dozen messages a minute, each 1.5-3.6 s, when 100 printing agents checkpointed together; the candidate kept
  message p99 under 170 ms with 71 threads instead of 302.
- **Resuming saved sessions.** `facade resume --local` reads a Claude Code transcript's title records without
  parsing every line: 58% faster on a 200 MB project on Windows, the same output.
- **Deliveries under load.** Found by the real-CLI ramps and fixed: Codex's and OpenCode's submissions confirmed
  across the console's lost paints on Windows; Muse Code's Enter taken as a newline; Grok Build 1.0.97 on Windows
  typed key by key with Alt+Enter line breaks instead of a paste it could split; a failed delivery whose input box
  is already empty releases the next message, and Facade's own unsent text no longer blocks the next one.

### Daemon sizing in 0.0.4

The daemon uses two Tokio workers on macOS, Linux and Windows. In a 720-second Linux scale test
with 100 agents printing, the workers were busy for 14.73% and 14.78% of the steady interval.
A linear extrapolation of the busier worker reaches saturation at about 677 agents at the same
work per agent. Total daemon CPU includes terminal I/O and blocking work.

To recheck, run `facade-stress --suite scale --only r3 --flooders 100 --flood-seconds 720`.
For each worker, sample Tokio's `RuntimeMetrics::worker_total_busy_duration` after the first
15 seconds of the flood and again at its end. Divide the difference by elapsed wall time. Record
total daemon CPU, memory, and the send and echo tails in the same window.

The daemon uses a 2,000 KiB SQLite page-cache target on macOS, Linux and Windows. Each daemon has
one write connection and one cache shared by its agents. The paired scale trials change the cache
target with the worker count and blocking policy held fixed. [Storage](../spec/interfaces/storage.md#rules)

Each platform's sizing trials held its native I/O and startup mechanisms fixed. The architecture records the
parameters for those mechanisms. [Native process and I/O parameters](../islands/architecture.md#native-process-and-io-parameters)

### 100 agents starting at once in 0.0.5

The hour below began by starting its 100 seats together, under conditions that differ from those of 0.0.4's 44 to 52
seconds above. It ran on the US VM (6 vCPUs, 32 GB) with a 0.0.5 candidate package (`42e85785f`) and 25 seats each of
Claude Code 2.1.335, Codex 0.172.0, OpenCode 2.2.0 and Pi 1.6.1; the 0.0.4 runs used OpenCode 2.1.4, on a six-core, 32
GB Linux VM that their record does not name. The candidate lacks four later changes of the release, and none of them
reaches these seats: FW-309, FW-310 and FW-311 change how Copilot's, Muse Code's and Grok Build's screens are read, and
FW-312 how a message that ends in a line break is submitted on Windows. Since FW-282, a machine allows two starts in
progress for each core the daemon can use, at most 32 (START-63): 12 on this VM, where 0.0.4 allowed 32. The seats
reached a model through the suite's gateway and made no model request before their opening turn.

All 100 were ready 86.9 seconds after the first start, and none went into Error before it was ready. The six cores were
at 95% or more for 85 of those seconds. The daemon log splits the time. The 100 start requests were made within 0.27
seconds. Each start then waited for a place in the queue: the daemon started its CLI 38.7 seconds after the request at
the median and 79.0 at most. From its process start, a CLI listed Facade's tools in 10.9 seconds at the median and 21.4
at most: Pi 7.0, Claude Code 9.9, Codex 11.9 and OpenCode 14.1 seconds at the median. The last seat's CLI began 79.1
seconds after the first request and listed its tools 7.3 seconds later.

The same VM with the same four CLI versions has earlier starts of 100 seats to set beside this one:

| Package | Starts at a time | Model | Runs | All 100 ready | Seats in Error before ready |
| --- | ---: | --- | ---: | --- | --- |
| 0.0.4, 2026-12-05 | 32 | not reachable | 4 | 64.8-66.8 s | 13-19 in each run, all Codex |
| 0.0.5 before FW-282 (`a2745d69c`), 2026-12-05 | 32 | not reachable | 4 | 66.1-68.4 s | 15-19 in each run, all Codex |
| 0.0.5 candidate (`42e85785f`), 2026-12-06 | 12 | through the gateway | 1 | 86.9 s | none |

This is FW-282's trade. With 12 starts at a time on six cores, the last of 100 seats was ready later in this run, and no
seat was marked in Error. With 32 at a time, 0.0.4 had all 100 ready sooner on the same VM, and in every run 13 to 19
Codex seats were marked in Error while their CLI was still starting. A start leaves the count once it settles, which can
come before its tools connect, such as while Claude Code asks whether to trust its folder; at most 17 seats were between
their CLI's start and the listing of their tools at the same time.

### Daemon memory over an hour of real-CLI load in 0.0.5

FW-265 in the [0.0.5 change register](../changes/0.0.5.md) asks whether the daemon's memory keeps growing under a steady
load of real CLIs. The same 0.0.5 candidate for Linux x64 (`42e85785f`, the static musl build of Extension checks run
47720944890) ran on the US VM (6 vCPUs, 32 GB, no swap, Ubuntu 24.04) on 2026-12-06. Its 100 seats, the start above,
passed 10 flowers among them for 3,600 seconds, from 17:29:05 to 18:29:05 PST, and each CLI called
deepseek-v4.1-flash-1017 through the suite's gateway. The suite sampled the daemon's and keeper's PSS every second. The
first 600 seconds of the load were warm-up, and the memory verdict reads the last 30 minutes.

| | Final package, one hour |
| --- | --- |
| Messages confirmed | 12,233; none lost, unconfirmed, misdelivered or doubled; all in the recipients' session records |
| Handoff p50 / p95 / max | 0.06 / 0.30 / 1.25 s |
| Daemon PSS, ten-minute medians | 65.9, 68.0, 69.0, 69.3, 69.5, 69.7 MiB |
| Daemon PSS, ten-minute slopes | 0.153, 0.202, 0.041, 0.047, 0.016, 0.026 MiB a minute |
| Daemon PSS, minute 10 to minute 60 | 66.67 to 69.74 MiB, +3.07 MiB |
| Daemon PSS, last 30 minutes | +0.64 MiB from minute 30 to 60; +0.66 MiB at the least-squares slope; tolerance 2 MiB |
| Keeper PSS | 2.69 MiB throughout |
| Facade's peak | 23% of a core, 100 MiB; no daemon or keeper replacement |
| Host CPU in the load, 1 s samples | 53% median, 80% p95, 99.7% at most; never 95% for 60 s |
| Model calls through the gateway | 23,591, 23,551 of them forwarded; none refused with 429 |
| Samples | 3,599, at most 1.007 s apart |
| Stop | accepted in 0.05 s; the last agent process ended 10.2 s later |
| Suite's verdict | `failed: daemon PSS grew persistently; heap cause not established` |

FW-265 reads the last 30 minutes of the load, after ten minutes of warm-up. Its tolerance is 0.5 MiB for the keeper and,
for the daemon, the larger of 2 MiB and 1% of its PSS at minute 30: 2 MiB here. Over those 30 minutes the daemon's PSS
rose 0.64 MiB from the sample at minute 30 to the one at minute 60, and 0.66 MiB at the least-squares slope of the 30
minutes. Both are within the tolerance, so no trend was detected in the last 30 minutes; the keeper's PSS stayed at 2.69
MiB. From minute 10 to minute 60 the daemon's PSS rose 3.07 MiB, from 66.67 to 69.74 MiB, more than the tolerance, and
its ten-minute slopes were all positive, smaller in the last 20 minutes than in the first 20. The suite's verdict for
the hour was failed, as the daemon's PSS grew in every window, and it did not establish the cause in the heap. FW-265 is
Deferred in the change register. On 2026-12-05, on the same VM, a build that had FW-272 and FW-285 had the daemon's PSS
rise from 95 to 313 MiB over 27 minutes of load, in the suite's five-second samples, still rising when the load ended.

The first attempt on the same package and VM, at 17:13 PST, stopped 61 seconds after its observation began, before its
load: the suite's CPU line, which then counted every phase but the stop, saw the six cores at 95% or more for 60
seconds while the seats were still starting. 53 seats were ready, no model request had been made, and the suite began
its stop 41 seconds later, once every queued start had returned. For the hour above, the suite was built from
`42e85785f` with one change: its CPU line counts only the samples of the load, as its handoff line does, and the CPU
of every phase is still recorded. The hour would have stopped if its seats had not all been ready within 600 seconds.

An earlier comparison on the same VM explains why the Linux package's daemon is built with musl. It is not a result of
the package above: it ran the earlier candidate `ae3afa990`, its seats were the test CLI drawn as Claude Code, and no
model was called. 100 seats passed 10 flowers for 45 minutes on the candidate's static musl package from CI, and for 25
minutes on the same source built on the VM with glibc.

| | musl package | glibc build of the same source |
| --- | --- | --- |
| Load | 45 min | 25 min |
| Daemon PSS, five-minute medians | 69.7-70.0 MiB throughout | 87.3, 88.7, 89.6, 90.1, 90.6 MiB |
| Change in the last window | +0.38 MiB over minutes 30-45, span 0.50 MiB | +1.55 MiB over minutes 10-25, 0.10 MiB a minute |
| Anonymous PSS | 57.2-57.5 MiB | 74.8-78.1 MiB |
| Keeper PSS | 2.74 MiB | 3.28 MiB |
| Daemon PSS 30 s after the stop | 30.7 MiB | 80.9 MiB |
| Messages confirmed | 389,144; none lost, unconfirmed, misdelivered or doubled | 243,616; the same |

The musl daemon held its memory flat from the first five minutes. The glibc build of the same code held more, still
grew slowly at 25 minutes with falling ten-minute slopes (0.33, 0.11 and 0.08 MiB a minute), and kept most of it after
the stop. Since the same code stays flat on musl, the glibc growth is most likely memory its allocator holds on to,
not data the daemon keeps. The test CLI drawn as Claude Code ran Claude Code's rule, typist and screen reading for
every seat. Idle processes of a separate Facade 0.0.3 installation shared the VM during that comparison and used about
5 seconds of CPU in all.

### Saved Unix cold connect in 0.0.5

On 2026-12-06 the cold connect of [0.0.4's section](#saved-unix-cold-connect-in-004) was measured again at the 120 ms
setting, on a six-vCPU Linux VM (Intel Xeon at 2.80 GHz, Ubuntu 24.04.5) instead of the two-vCPU CentOS Stream 10 host
that measured 0.0.4. Both builds were measured again on this VM: the released Linux x64 0.0.4 package (`a1553e593`) and
the CI package of `b09f4c153` from run 47735716210, each checked against its package checksums. The only Facade
Framework change between `b09f4c153` and `6b4672f5f` is FW-312, how a message that ends in a line break is submitted on
Windows, which this measurement does not reach. The numbers below compare the two builds with each other, not with the
0.0.4 section's.

The route is a veth pair between two network namespaces with 60 ms of netem delay at each end: 120.0 ms by ping and
120.1 ms over TCP. Each build completed 24 pairs in each of two runs, one pair a round, alternating which command starts
first, with test CLIs only. Unlike 0.0.4's runs, the SSH server was a test sshd in the namespace with its own
configuration and port; both builds were installed in the remote test home before `facade machine add`, as the namespace
has no route out for it to download them; each home's `facade machine link` was ended before the pairs, so that the
session the tool ends is the daemon's own; and the tool was built from `b09f4c153` without its `perf` feature.

| Run | 0.0.4 extra p50 / p95 | Candidate extra p50 / p95 | Candidate extra less TCP RTT, p50 | Median saving (95% interval) |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 127.1 / 128.1 ms | 126.8 / 484.1 ms | 6.7 ms | −0.2 ms (−1.1 to 0.8 ms) |
| 2 | 126.3 / 127.9 ms | 126.9 / 480.0 ms | 6.9 ms | −1.0 ms (−2.4 to 0.6 ms) |

At the median there is no difference: both intervals span zero. A plain SSH login, the control of each pair, took
1,777.8 to 1,778.5 ms at the median with either build, and a listing 1,903.9 to 1,904.9 ms.

The candidate's p95 comes from two listings in each run that took about 350 to 400 ms more than the median. Pauses of
the same size fell on control logins, which do not go through Facade Framework: one in each run, on the candidate's side
in the first and on 0.0.4's in the second. 0.0.4's one first listing in the second run took 541.0 ms more than its
login, against 126.8 to 129.7 ms for the other first listings. Of the 48 empty-roster listings of each build, the
candidate's paused 4 times and 0.0.4's none. The cause of these pauses was not established.

### Agents each machine carries in 0.0.5

FW-264 in the [0.0.5 change register](../changes/0.0.5.md#fw-264--find-each-machines-agent-limit-with-agent-relays)
finds each machine's agent limit. Each machine runs the flower suite at rising numbers of seats, in equal shares of
four CLIs with deepseek-v4.1-flash-1017 behind the suite's gateway, until a stop line or the highest step. One run was
made at each level.

#### Linux VM

On 2026-12-06 the US VM ran 175, 200 and 225 seats, each passing 12 flowers for 180 seconds. The VM has 6 vCPUs (Intel
Xeon at 2.80 GHz) and 32 GB of memory, 32,089 MiB of it usable, with no swap, on Ubuntu 24.04.5. The programs were the
Linux x64 package of `b6c4f1d59`, from Extension checks run 47726206420, with Claude Code 2.1.335, Codex 0.172.0,
OpenCode 2.2.0 and Pi 1.6.1. The package lacks three changes of the release: FW-310 and FW-311, which read Muse Code's
and Grok Build's screens through fields that only their rules set, and FW-312, which changes typing on Windows only.
None of them touches these four CLIs on Linux. The suite was built from `42e85785f`, which differs from `b6c4f1d59` only
in Copilot's rule and its tests. Between levels the run's files were copied off the VM and each seat's Codex temporary
folder, which holds its plugin downloads, was deleted; each level began with at least 22,639 MiB free on the disk.
Memory figures are PSS.

| Seats | Result | All ready | Messages in the load | Handoff p50 / p95 / max | Host CPU in the load, median / peak | Lowest memory available in a sample | Model calls forwarded |
| ---: | --- | ---: | --- | --- | --- | ---: | ---: |
| 175 | complete | 131.6 s | 645 confirmed; none lost, unconfirmed, misdelivered or doubled | 0.06 / 0.27 / 0.74 s | 59.4% / 75.9% | 5,886 MiB | 1,681 |
| 200 | inconclusive: the flowers kept moving for 39% of the load, below the 80% line | 153.9 s | 167 confirmed; none lost, unconfirmed, misdelivered or doubled | 0.10 / 0.20 / 0.24 s | 28.5% / 58.8% | 3,560 MiB | 913 |
| 225 | stopped at the memory line in the opening | 183.1 s | none: no load | none | none | 859 MiB | 640 |

No seat of any level was in Error before it was ready, and no model call met a 429.

At 200 seats the provider stopped answering one OpenCode seat. From 4.5 seconds into the load, each of that seat's four
model calls waited the gateway's 40 seconds without a response and ended as a transport error, and the seat began the
next 1.9 to 6.9 seconds later. 10 of the 12 flowers were delivered to it during the load, each within a second of its
send, and it passed none of them on. They stayed there until the load ended: 61% of the flowers' time in the load. Why
the provider did not answer that seat was not established. The host's CPU was not full: in the load it was busy 28.5% at
the median and 58.8% at the peak, against 59.4% and 75.9% at 175 seats. Facade Framework's handoff was not slow: 0.10
seconds at the median and 0.24 at most. Where the flowers did move, a seat kept a flower 4.3 seconds at the median
before passing it on, and its model calls in that time took 3.9 seconds at the median; at 175 seats, 2.8 and 2.4.

At 225 seats the memory ran out in the opening, the first turn of every seat, with the host's CPU 98.5% busy from the
start's last sample to the stop's. In the stop's sample, taken 3.6 seconds after the memory guard fired with every CLI
process still running, the CLIs held 29,678 MiB of the VM's 32,089: OpenCode 14,115 MiB over 56 seats, about 252 a
seat; Claude Code 9,027 over 57, about 158; Pi 4,298 over 56, about 77; and Codex 2,238 over 56, about 40. Facade
Framework held 175 MiB: the daemon 100, the keeper 2 and the 225 MCP relays 73. In the start's last sample the CLIs held
25,744 MiB and Facade Framework 153, so the opening added 3,934 MiB to the CLIs and 21 MiB to Facade Framework. The
limit is the CLIs' memory, not Facade Framework's.

The memory guard's line is 3,072 MiB available, and it fired at 862 MiB. The guard and the 5-second samples run between
the suite's steps, in each round of the start's watch and each pass of the opening's polling, and the guard records no
reading of its own. The opening's first step gives every seat its opening message and waits until each is delivered;
nothing is checked inside it. At 225 seats the sends of that step ran for 78.6 seconds, and the guard's first check
after it, 94.1 seconds after the first send, found 862 MiB. The last recorded reading before it is the start's last
sample, 5,328 MiB available, taken 0.8 seconds before the first send. The line was crossed some time in the 95 seconds
between; when is not recorded. At 175 and 200 seats the opening's first sample came 62.0 and 79.5 seconds after its
first send. The stop that followed was accepted in 0.33 seconds; the last seat's process ended 13.9 seconds into it and
Facade Framework's services 43.9 seconds into it, with none ended by force.

This VM's limit: 175 seats ran to the end, 200 was inconclusive, and at 225 the memory ran out.

#### Windows desktop

On 2026-12-06 a Windows 11 desktop (build 26300) with 16 logical processors (AMD family 23, model 96) and 40,829 MiB of
memory ran 25, 50 and 75 seats, passing 2, 5 and 7 flowers for 180 seconds, and 75 seats twice more on later packages.
The programs were the Windows x64 package of `b6c4f1d59`, from Extension checks run 47726206420, with Claude Code
2.1.337, Codex 0.174.0, OpenCode 2.2.4 and Pi 1.4.0; the second run at 75 seats used the package of `6b4672f5f`, from
run 47742629265, and the third the package of `e3a62acf6`, from run 47760272134, with the same CLIs. The package of
`b6c4f1d59` lacks FW-310 and FW-311, which read Muse Code's and Grok Build's screens through fields that only their
rules set, and FW-312, which changes how a message that ends in a line break is typed on Windows. No seat ran either of
those two CLIs, and no message of these runs held a line break, so none of the three changes touches them. The suite was
built from `b6c4f1d59` by Framework checks run 47726203319 and ran every run but the third at 75 seats. That run used a
build made on this machine from `92ab700d8` with FW-264's addition to the suite, which starts every Codex seat from a
copy of a given Codex home, and gave each Codex seat a copy of a home that Codex 0.174.0 had already migrated. Memory
figures are private working sets.

| Seats | Package | Result | All ready | Messages in the load | Handoff p50 / p95 / max | Host CPU in the load, median / peak | Lowest memory available in a sample | Model calls forwarded |
| ---: | --- | --- | ---: | --- | --- | --- | ---: | ---: |
| 25 | `b6c4f1d59` | complete | 13.3 s | 150 confirmed; none lost, unconfirmed, misdelivered or doubled | 0.08 / 0.20 / 0.22 s | 6.0% / 34.9% | 27,886 MiB | 373 |
| 50 | `b6c4f1d59` | complete: the flowers kept moving for 82% of the load | 35.9 s | 282 confirmed; none lost, unconfirmed, misdelivered or doubled | 0.08 / 0.20 / 0.21 s | 11.0% / 17.8% | 21,954 MiB | 698 |
| 75 | `b6c4f1d59` | failed in the opening: three Codex openings typed, never submitted | 54.0 s | none: no load | none | none | 17,817 MiB | 212 |
| 75 | `6b4672f5f` | failed in the opening: four Codex openings typed, never submitted | 53.5 s | none: no load | none | none | 16,919 MiB | 216 |
| 75 | `e3a62acf6` | complete | 50.2 s | 365 confirmed; none lost, unconfirmed, misdelivered or doubled | 0.12 / 1.15 / 2.86 s | 23.0% / 99.9% | 15,773 MiB | 923 |

No model call met a 429. Codex seats went into Error before they were ready, each because its CLI's activity could not
be determined within 30 seconds of its start, and each was ready later: none at 25 seats, one at 50, and 15, 14 and 5 of
the 19 Codex seats in the three runs at 75. In the first two runs at 75 every Codex seat started in a new Codex home,
where Codex 0.174.0 migrates five databases before it draws anything. In the 29 seats in Error, the 64 migrations of
Codex's state database took 11.0 to 27.6 seconds in all, Codex wrote its first log row 34.0 to 44.8 seconds after its
start, and in the five seconds before the deadline START-44 found neither 100 ms of CPU time nor 64 terminal bytes. The
daemon reads the same counter as the runs' process samples, the process's user and kernel time from `GetProcessTimes`,
and does not log what it reads. A person's agents share one Codex home, migrated once at its first use (FW-297), so that
wait belongs to this test's setup, and FW-314, which proposed counting a CLI's disk writes as a sign of progress, was
rejected. In the third run no Codex seat migrated at its start, and Codex wrote its first log row 8.6 to 25.6 seconds
after its start; the 5 seats in Error connected their Facade server 36.3 to 38.4 seconds after their CLI started, and
what they waited for was not established.

The suite could not check the CLIs' own sessions on Windows. It compares each session store's canonical path, which
Windows gives with a `\\?\` prefix, with the test stage's plain path, so every store looked outside the stage and every
message's session check came out unknown. The counts above are Facade Framework's records, in which each confirmed
message was seen submitted on its seat's screen.

At 50 seats one of the five flowers stopped at a Codex seat 16 seconds into the load. A second flower reached that seat
4.1 seconds after the first, while Codex was still working on the first. Facade Framework typed it and pressed Enter, as
it does for every message ([open question 21](../spec/messaging.md#inconsistencies-and-open-questions)). Codex showed it
as a message to be submitted after its next tool call, closed its open model call 45 milliseconds after the Enter, and
its next turn passed on only the second flower. The first stayed in that seat's conversation for the last 164 seconds of
the load. The flowers kept moving for 82% of the load, above the 80% line.

At 75 seats the first two runs failed in the opening, the first turn of every seat. All 75 seats were ready after 54.0
and 53.5 seconds, but Facade Framework never submitted the opening message of three Codex seats in the first run and of
four in the second. It typed each message in full. On Windows, Facade Framework types a message into Codex's console
input as key records, and Enter waits for the end of the paste, which ends with the one space added after the message's
last visible character (MSG-33). While 75 agents started, Codex kept its synchronized updates open past the screen's
limit of 150 ms (TERM-57); each time the limit ended one, the screen dropped the paint it saw since the paste, and Codex
prints only the cells that change, so the end of the paste was never proven. The typist's other way to press Enter, once
the message's own draft has shown unchanged for the CLI's settle time (MSG-34), compared the draft with the text byte
for byte, but Codex wraps the opening of 633 characters over six rows, so it never matched. Under load Codex also took
the console keys of the opening slowly: in 5 of the 7 failures the whole draft first showed in the frame read at its
29.5-second deadline (MSG-18), and in the other 2 earlier. Each delivery failed as unconfirmed, with the whole message
in the input box. In the 40.8 and 48.8 seconds before each stop's sample the host's CPU was 96.3% and 91.6% busy. The
messages held no line break, and the later package failed the same way, so FW-312 does not account for it. FW-313 reads
a draft that the CLI wrapped and moves a delivery's deadline on while its draft grows; the package of the third run
holds the first of those two changes, and in that run every opening was submitted. A defect of Facade Framework is not a
limit of the machine, so the first two runs set no limit.

Facade Framework's processes held at most 86.5 MiB at 50 seats, all of them together; the daemon's own peak was 42.8
MiB, the keeper's 1.0 and the 50 MCP relays' 43.1. In the third run at 75 seats they held at most 118.1 MiB, the
daemon's peak 53.2 MiB, the keeper's 1.0 and the 75 relays' 64.0. On this machine the commit charge, the memory Windows
has promised to all processes, nears its limit before the memory available nears the suite's line. The limit, the
physical memory and the page file together, was 43,389 MiB all evening. The commit charge peaked at 18,681 MiB at 25
seats and 29,091 at 50, and at 38,003 and 38,351 in the first two runs at 75, 88% of the limit in the second run's
opening; both of those readings are the stop's sample, taken in the opening, and those runs have no readings from a
load. The third run at 75 peaked at 40,512 MiB, 93.4% of the limit, in its opening, and at 40,422 in its load. Between
25 and 50 seats the commit charge rose about 416 MiB a seat, while the lowest memory available fell about 237 MiB a
seat, from 27,886 to 21,954 MiB. The suite's memory line watches only the memory available. The machine is the owner's
desktop, signed in at its console throughout, and both measures count all of its programs, not the seats alone; the
rates per seat are differences between two levels, which cancel most of that background but not necessarily all of it.

Two estimates follow from those rates; neither was measured. From the 40,512 MiB of the third run at 75 seats, at about
416 MiB a seat, the commit charge would reach its limit near 82 seats. From the 15,773 MiB available at that run's
lowest, at about 237 MiB a seat, the memory available would reach the 3,072 MiB line near 129 seats. This machine's one
page file has a size that Windows manages, 2,560 MiB when checked that evening, on a drive with 211.6 GiB free. Windows
may enlarge such a file, which would raise the limit and the first estimate, but in none of these runs did the limit
move, the third run's 93.4% included.

With this mix this machine carries 75 seats, its limit: the third run at 75 seats ran to the end, with all 365 messages
of its load confirmed and every opening submitted, and its commit charge peaked at 40,512 MiB, 93.4% of its limit, past
the 80% of the limit above which these runs started no larger level.

#### macOS

On 2026-12-07 a Mac with 10 CPU cores and 34.4 GB of memory ran 25, 50, 75 and 100 seats with the macOS arm64 package
of `65738e8a7`. At 25 and 50 seats only the start and the opening were measured, with no load after them.

| Seats | Result | All ready | Messages in the load | Handoff p50 / p95 / max |
| ---: | --- | ---: | --- | --- |
| 25 | start and opening only | 4.3 s | none: no load | none |
| 50 | start and opening only | 8.1 s | none: no load | none |
| 75 | stopped early at the level's request cap | 11.3 s | 649 of 649 confirmed | not recorded |
| 100 | complete, 180 seconds | 16.7 s | 666 confirmed; none lost or misdelivered; one delivered twice | 0.02 / 0.05 / 0.61 s |

At 100 seats one message reached a busy Claude Code twice. FW-325 in the
[0.0.5 change register](../changes/0.0.5.md#fw-325--send-a-message-once-to-a-busy-claude-code-that-queues-it) fixes
that after this package. Across the levels the memory available stayed at 9,885 MiB or more, far above the 3,072 MiB
line, and the host CPU's median was about 58%.

This Mac's limit was not reached: 100 seats, the highest step, ran to the end.

### SQLite writes during local delivery

A successful local delivery writes four times. Each transaction records facts the daemon knows
at that point.

| Write | When the transaction commits | Linux filesystem sync p50 / p95 (ms) |
| --- | --- | ---: |
| Inbox | The daemon saves the message and its number before it acknowledges the inbox. The transaction also records the route for a send with a request ID. | 5.50 / 9.89 |
| Paste reservation | The typist selects the message when the input is usable and saves the reservation before writing to the terminal. It revokes earlier draft proof in the same transaction. | 4.70 / 7.81 |
| Draft proof | Once the text renders, the daemon saves the observed draft so recovery can identify the message's own paste. | 4.88 / 9.47 |
| Settlement | Once the CLI confirms submission, or delivery ends in failure, the daemon saves the outcome before returning a settled receipt. It records any owed result or withdrawal in the same transaction. | 5.25 / 8.56 |

These timings come from 348 deliveries in a Linux test with 100 synthetic flooders at six times
the standard output per turn. The slowest inbox sync took 247 ms. SQLite's file-lock calls took
at most 0.051 ms at p95 across the four stages. A follow-up with 284 deliveries found that
waiting for the Store connection mutex took at most 0.7 µs at p95 across the four stages.
[Messaging](../spec/messaging.md#rules) · [Storage](../spec/interfaces/storage.md#rules)

### Known limits

- An exact-build saved Unix cold connect includes a round trip for the first forwarded query after both peers
  confirm their initial tables (NET-53). At 150 ms, the measurement build spent 4.6 ms from local command start
  to SSH spawn, 3.7 ms from bootstrap `ready` to the machine hello answer, and 0.3 ms confirming the tables and
  activating the route. The list returned 154.3 ms after activation, including the query round trip and the work
  to handle and return it.
- The first Unix CLI inventory lookup in a daemon waits for the login shell. Warm lookups check executable files
  and settings using the saved environment, triggering a background refresh on demand at most once per second per
  daemon. An install or removal on the current search path appears on the next lookup. Changes to the login
  configuration appear after the refresh reads them. Windows discovery uses the daemon process environment.
- Grok Build 1.0.97 on Windows reads typed keys about 50 ms apart on a fully loaded machine, so a message longer
  than about 500 characters cannot be typed within the 29.5-second delivery limit there; the delivery fails clearly
  and Facade clears its own unsent text.
- The PR4 Linux ramp and soak each withdrew one Oh My Pi message whose input remained ambiguous.
  A waiting Shell send and an MCP failure notice explain when Facade cannot recognize the input
  (MSG-19, MSG-23). The stress driver now includes the receipt's reason, text written and Enter
  written when it records a withdrawal.
- **Windows shared MCP startup.** With signed 0.0.3 packages, PowerShell took 189.5 ms p50 from its own
  creation to the relay's creation across 16 Grok stand-in starts. The same interval was 201.7 ms p50 in
  two real Devin starts. In 12 paired component trials on the same host, the signed relay took 187.2 ms
  to return the tool list through PowerShell and 21.8 ms when started directly. This version starts the
  Windows shared relay directly (SEC-21, SEC-43).
- **Linux file-watch limit.** Each Linux user may open 128 inotify instances by default
  (`fs.inotify.max_user_instances`). Idle real CLIs hold 0-6 each (Antigravity 6, Copilot 4, OpenCode 3, Grok
  Build 3, Codex 2, Kiro 2, Claude Code 1, Qoder 1; Pi, Oh My Pi, Devin and Muse Code none), so about 78 agents of
  the mix used here fit on a default system. Past that, a CLI that cannot open one may never draw. At its startup
  deadline Facade asks the kernel whether the account has room for another instance. When the limit is full, the
  startup error gives the limit and the number of visible inotify file descriptors. Duplicated descriptors and
  restricted processes can make that count differ from the kernel's instance count. To run more, an administrator
  can run `sudo sysctl -w fs.inotify.max_user_instances=1024`. To keep the setting after reboot, run
  `sudoedit /etc/sysctl.d/90-facade-inotify.conf` and set `fs.inotify.max_user_instances = 1024`.
- **Oh My Pi started many at once.** Oh My Pi keeps its own SQLite database in the user's home. When several of
  its agents start in the same moment, it can report "database is locked" while loading its MCP servers, so it runs
  without Facade's tools; Facade then shows the agent in Error because its tools did not connect. Restarting that
  agent is enough.

## Reference

### Machines and networks

| Role | Machine |
| --- | --- |
| Linux reference | Cloud VM, 4 vCPU (shared-core family), 16 GB, Ubuntu 24.04 |
| Remote initiator and PR4 fixed-delay routes | Cloud VM, 6 vCPU, 32 GB, Ubuntu 24.04; a network namespace with its own sshd and netem delays of 30, 120 and 150 ms round trip |
| Remote target and 0.0.4 S4 fixed-delay comparison | Cloud VM, 2 vCPU, 8 GB, CentOS Stream 10, about 100 ms from the initiator; a separate sshd and netem in the local fixed-delay test |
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
- **Process resources.** Each machine samples its own process table during real-CLI load and idle. The sampler
  assigns each process once to the daemon, keeper, relays, Windows console hosts, a CLI's process trees, or other
  processes. `facade_mb` covers the daemon, keeper and relays. `cli_<name>_mb` is a CLI's total and
  `agent_<name>_mb` is its median per-agent memory. The memory measure is physical footprint on macOS, PSS
  on Linux and private working set with private commit on Windows. macOS host memory uses active, wired and
  compressor pages. The Mach reply must include those counters and the paging counters and fit the supplied buffer.
  Process CPU counters are converted from Mach ticks using the macOS timebase, from ticks at `_SC_CLK_TCK` on Linux,
  and from 100 ns units on Windows. Each interval matches the PID and creation time at both ends.
  `*_cpu_percent` is relative to one logical core, and
  `*_cpu_host_percent` divides that result by the number of online logical cores. The whole-machine CPU reading
  uses the newest baseline at least 1.5 seconds earlier and reports the window in `host_cpu_window_s`. Linux counts
  iowait as idle and checks every CPU field for a decrease. An invalid host window records a null percentage and
  a `host_cpu_error` reason. Before sampling, read each service identity from its lock and every agent identity,
  including the echo probe, from the daemon's launch record. Verify the PID and birth value at registration and from
  the first snapshot. The probe contributes resources and the load level counts the agents that carry the workload.
  A missing, shared or reused root PID makes its group's resources null and records the reason in `*_root_errors`.
  Group CPU needs every registered root at both ends of the interval. Ramp cooldown registers the daemon and keeper
  again after stopping the agents. It continues reporting host counters after the services exit on idle (LIFE-39, LIFE-40).
  A failed table read is a failed sample. The process counts show the coverage of the other-process totals.
  The summary and table report p50, p95, peak and the number of complete and attempted samples for each resource.
  CPU baseline samples supply no CPU attempt.
  [Native counter verification](../../../framework/tests/tests/process_sampler.rs)
- **Real CLIs.** Normal-path cells send one-word prompts to the cheapest available models in isolated Facade
  homes. The stress ramp starts agents in waves of ten, sends counting prompts to make them busy, then measures
  one-to-all fanout and simultaneous senders. Configuration files are compared before and after, and only what
  the run added is removed.

### Running them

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

Each run writes `samples.jsonl`, `summary.json`, `table.md` and `manifest.json` (build, package hash, machine
role, hardware, load, round trips, CLI versions). `--summarize <dir>` and `--compare <summary> <baseline>`
recompute and compare.

#### Cold connect against a baseline

`facade-perf-remote --cells s4-empty` repeats the comparison in
[Saved Unix cold connect in 0.0.4](#saved-unix-cold-connect-in-004). Each route of the manifest runs one build,
and the first route is the baseline; `framework/scripts/perf/cold-connect.example.json` compares two. A route's
initiating home and the remote home it reaches run the same build and no agent: install each build in its own
test home with `lab.sh install` or `lab.sh install-release`, then save the route in it with
`facade machine add --home <remote home>`, which installs that build there (SHELL-19). The cell runs alone. Each
round takes one pair on every route, and every other round reverses their order, so the builds share each period of
the network.

On the fixed-delay route, `lab.sh delay setup` creates the namespace and `lab.sh delay <rtt>` sets each round trip.
The routes give the same value as `delay_rtt_ms`, and the run refuses to start unless the measured round trip
matches it. A public route uses the same manifest without `delay_rtt_ms`, run once from each end.

The run writes `cold.json` and `cold.md` beside its samples. For each build they give the extra time over the
control at p50 and p95 with their 95% intervals, the extra less the session's TCP round trip, and the medians of
the control and the listing. For each later build they give the saving against the baseline over the pairs of
the same round, as the median and its 95% interval. These are the columns of the 0.0.4 tables.
`facade-perf-remote --summarize <dir>` writes both files again from a finished run.

#### Real-CLI relay

Build `facade-stress` and `facade-fakecli` from `facade-scenarios` and keep them together. Supply the
release package under test and an exclusive prepared test home with YOLO enabled (ENG-23, MSG-6).
Configure `relay-claude`, `relay-codex`, `relay-opencode` and `relay-pi` as built-in CLI
entries with their test accounts and models. `--relay-profiles` can select four other configured
names in the same order. The Pi entry also runs a separate attach probe on the same daemon.

```sh
facade-stress --suite relay --role local --bin-dir <package> --home <test-home> \
  --workdir <workspace> --out <new-results-directory> --levels 10,25,50,100
```

The default ramp starts at 10, 25 and 50 and adds 50 per level after 50. It starts agents in
waves of ten, distributes the four profiles as evenly as possible and sends one baton per ring
member. Every forwarding turn increments the carried number and calls MCP `send_message`.
The default loaded interval is 1,800 seconds and the same processes are sampled idle for
600 seconds after the stop controls. Set `--relay-seconds`, `--relay-idle-seconds` and
`--relay-stall-seconds` to change those intervals or the default 120-second model stall period.
`--relay-batons` caps concurrent baton slots. `--relay-fresh-sessions` starts new agents at each
level. `--relay-step-ms` adds a pacing instruction to the agents. The timestamps show what the
agents actually did. For the idle delivery distribution, start with one baton per four ring
members. Keep the actual sample count with the result.

MCP acknowledges admission to the inbox (MCP-11). The receiving daemon's stored `at` and
`delivered_at` give the interval through confirmed terminal submission. To report the idle
distribution, use samples whose preceding native turn ended before admission, or whose receiving
station observed completion (DAPI-19) earlier than admission by more than the reviewed p99
observation delay. Their delivery time is the full interval.

The busy distribution gives the full interval for arrivals during a known native turn. The
split uses that turn's calibrated native end. Facade time runs from the native end through
confirmation, including the time Facade takes to detect completion. The level report gives
idle, busy, busy split and unclassified counts by direction. `--relay-calibration <file.json>`
takes reviewed entries keyed by station role and CLI profile. Each entry can provide
`idle_observer_p99_ms` and `native_turn_end`, using the signal name from the calibration file.
Without approved evidence the harness retains the total and counts the arrival as unclassified.
The harness uses each timestamp's recorded precision as a half-open interval. Native evidence
proves the recipient was idle if admission starts at or after the turn end interval's upper bound.
Overlapping intervals and a recipient's stop control arriving before confirmation leave the
sample unclassified. Timing samples include the duration bounds and midpoint estimates.
`relay-L<n>.turn-calibration.json` gives pairs, sample counts and signed delay distributions
per station and CLI, with the native signal and timestamp precision for each pair. The model step
runs from a confirmed receipt to the same agent's onward `send_routes.at`, joined by the request ID
on the two sides of the send (MSG-9, MSG-44). Unmatched or unordered times have no step sample.
The table includes p50, p95, p99 and maximum. Resource cells give median, p95, peak and an idle
slope when the observation window is long enough.
The resource sampler registers both services, every ring member and the dedicated probe for
the level. The probe is included in process resources and reported separately from ring size.

`relay-L<n>.receipts.jsonl` preserves incremental inbox, route and agent subscription records. The level's JSON
report gives confirmed, failed, withdrawn and outstanding receipts, stall replacements and
each agent's observed onward sends. A clean level includes a confirmed forwarding hop.
A pending receipt keeps its baton slot while Facade is delivering it. A stalled baton is
replaced after saving its last confirmed receipt for a native-session audit. A native user turn
with the receipt records a model stall where no onward tool failure is evidenced. An explicit
`send_message` error for the next baton in Claude, Codex, OpenCode or Pi records a Facade send
failure. A recorded call with no readable result has a separate count, even when a different
call for the same baton was accepted. A readable native session with no matching user turn records
`confirmed_not_received`. Missing or unreadable evidence has a separate count. Confirmed loss,
failed sends and unresolved audits prevent a clean level.
Duplicate baton numbers
use the same audit. The expected isolated
stores sit beside the Facade home in `claude/projects`, `codex/sessions`,
`opencode/data/opencode/opencode.db` and `pi/sessions`. The report separates repeated terminal
submissions, separate sends and cases with incomplete transcript evidence.

Add `--relay-zigzag <plan.json>` to interleave the local site with one or two remote sites.
The levels are per site. Half of the batons move in each direction, with one extra forward
baton for odd counts. Each site's observer reads the test inbox and samples the processes
locally. A wall records the level, site and reason. With three sites, the two remaining sites
can continue after scoped cleanup when the coordinator still reaches them.

The coordinator plan has an ordered `sites` array. Each remote entry supplies `role`,
`machine` (the selector in the coordinator's test roster), `workdir` and `worker`. The
`worker` array is an executable and its arguments and must invoke
`facade-stress --relay-station <site.json>` on that station, forwarding the remaining words and
the station's stdout. The site file supplies `role`, `home`, `workdir` and `bin_dir` with
paths on that station. The coordinator verifies that the worker's database identity matches
the selected Facade machine route before starting agents.
Keep the configured Facade connections open through the measurement.

An `ssh_rtt` map in the plan or site file supplies an SSH command array for each destination
that site dials. Each command opens a bidirectional stream to the destination's
`facade-stress --relay-ssh-echo`. Use approved test routes and noninteractive authentication.
The default measures one physical link per pair, dialed by the earlier site in the plan.
Both logical directions share that physical RTT. Set the plan's `ssh_links` to explicit
`[source, destination]` pairs for a routed comparison. A direction through a third site
reports both physical legs and the sum of their medians.

The first exchange warms the stream. Eight subsequent exchanges provide same-source-clock
RTT observations. `relay-network.json` gives three source-local and three cross-site Shell
`send -w` samples per logical direction on the same source clock (SHELL-17). It reports the
cross-site time above the source-local median plus the measured SSH path. Real baton delivery
uses the recipient's clock.

#### Real-CLI flower

`--suite flower` has real agents pass messages to random peers and reports Facade's side of each pass. Build
`facade-stress` and `facade-fakecli` as for the relay and keep them together; Python 3.12 runs the model gateway,
`framework/scripts/perf/flower_gateway.py`. Put the provider key in a file only the operator can read and name it
in `FACADE_FLOWER_KEY_FILE`, or give the key itself in `FACADE_FLOWER_KEY`, which wins when both are set. Only the
gateway gets the key: `facade-stress` takes `FACADE_FLOWER_KEY` out of its own environment as it starts, so neither
Facade nor the CLIs inherit it, and the CLIs get a placeholder.

```sh
FACADE_FLOWER_KEY_FILE=<key file> facade-stress --suite flower --role local --bin-dir <package> \
  --flower <plan.json> --out <new-results-directory>
```

The plan is a JSON object, such as `framework/scripts/perf/flower.example.json`. `model`, `upstreams` and
`request_cap` have no default.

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

For FW-265, `hour_observation` samples the original daemon and keeper from outside those processes until the
normal stop finishes. It records PID/birth, PSS, RSS, anonymous and file-backed PSS when available, private dirty
pages, swap, threads, descriptors, actual sample intervals and phase boundaries. It never restarts a service.
Host CPU at or above 95% for 60 consecutive observed seconds ends the load. After the fixed first 600 seconds,
each complete, non-overlapping 60-second window of terminal confirmations needs at least 100 messages before
its nearest-rank handoff p95 is compared with the one-second stop line. Insufficient samples are reported.
The report records the trigger, when the driver notices it, the stop command and process exits; a delayed sample
is not silently treated as several on-time samples. A gap above 2.5 seconds breaks observed CPU continuity
and makes full-hour memory coverage inconclusive.

The memory analysis always keeps the first ten minutes as warm-up and examines the final 30 minutes of a full
3600-second load. It reports raw slopes and ten-minute medians. The daemon's detection tolerance is the greater
of 2 MiB and 1% of its PSS at minute 30; the keeper's is 0.5 MiB. A result within that tolerance says only that
no trend was detected within the tolerance. Sustained growth fails, and incomplete duration or sampling is
inconclusive. PSS is resident proportional memory, not live heap: intended history and freed allocator pages
must be distinguished from leaked objects before choosing a fix. Token totals and billing remain unknown where
the provider supplies no complete usage; the approved request cap and provider-limit stops still apply.
The load and drain each retain admission, terminal and native-session audit totals. OpenCode `session_inbox`
entries are reported as pending CLI inputs, separately from consumed user messages. Body/part copies of a
single native message count once. Native store copies, including WAL/SHM, are inspected after the CLI stops.
Unknown native evidence is inconclusive; losses, unconfirmed deliveries, duplicates or missing consumed
native inputs fail the hour audit even when the terminal receipt said success.

`facade-memory-replay --checkpoint <copy> --log <copy> --out <new-jsonl>` reads one preserved screen checkpoint
and its following log once, without a daemon or model request. It uses the production 10,000-row history and
streams output, resize and forced-sync records. It reports successful allocations, frees, retained bytes,
scrollback rows/bytes, the work's allocation peak and the balance after dropping the screen. Input buffers and
report formatting are outside the measured screen operations. This accounts for that recording only; ten
OpenCode recordings do not stand for all 100 seats or for the daemon's other allocations. When the preserved
checkpoint is missing, `--empty-size 120x30` explicitly labels an assumed empty initial screen; such a replay
cannot reconstruct missing initial state and rejects a log requiring its own checkpoint. Originals stay
untouched, including the predecessor's delivery-replay utility, which is not a memory benchmark.

Each level runs in a new Facade home with YOLO on and the entries `flower-claude`, `flower-codex`, `flower-opencode`
and `flower-pi`. Each seat starts with `facade start -d` from its own `HOME`, which holds its CLI's settings and
sessions, and the CLI gets that environment (START-1) with the operator's `PATH`, user, shell, locale and `TZ`.
The controller, version probes, gateway and seats each get isolated home and temporary folders. On Windows,
`USERPROFILE`, `APPDATA`, `LOCALAPPDATA` and `ProgramData` also name folders inside that profile; the system's
launch variables are preserved. The plan's `python` may name the absolute installed Python executable.
A CLI whose launcher looks for its runtime under its profile, as Pi's managed install does for Node under
`HOME` or `LOCALAPPDATA`, needs that native runtime on the operator's `PATH`. The runtime is not copied from a
profile, and isolating CLI state does not restore the operator's settings. Fake plans disable the built-in
entries and start only their explicit fake aliases. The settings turn off each CLI's web tools: Claude Code's `WebFetch` and
`WebSearch`, Codex's web search, and OpenCode's `webfetch` and `websearch`; Pi has none. All seats start at once;
the daemon queues the excess (START-63). A seat is ready once it is idle with Facade's tools available, and a
seat whose CLI ends before then fails the level. A question or an error on its screen can pass: the daemon answers a
folder trust question for these unattended starts (SEC-4), a CLI can recover from an error, and `ready_seconds`
bounds the wait. The gateway gives each seat its own route: Claude Code uses Anthropic Messages, Codex uses
Responses, and OpenCode and Pi use Chat Completions. It refuses any other model, records every request, and stops
the round at the request cap or at the provider's first rate limit or refusal. Each request's outcome says how its
stream ended: `complete`, `incomplete` with the provider's reason, `stream_error` for an error event,
`invalid_stream`, `client_closed` when the CLI closed the connection first, as Codex does when a message arrives
during its turn and it sends the request again with it, or `stream_interrupted` without an end. The first time a CLI
offers the model a list of tools, `events.jsonl` keeps that list as the CLI sent it, with the CLI's whole first
request, and `summary.json` keeps its names, so a run shows the tools each model could call.

A level checks that `agent.list` holds the seats alone, asks each seat to call `list_agents` and waits until that
turn ends (MSG-49). The text gives the rule for flowers first, says that each message arrives by itself once the
turn has ended, so a model does not wait or poll for one, and asks for no message now; a seat that sends one starts
flowers the level did not put in, as a model may, so the level stops at once as inconclusive, and the outcome names
the seat, its CLI and the text. A turn that ends on the CLI's error, such as a provider's incomplete reply, has
ended too, and the report counts it. Then the level puts the flowers `FLOWER <run> <n>` into random seats. A seat
that receives one sends the same text to another seat with MCP `send_message`. After `seconds`, or when the gateway
stops, the gateway refuses new calls, the accepted messages get `drain_seconds`, and one `facade stop --all` ends
the seats (SHELL-12). Each process of the home is watched by PID and birth until it ends. The daemon and the keeper
end on their own (LIFE-39, LIFE-40); what still runs after `stop_seconds` is ended by its recorded identity and
counted. On Windows, the termination handle's creation time must match the recorded birth before that same
handle is used to terminate; the original observation handle confirms exit. While the
seats start, open, pass flowers and drain, the host's memory is checked several times a second. The level adds no
more load and goes straight to the stop when the available memory, as the samples measure it, falls below
`min_available_mb`, when macOS reports memory pressure at its warning level, or when the machine has swapped out
more than 256 MB since the level began, by the swap-out counters of macOS and Linux; on Windows, only the available
memory counts. So the system never has to end processes for memory, and no level goes on while the machine swaps;
the outcome gives the reason, the time and the phase. A `min_available_mb` of 0 turns the whole guard off.

Facade's counts cover every message of the load: the flowers put in from the command line and the seats' sends. Each
message ID is matched between the receiving daemon's `sent m<n>` log line and its store receipt (MCP-11, MSG-9).
Confirmed means a terminal submission with a `delivered_at`; lost means withdrawn, or failed before Enter was
written; the rest is unconfirmed. The handoff runs from `at` to `delivered_at` on the recipient's clock, with p50,
p95 and the maximum, and passes per minute count confirmed flowers by the minute of their confirmation. Each
recipient's own session shows how many inputs carried each receipt header (MSG-11), which finds double deliveries
and messages not seen, and a header in the inputs of a seat it was not sent to counts as delivered to another agent;
a session that cannot be read counts as unknown. The table names each CLI's kinds of input record, such as Claude
Code's `user`, and its `attachment/queued_command` for an input that waited while it worked. A message whose header
is only in records that are not inputs, such as Claude Code's `queue-operation`, is counted apart, which shows an
input record the reader does not know. Sends that were not a flower, sends to oneself, sends of a flower never sent
to the seat and how many flowers moved at all are the model's behaviour and are reported apart. So are flowers that
stopped: a flower confirmed at a seat that never sent it on, more than 30 s before the load ended. The report lists
each with the seat's CLI, the end of that seat's next model call that did not end cleanly, and the daemon's Error
line for it, and counts the turns that ended on a CLI's error. A stop whose message is not in the seat's session
never reached its model and counts as not seen; Facade's counts do not include the other stops. A flower moves from
the load's start until it stops; when the flowers kept moving for less than 80% of the load's flower time, the level
is inconclusive instead of complete. Resources sum the daemon, the keeper and every seat's `facade-mcp` in the same
sample, with service replacements, the lowest available memory and, on Linux, CPU pressure. Windows console
hosts are a separate group, not part of `facade_*`; the machine-readable resource summary also keeps their
CPU and private working set and the sampled Windows private commit values. Missing native input evidence
stays unknown and does not establish exactly-once delivery.

The results folder holds `manifest.json` (the build, the package's hash, the plan without local paths and the
versions of the CLIs with seats), `events.jsonl` (each sample, model call, delivery and process), `summary.json`,
`summary.txt` (four lines: what ran, what it looked for, when it finished, and the result) and `table.md`
(environment, scenario, metric and value). Published numbers come from the release package CI built.

##### Two-machine flower

`framework/scripts/perf/flower-sites.example.json` selects the two-station path (FW-253). Run the
controller on the `local` machine. Each station has a role, a new or empty absolute `root`, an isolated
absolute `home`, an absolute `bin_dir` for its installed package, and its seat count. The single value
in `agents` must equal their sum; `start_only`, `hour_observation` and `codex_home` are not supported with `sites`.
The shared `mix` is apportioned within
each station: 80 and 20 seats with equal shares mean 20 and 5 seats per CLI. An optional station
`min_available_mb` overrides the common line. Real runs keep the guard enabled.

Stage the approved package, `facade-stress` and `facade-fakecli` on both machines before running. Verify
the native CLI/runtime paths, the actual capacity for each assigned share, and sufficient disk for the
package and both original and copied evidence. A memory estimate or an earlier hardware snapshot does
not prove that a share fits. The workers record build identities, package hashes and CLI versions. They
start only their local seats, check that the normal Facade route reaches the other worker's machine ID,
and require the same complete global roster before opening turns or seeding flowers. All other built-in
CLI entries are disabled in these test homes. The model's random-peer instruction is unchanged.

`sites.worker` is an argv array ending in the remote `facade-stress --flower-worker` command. The example
uses an ordinary SSH connection with a reverse forward bound to `127.0.0.1` on both ends and
`ExitOnForwardFailure=yes`. Reserve `sites.gateway_port` on the remote machine; `{gateway_port}` in the
forward is replaced by the controller gateway's port. Each seat has a globally unique `seat-NNN` route,
so both stations share one request counter and cap. Only the controller gateway uses the existing key
reference; the remote worker and seats receive no provider key. There is no second gateway or quota
redistribution. The optional absent port is for same-host fake station fixtures, not a remote model path.

`sites.connect` supplies the SSH arguments for the held, ordinary
`facade machine connect --home <remote.home>` link (SHELL-19). Worker transport and this Facade link are
separate connections to the same assigned peer. Setup failure ends the run. A guard failure on either
station stops the whole round. At load end the controller seals the gateway, drains the receiving
inboxes, closes the held Facade connection and asks each station for `stop --local` (SHELL-12). Each station
watches only its own test home's processes by PID and birth; unconfirmed cleanup prevents a pass.

The evidence reader keys agents by machine and agent ID, and receipts by receiving machine and message
number (MSG-9). It joins source `send_routes` to destination store receipts by both full identities and
`request_id`, then checks the receiving daemon log and recipient native inputs. A source route alone
does not prove admission: without its destination receipt the result is unknown, and the copied source
native tool result and logs need inspection. It is not automatically counted as lost. Load and drain audit
totals remain separate, including OpenCode pending inbox inputs. Missing, queued-only
or unreadable native evidence prevents an exactly-once conclusion. Both cross-machine flower directions
must actually occur; local passes cannot stand in for either direction.

Handoff percentiles use each receiver's `delivered_at - at`; pooled percentiles use raw samples. These
times exclude forwarding before admission and are not end-to-end network latency. Received-before-send
checks compare an incoming receipt and an outgoing route on the same source machine. The moving fraction
requires an unambiguous terminal holder for each flower, and uses that holder's local load-end time and
duration for its stopped tail. The 30-second allowance and 80% line remain. Ambiguous histories are unknown;
the tool never orders different machines by message number or subtracts their wall clocks. Both local
windows and controller monotonic duration are retained. CPU and memory remain separate per station.

Each stopped station copies its store, WAL/SHM, daemon and screen logs and native sessions into its new
`evidence` folder before analysis. `files.json` records matching source/copy SHA-256 values, computed
before opening the copies. Original evidence remains in place. Configuration and credential files are
excluded. The controller's summary includes directional counts, route gaps, per-site native coverage,
resources and cleanup. A fake CLI without a recognized native session can validate transport while leaving
the overall result inconclusive. This harness does not collect a continuous wait history or establish
human-needed waits from a plain state observation.

#### Many agents starting at once

A flower plan with `"start_only": true` times the cold start alone. Each level starts its seats as above and, once
all are ready, stops them, with no opening and no flowers. `framework/scripts/perf/start.example.json` is the level
of the [0.0.4 measurement](#100-agents-starting-at-once-in-004): 100 seats, 25 of each CLI. `--bin-dir` names the
package, so two builds take turns with the same plan:

```sh
FACADE_FLOWER_KEY_FILE=<key file> facade-stress --suite flower --role local --bin-dir <package> \
  --flower framework/scripts/perf/start.example.json --out <new-results-directory>
```

The seats get no prompt. A CLI that calls the model while it starts goes through the gateway, and the level's
gateway count shows it.

Codex migrates its databases the first time it starts in a new home, with nothing on its screen. With 32 CLIs starting
at once on Windows, that took longer than START-44's 30 seconds. A person's Codex agents share a home that Codex has
already migrated, and `codex_home` gives the seats one: a folder made by one earlier start of the same Codex version,
without its sessions, logs and settings. Each Codex seat's home starts as its own copy of it.

Every level times its start this way. The clock starts just before the first `facade start -d`. A queued start
(START-63) returns only once its CLI runs, so the seats are watched from the first start on: each round lists the home's
agents once with `agent.list` and inspects the seats that list as idle, and a seat is ready at the round that finds
it idle with Facade's tools available. Rounds are 200 ms apart. `summary.json` gives, for the level and for each
CLI, the time to ready from the request and from the CLI's start, the agent's `started_at`, which leaves out the
wait in the queue. It also gives the seats ready within 30 seconds on each clock, the most seats between their CLI's
start and ready at the same time, and the seats that went into Error before they were ready (START-44, START-46),
each with the time and words of its first daemon log line in Error.

### Measurement records

The breakdowns cited on this page (commits per message, where start and cold-connect time goes, threads under
load) come from measurement builds' marks and counters, summarized in each run's `summary.json`.

The real-CLI attach probe records the key's monotonic time in `at_ns` and the time the complete draft first
appears in `parts.echo.shown_ns`. The matching frame index points into the `frames_ns` array in the probe's
`.echo.frames` sample. The probe observes for two more seconds after its deadline. A late echo retains its time
and counts as a deadline failure. An echo with no observed match retains the last observation time.
[Terminal frame rules](../spec/terminals.md#rules)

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
