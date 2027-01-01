# Performance

Measure VS Code host and rendering work or [JetBrains event-thread cost](#jetbrains).
See [Framework performance](../../framework/quality/performance.md) for the daemon and [testing](testing.md) for correctness.

## What is measured

| Metric | What | Reported as |
| --- | --- | --- |
| P1 Report | One agent's `updated` report among N, through Workspace agents, its roster a real file, and the panel model, the state made into the page's message as the view posts it. Visible: the agent turns Working or Idle. Title: its terminal title alone moves, which no card shows | The extension host's CPU per report: the mean of 1,000 reports after 200 that warm it up |
| P2 Frame | N cards in a headless Chrome 400 by 900 px, all Working; in each state, a frame apart, one card turns Idle, and back at the next, so all but at most one stay Working | The page's main-thread time in a frame with a state, and in a still frame with all N Working. The two do not add up: a state's style work and the breathing dots' share a frame |

The cards' icons come from a `facade.json` of 60 CLI entries, read as the measured build's panel reads it.

## Results

In #145, the 0.1.6 extension host stayed near 94% CPU with about 300 agents.
The costs, largest first, explain the following rules.

1. Each card reread `facade.json` for its icon (VIEW-16).
2. One report rebuilt all cards and updated every tab title (VIEW-57, TAB-11).
3. Every report locked and read the roster, even without a membership change (AGENT-1).
4. The page rewrote and measured every card and animated offscreen dots (VIEW-58, VIEW-14, VIEW-23).

At 300 cards, a title-only report used 0.09 ms of host CPU and a still frame took 0.73 ms on the main thread.
Measure visible changes separately from title-only changes. Check both CPU per report and rendering with all agents working.

## Known limits

- A report that changes a card still makes and sends the whole state, as VIEW-57 sends one: at 300 cards, 0.76 ms of
  the host and a 5.40 ms frame of the page.
- The page compares each card it is sent with the one it drew, so a state costs it a little for every card.
- The agent pickers still read `facade.json` once a row as they open (`entryIcon`): about 30 ms for 300 agents with a
  25 KB file, once an opening.
- With hundreds of agents the window's renderer is its busiest process; which of its terminals, the panel and the rest
  of the window costs what is not measured.

## JetBrains

The plugin has no process of its own. Its panel works on the IDE's event thread, which also handles typing, so that
thread's CPU time is what it costs. The part `scale` of the [journeys](acceptance.md#jetbrains-journeys) measures it in
a real IDE, with N made-up agents in ten folders and 34 rows in view, folder headings included. The test schedules a
report about every 50 ms. The list announces a separate change for at least nine of ten visible reports, and none for a
new title.

At 300 agents in IntelliJ IDEA 2026.3.1, a visible update used 4.5 ms of event-thread CPU and a title change used 2.4 ms.

- All simulated agents have task text. A title change updates the row in the list model without triggering a row change
  notification (JB-5, JB-8).
- Green dots pulse in place while the panel is visible (JB-9). With reduced motion they stay steady.

## Baseline environment

The VS Code baseline used a 10-core Apple M5 with 32 GB on macOS 27.2, Node 24.21.0 and Chrome 157.0.8103.81.
Reproduce that environment or record the differences.

## Running them

From `extension/vscode/`, after `npm run compile`:

```sh
node scripts/panel-scale.mjs
node scripts/panel-scale.mjs --tree <a compiled checkout of 0.1.6>/extension
node scripts/panel-scale.mjs --cards 300 --settings "/path/to/disposable/facade.json"
```

`--tree` measures another checkout's compiled `build/out`, its page's source and its style sheet. `--settings` takes
the cards’ icons from a disposable test configuration copied into a temporary folder. The page part needs Chrome or Chromium,
`CHROMIUM_EXECUTABLE` naming another; without one, it prints `no browser` for P2.

For the JetBrains plugin, from `extension/jetbrain/`:

```sh
FACADE_IT_ONLY=scale ./gradlew ideTest
```

Measure one IDE at a time. Subtract idle event-thread CPU time and compare the same number of agents.
The same figure can differ by a factor of two between runs.

## Report a comparison

Alternate baseline and candidate runs on the same quiet machine. Use three alternating rounds for VS Code.
Report the builds, machine, workload, idle cost and distribution in the review evidence.
Update this page only when the workload, method or interpretation changes.
