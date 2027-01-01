# Performance

## Guide

What the panel costs as the agents grow: the extension host's work for one agent's report, and the page's work for one
state. Both are measured the same way on 0.1.6 and on the candidate, on one machine, by `scripts/panel-scale.mjs`.
Facade Framework's own costs are in its [performance](../../framework/quality/performance.md) page; how the extension
is tested is in [testing](testing.md). The JetBrains plugin is measured in a real IDE and has [its own
section](#jetbrains).

### What is measured

| Metric | What | Reported as |
| --- | --- | --- |
| P1 Report | One agent's `updated` report among N, through Workspace agents, its roster a real file, and the panel model, the state made into the page's message as the view posts it. Visible: the agent turns Working or Idle. Title: its terminal title alone moves, which no card shows | The extension host's CPU per report: the mean of 1,000 reports after 200 that warm it up |
| P2 Frame | N cards in a headless Chrome 400 by 900 px, all Working; in each state, a frame apart, one card turns Idle, and back at the next, so all but at most one stay Working | The page's main-thread time in a frame with a state, and in a still frame with all N Working. The two do not add up: a state's style work and the breathing dots' share a frame |

The cards' icons come from a `facade.json` of 60 CLI entries, read as the measured build's panel reads it.

### Results

P1, the extension host's CPU per report, in ms:

| Cards | Visible, 0.1.6 | Visible, candidate | Title, 0.1.6 | Title, candidate |
| --- | --- | --- | --- | --- |
| 50 | 4.00 | 0.26 | 3.76 | 0.04 |
| 100 | 7.55 | 0.36 | 7.59 | 0.05 |
| 200 | 15.67 | 0.57 | 15.79 | 0.09 |
| 300 | 24.37 | 0.76 | 25.82 | 0.09 |

P2, the page's main-thread time, in ms:

| Cards | Frame with a state, 0.1.6 | Frame with a state, candidate | Still frame, 0.1.6 | Still frame, candidate |
| --- | --- | --- | --- | --- |
| 50 | 3.53 | 3.25 | 0.71 | 0.42 |
| 100 | 4.73 | 3.90 | 1.28 | 0.48 |
| 200 | 8.26 | 5.17 | 2.33 | 0.60 |
| 300 | 9.39 | 5.40 | 6.61 | 0.73 |

With a real `facade.json` of 25 KB in place of the 60 entries, one run at 300 cards: a visible report 32.11 ms in 0.1.6
and 0.81 ms in the candidate; a title 35.08 ms and 0.10 ms.

The page gains least in a frame with a state: it still reads the whole state and compares every card. Most of its gain
is in the frames between states, where the breathing dots out of view no longer cost.

End to end, on 2026-12-11 from 22:34 to 23:05: this build packaged and installed in VS Code 1.150.0, its panel open,
while the ad rehearsal ran real agents on three machines, up to 224 at once (113 on this Mac and 111 on another). Each
process's CPU time was read every second, and the table gives its share of one core over 10-second windows:

| Process | Mean | Median | 95th percentile | Most |
| --- | --- | --- | --- | --- |
| Extension host | 7.0% | 4.5% | 23.0% | 52.6% |
| The window's renderer: its terminals, the panel and the rest of the window | 21.6% | 18.1% | 63.1% | 89.4% |
| Facade Framework's daemon | 3.1% | 1.8% | 6.5% | 28.5% |

In #145, 0.1.6's extension host stayed near 94% with about 300 agents.

What made 0.1.6 slow, in the order it cost:

1. **The icons.** Each state read and parsed `facade.json` once for each card (`entryIcon`), and each report made a
   state: about 0.1 ms a card with a 25 KB file. The candidate reads it once a state (`entryIcons`, VIEW-16).
2. **Every card for one report.** Each report made every card's facts, compared them all, set every tab's title and
   made the whole state, its menus by a search for each card. The candidate makes again only the card the report is
   about, and the other cards and the state only where that card changed (VIEW-57); the tabs' titles are set only
   where a name or reference changed (TAB-11).
3. **The roster.** Each report took the roster's lock and read the file, though most change nothing of it. The
   candidate takes them only for a report that changes the roster or drops an agent (AGENT-1).
4. **The page.** Each state wrote every card, measured every first line and moved the eyes; and every breathing dot,
   in view or not, is a layer the page composes again on any change. The candidate writes only the cards that changed
   (VIEW-58), measures only the first lines that changed (VIEW-14), and keeps still the dots out of view (VIEW-23).

### Known limits

- A report that changes a card still makes and sends the whole state, as VIEW-57 sends one: at 300 cards, 0.76 ms of
  the host and a 5.40 ms frame of the page.
- The page compares each card it is sent with the one it drew, so a state costs it a little for every card.
- The agent pickers still read `facade.json` once a row as they open (`entryIcon`): about 30 ms for 300 agents with a
  25 KB file, once an opening.
- With hundreds of agents the window's renderer is its busiest process; which of its terminals, the panel and the rest
  of the window costs what is not measured.

### JetBrains

The plugin has no process of its own. Its panel works on the IDE's event thread, which also handles typing, so that
thread's CPU time is what it costs. The part `scale` of the [journeys](acceptance.md#jetbrains-journeys) measures it in
a real IDE, with N made-up agents in ten folders and 34 rows in view, folder headings included. The test schedules a
report about every 50 ms. The list announces a separate change for at least nine of ten visible reports, and none for a
new title.

| Agents | Visible report | New title | All Working | All Working, each with a new title every second |
| --- | --- | --- | --- | --- |
| 50 | 4.8 ms | 1.4 ms | 7% of a core | 8% of a core |
| 100 | 3.4 ms | 1.4 ms | 6% | 9% |
| 200 | 4.1 ms | 1.8 ms | 8% | 10% |
| 300 | 4.5 ms | 2.4 ms | 8% | 10% |

These are for IntelliJ IDEA 2026.3.1. In 2025.2.4 a visible report took 3.9 to 5.3 ms and a new title 1.4 to 2.5 ms, and
the last two columns were 7% to 8% and 8% to 10%.

- With six times as many agents, a new title cost up to 1.8 times as much. No other figure rose by more than a quarter.
- All simulated agents have task text. A title change updates the row in the list model without triggering a row change
  notification (JB-5, JB-8).
- Green dots pulse in place while the panel is visible (JB-9). With reduced motion they stay steady.

## Reference

### Machine

A MacBook Air with an Apple M5, 10 cores and 32 GB, on macOS 27.2, with Node 24.21.0 and Google Chrome
157.0.8103.81. Each figure is the median of three rounds that alternate 0.1.6 and the candidate in the same period,
on 2026-12-11. The machine's one-minute load was 1.4 to 3.0.

### Running them

From `extension/vscode/`, after `npm run compile`:

```sh
node scripts/panel-scale.mjs
node scripts/panel-scale.mjs --tree <a compiled checkout of 0.1.6>/extension
node scripts/panel-scale.mjs --cards 300 --settings ~/.facade/facade.json
```

`--tree` measures another checkout's compiled `build/out`, its page's source and its style sheet. `--settings` takes
the cards' icons from a real `facade.json`, copied into a temporary folder. The page part needs Chrome or Chromium,
`CHROMIUM_EXECUTABLE` naming another; without one, it prints `no browser` for P2.

For the JetBrains plugin, from `extension/jetbrain/`:

```sh
FACADE_IT_ONLY=scale ./gradlew ideTest
```

It measures one IDE at a time. Its figures are from the same MacBook Air on 2026-12-31. Each is the median of five rounds
of ten measurement intervals, less what the event thread uses when nothing happens. The machine's
one-minute load was 2. The same figure can differ by a factor of two between runs.

### Updating this page

Measure 0.1.6 and the candidate in the same period, three rounds alternating, on a machine with nothing else busy;
note the machine. Keep the earlier version's column until the next release. For JetBrains, replace the table.
