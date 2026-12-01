# Performance

## Guide

The measured performance of Facade Framework: how long the everyday operations take on one machine and across
machines, what the services cost at rest and under load, and how they behave through faults. This page holds the
baseline measured in the PR3 acceptance round on 2026-11-30, on the fleet [acceptance](acceptance.md#the-fleet)
describes. PR4 updates it with the measurements for each platform's process and thread model. How the numbers are
taken, and what they are expected to be, is in [R5 performance and stability](acceptance.md#r5-performance-and-stability).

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

Round-trip times (ICMP) between the fleet's machines: Mac to US 28 ms, to Asia 118 ms, to EU 148 ms; US to Asia
93 ms, US to EU 147 ms, EU to Asia 264 ms. The latency sets' medians were US 29.9 ms, Asia 119.3 ms and EU 149.5 ms.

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

**Cold connect.** After the idle connection closed (measured when sessions closed after 30 idle seconds; they now
stay 10 minutes) and with the remote daemon running, the first
`send -w` took 0.78 s to US, 2.6 s to Asia and 2.95 s to EU: about 20 round trips plus 0.2 s. This cost is accepted for
0.0.2.

**Launch.** All 12 CLIs started with Shell `start -d` from the home directory, remote ones with `--machine`, and
were Idle within 0.7-10 s on the first build and 0.6-7.6 s on the final one. One Claude Code agent started one agent
per machine with MCP `start_agent` and asked 15 agents "1+1"; all 15 replied in 41 s.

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
message was delivered; the missing replies were the routing and Muse Code findings above, and model mistakes. A ring
of 12 agents across all machine pairs returned 10/12; both misses were on the models' side.

### After the fixes

| Fix | Measured on the fleet |
| --- | --- |
| Replies after a reconnect (`08ed1ec22`) | Cut 60 s and reconnect: the EU reply arrived in 4.9 s; a second session check took 2.6 s |
| Muse Code after a restart or takeover (`be1f47d1c`) | Delivered 0.28 s after a takeover and 0.28 s after a daemon kill |
| Oh My Pi after a restart or takeover (`28479902e`) | Delivered 0.53 s after a takeover and 0.54 s after another kill |

## Reference

### Where the numbers come from

- **Latency.** Each operation was sampled in warm sets from the Mac's Shell; the table gives the medians of sets 2 and
  3. Remote minus local is expressed in the measured RTT of that path, with the residual left over.
- **Resources.** CPU and RSS of the daemon and keeper were sampled on every machine through the soak; fault windows
  are kept apart from quiet windows.
- **Raw data.** The samples, launch logs and fault timelines are kept with the round's evidence, outside the
  repository.

### Updating this page

1. Run R5 as [acceptance](acceptance.md#r5-performance-and-stability) describes, on the candidate's packages and the
   same fleet roles, with the same representative CLI and input for local and remote measurements.
2. Replace the tables with the new medians, keep the build table current, and say what changed and why.
3. Name machines by role only; never write their addresses, host names or accounts.

### Open questions

- **Cold connect.** About 20 round trips before the first message on a cold connection; accepted for 0.0.2.
- **Windows.** No Windows numbers yet: its packages could not run unattended in this round.
