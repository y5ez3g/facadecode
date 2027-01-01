# Performance

Use this page to decide whether a change slowed an interaction or a machine can carry more agents.
[Live acceptance](testing.md#live-acceptance) covers release checks. A fast run that drops a message fails.

## Which comparison answers the question?

Compare the candidate's CI packages with the previous release in the same period on Linux, macOS,
Windows and the relevant remote routes. Publish package results only. On Windows use signed packages.
Use an instrumented build to explain a delay only when totals agree within noise. Keep versions, hashes,
hardware, load, raw results and explanation with the release report. Identify machines only by role.

Pair each operation with a control on the same machine in the same period. Keep elapsed time as
well as the difference. The person experiences the full wait.

| Question | Comparison | Easy mistake |
| --- | --- | --- |
| How much time does local delivery add (S1)? | Compare Shell and MCP sends with process launch, a new local connection, required commits, CLI work and the measured Enter delay accounted for. Report Framework p95 and each real CLI's median time to submission. | Timing MCP until inbox admission misses the terminal entirely. |
| What does an open route cost (S2, S3)? | Compare send and Attach echo with the paired local operation. For local echo, use the same CLI alone in a terminal. Report local p95, added round trips and residual delay. | Ping and the TCP path used by SSH can differ. Measure both. |
| What does a cold connection cost (S4)? | Use dedicated homes with a saved route, the same build on both ends and no open session. Pair the first listing with system SSH using the same options and login shell. Interleave builds and reverse their order on alternate rounds. | A saved Unix route still needs the first query round trip after table confirmation (NET-53). Verify injected delay and test both directions on public routes. |
| What does launch add (S5)? | Compare detached start to Idle with the same CLI started alone until its input appears. For a batch, time readiness with tools from both the request and actual process start. | The second clock omits queueing (START-63). A launch receipt proves neither readiness nor tool access. |

Use three interleaved batches, normally 100–200 samples per cell, more for a noisy p95. Keep failures
and timeouts. Use nearest ranks and exact order-statistic 95% intervals. A latency cell requires every
message exactly once with the right text. In at least 95% of samples, Framework time must be within
the larger of 10 ms and 10% of total time. An Attach echo first observed after the deadline still fails.
An unobserved echo has no known latency.

## Sizing a daemon

In the 0.0.4 Linux measurement,
100 agents printed for 720 seconds. The two workers were busy for 14.73% and 14.78%
of the steady interval. Keep the worker count and
native I/O settings fixed for comparisons.
When varying the shared SQLite cache, keep the workers and blocking policy fixed. Sample **total**
daemon CPU alongside each worker's busy fraction. Terminal and blocking work can exhaust a machine
while the workers still look idle.

| Decision | Evidence |
| --- | --- |
| Idle cost (R1) | Median keeper and daemon memory and CPU over 60 seconds with one idle agent |
| Marginal cost (R2) | Slope from 1 to 100 agents, separating daemon, relays and Windows console hosts |
| Responsiveness under output (R3) | Memory and p95 echo and send latency with 100 agents printing for ten minutes. For the longer worker comparison, run for 720 seconds and measure all counters over the same window starting 15 seconds in. |
| Growth (R4) | One hour of accelerated sends, echo, starts and stops, then 20 minutes idle. Compare growth per 10,000 operations and per idle hour. R4 has no recorded baseline. |

Count each process once. Include the probe in resources but exclude it from the number carrying load.
Separate CLI trees and console hosts from the daemon, keeper and relays. A missing, shared or reused process
identity invalidates attribution. Compare complete samples with attempts. Missing CPU or memory
is unknown. Distinguish one core from the whole machine and compare like measures within an OS
(macOS footprint, Linux proportional set size, Windows private working set and private commit).

For the Linux one-hour observation, follow the original services without restarting them. Keep ten
minutes of warm-up and examine the last 30 minutes of the full hour. A gap over 2.5 seconds or a short
run leaves the memory result inconclusive. Sustained growth fails. The detection tolerance is the
larger of 2 MiB and 1% of minute-30 PSS for the daemon, 0.5 MiB for the keeper. A flat result only
bounds growth at that sensitivity. History and freed allocator pages can both raise resident memory.
Replaying a checkpoint and log can isolate one screen's allocations. An assumed empty start cannot
reconstruct a missing checkpoint or account for the rest of the daemon.

## Which runs need extra controls?

For cold comparisons the first route is the baseline. Keep both ends free of agents and
keep the route saved when the SSH session closes.

Use the measurement programs (`framework/tests/src/bin/`) and
example plans (`framework/scripts/perf/`). Follow [approval and isolation](testing.md#prepare)
even for start-only runs. Some CLIs call a model at startup. Compare settings before and after.
For ordinary live checks, send one-word prompts to the cheapest available models.
Use only test agents and accounts. Keep an isolated home per seat in a flower run,
with the needed runtime on the test path. Pi can otherwise lose access to Node
when its profile changes.

Live relay and flower runs require exclusive disposable homes with YOLO enabled and approved
test routes. Disable unrelated built-ins in fake runs. Use the represented CLI's rule for a stand-in when testing a release
package. The package lacks the fake rule.

- For random forwarding (flower), use one gateway and one approved request cap across all sites.
  Keep the remote forward on loopback at both ends. Only the controller gateway gets the provider key. Stop at the cap or the first provider refusal
  or rate limit. Incomplete usage leaves billing unknown. An opening send adds unintended traffic
  and makes the level inconclusive.
- Keep the memory guard on from startup through drain. Stop the round if either site falls below its
  available-memory floor (3,072 MB by default), macOS reports warning pressure, or swap-out exceeds
  256 MB since startup on macOS or Linux. Windows uses available memory alone. A zero floor disables
  the entire guard.
- In the hour test, stop at 95% host CPU or higher for 60 continuously observed seconds. After warm-up,
  stop if handoff p95 exceeds one second in a non-overlapping 60-second window of at least
  100 confirmations. Report undersampled windows. A gap over 2.5 seconds breaks CPU continuity.
- Stop new calls, let accepted messages drain, then stop only the test homes' agents. Check each local
  process by PID and birth time. Unconfirmed cleanup prevents a pass. Copy logs, native sessions and
  stores with their journals after shutdown. Verify copies before opening them. Exclude settings and
  credentials.

## Did the load really run?

### Relay

- Check the actual rate from timestamps as each agent passes a numbered message to
  the next. Measure admission to confirmation on the receiver's clock.
- Require reviewed evidence for the CLI and site. Classify a turn as idle only if
  it ended natively before admission or its observed completion preceded admission
  by more than the calibrated p99 delay.
- Leave overlapping intervals and stops before confirmation unclassified. For a known
  busy turn, charge the time after its native end to Framework, including detection
  delay. Keep the whole interval when the split is unknown.
- Audit a stalled or duplicate message against the receiving session and onward tool
  result. Distinguish admission, a model that stopped forwarding and a tool error.
- Require a confirmed hop. Failed sends, confirmed loss or unresolved audits prevent
  a clean result.

### Flower

- Check the roster before agents pass the same message to random peers. Audit load
  and drain separately.
- Match receiving receipts to consumed native inputs. Count copies of one message once,
  checking separately for duplicates and wrong recipients. A queued OpenCode input or
  log mention cannot prove consumption.
- Fail the hour audit on loss, unconfirmed submission, duplication or a missing consumed
  input. Unreadable or unknown evidence is inconclusive.
- Check whether the last holder stopped forwarding more than 30 seconds before load
  ended. Less than 80% of possible flower time in motion makes the level inconclusive.

### Two sites

- Verify actual capacity per machine, a common roster and forwarding in both directions.
  Keep the worker connection separate from the Facade route. Check that both reach the
  assigned peer.
- Match both full identities and the request ID, then the receiving machine and message
  number (MSG-9). A route at the source cannot prove admission.
- Never subtract clocks across machines or order their message numbers. Pool raw samples
  for percentiles. Receiver handoff excludes forwarding before admission.
- A state snapshot cannot establish how long a human was needed. The two-site plan excludes
  start-only runs, the hour observation and prepared Codex homes.

## Known limits

- The first Unix inventory lookup waits for the login shell. A warm lookup sees file changes on
  the saved path at once. Login configuration changes wait for a background refresh, requested
  at most once per second. Windows uses the daemon environment.
- Under full load on Windows, Grok Build 1.0.97 read keys about 50 ms apart. Messages
  over roughly 500 characters could exceed the 29.5-second window in that test.
  Check actual writes and MSG-55 before blaming the daemon. Starting the shared
  relay through PowerShell also added measurable startup time. Keep the direct path (SEC-21, SEC-43).
- The Linux account tested allowed 128 inotify instances by default. Idle CLIs held
  zero to six each, enough for about 78 agents in that mix. A CLI that cannot open
  another instance may never draw. Check the account limit first. Visible descriptors
  can be duplicated or hidden.
- Under load, a ramp and a soak each withdrew one Oh My Pi message whose input
  remained ambiguous. Inspect the reason and writes.
- Concurrent Oh My Pi starts can lock its own database and leave tools unavailable without a Facade
  warning. Restart the affected test agent. Concurrent first starts of Codex on Windows have exceeded
  the startup deadline during database migration. For an already migrated profile, give each seat its
  own copy prepared by the same version without sessions, logs or settings.
