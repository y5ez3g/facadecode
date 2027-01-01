# Facade Code for JetBrains

## Design and quality review

Use this guide to review a change to the panel, tabs, pickers or settings. The
[plugin reference](../../docs/extension/spec/jetbrains.md#reference) owns behavior. These questions describe how to judge the
result in IntelliJ IDEA.

**Design by subtraction. Require consistency across views and across frames.** Remove what a person
can comfortably do without. Shared elements must look and behave alike. Anything outside the intended
change must remain unchanged.

### Design

**Start with the person's next action.** Open the control with ordinary data. What will the person
look at first? What will a click or Enter do? Can they tell before trying it? The target of the
action should be easier to find than any optional setting or explanation.

**Justify each element.** Identify the task, the existing way to do it and the Facade behavior or
IntelliJ precedent behind the design. Apply the same two questions to a proposed addition and to an
existing control.

1. Can the person still complete the task if we remove this?
2. If so, does the remaining path impose real effort, such as repeated navigation, losing context
   or guessing which item is correct?

If the task is still straightforward, use the existing path. Extra information alone does not justify
another badge, hint, tooltip or step. Keep enough words to explain a choice, distinguish two similar
targets or help someone recover. For example, a quiet panel lamp can signal a request for input.
The terminal already contains the question. A second lamp on the folder adds no action.

**Use the host's language.** Keep the [Facade workflows](../../docs/extension/spec/pickers.md)
recognizable. Use IntelliJ's controls, theme, typography, focus behavior and keyboard conventions.
The [IntelliJ popup API](https://plugins.jetbrains.com/docs/intellij/popups.html) supports both list
choices and custom content. The decision to center the three header pickers and
**Rename Agent** belongs to Facade. A row's menu and details stay by that row (JB-7).

**Check the reading order.** Read both a selected and an unselected row. The primary text,
supporting detail and grouping should remain distinguishable in both.
Check that clipped names really lack space and that gaps still make sense with just one or two results.

| Picker | What the person needs to know | Behavior to preserve | Reference |
| --- | --- | --- | --- |
| Filter Agents | Which scope will apply? Which folders are checked? | All and Auto are exclusive presets. Folders can accumulate across machines and searches. One check covers a repository and its linked worktrees (JB-17). Counts use the opening snapshot and stay in one column. Hover reveals the path only for a clipped location (JB-20). Navigation moves the current row. Click or Space toggles without closing. Enter or Apply confirms. Escape or clicking outside discards. | JB-10 and [checkbox semantics](https://plugins.jetbrains.com/docs/intellij/checkbox.html) |
| Resume Agent | Which previous session is mine? | Group recent agents by machine, then show saved sessions. Search by name, task or folder. A one-line hint near the pointer identifies the working directory (JB-20). Keep the identifying text legible, the time secondary and the choice direct. | JB-15 and [Recent Files](https://www.jetbrains.com/help/idea/recent-files-and-changes.html) |
| New Agent | What will start, and where? | Highlight the first available CLI for the explicit folder or current project. The focused search field filters by CLI name or key. A native Location dropdown and optional Name field sit below the CLIs (JB-18). Hover reveals the path of a clipped location or worktree (JB-19). Editing either field keeps the person in the picker. Choosing a CLI starts the agent. | JB-15 and [Search Everywhere](https://www.jetbrains.com/help/idea/searching-everywhere.html) |

### Quality

**Forms and feedback (JB-34, JB-35, JB-67, JB-129, JB-130).** Name the action on the button.
Put examples in empty fields. A name that can be left blank shows **Random name** only while empty.
Distinguish a search with no matches from an empty history or a failure. Use the notice title for the event
and its target. Give the reason once and offer an action only when it can help.

**Row hover (JB-13, JB-16).** In all three searches, both machine lists and the Location dropdown,
move from the selected row to another row, a caption or divider and back. The pointer gets a quiet
highlight with the panel's theme color. The selected row keeps its blue fill. Check that pointer
movement leaves the keyboard target, checks, focus and all text positions alone. Scroll under a
stationary pointer, let another batch arrive, then use the keyboard or leave the list. Look for
a stale highlight, a second selection or a change to the path hint delay.

**Hover and grouping.** Check right-aligned captions in all three grouped lists with only the local machine,
with a remote machine and after narrowing a search to one result. Scroll to the end of a multi-machine
Resume list. Check the top edge too. No fragments from the preceding row should remain. In Resume, Filter, Location and
Details compare the same directory. Only the icon and path belong in the hint. Test the first and last rows,
long paths, counts, the add button and Apply. Leaving a target or scrolling must clear the hint (JB-16, JB-19, JB-20).

**Location and search.** Check the 8 px selection inset against a native searchable popup in each density.
The selection must align with the search field unless a persistent scroll bar occupies the right edge.
In that case, measure the right inset from the track. Measure from the painted checkbox and badge edges
to the selection. The native checkbox includes transparent space. At the last row measure 8 logical pixels
from the viewport to the footer divider or popup edge. Repeat after scrolling and keyboard navigation.
In Location, measure the first caption from the top edge. The caption itself supplies the space
above the first choice. Do not add the bottom inset to the top. Record the first dropdown,
viewport and row widths. Open New Worktree, cancel, then reopen Location. Compare the widths
and the right edge of Add with the first opening in both themes and at 125% zoom (JB-18).
Compare short and overflowing lists. Capture the first paint before waiting for any animations.
Test macOS with a mouse connected. The bar must float over the rows and hide, although a standard IDE
list keeps its bar in view then. Check
that opening, delayed results and positioning a selection near the end of Location do not reveal
the thumb. Reopen Location and repeat. Check that the first wheel gesture or keyboard scroll
moves the view and shows the thumb. Test reaching for the bar directly. Scroll through hundreds
of rows and drag to the end. Check expansion and fading. Then set Show scroll bars to Always in macOS
and reopen the project. The thumb must be visible on the first
overflowing frame and after the pointer leaves. Inspect the right corners of the highlight and the final digits
of each count. Filtering must keep row and button bounds unchanged unless a persistent scroll bar
gains or releases its column.
Check the last pixel of More and Add with the bar visible and after it fades. The button must
receive the click in both cases
(JB-7, JB-10, JB-13, JB-16, JB-18).
Agent, folder and worktree icons start in the same column. New Location uses the IDE's Add icon
in that column, matching the VS Code action. Its label stays aligned with the locations above it.
Compare repositories with no count, a single digit and a long count. Rows without a count use the
full text width. The Add icon stays at the same distance from the right edge on all three. Moving
onto the row reveals the icon over a soft text fade. Moving onto the icon changes only its rounded
background. Compare with More on a folder, agent and machine. Hover over Add even when the name fits.
Check for the repository icon and path. Counts and gaps have no hint (JB-13, JB-18, JB-19).
Scroll a long list to both ends. Test the repository button, keyboard navigation,
returning from the local chooser, and cancelling a remote path. Confirm a late result cannot take the draft.

**Across views, compare like with like.** Place all three pickers side by side with the same theme,
density, window size and scale. Check the shared width and top edge, title treatment, list insets,
row heights, text baselines, icon alignment and selection styling. Compare the search fields in
Filter, Resume and New Agent. A difference needs a reason in the task, such as a checkbox for multiple choices.
An unexplained difference fails review even if each picker looks good on its own.
Compare a fast short reply with a delayed one and with a long list. Count complete rows above the footer, including in a
small frame. During loading allow eight CLI rows in New Agent and ten records plus one caption in
Resume when space permits (JB-27).

**Across frames, name what may change before performing the action.** All other regions must keep
their appearance, position and hit areas. Compare the first frame, intermediate frames, the settled
state and the return path. A single frame of unrelated movement, lost hover or wrong selection is a
defect even if the final screenshot looks right.

| Action | Expected change | What stays stable |
| --- | --- | --- |
| Move from the panel to an agent tab, menu, picker or details | The terminal or popup receives input. A regular file or another tool window gets the IDE's own selection back. | While working in Facade the visible panel's stripe button keeps the same selected color, logo and bounds. Opening or hiding the panel preserves its alert badge and count (JB-9, JB-24). |
| Hide the panel, change the number of agents needing attention and reopen it | The button uses IntelliJ's upper-right dot. Hover for the filtered total, including folded agents and Pins. Red takes priority over yellow. At zero the dot and total disappear (JB-9, JB-24). | The button bounds, the visible panel title, its actions and the lower-right dots on rows and tabs. |
| Switch themes with a PNG, SVG and theme-specific CLI icon | Each row and tab shows the same artwork as its CLI in each theme (JB-9). Unknown names use the pearl robot. | Icon size, text origin and dot center. |
| Wait for input, report an error, then resume work | Only the light changes on the row. The screen reader gives the reason once in the row’s name. Details stay unchanged (JB-8, JB-54, JB-72). | Task, name, text origin, row height, hover target and selection. |
| Follow an agent from work to a question, an error and idle | The row and tab pulse green together, then show steady yellow, steady red and finally no dot. Reduced motion keeps green steady (JB-9). | The icon, dot center, name, close button and neighboring tabs. Focus and filtering never clear a tab's dot. |
| Move between rows or across a row button | Reveal the button and any disclosure together. Fade only the text under the approaching action. Keep the arrow and menu icon sharp. | Text origins, row bounds, lamp position, pulse phase and surrounding gap. Related hover elements enter and leave together (JB-9, JB-13). |
| Pin or unpin in either the panel or the editor | The Pinned group and IntelliJ's native tab pin agree (JB-11). | The active editor, tab titles, input focus and panel scroll position. A closed tab stays closed. |
| Compare the agent and group menus | Show details or start and resume first, then manage the agent or reorder its group, then stop. Pinned offers only Stop and Unpin Agents. | Use a single native separator between sections. Skip an empty movement section and keep Stop last (JB-6, JB-65). |
| Open a row menu and continue to details or a new name | The menu hands over to the details view at its final position or the centered name field | The originating row remains highlighted until that view closes. The card does not jump from below the row to above it (JB-8, JB-13). |
| Right-click a row, or Ctrl-click it on macOS | Nothing | The whole panel, the open tab and focus. Menus open from **⋮** and the keyboard (JB-23). |
| Navigate or toggle a filter | Navigation changes the current row. A toggle changes the affected checks. | The two states remain distinguishable. Searching and clearing the query preserves checked locations (JB-10). |
| Search, clear, load or receive results | The results change. Additional rows scroll within the original bounds (JB-27). | The upper edge, search field, query and active input stay in place. Filter and New Agent keep their footers still, even with no matches. A late reply cannot replace a newer result or reopen a dismissed picker (JB-7). |
| Change the launch location | The location and valid CLI choices update. | The edited name and position of the editing controls survive the refresh. The previous location's choices cannot launch (JB-15). |
| Resize the panel | Available text space and header action overflow adapt. | Icons and names keep their origins. Text should not flicker back and forth at a width threshold (JB-7, JB-12). |

### Connection, selection and terminal input

Before the first snapshot, check the connecting message and a failed connection. Choose two
commands while disconnected. Only the last name should appear. Reconnect before and after the
30-second limit. A late reply must leave the editor alone (JB-37).
Reopen the project after folding Pinned and a folder, including after a change of filter (JB-4).
Use Find Action with a different agent selected in the editor and in the panel. The editor takes
priority. Check the same commands with a normal file selected and with no agent selected. Showing
details for a hidden agent must leave its group closed (JB-38).
Shift-drop several files, including spaces and quotes, on an agent terminal. Check the exact input
and verify the files are still in place. Repeat without Shift and with a sign-in tab (JB-39).

### Machines and input

Compare Manage Machines with New Location (JB-28). Their rows share the same text origins as Resume.
Hover over a clipped machine name in both lists. The hint shows the same icon and the full name.
A name that fits, the destination, the state and More have no hint (JB-131).
Compare short and long states. Both lists use the same right edge. When More appears, only the end
of the text fades into the row background. Compare that transition with an agent task and a folder
heading. Only the management list has machine actions.
Change IDE zoom while the panel is already open. Its rows and buttons must scale together (JB-5).
Move from the row to **⋮**, back into the row, then off it. Only the button background changes at the
button boundary. Compare the rounded fill with the panel and verify that an open menu keeps it visible
even when the pointer moves into the menu (JB-13, JB-28).
Read the two removal choices. Check the direction of each connection and that agents keep running.
Cancel with Escape and confirm the same machine remains selected (JB-117).
In Settings, check all four options for closing a project and the explanation about restarting the IDE.
Rename a machine so it sorts to a new position. The selection should follow the same machine.
Watch New Agent while choosing New Location, opening a remote path and returning to the machine list.
Both steps share one child popup. Its top and sides stay still. The draft stays visible in place with
one uninterrupted shade. Check the selected machine and scroll position on return. Escape from the
machine list should return to New Location in the Location dropdown. Cancel the local folder chooser
and check that the draft stayed visible throughout (JB-18, JB-28, JB-29).
On a repository in Location, Add replaces the count in place on pointer hover. Keyboard navigation
keeps the count visible and Right opens the worktree input. Compare all five single-field popups at
the same scale. Only the parent picker should dim. Click its visible area to dismiss the input without
starting a CLI. Confirm an invalid remote path, cancel it, then try another machine. Check the original
draft, keyboard focus and the bottom edge before and after the round trip (JB-29).

Check both empty states. Only the first button should use the IDE's primary style (JB-85).
In Details, hover over a shortened session name, start time and directory. Compare the icon with
the one on the card. Only the screen reader should hear the session prefix. Select the address
and let the agent change state. No status or reason should appear. The selection must survive (JB-72).

### Evidence for a review

- Use the [isolated IDE setup](README.md#build-and-check). Capture the running plugin with comparable
  data, theme, density, window size and scale. Look at it at normal viewing size before zooming in.
- Compare dark and light themes, regular and compact density, narrow and wide windows, long and short
  lists, duplicate names and mixed-language text. Include loading, no matches, no data and failures
  when relevant. Each state should explain what happened without redundant instructions.
- Exercise the same task by keyboard and pointer. Check focus, cancellation, rapid repetition and
  late responses. Review motion at normal speed and frame by frame. Check pixels outside the regions
  expected to change. A stable pair of endpoints cannot establish what happened between them.
- Report separately what was observed, what felt unclear, what was tested and what remains unverified.
  Distinguish captures of a component from a recording of the complete window, pointer and focus.
  Passing functional tests alone leaves visual and interaction quality open.
