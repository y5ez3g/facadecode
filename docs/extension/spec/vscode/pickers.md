# VS Code pickers

Use PICK for Filter, New, Resume, Go to Agent and Manage Machines. Find [commands](commands.md)
by ID. Compare common interactions with [JetBrains](../design.md).

Keep a choice attached to its target while data arrives. Filter, Resume and Go to Agent can
refresh location information. Drawing from memory must never make the picker wait for that
refresh. For launch and resume outcomes see AGENT-4 and AGENT-6.

## Rules

PICK-14, PICK-29 and PICK-40 set timing targets. Do not infer a measured result from these rules.
Use [performance checks](../../quality/performance.md) for evidence.

### Filter Agents

| ID | Rule |
| --- | --- |
| PICK-1 | WHEN the person runs Filter Agents, THE extension MUST show one native multi-select Quick Pick titled `Filter Agents`, with the placeholder `Select All, Auto, or specific folders` and the current filter's rows checked; WHILE the agents watch has not delivered its first snapshot, THE picker MUST be busy and list no rows. |
| PICK-2 | THE extension MUST list All, Auto, then folders with running agents or saved checks, one per machine and main folder, combining linked worktrees. |
| PICK-3 | WHEN a picker lists locations, THE extension MUST group them under one separator per machine, this machine's first as `{0} · Local` with its name, `This machine · Local` where Facade Framework reports none, and the others after it by name. |
| PICK-4 | Filter Agents and Location MUST follow the panel order inside each machine group (VIEW-42). Unranked folders MUST follow by name, with ties by path. The Worktree list MUST show the main checkout before linked worktrees sorted by name then path. |
| PICK-5 | WHEN a view or picker displays a location, THE extension MUST show its folder name; WHERE a row stands for the location - a location row, or New Agent's `Location` - it MUST lead with the location's actual `repo`, `worktree` or `folder` icon - `$(facade-repo)`, `$(facade-worktree)` or `$(facade-folder)`, U+EA62, U+EC7E or U+EA83 of `media/codicons.woff` - except New Agent's `Location` row in Devin (PICK-57), AND a location in the description of a row that stands for something else MUST have no icon. A worktree MUST show the name of its repository’s main folder as context except in PICK-28. Other locations and the rows in PICK-28 MUST show the parent path. Only the local macOS or Linux home and parents inside it MUST use `~`. A local home shown as `~` has empty context. |
| PICK-6 | THE extension MUST count running agents by folder, including all linked worktrees, as the picker opens and omit zero counts. |
| PICK-7 | WHEN Filter Agents opens, THE extension MUST count every running agent for `All` and the agents Auto shows for `Auto`, MUST show those counts as PICK-8 shows a location's, and MUST show no count where it is 0. |
| PICK-8 | WHERE the editor's Quick Pick has its internal `update`, THE extension MUST send it `hideCheckAll: true` before the picker shows, MUST mark every row button it sends afterwards `alwaysVisible`, and, except in Devin (PICK-57), MUST draw each count as a round badge button at the row's end in VS Code's default badge colors (`#616161` with white text in dark themes, `#CCCCCC` with `#333333` text in light ones), `99+` above 99, its tooltip `1 agent` or `{0} agents`; IF `update` is missing or throws, OR the editor is Devin, THEN THE extension MUST append ` · 1 agent` or ` · {0} agents` to the row's description instead. |
| PICK-9 | WHEN the person checks All or Auto, THE extension MUST uncheck every other row; WHEN the person checks a location, it MUST uncheck All and Auto; WHEN the person unchecks every row, it MUST check the window's default (PICK-12); WHEN the person clicks a row's badge, it MUST check or uncheck that row by these rules; WHEN the person presses Enter or OK, it MUST apply the checked rows; WHEN the picker closes otherwise, it MUST NOT change the filter. |
| PICK-10 | WHILE the person types in Filter Agents, THE picker MUST match each location's name and description, MUST keep every location of a machine whose name contains the text, its checked rows staying checked, and MUST NOT set an order of its own. |
| PICK-11 | THE extension MUST show running Pins once under every filter. It MUST show all other agents under All, those in workspace folders, their worktrees and subfolders under Auto, and those in the checked folders under manual selection. Filter Agents MUST combine a repository’s main folder and linked worktrees on the same machine in one row, even when panel grouping is off. |
| PICK-12 | THE extension MUST keep each workspace's filter in the workspace's state, `{"kind":"auto"}` for Auto and no choice for All; WHERE none is kept, it MUST apply Auto IF the window has a workspace folder, ELSE All, and MUST apply the other WHEN the window's folders change so; MUST read a folder or location an earlier version saved as that location checked once the catalog names its folder, and drop the machine, CLI, state and Pin choices it saved, as if none was kept where none is left; MUST keep a checked location without agents checked; and MUST NOT let the filter change access. A start MUST NOT change the filter, even where the filter then hides its agent, and opening an agent, from its card or Go to Agent, MUST NOT add it to Auto. |
| PICK-13 | WHEN Filter Agents opens, THE extension MUST draw the agent counts and cached locations immediately, then refresh displayed folders on their own machines according to PICK-55 and preserve the person’s draft selection, search and active row. |
| PICK-14 | WHEN the person runs Filter Agents after the agents watch has loaded, THE picker SHOULD show its rows within 0.1 s. |

### New Agent

| ID | Rule |
| --- | --- |
| PICK-15 | WHEN the person runs New Agent from the panel's title, an empty state or the Command Palette, THE extension MUST show one native Quick Pick titled `New Agent` with the placeholder `Select a CLI to start an agent`, busy and with no rows until it draws its rows once, complete, and MUST NOT ask another machine or redraw a row before the person opens the Location step; each later step MUST have Back to the step before, keeping what was entered, and Escape MUST end New Agent without a start. |
| PICK-16 | WHEN New Agent opens without a menu target, THE extension MUST check folders on disk in workspace order and preselect the first existing folder. IF none exists, THEN it MUST preselect this machine's home folder. It MUST NOT ask Facade Framework, show an error or use the panel's filter to make this choice. |
| PICK-17 | WHEN New Agent opens, THE extension MUST display a known start folder from memory and read it again in the background. For an unknown start folder it MUST read its location before listing its CLIs. |
| PICK-18 | WHEN New Agent draws the CLI rows of a location, as it opens or as a location is chosen, THE extension MUST draw at once the `cli.list` answer this window keeps for the location's machine and folder and then ask `cli.list` again, the answer replacing the kept one for the next New Agent without redrawing the open picker, and WHERE none is kept MUST ask `cli.list` for the location's folder on its machine before drawing; THE extension MUST keep the last answer for each machine and folder in the window's memory, IF an ask fails, THEN forgetting it; WHEN the workspace has loaded, it MUST ask once for the list of the folder New Agent would open at, unless one is kept; WHEN this machine's facade.json is saved, created or removed, it MUST ask again for every list kept for this machine; it MUST keep a step's answer while the person names the agent or goes Back, MUST list the usable CLIs in the settings file's order with their icons, none in Devin (PICK-57), and names, and MUST highlight the first usable CLI without starting it; THE extension MUST NOT list an entry `cli.list` reports with a problem of its own (SET-9) (PICK-20). |
| PICK-19 | WHEN New Agent draws its Options, THE extension MUST show `Location` led by the PICK-5 icon and described by its folder, context and machine, with no icon in the description. A worktree to create MUST lead with the worktree icon and be described by the full branch name, `New worktree from {repository}` and the machine. It MUST show `Name` with the draft name or `Automatic` and render names as plain text. In Devin no Options row has an icon (PICK-57). |
| PICK-20 | New Agent MUST distinguish an empty CLI list from a failed read. Only a successful empty result MUST suggest installing or configuring a CLI. A failed list MUST identify the target machine and the command to retry. An unreadable starting folder MUST point to Location. All three cases MUST preserve Options. On this machine it MUST also offer `Open Settings`. It MUST log read failures. For configuration problems reported by a successful local list it MUST offer `Edit in facade.json` once per problem per window, excluding uninstalled built-ins. |
| PICK-21 | WHEN the person chooses a CLI, THE extension MUST close the picker and send one `agent.start` with the CLI, the location's folder, the machine's selector for another machine, `worktree` for a worktree to make and `name` only where one was typed; AGENT-4 owns its result. |
| PICK-22 | WHEN the person chooses `Name`, THE extension MUST open the Input Box `New Agent · Name` holding the current name, with the placeholder `Enter a name or leave blank to use a random name` and no prompt, and WHEN Enter or Back is pressed, MUST return to New Agent with the text trimmed as the name, a blank one leaving it to Facade Framework. |
| PICK-23 | THE extension MUST NOT read or write a previous start's CLI or folder as New Agent defaults. |
| PICK-24 | WHEN Location opens, THE extension MUST show workspace locations, current selection and running agents’ folders under machine headings in `New Agent · Location` with `Select where the agent will run`. It MUST combine linked worktrees and their counts under each main folder per PICK-3 to PICK-8, highlight the current folder and restore the prior row on Back. A badge MUST select its row. A plain folder MUST return to New Agent and a repository MUST open PICK-28. |
| PICK-25 | WHEN Location opens, THE extension MUST draw known locations and `New Location...`, then resolve unclassified folders before displaying them, retaining ordinary folders on failure. It MUST skip unchanged redraws. It MUST preserve the active location across updates and log an automatic read failure. IF a folder explicitly selected by the person cannot be read, THEN the picker MUST show the reason and the next step. |
| PICK-26 | WHEN the person chooses `New Location...` WHILE the machines watch lists another machine, THE extension MUST ask `New Location · Machine` with the placeholder `Select the machine where the agent will run`, this machine first as `{0} · Local` with no state, then every other machine of the machines watch, labeled with its name and described with its selector where that differs and its state (`Online`, `Connecting`, `Disconnected`, `Sleeping`, `Unavailable` or `Sign-in required`); WHILE it lists none, THE extension MUST use this machine without asking. |
| PICK-27 | WHEN the folder is to be on this machine, THE extension MUST hide the picker and show VS Code's folder dialog titled `New Location` with the button `Select Folder`, opened at the current location where it is on this machine, going back on Cancel; WHEN it is to be on another machine, it MUST ask `New Location · Path · {machine}` with the placeholder `Enter an absolute folder path` and no prompt, MUST say `Enter an absolute folder path` for an empty text and `Enter an absolute folder path` for a relative one, and MUST have Facade Framework read an absolute one on that machine, IF it cannot, THEN keeping the path in the box and saying under it Facade Framework's reason as CALL-13 words it; a folder MUST be read with `location.list` on its machine before it is used, a failure on this machine saying `Facade Code could not read the selected folder: {0}. Check that the folder exists and that you have access to it.`. |
| PICK-28 | WHEN choosing a listed or newly located repository, THE extension MUST show `New Agent · Worktree` with `Select a worktree for {0}`, the main and linked worktrees with their folder names, parents, icons and counts, and `New Worktree...` last. The picker MUST draw its rows once and reuse a complete report from this Location flow. While waiting for the selected repository alone, Location MUST stay busy and accept Back and Escape. On failure the picker MUST offer the known rows. The current checkout MUST be active when present. An existing choice MUST use its exact folder on the selected machine, preserving a typed path when the report cannot identify its checkout. `New Worktree · {repository}` MUST request a nonblank branch name with `Enter a name for the new branch` and defer creation until CLI selection. |
| PICK-29 | WHEN the person runs New Agent, THE picker SHOULD draw its rows within 1 s, busy meanwhile. |

### Resume Agent

| ID | Rule |
| --- | --- |
| PICK-30 | WHEN the person runs Resume Agent without a menu target, THE extension MUST show at once one native Quick Pick titled `Resume Agent` with the placeholder `Select an agent or saved session to resume`, busy and with no rows, and MUST keep it busy until every batch has been drawn or has failed. |
| PICK-31 | WHEN Resume Agent opens, THE extension MUST ask at once for ① `agent.resume_list` with `scope` `machine` naming this machine and ② one `agent.resume_list` with `scope` `machine` for each other machine of the machines watch whose state is neither `unreachable` nor `ssh_interaction_required`, keeping the ended agents of both; WHEN ① has answered or failed, it MUST ask for ③ one `agent.resume_list` with `scope` `local`, `folder_scope` `cwd` and `folder` for each of the workspace's folders, not their worktrees, or one without `folder` when no folder is open, at most eight at a time, keeping their saved sessions; a batch of several calls MUST leave out each call that fails, and fail only where all of them do. |
| PICK-32 | WHEN global resume candidates arrive, THE extension MUST display local records first, then whole ready peer groups using cached locations or the plain folders. A refresh MUST redraw only changed content. The displayed folders MUST be refreshed according to PICK-55, preserving candidates and the active selection. |
| PICK-33 | WHEN the local record request has settled and a batch is ready, THE extension MUST add its rows in their places - the ended agents grouped by machine, this machine's first as `{0} · Local` (`This machine · Local` where it has no name) and the others by name, the newest first within each; the saved sessions after them under `Saved CLI Sessions`, the newest first - and MUST NOT change a row already drawn or move the cursor or the scroll position. |
| PICK-34 | THE extension MUST list one row for each machine, CLI and session, the one drawn first. |
| PICK-35 | WHEN Resume Agent draws a row, THE extension MUST show its CLI's icon (none in Devin, PICK-57) and no location icon; for an ended agent it MUST label it with its name as PICK-36 says, else its session name, else its title, else `-`, and describe it `{ago} · {folder} · {context} · {session}`, `{session}` being its session name where its row carries one, else its title; for a saved session it MUST label it with its session name, else its title, else `-`, and describe it `{ago} · {folder} · {context}`; it MUST cut a session name or title used as a label after 36 characters with `…` and pass the full text to the editor in the description wherever `{session}` appears, even if the label repeats it. Rows MUST follow PICK-5 for the location and MUST omit the session ID and machine address. `{ago}` MUST follow VS Code's short `fromNow` words in the editor's language: `just now` under 30 rounded seconds, then `{0} seconds ago`, `{0} minute ago`, `{0} hour ago`, `{0} day ago`, `{0} week ago`, `{0} month ago` and `{0} year ago` with their plurals, the unit changing at 60 seconds, 60 minutes, 24 hours, 7 days, 30 days and 365 days and rounded as VS Code rounds; a time ahead of the clock MUST show the language's date and time. |
| PICK-36 | WHERE a nonempty name repeats after case-sensitive trimming within one machine group of Resume Agent or Go to Agent, THE picker MUST label each such agent `{name} · {agent_id}`. Other names MUST appear without an ID. The full reference MUST remain available for search and targeting. |
| PICK-37 | WHILE the person types in Resume Agent, THE picker MUST list, besides the rows VS Code's own matching finds, each row that holds every word of the text in its label, its description or its other fields - its CLI's ID and name, complete path, reference, session ID, session name, title and machine name - one word at least in those other fields. |
| PICK-38 | IF a batch fails, THEN THE extension MUST leave it out; IF all requested lists fail, including where there are no peers to query, THEN it MUST close the picker and say `Facade Code could not load agents or saved sessions: {0}. Use Resume Agent to try again.` with batch ①'s reason; WHEN every batch is done and none found a row, THE placeholder MUST say `No agents or saved sessions are available to resume. Use New Agent to start one.`, and MUST NOT say it before. |
| PICK-39 | WHEN the person chooses a row, THE extension MUST close the picker and send `agent.resume` with the row's `target` unchanged; AGENT-6 owns its result. |
| PICK-40 | WHEN the person runs Resume Agent, THE picker SHOULD appear within 0.1 s and draw this machine's batch within 1 s, and MUST accept a choice among the rows drawn while other batches are awaited. |

### Go to Agent

| ID | Rule |
| --- | --- |
| PICK-41 | After refreshing the same agents, THE picker MUST skip redraws if the location descriptions are unchanged. WHEN Go to Agent opens, THE extension MUST show its title and `Select a running agent to open its terminal`, draw the running agents as soon as the watch is ready, and refresh their displayed folders according to PICK-55. |
| PICK-42 | THE extension MUST list in Go to Agent each running managed agent of the agents watch once, grouped by machine, this machine first as `{0} · Local` (`This machine · Local` where it has no name) and the others by name, the newest start first within each; WHILE none runs, its placeholder MUST say `No agents are running. Start a new agent or resume a previous session.`. |
| PICK-43 | WHEN Go to Agent draws a row, THE extension MUST retain the CLI icon (none in Devin, PICK-57), the name and the short ID per PICK-36. An unnamed row MUST use the title as its label under PICK-35's 36-character limit, or `-` without a title. Its description MUST include elapsed time, folder and context, then the full title where present, and no location icon. |
| PICK-44 | WHILE the person types in Go to Agent, THE picker MUST match rows as PICK-37 does, the other fields being the CLI's ID and name, the complete path, the reference, the title and the machine's name. |
| PICK-45 | WHEN the person chooses a row of Go to Agent, THE extension MUST close the picker, open that agent's terminal as TAB-4 and TAB-20 say and select its card, and MUST NOT add the agent to the workspace's roster. |
| PICK-46 | IF the agents watch cannot be read, THEN THE extension MUST close Go to Agent and say `Facade Code could not load running agents: {0}. Reload the window and try again.`. |

### Manage Machines

| ID | Rule |
| --- | --- |
| PICK-47 | WHEN the person runs Manage Machines, THE extension MUST show `Manage Machines` with the placeholder `Select a machine to manage`: this machine first as `{0} · Local` (`This machine · Local` where it has no name) with no state, then the other machines of the machines watch by name, each described with its state (`Online`, `Connecting`, `Disconnected`, `Sleeping`, `Unavailable` or `Sign-in required`), then under `Options` the row `Add Machine...`, the cursor on the machine last chosen, else this machine. The local, remote and Add Machine rows MUST use the native `device-desktop`, `globe` and `add` icons respectively. |
| PICK-48 | WHEN a machine is chosen, THE extension MUST show `Manage Machines · {name} (Local)` (with `This machine` if unnamed) or `Manage Machines · {name} ({state})` with Back, its placeholder `Select an action` (or the machine's SSH error where another machine has one), offering `Sign In...` first where this machine's saved SSH connection to it carries a command to sign in (DAPI-38), `Open SSH Terminal` and `Remove...` where that connection exists, and `Rename...` for every machine; THE extension MUST take that connection from this machine's own row of the machines watch. Available actions MUST use the theme icons `sign-in`, `terminal`, `edit` and `trash` as described above. |
| PICK-49 | WHEN the person chooses `Add Machine...`, THE extension MUST ask `Manage Machines · Add` with the placeholder `Enter an SSH destination (user@host). Use --bidirectional to let the host connect back.`, with no separate prompt, saying `Enter an SSH destination` for an empty text, and WHEN Enter is pressed MUST close the picker and open a terminal `Add Machine` running Shell's `facade machine add` with the words typed, `--bidirectional` moved before the others wherever it was typed. |
| PICK-50 | WHEN the person chooses `Sign In...`, THE extension MUST close the picker and open a terminal `Sign In to {0}` running the window's `facade machine` with the words that follow `facade machine` in the connection's command to sign in; WHEN the person chooses `Open SSH Terminal`, it MUST close the picker and open a terminal `SSH · {0}` running `ssh` with the connection's saved SSH arguments, or with its destination alone where it saved none. |
| PICK-51 | WHEN the person chooses `Rename...`, THE extension MUST ask `Manage Machines · Rename` holding the machine's name, with the placeholder `Enter a new machine name. It appears after @ in agent addresses.`, and no prompt, MUST NOT check the name itself, leaving it to Facade Framework (SHELL-20), and WHEN Enter is pressed on a changed name, trimmed, MUST send `machine.rename` with the machine's selector and that name, the step busy; IF it fails, THEN it MUST say `Facade Code could not rename {0}: {1}.` with the reason and next step from EXT-13; it MUST then return to the machines. |
| PICK-52 | WHEN the person chooses `Remove...`, THE extension MUST ask in a modal dialog `Remove the connection to {0}?`, with the detail `Remove Connection deletes the saved connection to {0} and tries to remove this machine’s SSH key from {0}. Access from {0} to this machine stays unchanged.<br><br>Remove Both Connections also tries to remove the reverse connection and revoke SSH access from {0} to this machine.<br><br>Agents on {0} keep running.` and the buttons `Remove Connection` and `Remove Both Connections`, and WHEN one is chosen MUST send `machine.remove` with the machine's selector and the scope `plain` or `bidirectional`, the step busy (SEC-36, SEC-37). WHEN the result's `authorization` is `requires_administrator`, it MUST ask for the permission (PICK-53). IF `there` is `refused`, THEN it MUST warn `Removed the connection to {0}. The remote machine rejected this machine’s SSH key, so Facade Code could not verify the remote settings.`; IF `there` is otherwise not answered, or its `key` failed, it MUST warn `Removed the connection to {0}. Facade Code could not remove this machine’s SSH key from {0}: {1}. The key may still work.`; IF `there.return_connection` failed, or with `bidirectional` `there` is neither answered nor `refused`, it MUST warn `Removed the connection to {0}. Facade Code could not remove the connection from {0} to this machine: {1}.`; IF the permission was not got, it MUST warn `{0} can still sign in to this machine. To remove its SSH key, open a terminal as an administrator and run "{1}".`, `{1}` being `facade machine remove --bidirectional <ID>`. IF `authorization` failed after removal, THEN it MUST report `Removed the connection to {0}. Facade Code could not revoke SSH access from {0} to this machine: {1}.` with `Run 'facade machine remove --bidirectional <ID>' in a terminal.` The saved connection is already gone. IF the call itself fails, THEN it MUST say `Facade Code could not remove the connection to {0}: {1}.` with the reason and next step from EXT-13. It MUST then return to the machines. |
| PICK-53 | THE extension MUST run Shell's own `facade machine add` for Add Machine and Sign In in a terminal, with the window's Facade home as `FACADE_HOME`, that the editor does not keep across a restart or a reload (`isTransient`); MUST rename and remove a machine only with Facade Framework's `machine.rename` and `machine.remove`, naming it by its selector, a failure's reason being Facade Framework's as CALL-13 words it; WHERE a removal needs Windows administrator permission, MUST run the bundled `facade machine authorized-keys remove <ID> --ask` with that home, except in a remote window; and MUST NOT change a machine any other way. |

### Reading locations

| ID | Rule |
| --- | --- |
| PICK-54 | THE extension MUST take every folder as a location, with or without Git, as `location.list` reports it on its machine, and MUST say nothing of a missing Git; WHEN the agents watch first reports an agent working in a folder, THE extension MUST read that folder's location once with `location.list` on its machine. |
| PICK-55 | WHEN a location-bearing picker or card details opens, except for PICK-28 and PICK-59, THE extension MUST display known locations from memory first and refresh the displayed folders on their machines, updating changed rows without resetting selection. THE extension MUST also refresh workspace folders at startup, when they change, and when a local agent appears outside them. Arrivals during a read MUST share the follow-up read. |
| PICK-56 | IF a folder's read fails, whether read in the background or as a workspace folder read on its own, THEN THE extension MUST keep what memory has for it and write the failure to the `Facade Code` log; IF a workspace folder's read fails AND the folder is not on this machine's disk or is no folder, THEN THE extension MUST give it no locations, write that to the log AND count its read as answered, not failed; IF an automatic refresh fails on startup, on an agent arrival, on a workspace change or while a picker is open, THEN it MUST log the failure and keep the cached locations. |

### In Devin

| ID | Rule |
| --- | --- |
| PICK-57 | WHERE the editor's name (`vscode.env.appName`) starts with `Devin`, THE extension MUST give no row of New Agent, Resume Agent or Go to Agent an icon, MUST start the description of each Resume Agent and Go to Agent row with its CLI's display name and ` · `, AND MUST show the counts of Filter Agents and the Location step after the rows' descriptions (PICK-8), those rows keeping their icons. |

### From a folder heading

| ID | Rule |
| --- | --- |
| PICK-58 | WHEN New Agent Here... runs from a folder heading, THE picker MUST preselect the group's machine and folder, using the main checkout for a repository, and highlight the first usable CLI regardless of card order. It MUST allow edits and wait for a CLI before starting. |
| PICK-59 | WHEN Resume Agent Here... runs, THE picker MUST name the folder and remote machine where applicable, use only exact folders on that machine per the guide, include linked checkouts only for a folder heading, and display the deduplicated, sorted results once. It MUST preserve the candidate's target. |

## Filter Agents

A window whose workspace holds the repository `facadecode`, with agents in its worktree `fix-login`, in its subfolder
`extension` and in the home folder, and one on the machine `gpu`:

```text
Filter Agents             Select All, Auto, or specific folders
[ ] All          Agents on all reachable machines                                    (5)
[x] Auto         Agents in this workspace’s folders and worktrees                            (3)
    m910q · Local
[ ] facadecode   ~/code                          (2)
[ ] extension    ~/code/facadecode               (1)
[ ] ~                                            (1)
    gpu
[ ] api          /work                           (1)
```

`facadecode` counts the two agents in `fix-login`. Auto includes those agents and the one in `extension`.

| Part | Comes from | Read when |
| --- | --- | --- |
| Running agents, their folders and machines | The `agents` watch | Its snapshot as the window starts, then each change |
| A folder's location: kind, repository and main folder | `location.list` on the folder's machine | On the agent's arrival (PICK-54) and when a view displays it (PICK-55) |
| Machine names | The `machines` watch | Its snapshot, then each change |
| The current filter | The workspace's state | As the window starts |

| Action | Result |
| --- | --- |
| Check All or Auto | Every other row is unchecked |
| Check a location | All and Auto are unchecked; several locations can be checked |
| Click a row's badge | Checks or unchecks that row |
| Uncheck every row | The window's default is checked: Auto with a folder, All without (PICK-12) |
| Enter or OK | The checked rows apply |
| Escape | The filter stays as it was |

## New Agent

New Agent as it opens in the same window, with `facadecode` as the first workspace folder:

```text
New Agent                        Select a CLI to start an agent
  Claude Code                                     <- first usable CLI
  Codex
  Muse Code
  ── Options ──
  Location      facadecode · ~/code · m910q
  Name          Automatic
```

Use the selected machine to read its folder (NET-24). Use PICK-47 for the state labels
and `This machine` wherever the local name is missing.

## Resume Agent

Resume Agent Here... uses `Resume Agent · {folder}` and appends ` · {machine}` for a remote folder.
With no matches the picker says `No agents or saved sessions to resume here.` (PICK-59).

| Batch | Call | Keeps | Drawn |
| --- | --- | --- | --- |
| ① This machine | `agent.resume_list`, `scope` `machine` naming this machine | Its ended agents | In this machine's group |
| ② Each other machine | One `agent.resume_list` per machine of the `machines` watch, `scope` `machine`, all at once, none for a machine that is unavailable or requires sign-in; a call that fails is left out | Their ended agents | In each machine's group, as whole groups become ready after the local request settles |
| ③ Saved sessions, once ① has answered or failed | One `agent.resume_list` per workspace folder, `scope` `local`, `folder_scope` `cwd`, at most eight at a time; one for the home folder with no folder open; a call that fails is left out | Their saved sessions | Under `Saved CLI Sessions` |

| Part | Ended agent | Saved CLI session |
| --- | --- | --- |
| Icon | Its CLI's; none in Devin (PICK-57) | Its CLI's; none in Devin |
| Label | Its name, `{name} · {agent_id}` where PICK-36 says; else its session name, else its title, cut after 36 characters with `…`; else `-` | Its session name, else its title, cut after 36 characters with `…`; `-` without either |
| Description | `{ago} · {folder} · {context} · {session}`, `{session}` being its full session name or, if absent, its full title | `{ago} · {folder} · {context}` |

`{ago}` is how long ago, from the time Facade Framework gives the item, in PICK-35's words; `{context}` is a
worktree's repository, else the folder's parent (PICK-5). In Devin each description starts with `{cli} · `, the
CLI's name (PICK-57). A stopped agent and a crashed one look alike. A session
name is the row's `session_name`, and a title its `title`, an ended agent's being the one its CLI set; when a row
carries a session name is Facade Framework's (DAPI-22). Typing
matches both, whichever shows.

## Go to Agent

The picker is titled `Go to Agent`, its placeholder `Select a running agent to open its terminal`. Its rows are
grouped by machine, this machine first as `{name} · Local` (`This machine · Local` where it has no name), the others
by name, the newest start first within each:

| Part | A running agent |
| --- | --- |
| Icon | Its CLI's; none in Devin, where the description starts with `{cli} · `, the CLI's name (PICK-57) |
| Label | Its name, with ` · {agent_id}` for repeats in this machine group (PICK-36). An unnamed agent uses its CLI title cut after 36 characters with `…`, or `-` if missing |
| Description | `{ago} · {folder} · {context} · {title}`: how long since its run started, a resumed agent counting from its resume, in PICK-35's words; its folder's name; a worktree's repository, else the folder's parent; the full title its CLI set, where there is one |

No row says its machine, which its group names, or its state, which its card shows. Typing also matches the CLI's ID
and name, the complete path, the reference, the title and the machine's name. Choosing a row opens the agent's
terminal and selects its card; going to an agent adds nothing to Auto (PICK-12).

## Manage Machines

When changing the arguments to `facade machine add`, check
SHELL-19 for the absolute path requirement
on `--home`. Run Add Machine and Sign In in a terminal so SSH can ask the person about a
host key or password (PICK-53).

## Why it works this way

- Most people use one main agent per folder. Starting here should take one choice.
- Nielsen's response time limits
  explain the targets in PICK-14, PICK-29 and PICK-40. A tenth of a second feels immediate,
  a second can interrupt the flow and a wait of ten seconds risks losing attention.

- The agents watch already has the running agents (DAPI-19). Start with the opening counts and
  cached folders. A worktree can change its main checkout while the picker is open. Refresh the
  location and retain checked projects, draft selection and the active target (PICK-13, PICK-55).
- Without a menu target, New Agent starts locally. A sleeping peer can delay an otherwise local
  start (DAPI-16). Refresh the displayed folders in Location. Keep an already displayed CLI list
  stable until the next opening or Enter could launch a different program.
- Resume Agent accepts a local choice while peers are still answering. Adding a batch must keep
  existing rows and scroll position. A location refresh may update descriptions without replacing
  candidates (PICK-32, PICK-33).
- Saved sessions are listed per folder, one call each. All at once would send Facade Framework a burst of calls for
  a large workspace, and one at a time would be slow, so eight at a time. The workspace's folders alone are asked,
  as a repository's worktrees can be many, each a call of its own.
- The badges and the missing select-all box follow Source Control Graph's reference picker: a count reads at a
  glance at each row's end, and a select-all box would check All, Auto and every location at once, which means
  nothing.
- A repository has one folder row in Filter Agents and Location. Its worktrees have separate launch targets in the Worktree step.
- `~` is how a shell prompt writes the home folder. Another machine's paths stay whole rather than guessed, as
  Facade Framework gives no home folder for it (PICK-5).
- Auto follows working locations. A Pin does not change which workspace contains a folder.
- Manage Machines renames and removes through Facade Framework's own calls, which say their own reason, and a
  removal there is the one SEC-36 gives Shell and the editor alike. Facade
  Framework judges a name (SHELL-20); a check of the editor's own had
  drifted from it. Adding and signing in run Shell's own command in a terminal because SSH asks its questions there:
  a host's fingerprint, a password.
- New Location lists every machine with its state, as Manage Machines does. Whether a machine can be reached is
  Facade Framework's to know (NET-4), and where it cannot read a folder there, its
  reason and the command to run tell the person more than a machine left out.
- The pickers follow VS Code's [Quick Pick guidelines](https://code.visualstudio.com/api/ux-guidelines/quick-picks):
  a title for each step of a multi-step flow, a placeholder for every input, separators for obvious groups, a
  multi-select for closely related choices made in one step, and an option to create a new item, `New Location...`.

## Not done

- No filter by CLI, state or Pin, and no machine as a filter of its own: a machine's name typed in the search keeps
  its locations.
- Keep the opening counts. There is no manual refresh button or key to check every row. All shows every agent.
- Without a folder target, New Agent starts locally. A direct target can name another machine
  (PICK-58). Never persist CLI lists beyond the window. Remember only this machine's last folder.
- No branch check, worktree creation or deletion in a picker: worktrees are Facade Framework's
  (LIFE-34, LIFE-35), and Facade Extension runs no Git (EXT-17).
- No saved sessions of worktrees, of other folders or of other machines in Resume Agent, no age limit of the
  extension's own (ended agents expire as LIFE-20 says), and no preview of a
  session.
- No machine change and no name check of the editor's own: Facade Framework's `machine.rename` and `machine.remove`
  and Shell's `facade machine add` and `facade machine authorized-keys` make every change.
- No webview: each picker is VS Code's own Quick Pick (EXT-7).

## Identify a location

A location is identified by its machine and path. Compare resolved local paths case-insensitively
on Windows and macOS. Match remote paths exactly. A label cannot identify a location. Treat
external text literally, even when it looks like an icon reference. Filtering never changes
access, a launch target or the roster.

## Pitfalls

- A targeted location read can share one already in progress. A workspace refresh also rereads
  workspace folders. Avoid triggering one for each unknown folder.
- Set up the native picker before assigning rows so later updates preserve visible buttons.
  Reuse separators when adding rows or keyboard navigation can jump.
- The badges are fixed SVG images in VS Code's default badge colors, one for dark themes and one for light; a theme's
  own badge colors do not reach them.
- Each batch keeps one kind of row, whatever its answer holds: ① and ② their ended agents, ③ its saved sessions,
  one call per folder (LIFE-23 says what each scope lists). Batch ① names this
  machine by its ID with `scope` `machine`, as ② names the others, and PICK-34 still keeps the row drawn first.
- On Windows only the home folder itself appears as `~`. A folder inside it keeps its full parent path.
- Equal names sort by their paths with `localeCompare`, so letter case and the editor's language can decide a tie.
- Where the editor still shows select-all, checking every row at once keeps only the first
  newly checked All or Auto (PICK-8, PICK-9).
- Use Shell for adding a machine or removing a key with administrator permission. Rename and
  Remove use Framework calls and machine selectors. Names can repeat. Read this machine's saved
  connections from its own row. The peer's row describes what the peer saved.

## Inconsistencies and open questions

1. **All's and Auto's counts (to confirm).** One wording of the decision gives All the description
   `Agents on all reachable machines · {n} agents` and Auto `Agents in this workspace’s folders and worktrees · {n} agents`. PICK-7 and the implementation
   give them `Agents on all reachable machines` and `Agents in this workspace’s folders and worktrees` with the count as a badge, ` · {n} agents` only without the internal
   update, and no count at 0. Options: (a) PICK-7; (b) the count always in the description and no badge on these two
   rows.
3. **Saved sessions with no folder open (to confirm).** PICK-31 asks for the home folder's, as before.
6. **The order of other machines.** `New Location · Machine` lists them in the machines watch's order
   while the other lists sort machines by name. The choice between these orders remains open.
7. **The reason when all of Resume Agent fails.** PICK-38 says batch ①'s reason, so the message is the same however
   the batches race. Options: keep; the first failure's.
9. **The internal update.** The look depends on VS Code applying an unknown Quick Pick property as given, read in
   VS Code 1.148's code but not yet seen in a real editor on Windows.
12. **Go to Agent lists agents it cannot reach.** Its rows are the agents watch's, as the cards are (PICK-42), so an
    agent whose machine cannot be reached is listed, and opening it says `unable to reach {0}` (TAB-20). The earlier
    specification left such a machine out. Options: keep, as the cards do; leave them out.
13. **A workspace folder that cannot be read stays listed.** If a batch fails and the editor
    retries each folder, a temporary read failure preserves cached locations and logs the error
    (PICK-25, PICK-56). A start there can fail with Framework's reason (AGENT-5). A folder missing
    from disk loses its locations. Whether to omit temporarily unreadable folders remains open.
14. **Response targets.** PICK-14, PICK-29 and PICK-40 stay planned until their times are recorded on release
    fixtures (`docs/extension/quality/acceptance.md`).
