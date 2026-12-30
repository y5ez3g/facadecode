# Performance records

This page keeps old measurements for comparing Facade Framework releases. You normally do not need it: read it only to
look up an old measurement. [Performance](performance.md) describes the metrics, methods and machines.

Each section describes the version and the day it names, not how Facade Framework works today.

## 0.0.3 compared with 0.0.2

Values are medians unless the metric specifies a different percentile. The 0.0.2 column uses the released package. The
candidate column reports the measured packages of 0.0.3 before its release.

Linux figures compare the released musl packages (0.0.2 and the candidate's CI package); Windows figures compare signed
packages. Facade's own time counts Grok Build's measured 80 ms wait before Enter as the CLI's need.

| Metric | Machine | 0.0.2 | Candidate |
| --- | --- | --- | --- |
| S1 Facade's own time, p50 / p95 (fake CLI) | Linux reference | 26.2 / 30.5 ms | 19.2 / 22.0 ms |
| S1 Facade's own time, p50 / p95 (fake CLI) | Windows | 45.3 / 77.4 ms | 21.6 / 35.2 ms |
| S1 delivered and submitted, real CLIs, p50 | Linux | Claude Code 205, Codex 123, Pi 110, OpenCode 192, Antigravity 222, Muse 279, Devin 146, Kiro 188, Oh My Pi 180, Qoder 176, Grok Build 127, Copilot 296 ms | Claude Code 134, Pi 25, OpenCode 110, Antigravity 47, Muse 144, Devin 42, Kiro 64, Oh My Pi 70, Qoder 149, Copilot 289 ms; Codex and Grok Build not recorded |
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
| R4 Accelerated load | three systems | not measured | not recorded |

## Cold connections to saved Unix machines in 0.0.4

The released Linux x64 musl 0.0.3 package (`05c12ec94`) and the CI candidate from run `46962183480` (`67a0a8468`) were
checked against their package checksums and build stamps. Each pair compares a cold `facade list --machine` with awake
daemons and an empty roster against a fresh system SSH login using the same options and login profile. The runs
alternate which command starts first and compare the builds in the same period. The extra time is the difference between
commands within a pair.

The fixed-delay route ran between namespaces on a two-vCPU Linux host. Each build completed 24 pairs at each delay. The
measurement build used the candidate's source and musl target with `facade/perf,facade-relay/perf`.

| RTT setting | 0.0.3 extra p50 / p95 | Candidate extra p50 / p95 | Measurement build extra p50 / p95 | Candidate extra less TCP RTT, p50 |
| ---: | ---: | ---: | ---: | ---: |
| 30 ms | 54.9 / 60.0 ms | 50.6 / 57.3 ms | 53.0 / 56.7 ms | 20.6 ms |
| 120 ms | 191.3 / 195.6 ms | 131.1 / 134.8 ms | 133.0 / 137.0 ms | 11.0 ms |
| 150 ms | 220.5 / 227.4 ms | 161.3 / 166.2 ms | 162.7 / 168.9 ms | 11.1 ms |

The median savings across interleaved rounds were 3.7, 59.7 and 59.0 ms. Their 95% intervals were −1.1 to 6.7 ms, 57.9
to 61.3 ms and 57.4 to 62.5 ms. The shorter route gives the profile and version probe less time to run before stdin
arrives. In the measurement build, the bootstrap reported its version about 22 ms and 51 ms ahead of `ready` at 120 and
150 ms. At 30 ms, the version report and `ready` arrived together.

The public route completed 32 pairs per build in each direction at a ping median of 104–105 ms.

| Direction | 0.0.3 extra p50 / p95 | Candidate extra p50 / p95 | Candidate extra less TCP RTT p50 |
| --- | ---: | ---: | ---: |
| Toward the two-vCPU host | 169.9 / 282.2 ms | 115.3 / 220.2 ms | 13.9 ms |
| Reverse | 132.7 / 432.7 ms | 114.1 / 406.3 ms | 12.4 ms |

Wall-clock list medians were 1,591.7 and 1,573.1 ms in the first direction and 1,600.2 and 1,614.2 ms in reverse. The
95% intervals for the median paired savings spanned zero in both directions.

## 100 agents starting at once in 0.0.4

On 2026-12-04 the final 0.0.4 package started 100 agents together, 25 each of Claude Code 2.1.335, Codex 0.172.0,
OpenCode 2.1.4 and Pi 1.6.1, on a six-core, 32 GB Linux VM in four runs. All 100 were ready in 44 to 52 seconds, and 47
to 57 of them within 30 seconds. FW-196 in the [0.0.4 change register](../changes/0.0.4.md) records these runs and the
limiter trials that set the queue at 32 starts (START-63). A start-only flower plan repeats the measurement:
[Many agents starting at once](performance.md#many-agents-starting-at-once).

## Real-CLI ramps and soaks in 0.0.3

The macOS, Windows and Asia ramps on 2026-12-02 used build `6013b95b7` in isolated Facade homes. The Windows package was
signed and came from CI run `46808347083`. The Windows mix was Claude Code and Codex, capped at five each per level,
plus Devin and Muse Code. The Asia retry used Devin and Muse Code. The counts below describe the measured machines and
CLI mixes.

MCP `send_message` returns when queued, so admission to confirmation measures user-facing delivery, and the driver's
burst timings also include waiting for one of 16 in-flight delivery calls on its single connection.
[Daemon API](../spec/interfaces/daemon-api.md)

| Machine and level | Initial sends confirmed | Admission-to-confirmation p95 s | Driver burst p95 s | Attach echo p95 ms |
| --- | ---: | ---: | ---: | ---: |
| macOS 50 | 48 | 2.37 | 2.96 | 12.5 |
| macOS 100, 102 started | 97 | 1.24 | 2.73 | 44.7 |
| macOS 150 | 141 | 5.96 | 8.78 | 79.1 |
| Windows 50 | 50 | 11.69 | 13.38 | 301 |
| Windows 100 | 100 | 20.60 | 45.94 | 83 |
| Windows 150 | 150 | 32.93 | 118.86 | 311 |

- **macOS.** The highest clean level was 102 load agents. At 150, the later simultaneous-sender phase failed to open 14
  connections at the test driver's 256-descriptor ceiling. The initial sends and one-to-all fanout settled. Facade used
  321 MiB idle and peaked at 356 MiB, with 14 daemon threads at that level. The machine peaked at 24.1 of 32 GiB with
  zero swap. The 30-minute hold at 102 recorded 36 account quota findings, five Qoder startup exits after refused
  connections to its model-list service, and one Facade delivery that remained unconfirmed after writing the Qoder draft
  and Enter.
- **Windows.** The highest clean level was 100. At 150, the driver's attach observer missed one of 2,613 echoes. The
  native screen journal shows the key rendered, and the attached redraw time is unknown. CPU reached 100%, the lowest
  available memory was 11.7 GiB, and Facade peaked at 248 MiB. The prior L50 run reached 63.9 of 67.9 GiB committed. In
  this run, the 150-message burst filled the 16 call slots and took 112 s to admit the last send. The macOS run hit the
  same 16-call limit and admitted 141 messages in 8.4 s.
- **Asia Linux.** The 2-vCPU, 8 GB VM cleared 50 load agents. One Devin was waiting at its native approval prompt, and
  all 147 sends across the three phases for the other 49 agents succeeded. The initial burst p95 was 4.43 s, echo p95
  was 62 ms, and Facade peaked at 74 MiB. The ramp stopped during the 100-agent startup after 90 load agents and the
  probe had started, with about 96–128 MiB available and zero swap.
- **EU Linux.** The 25-agent soak confirmed 6,882 sends. The 813 records the driver missed all appeared once in
  OpenCode's native SQLite store. All 2,695 Codex prompts were present, including those from the 11 agents that later
  hit account limits. One separate Oh My Pi send was withdrawn.

## Windows paired floods in 0.0.3

Three pairs alternated the released `0.0.2` package with signed CI `46808347083` (`6013b95b7`). Each arm ran 100
synthetic flooders for 720 seconds with a quiet synthetic CLI using the Grok Build input rule, followed by 60 seconds of
cooldown. The six arms recorded 10,162 sends and 50,810 echo samples with zero failures.

| Pair | 0.0.2 send p50 / p95 / p99 ms | 6013b95b7 send p50 / p95 / p99 ms | 0.0.2 echo p50 / p95 / p99 ms | 6013b95b7 echo p50 / p95 / p99 ms |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 115.4 / 125.7 / 128.3 | 113.3 / 124.4 / 127.6 | 2.6 / 4.2 / 4.8 | 2.7 / 4.3 / 5.0 |
| 2 | 115.2 / 125.1 / 128.3 | 113.7 / 124.6 / 128.0 | 2.6 / 4.2 / 4.9 | 2.9 / 4.5 / 5.1 |
| 3 | 116.3 / 126.2 / 129.4 | 113.0 / 124.6 / 127.2 | 2.7 / 4.3 / 5.0 | 2.7 / 4.4 / 5.0 |
| Range | 115.2–116.3 / 125.1–126.2 / 128.3–129.4 | 113.0–113.7 / 124.4–124.6 / 127.2–128.0 | 2.6–2.7 / 4.2–4.3 / 4.8–5.0 | 2.7–2.9 / 4.3–4.5 / 5.0–5.1 |

An earlier comparison of two signed revisions recorded send p95 and maximum of 145.5 and 300.2 ms in the first run and
178.1 and 326.9 ms in the second. Their memory peaks were 224 and 197 MB, with 15 and 14.5 MB after the flood. In the
three pairs above, send p95 fell by 1.3, 0.5 and 1.6 ms.

## What changed in 0.0.3 and 0.0.4

- **Wait before Enter.** Facade waited 80-250 ms after a draft showed before pressing Enter, by rule, never measured.
  Each real CLI was measured on Linux, macOS and Windows, 50 sends per value, with zero swallowed Enters and one Enter
  per message required, on quiet and on busy machines: Claude Code, Codex, OpenCode, Pi, Antigravity, Devin, Kiro and Oh
  My Pi need no wait; Qoder 80 ms; Muse 120 ms (Windows needs more than 80); Grok Build keeps 80 ms (its stable build on
  Windows swallowed or repeated a submission at 40 ms or less).
- **Cold connect.** The first SSH stdin carries the machine hello and initial table, and an exact-build peer serves
  immediately. The remembered login reader lets a saved machine added without `--home` use one SSH login. In 0.0.4 the
  saved Unix bootstrap goes in the SSH exec command. The remote login profile and version probe can run while OpenSSH
  waits for the channel window to allow stdin. In the 150 ms baseline, Facade queued stdin 0.64 ms after spawning SSH.
  OpenSSH started with a zero send window and received its update 151.5 ms after sending exec. The remote reader began
  the login profile after 152.0 ms, followed by 14.7 ms in the profile and 7.2 ms from bootstrap start to the
  `machine serve` exec.
- **Agent start.** A CLI whose state is read from its screen is Idle as soon as its rule sees a usable input, instead of
  200 ms later.
- **Local send.** Four commits per message instead of six: a draft's revocation joins the next paste grant, and a Shell
  send's route joins its inbox entry. The commits the guarantees need stay.
- **Cold connect on machines with history.** A new route's agents watch starts after the first foreground reply, or
  after 500 ms when nothing is waiting, so a large snapshot of ended agents no longer delays the first command; with a
  reply still pending, the watch waits for it, at most 3 seconds.
- **Many printing agents.** At most two optional screen checkpoints are written at once, and the daemon's blocking pool
  is 64 threads with idle threads retired after a second on every platform. 0.0.2's Linux package fell to about a dozen
  messages a minute, each 1.5-3.6 s, when 100 printing agents checkpointed together; the candidate kept message p99
  under 170 ms with 71 threads instead of 302.
- **Resuming saved sessions.** `facade resume --local` reads a Claude Code transcript's title records without parsing
  every line: 58% faster on a 200 MB project on Windows, the same output.
- **Deliveries under load.** Found by the real-CLI ramps and fixed: Codex's and OpenCode's submissions confirmed across
  the console's lost paints on Windows; Muse Code's Enter taken as a newline; Grok Build 1.0.97 on Windows typed key by
  key with Alt+Enter line breaks instead of a paste it could split; a failed delivery whose input box is already empty
  releases the next message, and Facade's own unsent text no longer blocks the next one.

## 100 agents starting at once in 0.0.5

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

## Daemon memory over an hour of real-CLI load in 0.0.5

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
the hour was failed, as the daemon's PSS grew in every window, and it did not establish the cause in the heap. On
2026-12-05, on the same VM, a build that had FW-272 and FW-285 had the daemon's PSS rise from 95 to 313 MiB over 27
minutes of load, in the suite's five-second samples, still rising when the load ended.

The first attempt on the same package and VM, at 17:13 PST, stopped 61 seconds after its observation began, before its
load: the suite's CPU line, which then counted every phase but the stop, saw the six cores at 95% or more for 60 seconds
while the seats were still starting. 53 seats were ready, no model request had been made, and the suite began its stop
41 seconds later, once every queued start had returned. For the hour above, the suite was built from `42e85785f` with
one change: its CPU line counts only the samples of the load, as its handoff line does, and the CPU of every phase is
still recorded. The hour would have stopped if its seats had not all been ready within 600 seconds.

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

The musl daemon held its memory flat from the first five minutes. The glibc build of the same code held more, still grew
slowly at 25 minutes with falling ten-minute slopes (0.33, 0.11 and 0.08 MiB a minute), and kept most of it after the
stop. Since the same code stays flat on musl, the glibc growth is most likely memory its allocator holds on to, not data
the daemon keeps. The test CLI drawn as Claude Code ran Claude Code's rule, typist and screen reading for every seat.
Idle processes of a separate Facade 0.0.3 installation shared the VM during that comparison and used about 5 seconds of
CPU in all.

## Cold connections to saved Unix machines in 0.0.5

On 2026-12-06 the cold connect of [0.0.4's section](#cold-connections-to-saved-unix-machines-in-004) was measured again
at the 120 ms setting, on a six-vCPU Linux VM (Intel Xeon at 2.80 GHz, Ubuntu 24.04.5) instead of the two-vCPU CentOS
Stream 10 host that measured 0.0.4. Both builds were measured again on this VM: the released Linux x64 0.0.4 package
(`a1553e593`) and the CI package of `b09f4c153` from run 47735716210, each checked against its package checksums. The
only Facade Framework change between `b09f4c153` and `6b4672f5f` is FW-312, how a message that ends in a line break is
submitted on Windows, which this measurement does not reach. The numbers below compare the two builds with each other,
not with the 0.0.4 section's.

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

## Agents per machine in 0.0.5

FW-264 in the [0.0.5 change register](../changes/0.0.5.md#fw-264--find-each-machines-agent-limit-with-agent-relays)
finds each machine's agent limit. Each machine runs the flower suite at rising numbers of seats, in equal shares of four
CLIs with deepseek-v4.1-flash-1017 behind the suite's gateway, until a stop line or the highest step. One run was made
at each level.

### Linux VM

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
process still running, the CLIs held 29,678 MiB of the VM's 32,089: OpenCode 14,115 MiB over 56 seats, about 252 a seat;
Claude Code 9,027 over 57, about 158; Pi 4,298 over 56, about 77; and Codex 2,238 over 56, about 40. Facade Framework
held 175 MiB: the daemon 100, the keeper 2 and the 225 MCP relays 73. In the start's last sample the CLIs held 25,744
MiB and Facade Framework 153, so the opening added 3,934 MiB to the CLIs and 21 MiB to Facade Framework. The limit is
the CLIs' memory, not Facade Framework's.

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

### Windows desktop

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
it does for every message. Codex showed it as a message to be submitted after its next tool call, closed its open model
call 45 milliseconds after the Enter, and its next turn passed on only the second flower. The first stayed in that
seat's conversation for the last 164 seconds of the load. The flowers kept moving for 82% of the load, above the 80%
line.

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

### macOS

On 2026-12-07 a Mac with 10 CPU cores and 34.4 GB of memory ran 25, 50, 75 and 100 seats with the macOS arm64 package of
`65738e8a7`. At 25 and 50 seats only the start and the opening were measured, with no load after them.

| Seats | Result | All ready | Messages in the load | Handoff p50 / p95 / max |
| ---: | --- | ---: | --- | --- |
| 25 | start and opening only | 4.3 s | none: no load | none |
| 50 | start and opening only | 8.1 s | none: no load | none |
| 75 | stopped early at the level's request cap | 11.3 s | 649 of 649 confirmed | not recorded |
| 100 | complete, 180 seconds | 16.7 s | 666 confirmed; none lost or misdelivered; one delivered twice | 0.02 / 0.05 / 0.61 s |

At 100 seats one message reached a busy Claude Code twice. FW-325 in the
[0.0.5 change register](../changes/0.0.5.md#fw-325--send-a-message-once-to-a-busy-claude-code-that-queues-it) fixes that
after this package. Across the levels the memory available stayed at 9,885 MiB or more, far above the 3,072 MiB line,
and the host CPU's median was about 58%.

This Mac's limit was not reached: 100 seats, the highest step, ran to the end.

## SQLite writes during local delivery in 0.0.4

A successful local delivery wrote four times. Each transaction recorded facts the daemon knew at that point. The draft
proof has since been removed.

| Write | When the transaction commits | Linux filesystem sync p50 / p95 (ms) |
| --- | --- | ---: |
| Inbox | The daemon saves the message and its number before it acknowledges the inbox. The transaction also records the route for a send with a request ID. | 5.50 / 9.89 |
| Paste reservation | The typist selects the message when the input is usable and saves the reservation before writing to the terminal. It revokes earlier draft proof in the same transaction. | 4.70 / 7.81 |
| Draft proof | Once the text renders, the daemon saves the observed draft so recovery can identify the message's own paste. | 4.88 / 9.47 |
| Settlement | Once the CLI confirms submission, or delivery ends in failure, the daemon saves the outcome before returning a settled receipt. It records any owed result or withdrawal in the same transaction. | 5.25 / 8.56 |

These timings come from 348 deliveries in a Linux test with 100 synthetic flooders at six times the standard output per
turn. The slowest inbox sync took 247 ms. SQLite's file-lock calls took at most 0.051 ms at p95 across the four stages.
A follow-up with 284 deliveries found that waiting for the Store connection mutex took at most 0.7 µs at p95 across the
four stages. [Messaging](../spec/messaging.md#rules) · [Storage](../spec/interfaces/storage.md#rules)

## Earlier baseline: the 0.0.2 acceptance round

The PR3 acceptance tests on 2026-11-30 used the 0.0.2 CI packages on a Mac with Apple silicon, two Ubuntu 24.04 VMs (US
and EU) and a CentOS Stream 10 VM (Asia). See [Acceptance](acceptance.md#speed-and-a-soak) for the measurement
procedure. Cold connections took about 20 round trips. The results above include later cold connection measurements and
Windows results, which this round lacked.

```mermaid
flowchart LR
    M["Mac<br/>Shell commands"] -->|"one-way, held machine connect<br/>RTT 28-148 ms"| U["US VM"]
    M --> E["EU VM"]
    M --> A["Asia VM"]
    U <-->|bidirectional| E
    U <-->|bidirectional| A
    E <-->|bidirectional| A
```

### Builds

| Build | Source | Used for |
| --- | --- | --- |
| `0.0.2+framework.1796043275.62b1636a1` (CI package) | tree of `16b44e42b` | Fleet setup, R1 launch, latency sets, soak to T+90 minutes |
| `0.0.2+framework.1796047808.d84993cb0` (CI package) | tree of `cad731cb1` | The takeover at T+90 minutes and the soak from T+90 to T+120 minutes |
| `0.0.2+framework.1796050954.5c84e2af4` (CI package) | `08ed1ec22` and docs | The final R1 launch |

### Network

Round-trip times (ICMP) between the fleet's machines: Mac to US 28 ms, to Asia 118 ms, to EU 148 ms; US to Asia 93 ms,
US to EU 147 ms, EU to Asia 264 ms. The latency sets' medians were US 29.9 ms, Asia 119.3 ms and EU 149.5 ms.

### Latency

Medians over latency sets 2 and 3: warm, with each `machine connect` held, Shell on the Mac.

| Operation | Mac | US | Asia | EU | Remote minus local |
| --- | --- | --- | --- | --- | --- |
| `send -w` | 100 ms | 133 ms | 236 ms | 262 ms | 1.08-1.14 RTT, residual 3-17 ms |
| Attach echo | 3.3 ms | 35.5 ms | 124.9 ms | 153.2 ms | 1.00-1.07 RTT, residual 0.4-2.3 ms |
| `list --machine` | 14 ms | 43 ms | 141 ms | 169 ms | 0.97-1.06 RTT, residual -1 to +8 ms |
| `list` (all machines) | 169 ms | | | | the slowest RTT plus 20 ms |
| `start -d` (the command) | 17 ms | 67 ms | 255 ms | 189 ms | 1-2 RTT |
| `start -d` to Idle | 0.55 s | 0.70 s | 1.55 s | 1.19 s | includes each machine's own CLI start, not separated |

**Cold connect.** After the idle connection closed (measured when sessions closed after 30 idle seconds; they now stay
10 minutes) and with the remote daemon running, the first `send -w` took 0.78 s to US, 2.6 s to Asia and 2.95 s to EU:
about 20 round trips plus 0.2 s. This cost is accepted for 0.0.2.

**Launch.** All 12 CLIs started with Shell `start -d` from the home directory, remote ones with `--machine`, and were
Idle within 0.7-10 s on the first build and 0.6-7.6 s on the final one. One Claude Code agent started one agent per
machine with MCP `start_agent` and asked 15 agents "1+1"; all 15 replied in 41 s.

### Resources

| What | Measured |
| --- | --- |
| Daemon CPU, 15-minute quiet window after the last agent stopped working | 0.05 % Mac, 0.00 % US, 0.11 % Asia, 0.00 % EU |
| Keeper CPU | about 0 % on every machine |
| Keeper RSS | 4.3-5.0 MiB, flat |
| Daemon RSS | about 12 MiB, rising to 26-30 MiB when agents start, then flat |
| Daemon RSS after a restart or takeover | settles at 23-27 MiB |

### Soak and faults

A two-hour soak (7,380 s) ran every CLI on every machine, with these faults:

| When | Fault | Result |
| --- | --- | --- |
| T+30 min | The EU VM isolated for 120 s | `list` returned in 10.4 s with a warning for EU while the other machines answered at once; a send during the cut failed clearly ("result unknown", not saved, so no ghost delivery); the send after the cut was delivered in 3.3 s; the held `machine connect` ended with a reconnect hint; no agent's process changed. Replies from EU then failed for about 9 minutes, fixed in `08ed1ec22` |
| T+60 min | The US daemon killed with SIGKILL | The keeper started a new daemon within 1 s; no agent's process changed; `list` took 0.64 s and a send 0.57 s. Idle Muse Code stopped taking messages, fixed in `be1f47d1c` |
| T+90 min | All four machines taken over by a newer build | Mac 1.0 s, VMs 0.7-5.6 s including upload; every agent kept its process; an Attach stayed open through it; sends during it were delivered; held connects ended and were reopened |

Messaging rounds, with Shell `send -r` to every agent, returned 11/12, 9/12, 15/16, 15/16 and 14/16 replies. Every
message was delivered; the missing replies were the routing and Muse Code findings above, and model mistakes. A ring of
12 agents across all machine pairs returned 10/12; both misses were on the models' side.

### After the fixes

| Fix | Measured on the fleet |
| --- | --- |
| Replies after a reconnect (`08ed1ec22`) | Cut 60 s and reconnect: the EU reply arrived in 4.9 s; a second session check took 2.6 s |
| Muse Code after a restart or takeover (`be1f47d1c`) | Delivered 0.28 s after a takeover and 0.28 s after a daemon kill |
| Oh My Pi after a restart or takeover (`28479902e`) | Delivered 0.53 s after a takeover and 0.54 s after another kill |

### Where the numbers come from

- **Latency.** Each operation was sampled in warm sets from the Mac's Shell; the table gives the medians of sets 2 and
  3. Remote minus local is expressed in the measured RTT of that path, with the residual left over.
- **Resources.** CPU and RSS of the daemon and keeper were sampled on every machine through the soak; fault windows are
  kept apart from quiet windows.
- **Raw data.** The samples, launch logs and fault timelines are kept with the round's evidence, outside the repository.

## Replies through `send_message` in 0.0.4 and 0.0.5

On 2026-12-02, we tested each CLI with its cheapest model on 0.0.4, usually five times per case. The table counts
replies sent through `send_message`. The figures in parentheses are for 0.0.3 on the same day and machine with the same
model.

| CLI and model | Message from an agent | Message from the Shell |
| --- | --- | --- |
| Kiro, qwen3-coder-next, low effort | 0 of 5 (5 of 5) | 0 of 5 (5 of 5) with a reply address |
| Kiro, the same model, high effort | 1 of 5 | 0 of 5 |
| OpenCode, mimo-v2.6-flash, free | 3 of 5 (5 of 5) | 0 of 5 (4 of 5) |
| Muse Code, muse-ember-1.0, its default max effort | | 2 of 5 (5 of 5) |
| Claude Code, claude-haiku-5-5, low effort | | 2 of 5 (4 of 4) |
| Oh My Pi, gpt-6-luna, low effort | | 0 of 2 (2 of 2) |
| Devin, swe-2-flash-medium | 4 of 5 (5 of 5) | 3 of 5 (5 of 5) |

As a Guest, Kiro replied through `send_message` in 4 of 5 runs (5 of 5 on 0.0.3).

For Shell messages without a reply address, Codex (gpt-6-luna, low effort) used "command line" as the destination of
`send_message` in 4 of 5 runs on 0.0.4 and in none of 5 on 0.0.3. Facade Framework refused those calls.

On 2026-12-05, we tested Codex 0.174.0 (gpt-6-luna, low effort) and Claude Code 2.1.337 (claude-haiku-5-5, low effort)
on 0.0.5. Each CLI ran 50 tasks with only its own tools and another 50 with an additional MCP server that supplied 120
tools. Each task category required a pass rate of at least 95%.

| CLI and setup | Replies | Listing agents | Starting an agent |
| --- | --- | --- | --- |
| Pass mark | 29 of 30 | 10 of 10 | 10 of 10 |
| Codex, its own tools | 27 of 30 | 9 of 10 | passed |
| Codex, 120 more tools | 24 of 30 | 6 of 10 | 9 of 10 |
| Claude Code, its own tools | passed | passed | passed |
| Claude Code, 120 more tools | 28 of 30 | passed | passed |

In ten runs per model, we asked each model to contact two agents at once. After receiving replies, Claude Code sent 16
follow-up messages in seven runs and Codex sent six in one run. Most were thanks. With the first line of the 0.0.4
instructions, Claude Code sent two follow-ups in one run and Codex sent none. In a separate run, Codex repeated a
request twice before the agent replied. The agents answered every message, so some exchanges continued for two or three
rounds before the model stopped sending messages.
