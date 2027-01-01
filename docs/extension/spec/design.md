# Facade Code in an editor

Compare the same task in VS Code and JetBrains. Keep differences that follow native editor conventions.
For exact behavior use [VS Code](vscode/rules.md) or [JetBrains](jetbrains/rules.md).

A person who changes editors should recognize the task, know which agent or folder a command will
affect and know what will stay in place. Both clients use the same CLI images (`extension/media/agents/`),
command catalog (`extension/l10n/`) and Framework operations. Each uses its editor's controls, text
metrics, theme, focus indicators, keyboard navigation and accessibility APIs.

### Decide what belongs

For each control, identify the next action it helps with. Can the person complete the task without it?
If so, would the remaining path cost repeated navigation, lose context or leave a real choice ambiguous?
Keep the shortest clear explanation and remove anything that adds no useful action.

A resizable panel already has details and a terminal. Hover should leave the reader alone. In a picker
of fixed width, a clipped path can conceal which of two targets the person is choosing. Reveal the path
there and disambiguate duplicate labels for keyboard users too. A folder status dot adds no action.

### Reading a picker row

Use a fixed gap between a name and a muted description. Separate adjacent facts within the same
text style with a middle dot when they need a boundary. A separate column supplies its own boundary.
Keep the punctuation and spacing stable through selection, hover and theme changes. This applies
to both native Quick Pick labels and descriptions and the JetBrains row renderer (JB-16, JB-28).

### What to compare

Use the same data in both editors. Check the target and effect of the command across editors. Compare
geometry and paint within each editor at its own scale. For every action, name what may change before
trying it. Check the beginning, transitions, settled state and return path. A single unrelated jump,
lost hover or focus change fails review even if the two endpoints match.

| Task | Expected change | Keep stable |
| --- | --- | --- |
| Scan a panel | Default to one line grouped by folder. Show the CLI, name, task and status. Reveal row actions together. | Icon, lamp, text origins, hit areas and neighboring rows during hover. Keep the row highlighted from menu to details. |
| Pin or open a tab | Pin changes membership and the existing tab mark. Opening a row reveals its terminal. Closing a view detaches it. | Pin should leave the active file and input alone. A late response cannot take focus. Closing a view never stops the agent. |
| Filter | Move the current row independently of the checks. Confirm once to apply. Dismiss to discard. Group worktrees by repository on each machine. | Search, refresh and late location discovery preserve the draft. A pinned agent appears once. |
| Resume | Choose a specific recorded agent or session by name, task, location and time. | Keep the chosen identity through loading and sorting. Distinguish no matches from a failed read. |
| Start | A folder action targets that folder. Otherwise prefer the current project and the first available CLI. Only a CLI choice starts an agent. | Changing location retains the name and search. Old results cannot launch. Use the exact checkout even when Filter combines it. |
| Configure | Use the editor for editor preferences. Open the file reported by Framework to edit CLI configuration. | Keep project preferences separate from Framework configuration. Cancellation writes nothing. |

### Existing differences

The editor-specific rules remain authoritative for shipped behavior. When a client changes, amend its
owning rule and tests together. Preserve existing preferences across upgrades.

- VS Code offers two list styles and optional grouping (VIEW-11, VIEW-41). The single-line menu
  currently borrows space from the summary (VIEW-44). Status can replace the task and the green lamp
  pulses (VIEW-23, VIEW-25). JetBrains keeps the task beside the name when the light changes
  and lends only the end of its single row to visible actions (JB-8, JB-13).
- JetBrains rows and tabs pulse green together while working and show steady yellow for input
  or red for errors. The tool window button shows only yellow and red, even with the panel
  open (JB-9). VS Code uses a spinner on working tabs (TAB-14).
- In VS Code a Pin reveals the tab and closing a marked tab removes the Pin (TAB-28, TAB-29).
  JetBrains shares one Pin between the panel and the IDE's Pin Tab. The current editor and tab titles
  stay in place. Closing a view retains its Pin (JB-11).
- Both clients stop a closing project's agents by default (WIN-21, JB-31). JetBrains keeps them running when the
  IDE restarts. In VS Code a restart stops them too.
- For group stop, compare the actual targets. VS Code specifies current members (VIEW-44). JetBrains
  requires membership both at menu open and at invocation. A folder excludes Pins. The Pinned menu
  stops only Pins and clears each Pin after its stop succeeds (JB-6, JB-64).
- Both clients show nonzero opening counts in Filter. In JetBrains, Location shows the count for
  each exact checkout, while Filter combines the repository's checkouts (JB-17, JB-18). VS Code uses Quick Pick and separate steps for name and location (PICK-8, PICK-15, PICK-22).
  JetBrains uses centered native pickers with inline name and location. In both editors a row menu stays
  with its row and never opens on a right click (VIEW-45, JB-23). Rename Agent opens where the pickers do
  (AGENT-10, JB-7). VS Code groups Resume by machine (PICK-33). JetBrains groups by machine and then saved sessions,
  newest first in each group (JB-15). Filter, Resume and Location keep the divider and machine name
  even when only one machine or one matching item remains (JB-16).

## Verify a shared interaction

| Contract | VS Code rules | Evidence |
| --- | --- | --- |
| Multi-selection, exclusive presets, default scope and cancellation | PICK-9 to PICK-13 | Both clients run the same filter cases (`extension/test/filter.json`). A dismissed draft must cause zero writes. |
| Opening, detaching and restoring running agents | TAB-6, TAB-7, AGENT-17 | Exercise the installed package with a temporary home and a fake CLI. Check the target and number of requests as well as the active editor. |
| Native presentation | VIEW-11, VIEW-41, PICK-1, PICK-15 | Compare Filter, Resume and New Agent side by side. Check the search baseline, icons, insets, selection and reading order. |

Use keyboard and pointer, light and dark themes, normal and compact density, narrow and wide windows,
long and empty lists, duplicate names and mixed scripts. Record the exact build and environment.
Report component tests, full-window recordings, performance results and unverified combinations separately.
The [acceptance guide](../quality/acceptance.md) describes what an editor journey proves.
