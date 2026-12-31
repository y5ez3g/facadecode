# Pickers

## Guide

Facade Extension has five pickers for the agents a person works with and the machines they run on. **Filter Agents**
chooses which running agents the panel shows. **New Agent** starts a CLI as an agent at a location. **Resume Agent**
brings back an ended agent, or starts one from a session a CLI saved itself. **Go to Agent** opens any running
agent's terminal. **Manage Machines** adds and signs in to machines through Shell's own command, and renames and
removes them through Facade Framework. Each is VS Code's own Quick Pick, so it looks, searches and answers keys as
the editor's pickers do.

Filter Agents, New Agent and Resume Agent follow one principle: draw each row once, complete, from what Facade
Extension already holds, and ask Facade Framework only for what memory cannot answer. Filter Agents asks nothing as
it opens: the agents watch ([DAPI-19](../../framework/spec/interfaces/daemon-api.md)) keeps the running agents in
memory, and each folder's location is read once, when an agent is first seen working there. New Agent asks this
machine alone before it draws: one `location.list` when the start folder's kind is not known yet, and one `cli.list`
unless the window keeps that list (PICK-18). It asks another machine only in Location or when the person
chooses New Agent Here... on that machine (PICK-58). Resume Agent opens
at once and fills in three batches: this machine's ended agents, each other machine's, and, once this machine has
answered, the sessions the CLIs saved in the workspace's folders. In every picker, a row once drawn never changes.

This page owns every picker: what it lists, in what order, what each row says, when each part is drawn and which
Facade Framework call answers it, and how the locations the pickers show are named and read. The start and the
resume that a choice sends are AGENT-4 and AGENT-6. The controls and words every picker shares are EXT-7 and EXT-12,
and the panel the filter acts on is VIEW-9. The calls are those of the
[Daemon API](../../framework/spec/interfaces/daemon-api.md), and the words those of the
[glossary](../../framework/glossary.md).

Filter Agents draws the cached locations and then updates them:

```mermaid
sequenceDiagram
    participant P as Person
    participant X as Facade Extension
    participant F as Facade Framework
    F->>X: the agents watch - a snapshot, then each change
    X->>F: location.list, once per folder, when an agent is first seen working there
    F-->>X: the folder's location - a repository, a worktree or a folder
    P->>X: Filter Agents...
    Note over X: first draw from memory
    X-->>P: All and Auto, then each machine's locations, with their counts
    X->>F: location.list for displayed folders
    F-->>X: refreshed location kinds and repositories
    X-->>P: update rows, retaining the selection
    P->>X: checks rows, then Enter
    X-->>P: the panel shows the agents the filter selects
```

This sequence covers New Agent with no menu target. New Agent Here... starts on the selected machine (PICK-58).

```mermaid
sequenceDiagram
    participant P as Person
    participant X as Facade Extension
    participant F as Facade Framework
    P->>X: New Agent...
    X-->>P: the picker, busy, with no rows
    Note over X: start folder - the first workspace folder on disk, else this machine's home folder
    opt the folder's kind is not in memory
        X->>F: location.list for that folder, on this machine
        F-->>X: a repository, a worktree or a folder
    end
    Note over X: a CLI list this window kept is drawn at once instead,<br/>and this answer kept for the next New Agent
    X->>F: cli.list for that folder, on this machine
    F-->>X: its CLIs and any settings problem
    X-->>P: the usable CLIs, Location and Name, drawn once
    opt a settings problem this window has not said
        X-->>P: a warning with Edit in facade.json
    end
    opt the person chooses Location
        X-->>P: this machine's locations from memory, at once, busy
        X->>F: location.list: the workspace's folders here, other machines' unknown agent folders there
        F-->>X: their locations, a worktree made meanwhile included
        X-->>P: the new rows, in their places, as each read answers
        P->>X: a folder on another machine
        opt the folder is a repository
            X-->>P: its working folders and New Worktree...
            P->>X: an existing folder or a new branch
        end
        X->>F: cli.list on that machine
        F-->>X: that machine's CLIs
        X-->>P: its CLIs, Location and Name
    end
    P->>X: a CLI
    X->>F: agent.start
    X-->>P: the picker closes, the new card is selected and its terminal opens
```

Resume Agent opens at once and adds each batch as it answers:

```mermaid
sequenceDiagram
    participant P as Person
    participant X as Facade Extension
    participant F as Facade Framework
    P->>X: Resume Agent...
    X-->>P: the picker at once, busy, with no rows
    par 1, then 3. this machine
        X->>F: agent.resume_list, scope machine, this machine
        F-->>X: this machine's ended agents
        X-->>P: this machine's group
        X->>F: agent.resume_list, scope local, one workspace folder each, at most eight at once
        F-->>X: the sessions the CLIs saved there
        X-->>P: Saved CLI Sessions
    and 2. each other machine, unless unavailable or requiring sign-in
        X->>F: agent.resume_list, scope machine, one call per machine
        F-->>X: each machine's ended agents
        X-->>P: the other machines' groups, once all have answered
    end
    Note over P,X: before a batch is drawn, its folders not in memory are read with location.list
    X-->>P: busy ends - the placeholder says nothing was found only if none of the three found a row
    P->>X: a row
    X->>F: agent.resume with the row's target
    X-->>P: the picker closes, the card is selected and its terminal opens
```

Go to Agent lists the running agents of the agents watch, once their folders have been read again:

```mermaid
sequenceDiagram
    participant P as Person
    participant X as Facade Extension
    participant F as Facade Framework
    P->>X: Go to Agent...
    X-->>P: the picker, busy, with no rows
    Note over X: the running agents from the agents watch
    X->>F: location.list for every running agent's folder and the workspace's folders, each on its machine
    F-->>X: their locations
    X-->>P: the running agents by machine, the newest first, drawn once
    P->>X: an agent
    X->>F: attach to its terminal
    X-->>P: the picker closes, its terminal opens and its card is selected
```

Manage Machines draws the machines watch, renames and removes a machine through Facade Framework, and adds one
through Shell's own command:

```mermaid
sequenceDiagram
    participant P as Person
    participant X as Facade Extension
    participant F as Facade Framework
    participant S as Shell, facade machine add
    P->>X: Manage Machines...
    X-->>P: this machine, then the others with their states, from the machines watch
    P->>X: a machine, Rename..., a new name
    X->>F: machine.rename with the machine's selector, the step busy
    F-->>X: done, or Facade Framework's reason
    X-->>P: the machines again
    P->>X: Add Machine..., an SSH destination
    X->>S: facade machine add, in a terminal of its own
    S-->>P: SSH's questions and Shell's words, in that terminal
```

### Rules

**Filter Agents**

1. **PICK-1** Filter Agents is one native multi-select Quick Pick titled `Filter Agents`, its placeholder
   `Select All, Auto, or specific folders`. It opens with the current filter's rows checked. Until
   the agents watch has delivered its first snapshot, it is busy and lists no rows.
2. **PICK-2** Its rows are `All`, described `Agents on all reachable machines`; `Auto`, described `Agents in this workspace’s folders and worktrees`; then each folder
   with an agent or a saved check. A repository and its worktrees share one row under the main folder.
3. **PICK-3** The locations are grouped by machine under a separator naming it: this machine first, as
   `{name} · Local` (`This machine · Local` where Facade Framework reports no name), then the other machines by name.
4. **PICK-4** Filter Agents and New Agent's Location step follow the panel's folder order within
   each machine (VIEW-42). Unranked folders follow in name order with ties by path. Repositories,
   ordinary folders and home have equal priority. Inside a repository the main worktree leads, followed
   by linked worktrees in folder name order with ties by path.
5. **PICK-5** Location text uses the folder’s name. A repository or plain folder shows its parent, and a worktree shows the name of its main repository folder except in the repository’s own worktree list, which shows the parent path (PICK-28). Local macOS and Linux paths show the home folder as `~` and shorten parents beneath it. Windows and remote paths show their absolute parent.
   A row that stands for a location - a location row, or New Agent's `Location` - leads with its kind's icon, `repo`,
   `worktree` or `folder`. Each is Facade Extension's own copy of that codicon, so an editor whose codicons lack one,
   as some forks lack `worktree`, still shows it. A location in the description of a row that stands for something
   else, such as an agent, has no icon: words come before it there.
6. **PICK-6** A folder’s count includes its running agents and those in all linked worktrees. Count once at
   opening, omitting zero. Combine the counts if a refresh identifies a worktree's repository.
7. **PICK-7** `All` counts every running agent and `Auto` the agents Auto shows, taken as the picker opens. They show
   their counts as the location rows do, and no count at 0.
8. **PICK-8** A count is a round badge at the row's end, in VS Code's default badge colors, its tooltip `1 agent` or
   `{0} agents`, and the picker has no select-all box, as Source Control Graph's reference picker has none. Both need
   the editor's internal Quick Pick update, the one exception to DEV-1's rule against VS Code's internals, and so does
   the badge of New Agent's Location step (PICK-24). Where the editor has none, or it fails,
   the box shows and each count follows the description instead: `Agents on all reachable machines · 7 agents`, `/work · 1 agent`.
   In Devin, whose pickers show a row's buttons only under the pointer, each count follows the description too
   (PICK-57).
9. **PICK-9** Checking All or Auto unchecks every other row. Checking a location unchecks All and Auto, and several
   locations can be checked. Unchecking every row checks the window's default, Auto in a window with a folder and All
   in one without (PICK-12). A click on a row's badge checks or unchecks that row. Enter or OK applies the checked
   rows; Escape leaves the filter as it was.
10. **PICK-10** Typing matches a location's name and context, and a machine's name keeps every location of that
    machine. While text is typed, VS Code hides the separators and orders the matching rows as it does by default.
11. **PICK-11** All filters show this workspace's running Pins first, with a heading only when grouped (VIEW-41). All shows every running
    agent. Auto includes the same Pins for crash notifications (AGENT-15) and stopping on close (WIN-21), even on other machines.
    It also shows agents working in the workspace's folders, their worktrees and folders inside them.
    Manual selection also shows agents in the checked folders on the chosen machines. A previous
    worktree check selects its main folder. This grouping affects only display, never launch or the actual working path.
12. **PICK-12** Each workspace keeps its filter across reloads. Until the person chooses one, the filter is Auto in a
    window with a folder and All in a window without one. It
    follows the window's folders as they change: Devin adds a folder to its agent workspaces without restarting
    extensions, so a filter read only at the start would stay All there. A folder or location that an earlier version
    saved is read as that location checked; the machine, CLI, state and Pin choices it saved are dropped, and where
    none is left the filter is as if none was chosen. A checked location
    where no agent runs any more stays checked. The filter changes only what the panel shows and grants no access. No
    start changes it, even one it then hides, and opening an agent through Go to Agent adds nothing to Auto.
13. **PICK-13** Filter Agents shows cached locations immediately, then refreshes the displayed folders on their machines. A changed location updates in place and keeps the current checks, search and cursor.
14. **PICK-14** Its rows appear within 0.1 s of the command, Nielsen's limit within which a response feels instant.

**New Agent**

15. **PICK-15** New Agent is one native Quick Pick titled `New Agent`, its placeholder
    `Select a CLI to start an agent`, the same flow from the panel's title, its empty states and
    the Command Palette. It is busy with no rows until it draws them once, complete, so an Enter meanwhile starts
    nothing. Opening never asks another machine and never redraws a row. Every later step has Back to the step
    before, keeping what was entered; Escape ends New Agent and starts nothing.
16. **PICK-16** Without a menu target, New Agent opens at the first workspace folder that still exists on the
    workspace machine, in workspace order. With no such folder it opens at that machine's home folder.
    The extension checks the folders on disk silently. The panel's filter has no effect on this choice.
17. **PICK-17** New Agent uses the known start folder immediately and refreshes its kind in the background. It reads an unknown start folder before listing its CLIs.
18. **PICK-18** The CLI rows come from `cli.list` for the location's folder on its machine. The window keeps its last
    answer for each machine and folder, in memory, and forgets it when an ask fails. A New Agent that finds one, as it
    opens or as a location is chosen, draws it at once and asks again, the answer kept for the next New Agent and
    never drawn into the open picker; one that finds none asks before it draws. The window also asks once for the
    start folder's list when the workspace has loaded, and again for this machine's lists when facade.json is saved,
    created or removed. Naming the agent or going Back keeps the step's answer. The rows are the usable CLIs in the
    settings file's order ([SET-6](../../framework/spec/interfaces/settings.md)), each with its icon (VIEW-16) and
    name. New Agent highlights the first usable CLI. Starting requires a choice.
    An entry with a problem of its own
    ([SET-9](../../framework/spec/interfaces/settings.md)) is never a row; on this machine New Agent says the problem
    instead (PICK-20).
19. **PICK-19** Under `Options`, `Location` leads with the PICK-5 icon and describes the folder and context, followed by the machine, with no icon in the description. A new worktree leads with the `worktree` icon and describes the full branch name, `New worktree from {repository}` and the machine. `Name` shows the name entered or `Automatic`. Names and paths remain plain text.
20. **PICK-20** Only a successful list with no usable CLI suggests installation. A failed CLI lookup names the machine and offers a retry through New Agent. An unreadable starting folder directs the person to Location. The local list offers `Open Settings`; both keep `Location` and `Name`. Read failures go to the log. A local configuration problem reported by a successful list still offers `Edit in facade.json` once per problem per window.
21. **PICK-21** Choosing a CLI sends one `agent.start` - the CLI, the location's machine and folder, the branch of a
    worktree to make, and a name where one was typed - and closes the picker at once. AGENT-4 owns the card, the
    terminal and a refusal.
22. **PICK-22** `Name` opens `New Agent · Name`, an Input Box holding the current name, its placeholder
    `Enter a name or leave blank to use a random name`. Enter or Back returns to New Agent with that name, trimmed; a
    blank name is left to Facade Framework, which picks one ([LIFE-9](../../framework/spec/lifecycle.md)).
23. **PICK-23** New Agent never reads or saves a previous start's CLI or folder for the next start.
    Each opening uses the defaults above, including after a start on another machine.
24. **PICK-24** `Location` opens `New Agent · Location`, with `Select where the agent will run`.
    List the workspace locations, every running agent's folder and the current location, grouped by
    machine as in Filter Agents (PICK-3 to PICK-8). Each repository and its linked worktrees share
    one folder row and count. Highlight the current folder. A plain folder returns to New Agent.
    A repository opens the worktree list (PICK-28), even when only the main worktree exists. A badge
    chooses its row. Back restores the folder or `New Location...` row that opened the next step.
25. **PICK-25** Location shows known folders immediately. Hold unclassified folders until their read identifies any linked worktrees, keeping the folder itself on failure. Skip unchanged redraws. It reads the displayed folders in the background, updates their names, icons and grouping, and keeps the highlighted row when present. `New Location...` remains available after a failed refresh.
26. **PICK-26** Only `New Location...` asks for a machine when the machines watch lists another one. Show this
    machine as `{name} · Local`, without a state, then every other machine with its state, one that is unavailable or
    requires sign-in too. Use the same local and remote machine icons as Manage Machines (PICK-47).
    Where Facade Framework cannot read a folder there, the path step says why (PICK-27).
27. **PICK-27** On this machine the folder comes from VS Code's folder dialog, opening at the current location. On
    another machine it comes from a typed absolute path, which Facade Framework reads on that machine before New
    Agent goes on. A path it cannot read stays in the box, with Facade Framework's reason under it, and the command
    to run where it gives one, such as a sign-in's ([DAPI-38](../../framework/spec/interfaces/daemon-api.md)),
    worded as CALL-13 says.
28. **PICK-28** Both a listed repository and a repository found through `New Location...` open
    `New Agent · Worktree`. Show the list once, with all its rows in place. Reuse the repository's
    complete report for this Location flow, including after Back. While waiting for a missing report,
    keep Location busy and allow Back or Escape. A failed read leaves the known choices available.
    Each row shows its actual folder name, parent path, icon and per-folder
    agent count. The main checkout adds `Main worktree` to the description. Include known linked worktrees
    even when idle. Use the chosen machine's folder report. Highlight the current checkout when present,
    otherwise the main one. Selecting an existing folder preserves its path and machine.
    If a remote report cannot match a typed path to a checkout, keep the typed path.
    `New Worktree...` under `Options` opens `New Worktree · {repository}` and asks for a nonblank branch name. Back keeps the draft.
    Facade Framework checks the branch and makes the worktree at the start
    ([LIFE-34](../../framework/spec/lifecycle.md)), after a CLI is chosen.
29. **PICK-29** New Agent's rows appear within 1 s of the command, Nielsen's limit within which the person's flow of
    thought stays unbroken, its busy state showing meanwhile.

**Resume Agent**

30. **PICK-30** Global Resume Agent is one native Quick Pick titled `Resume Agent`, its placeholder
    `Select an agent or saved session to resume`, opened from the panel's title, the empty panel and the
    Command Palette. It opens at once, busy and empty, and stays busy until every batch has answered or failed.
31. **PICK-31** It asks at once for ① this machine's ended agents and ② each other machine's, one call per machine,
    leaving out a machine that is unavailable or requires sign-in; once ① has answered or failed, it asks for ③ the
    sessions the CLIs saved themselves in each of the workspace's folders - not in their worktrees - or in the home
    folder when no folder is open, at most eight folders at a time. A call that fails is left out of its batch.
32. **PICK-32** Global Resume Agent shows local records first, then each complete remote group as it is ready. Refresh location descriptions on the same candidates and redraw only when they change.
33. **PICK-33** After the local records settle, show the available batches in place, keeping the list usable while others load: the ended agents grouped by machine, this machine
    first as `{name} · Local` (`This machine · Local` where it has no name) and the others by name, the newest first
    within each; then, under `Saved CLI Sessions`, the saved sessions, newest first. A row once drawn never changes,
    and rows added later move neither the cursor nor the scroll position.
34. **PICK-34** Nothing is listed twice. Which ended agents and saved sessions the resume list offers is Facade
    Framework's ([LIFE-23](../../framework/spec/lifecycle.md)); Facade Extension keeps one row for a machine, CLI and
    session: the one drawn first.
35. **PICK-35** A row shows its CLI by its icon, who or what it is in its label, and when and where in its description,
    as the table below says. A session name or title used as a label gets up to 36 characters, then `…` if longer,
    to leave room for the time and location. The description keeps the full text even when it repeats the label.
    The editor clips the end of the line to fit. Elapsed time follows VS Code's short wording in the editor's
    language, from `just now` under 30 rounded seconds to `{0} seconds ago`, `{0} minute ago` and on to years.
    A time ahead of the clock shows its date and time.
36. **PICK-36** In Resume Agent and Go to Agent, a name that repeats within a machine group gets the short agent
    ID, as `{name} · {agent_id}`. Names on different machines already have distinct group headings.
    Search and targeting keep the full reference.
37. **PICK-37** Typing matches the name, the CLI's name, the folder's name and complete path, the reference, the
    session ID, name and title, and the machine's name; a match in a field the row does not show still lists it.
38. **PICK-38** The placeholder says `No agents or saved sessions are available to resume. Use New Agent to start one.` only once all three batches are
    done and none found a row. A batch that fails is left out. Where every request fails, including with no peers to query, the picker closes and says
    `Facade Code could not load agents or saved sessions: {0}. Use Resume Agent to try again.`, with this machine's batch's reason.
39. **PICK-39** Choosing a row sends `agent.resume` with the row's exact target and closes the picker; AGENT-6 owns
    what follows.
40. **PICK-40** Resume Agent appears within 0.1 s and draws this machine's batch within 1 s, within Nielsen's first two
    limits; the rows drawn stay usable while other machines answer.

**Go to Agent**

41. **PICK-41** Go to Agent opens with `Select a running agent to open its terminal`. Once the agents watch is ready, it displays the running agents from memory and refreshes their locations in the background.
42. **PICK-42** Its rows are the running agents of the agents watch, grouped by machine as Resume Agent's ended agents
    are, this machine first as `{name} · Local` and the others by name, the newest start first within each. With no
    agent running, its placeholder says `No agents are running. Start a new agent or resume a previous session.`.
43. **PICK-43** Each Go to Agent row shows the CLI icon and the agent's name (PICK-36). An unnamed agent uses its title
    with the same 36-character limit as Resume Agent (PICK-35), or `-` if missing. The description shows elapsed
    time, folder, context and the full title, with no location icon (PICK-5).
44. **PICK-44** Typing also matches the CLI's ID and name, the complete path, the reference, the title and the
    machine's name.
45. **PICK-45** Choosing a row closes the picker, opens the agent's terminal (TAB-4, TAB-20) and selects its card
    (VIEW-43). Going to an agent adds nothing to Auto.
46. **PICK-46** Where the agents cannot be read, the picker closes and says `Facade Code could not load running agents: {0}. Reload the window and try again.`.

**Manage Machines**

47. **PICK-47** Manage Machines, opened from the panel's `…` menu and the Command Palette (VIEW-3, CMD-5), lists this
    machine first as `{name} · Local`, without a state, then the other machines by name with their states, then
    `Add Machine...` under `Options`. Use the editor's `device-desktop` for this machine, `globe` for every
    other machine regardless of state and `add` for Add Machine. The cursor starts on the machine last
    chosen, else this machine.
48. **PICK-48** Choosing a machine opens its step, `Manage Machines · {name}`, which says its state and any SSH error,
    and offers only what applies to it: Open SSH Terminal and Remove... for another machine with this machine's saved
    SSH connection, Sign In... first where that connection carries Facade Framework's command to sign in
    ([DAPI-38](../../framework/spec/interfaces/daemon-api.md)), and Rename... for every machine.
    Sign In, Open SSH Terminal, Rename and Remove use the editor's `sign-in`, `terminal`, `edit` and `trash`
    icons respectively, with the theme's ordinary icon colour.
49. **PICK-49** `Add Machine...` asks for an SSH destination and its options in one placeholder, explaining that
    `--bidirectional` lets that machine connect back to this one, then closes the picker and opens a terminal running
    Shell's `facade machine add` with them ([SHELL-19](../../framework/spec/interfaces/shell.md)), where SSH's
    questions are answered. Shell reads its own options before the SSH target and passes everything after it to ssh,
    so `--bidirectional` goes first wherever it was typed.
50. **PICK-50** `Sign In...` opens a terminal running that command, where the person signs in; `Open SSH Terminal`
    opens a terminal running `ssh` with the connection's saved SSH arguments.
51. **PICK-51** `Rename...` asks for the new name and sends it, with the machine's selector, in Facade Framework's
    `machine.rename`, then returns to the machines. It checks no name itself: Facade Framework judges it
    ([SHELL-20](../../framework/spec/interfaces/shell.md)), and a failure says `Facade Code could not rename {0}: {1}.` with
    Facade Framework's reason and the next step (EXT-13).
52. **PICK-52** `Remove...` asks first, in a modal dialog with `Remove Connection` and `Remove Both Connections`, then sends Facade
    Framework's `machine.remove` with the machine's selector and the scope `plain` or `bidirectional`, which does what
    Shell's `facade machine remove`, without and with `--bidirectional`, does ([SEC-36 and
    SEC-37](../../framework/spec/security.md)), and returns to the machines. Where this machine's key file needs
    Windows administrator permission, the extension asks for it ([SEC-47](../../framework/spec/security.md)). It then
    says only what could not be removed, each in a warning. A failure of the call says `Facade Code could not remove
    the connection to {0}: {1}.` with Facade Framework's reason and the next step (EXT-13), while failure to revoke access locally after removal reports the partial result, the reason and the terminal command to retry with the machine ID.
53. **PICK-53** Add Machine's and Sign In's terminals run Shell's `facade machine add` with the window's Facade home.
    The editor does not keep them across a restart or a reload: after a restart it would run the command again,
    adding the machine once more and, for a two-way connection, asking for Windows' administrator permission again.
    A rename's or a removal's reason is Facade Framework's, worded as CALL-13 says. The editor changes no machine
    itself: it opens Shell's terminals, sends these two calls, runs Shell's `facade machine authorized-keys remove
    <ID> --ask` where a removal needs administrator permission, and draws its pickers. In a remote window, where
    nobody would see Windows' prompt, it does not run it and says the command instead.

**Reading locations**

54. **PICK-54** Every folder is a location, with or without Git, as `location.list` reports it on its machine
    ([`LocationKind`](../../framework/spec/interfaces/daemon-api-types.md#locationkind)), and nothing is said of a
    missing Git. Each running agent's folder is read once, when the agents watch first reports an agent working
    there.
55. **PICK-55** The workspace folders are read at startup, when they change and when a local agent appears outside them. Filter Agents, the Location step, Resume Agent, Go to Agent and card details draw cached locations first. Each then re-reads the folders it shows on their own machines and updates the open view.
56. **PICK-56** A folder whose read fails - read in the background, or a workspace folder read on its own - keeps
    what memory had, and the failure goes to the `Facade Code` log. A workspace folder whose read fails because it is
    gone from the disk, deleted since the window opened, or is no folder now has no locations: the log says so, and
    its read counts as answered, not failed. If no workspace folder can be read during an automatic refresh, the log records the failure and the picker keeps the locations it can display. An explicitly chosen folder reports its failure in the picker flow (PICK-27).

**In Devin**

57. **PICK-57** Devin's pickers leave an empty place where a row's icon is an image, as every CLI's is, and show a
    row's buttons only on the row under the pointer or the one the keyboard highlights. Devin draws its pickers itself,
    and no extension can show the buttons of other rows. So in Devin no row of New Agent, Resume Agent or Go to Agent
    has an icon, and their rows line up. New Agent's CLI rows are named by their CLIs already; a Resume Agent or Go to
    Agent row's description starts with its CLI's name instead, as `Claude Code · 7 hours ago · fix-login · facadecode`.
    Filter Agents and the Location step keep their icons, which are Devin's own kind, and say each count after the
    description (PICK-8). Facade Extension knows Devin by the editor's name.

**From a folder heading**

58. **PICK-58** New Agent Here... on a folder heading opens New Agent at the group's folder on its machine.
    For a repository, use the main checkout regardless of card order. Highlight the first usable CLI.
    Location and Name remain editable. Only accepting a CLI starts an agent.
59. **PICK-59** Resume Agent Here... opens `Resume Agent · {folder}`, adding ` · {machine}` on a peer.
    Query that machine for ended agents and saved CLI sessions in the heading's folder and all its current
    linked worktrees. Read the folder when the command opens even if the panel has not identified a repository yet.
    Show the deduplicated results once, newest first within each section.
    Keep the original resume target. With no results show `No agents or saved sessions to resume here.`.

An explicit `run_id` from a key binding ([CMD-4](interfaces/commands.md)) scopes either command to the
agent's exact working folder. New Agent still highlights the first usable CLI.

### Filter Agents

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

### New Agent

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

| Part | Comes from | Asks another machine |
| --- | --- | --- |
| The start folder | The workspace folders in order, checked on this machine's disk, or its home folder | No |
| Its kind and context | Memory, else one `location.list` on this machine | No |
| The CLI rows | The list this window keeps for the folder, drawn at once and asked again for the next New Agent; else one `cli.list` on this machine, before drawing | No |
| The Location step | Memory at once; then one `location.list` on this machine for the workspace's folders, one per folder where that fails, and a fresh read of the other displayed folders on their machines | Only for such a folder |
| The CLI rows of a location on another machine | The list this window keeps for it, asked again; else `cli.list` on that machine | Yes: the person chose it |

| Problem | Row, placeholder or notification | Choosing it |
| --- | --- | --- |
| The starting folder could not be read | `Facade Code could not read the selected folder. Select Location to choose another folder.` | Location (PICK-24) |
| Reading this machine’s CLI list failed | `Facade Code could not load the CLI list on this machine. Run New Agent to try again.` | New Agent |
| Reading another machine’s CLI list failed | `Facade Code could not load the CLI list on {0}. Run New Agent to try again.` | New Agent |
| This machine has no usable CLI | `Open Settings` and the placeholder `No CLIs are available on this machine. Install or configure a CLI to start an agent.` | Opens Settings (CMD-10) |
| A CLI entry on this machine has a problem of its own (PICK-18) | No row; a warning notification, once in the window, with Facade Framework's words for the problem ([SET-9](../../framework/spec/interfaces/settings.md)) | Its `Edit in facade.json` opens facade.json (CMD-11) |
| This machine's settings file has a problem as a whole | No row; a warning notification, once in the window, with Facade Framework's words for the problem ([SET-5](../../framework/spec/interfaces/settings.md)) | Its `Edit in facade.json` opens facade.json (CMD-11) |
| The location or its CLIs cannot be read | The empty state for the selected machine. The reason goes to the log | - |
| The location's machine is another one and has no usable CLI | Placeholder `No CLIs are available on {0}. Install or configure a CLI on that machine.` | - |

| Step | Title | Placeholder |
| --- | --- | --- |
| The CLIs | `New Agent` | `Select a CLI to start an agent` |
| Name | `New Agent · Name` | `Enter a name or leave blank to use a random name` |
| Location | `New Agent · Location` | `Select where the agent will run` |
| The machine, where the machines watch lists another | `New Location · Machine` | `Select the machine where the agent will run`; rows such as `m910q · Local`, `gpu` described `Sleeping`, or `gpu.lab · Sleeping` where its selector differs from its name, and `lab` described `Sign-in required` |
| A folder on this machine | VS Code's folder dialog `New Location`, button `Select Folder` | - |
| A folder on another machine | `New Location · Path · {machine}` | `Enter an absolute folder path`; under the box, `Enter an absolute folder path` for an empty path, `Enter an absolute folder path` for a relative one, and Facade Framework's reason for a path it cannot read there, ending `Run '{0}'.` with the command where it gives one |
| A repository | `New Agent · Worktree` | `Select a worktree for {0}` |
| A new branch | `New Worktree · {repository}` | `Enter a name for the new branch` |

A machine's state is `Online`, `Connecting`, `Disconnected`, `Sleeping`, `Unavailable` or `Sign-in required`, the
words for the `machines` watch's states
([`MachineState`](../../framework/spec/interfaces/daemon-api-types.md#machinestate)), as Manage Machines says them.
Choosing one leads to its folder, which Facade Framework reads on that machine
([NET-24](../../framework/spec/network.md) says when it wakes one). Where Facade Framework reports no name for this
machine, `This machine` stands for it in every step and in the Location row.

### Resume Agent

| Batch | Call | Keeps | Drawn |
| --- | --- | --- | --- |
| ① This machine | `agent.resume_list`, `scope` `machine` naming this machine | Its ended agents | In this machine's group |
| ② Each other machine | One `agent.resume_list` per machine of the `machines` watch, `scope` `machine`, all at once, none for a machine that is unavailable or requires sign-in; a call that fails is left out | Their ended agents | In each machine's group, once every call has answered |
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
carries a session name is Facade Framework's ([DAPI-22](../../framework/spec/interfaces/daemon-api.md)). Typing
matches both, whichever shows.

### Go to Agent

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

### Manage Machines

| Step | Title | Placeholder | Rows |
| --- | --- | --- | --- |
| The machines | `Manage Machines` | `Select a machine to manage` | This machine as `{name} · Local` (`This machine · Local` if unnamed), with no state; the others by name, each described with its state; under `Options`, `Add Machine...`. The cursor starts on the machine last chosen, else this machine |
| A machine | `Manage Machines · {name} (Local)` or `Manage Machines · {name} ({state})` | `Select an action`, or its SSH error where another machine has one, such as `ssh: connect to host gpu.lab port 22: No route to host` | As the next table says |
| Add Machine... | `Manage Machines · Add` | `Enter an SSH destination (user@host). Use --bidirectional to let the host connect back.` | An Input Box with the option explained in the placeholder. An empty value says `Enter an SSH destination` |
| Rename... | `Manage Machines · Rename` | `Enter a new machine name. It appears after @ in agent addresses.` | An Input Box holding the name; it checks no name, which Facade Framework judges ([SHELL-20](../../framework/spec/interfaces/shell.md)) |

A machine's state is `Online`, `Connecting`, `Disconnected`, `Sleeping`, `Unavailable` or `Sign-in required`, the
words for the `machines` watch's states
([`MachineState`](../../framework/spec/interfaces/daemon-api-types.md#machinestate)); this machine says none.

| Row | Offered for | Does |
| --- | --- | --- |
| `Sign In...` | Another machine whose saved SSH connection from this machine carries Facade Framework's command to sign in ([DAPI-38](../../framework/spec/interfaces/daemon-api.md)) | Opens a terminal `Sign In to {0}` running that command, where the person signs in |
| `Open SSH Terminal` | Another machine with this machine's saved SSH connection | Opens a terminal `SSH · {0}` running `ssh` with the connection's saved SSH arguments, or its destination alone where it saved none |
| `Rename...` | Every machine | Opens `Manage Machines · Rename`; Enter sends `machine.rename` with the machine's selector and the name, trimmed, nothing for an unchanged name, and returns to the machines |
| `Remove...` | Another machine with this machine's saved SSH connection | Asks in a modal dialog `Remove the connection to {0}?`, with `Remove Connection deletes the saved connection to {0} and tries to remove this machine’s SSH key from {0}. Access from {0} to this machine stays unchanged.<br><br>Remove Both Connections also tries to remove the reverse connection and revoke SSH access from {0} to this machine.<br><br>Agents on {0} keep running.` and the buttons `Remove Connection` and `Remove Both Connections`; then sends `machine.remove` with its selector and the scope `plain` or `bidirectional` ([SEC-36 and SEC-37](../../framework/spec/security.md)) and returns to the machines |

`Add Machine...` closes the picker and opens a terminal `Add Machine` running `facade machine add` with what was typed,
`--bidirectional` first wherever it was typed, where SSH's questions, such as a fingerprint or a password, are answered and Shell's and SSH's own errors appear.
Shell's terminals run with the window's Facade home. A rename or a removal that fails says
`Facade Code could not rename {0}: {1}.` or `Facade Code could not remove the connection to {0}: {1}.`, the reason being Facade Framework's (CALL-13).

### Scenarios

- You open Filter Agents in the window above. You see `All` with 5, `Auto` with 3, then `m910q · Local` with
  `facadecode`, `fix-login` with 2, `extension` with 1 and `~` with 1, then `gpu` with `api` and 1, at once.
- You check `fix-login` and press Enter. The panel shows its two agents; the filter icon looks as it did.
- You type `gpu` in Filter Agents. You see every location on `gpu`, whatever its name.
- Your editor has no internal Quick Pick update. You see the select-all box, `All` described
  `Agents on all reachable machines · 5 agents` and `fix-login` described `facadecode · 2 agents`.
- You started Codex in `extension`. New Agent opens again with the first usable CLI highlighted and
  `Location` set to the first workspace folder, `facadecode`.
- You open New Agent Here... on a folder heading. The picker shows that folder on its machine even if
  the first agent in the group works in a linked worktree.
- Shell made the worktree `fix-ui` after the window opened. Choose `Location`, then `facadecode`. The worktree list includes `fix-ui`.
- The read of the workspace's folders fails. You choose `Location`: each folder is read on its own, and the step
  adds those that can be read as they are now, keeping one that cannot as last read. You see no error.
- You choose `Location`, then `api` on `gpu`. New Agent asks `gpu` for its CLIs; you see them, and Enter on `Codex`
  starts the agent there.
- You choose `New Location...`, then `gpu`, type `/srv/app`, choose `New Worktree...` and enter `feat/ui`. You see `Location` say
  `feat/ui · New worktree from app · gpu`; choosing a CLI sends the start with that branch (PICK-21).
- `lab` requires sign-in. You choose `New Location...` and see `lab` described `Sign-in required`. You choose it and
  type `/srv/work`: under the box you see Facade Framework's reason, then `Run '{0}'.` with the command it gives to
  sign in, and the path stays in the box.
- You open Resume Agent. You see this machine's ended agents within a second, newest first; `gpu`'s group appears
  below them as `gpu` answers, then `Saved CLI Sessions` at the end; the row under the cursor stays where it was.
- `gpu` is slow to answer. You choose one of this machine's rows meanwhile, and it resumes without waiting for
  `gpu`.
- Two ended agents on this machine are named `Ada`. You see `Ada · a1` and `Ada · a2`.
- No machine has an ended agent and no CLI saved a session in the workspace's folders. Once all three batches have
  answered, you see `No agents or saved sessions are available to resume. Use New Agent to start one.`.
- You run Go to Agent. You see `m910q · Local` with this machine's running agents, the newest first, then `gpu`'s.
  Choosing one opens its terminal and selects its card.
- Two of this window's agents are named `Sensor`. Go to Agent lists `Sensor · a2` and `Sensor · a1`.
- You open Manage Machines. You see `m910q · Local`, then `gpu` described `Online`, then `Add Machine...`. You choose
  `gpu`, then `Rename...`, and type `gpu-lab`: Facade Framework renames it, and you are back at the machines.
- You rename `gpu` to `-box`. Facade Framework refuses the name, and you see `Could not rename gpu: …` with its
  reason; you are back at the machines.
- You choose `Add Machine...` and type `me@gpu.lab -p 2222`. A terminal `Add Machine` runs
  `facade machine add me@gpu.lab -p 2222`, and you answer SSH's questions there. Typed as
  `me@gpu.lab -p 2222 --bidirectional`, it runs `facade machine add --bidirectional me@gpu.lab -p 2222`.
- `lab`, which this machine saved, requires sign-in. You choose `lab` and see `Sign In...` first; choosing it opens a
  terminal `Sign In to lab` running the command Facade Framework gives, where you sign in.
- You choose `Remove...` on `gpu` and confirm. Facade Framework refuses, and you see `Could not remove gpu: …` with
  its reason; you are back at the machines.

### Why it works this way

- Memory first. The agents watch ([DAPI-19](../../framework/spec/interfaces/daemon-api.md)) already holds the running
  agents, so a question at opening would only add a wait. Under 0.1 s a response feels instant and needs no feedback
  but the result
  ([Nielsen, *Response Times: The 3 Important Limits*](https://www.nngroup.com/articles/response-times-3-important-limits/)).
- Each folder is read once, when an agent is first seen there, because a folder's kind rarely changes, and a picker
  that reads as it opens is a picker that waits.
- A person usually runs one main agent per folder and leaves further agents to agents. So starting where they are
  takes one choice. Starting at another listed location takes three - Location, the location, then Enter on the CLI
  under the cursor - and a new folder, machine or worktree a few more.
- Without a menu target, New Agent asks only this machine before it draws. Another machine may be slow or asleep, and a call to it waits as
  Facade Framework's [DAPI-14 and DAPI-16](../../framework/spec/interfaces/daemon-api.md) say, so the most common
  action would wait on a rare one. Each workspace folder is checked on this machine's disk, so a deleted folder costs no
  call and no error. The Location step shows what memory holds at once and adds what the reads bring: a worktree made
  meanwhile by Shell or another window, and another machine's folder that memory did not know yet. Each agent's
  folder was read when its agent was first seen (PICK-54), so another machine is asked only for a folder that read
  left unknown.
- Rows are drawn once, complete. A row that changes after it is drawn can be chosen in its old form: an Enter on a
  CLI list redrawn a moment later starts another CLI, or another machine's. So a kept CLI list is drawn as kept, its
  fresh answer waiting for the next New Agent: no wait for `cli.list`, and no row that moves.
- Resume Agent fills in batches so that this machine's rows never wait for another machine's answer
  ([DAPI-16](../../framework/spec/interfaces/daemon-api.md) says how long that may take). Past 1 s the busy state
  shows that the picker is still working, and rows that arrive well
  within 10 s keep the person's attention on the task (Nielsen). A drawn row never changes, so the cursor never lands
  on a row other than the one the person aimed at. The saved sessions are asked once this machine's ended agents have
  answered, so that the CLIs' saved sessions are never scanned before those are drawn.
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
  removal there is the one [SEC-36](../../framework/spec/security.md) gives Shell and the editor alike. Facade
  Framework judges a name ([SHELL-20](../../framework/spec/interfaces/shell.md)); a check of the editor's own had
  drifted from it. Adding and signing in run Shell's own command in a terminal because SSH asks its questions there:
  a host's fingerprint, a password.
- New Location lists every machine with its state, as Manage Machines does. Whether a machine can be reached is
  Facade Framework's to know ([NET-4](../../framework/spec/network.md)), and where it cannot read a folder there, its
  reason and the command to run tell the person more than a machine left out.
- The pickers follow VS Code's [Quick Pick guidelines](https://code.visualstudio.com/api/ux-guidelines/quick-picks):
  a title for each step of a multi-step flow, a placeholder for every input, separators for obvious groups, a
  multi-select for closely related choices made in one step, and an option to create a new item, `New Location...`.

### Not done

- No filter by CLI, state or Pin, and no machine as a filter of its own: a machine's name typed in the search keeps
  its locations.
- No count that changes while Filter Agents shows it, and no refresh button.
- No key checks every row; All shows every agent.
- No question to another machine when New Agent opens, and none from its Location step but for a folder of that
  machine's agents that memory does not know; no CLI list kept beyond the window, none fetched ahead but the start
  folder's, no remembered folder of another machine, and no list of recent folders but this machine's last one.
- No branch check, worktree creation or deletion in a picker: worktrees are Facade Framework's
  ([LIFE-34, LIFE-35](../../framework/spec/lifecycle.md)), and Facade Extension runs no Git (EXT-17).
- No saved sessions of worktrees, of other folders or of other machines in Resume Agent, no age limit of the
  extension's own (ended agents expire as [LIFE-20](../../framework/spec/lifecycle.md) says), and no preview of a
  session.
- No machine change and no name check of the editor's own: Facade Framework's `machine.rename` and `machine.remove`
  and Shell's `facade machine add` and `facade machine authorized-keys` make every change.
- No webview: each picker is VS Code's own Quick Pick (EXT-7).

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| PICK-1 | WHEN the person runs Filter Agents, THE extension MUST show one native multi-select Quick Pick titled `Filter Agents`, with the placeholder `Select All, Auto, or specific folders` and the current filter's rows checked; WHILE the agents watch has not delivered its first snapshot, THE picker MUST be busy and list no rows. | `extension/vscode/src/ui/pickers/filter.ts` `pickFilter`; `extension/vscode/src/ui/commands/panel.ts` `registerPanelUi` | `extension/vscode/src/test/pickers.test.ts` `…one multi-select titled Filter Agents…`, `…while the agent list loads the picker is busy with no rows, then opens with the current filter checked` | implemented |
| PICK-2 | THE extension MUST list All, Auto, then folders with running agents or saved checks, one per machine and main folder, combining linked worktrees. | `extension/vscode/src/ui/pickers/filter.ts` `itemsOf`; `extension/vscode/src/ui/model.ts` `PanelModel.filterRows`; `extension/vscode/src/core/names.ts` `leadingRepository` | `extension/vscode/src/test/pickers.test.ts` `…one multi-select titled Filter Agents…`; `extension/vscode/src/test/model.test.ts` `…checked locations show their agents and stay listed with their opening counts`, `…a worktree listed in Filter Agents brings its repository's row…` | implemented |
| PICK-3 | WHEN a picker lists locations, THE extension MUST group them under one separator per machine, this machine's first as `{0} · Local` with its name, `This machine · Local` where Facade Framework reports none, and the others after it by name. | `extension/vscode/src/ui/pickers/location.ts` `byMachine` | `extension/vscode/src/test/pickers.test.ts` `…one multi-select titled Filter Agents…`, `…machine names and counts stay as they were when Filter Agents opened`, `…with the editor's update, the Location step's rows end with a badge…` | implemented |
| PICK-4 | Filter Agents and Location MUST follow the panel order inside each machine group (VIEW-42). Unranked folders MUST follow by name, with ties by path. The Worktree list MUST show the main checkout before linked worktrees sorted by name then path. | `extension/vscode/src/ui/pickers/location.ts` `inPickerOrder` | `extension/vscode/src/test/pickers.test.ts` `…Filter Agents follows project order…`, `…the Location step combines worktrees…` | implemented |
| PICK-5 | WHEN a view or picker displays a location, THE extension MUST show its folder name; WHERE a row stands for the location - a location row, or New Agent's `Location` - it MUST lead with the location's actual `repo`, `worktree` or `folder` icon - `$(facade-repo)`, `$(facade-worktree)` or `$(facade-folder)`, U+EA62, U+EC7E or U+EA83 of `media/codicons.woff` - except New Agent's `Location` row in Devin (PICK-57), AND a location in the description of a row that stands for something else MUST have no icon. A worktree MUST show the name of its repository’s main folder as context except in PICK-28. Other locations and the rows in PICK-28 MUST show the parent path. Only the local macOS or Linux home and parents inside it MUST use `~`. A local home shown as `~` has empty context. | `extension/vscode/src/ui/pickers/location.ts` `locationItem`, `placeTextOf`; `extension/vscode/src/core/names.ts` `placeText`; `extension/vscode/package.json` `contributes.icons`; `extension/vscode/scripts/codicons.py` | `extension/vscode/src/test/catalog.test.ts` `one view container and webview, startup activation…`; `extension/vscode/src/test/pickers.test.ts` `…Filter Agents follows project order…`, `…one multi-select titled Filter Agents…`, `…Go to Agent lists every running agent by machine…`, `…named ended-record reads precede the saved scan…` | implemented |
| PICK-6 | THE extension MUST count running agents by folder, including all linked worktrees, as the picker opens and omit zero counts. | `extension/vscode/src/ui/model.ts` `PanelModel.filterRows`; `extension/vscode/src/ui/pickers/filter.ts` `pickFilter`; `extension/vscode/src/ui/pickers/location.ts` `locationItem` | `extension/vscode/src/test/pickers.test.ts` `…Filter Agents follows project order…`, `…machine names and counts stay as they were when Filter Agents opened`; `extension/vscode/src/test/model.test.ts` `…checked locations show their agents and stay listed with their opening counts`, `…a worktree listed in Filter Agents brings its repository's row…` | implemented |
| PICK-7 | WHEN Filter Agents opens, THE extension MUST count every running agent for `All` and the agents Auto shows for `Auto`, MUST show those counts as PICK-8 shows a location's, and MUST show no count where it is 0. | `extension/vscode/src/ui/pickers/filter.ts` `itemsOf`, `counted`; `extension/vscode/src/ui/model.ts` `PanelModel.count` | `extension/vscode/src/test/pickers.test.ts` `…All and Auto show no zero count with or without badges`, `…machine names and counts stay as they were when Filter Agents opened`, `…one multi-select titled Filter Agents…`, `…with the editor's update, Filter Agents has no select-all box…` | implemented |
| PICK-8 | WHERE the editor's Quick Pick has its internal `update`, THE extension MUST send it `hideCheckAll: true` before the picker shows, MUST mark every row button it sends afterwards `alwaysVisible`, and, except in Devin (PICK-57), MUST draw each count as a round badge button at the row's end in VS Code's default badge colors (`#616161` with white text in dark themes, `#CCCCCC` with `#333333` text in light ones), `99+` above 99, its tooltip `1 agent` or `{0} agents`; IF `update` is missing or throws, OR the editor is Devin, THEN THE extension MUST append ` · 1 agent` or ` · {0} agents` to the row's description instead. | `extension/vscode/src/ui/pickers/location.ts` `nativeLook`, `badgeButton`, `locationItem`; `extension/vscode/src/ui/pickers/filter.ts` `counted`; `extension/vscode/src/ui/pickers/launchLocation.ts` `chooseLocation` | `extension/vscode/src/test/pickers.test.ts` `…with the editor's update, Filter Agents has no select-all box…`, `…one multi-select titled Filter Agents…`, `…with the editor's update, the Location step's rows end with a badge…`, `…in Devin, Filter Agents says its counts in words…`, `…in Devin, New Agent shows no icon on any row, so that its rows line up, and its Location step says its counts in words…` | implemented |
| PICK-9 | WHEN the person checks All or Auto, THE extension MUST uncheck every other row; WHEN the person checks a location, it MUST uncheck All and Auto; WHEN the person unchecks every row, it MUST check the window's default (PICK-12); WHEN the person clicks a row's badge, it MUST check or uncheck that row by these rules; WHEN the person presses Enter or OK, it MUST apply the checked rows; WHEN the picker closes otherwise, it MUST NOT change the filter. | `extension/vscode/src/ui/pickers/filter.ts` `pickFilter`, `filterOf`; `extension/vscode/src/ui/model.ts` `PanelModel.defaultFilter`; `extension/vscode/src/ui/order.ts` `PanelPrefs.defaultFilter` | `extension/vscode/src/test/pickers.test.ts` `…All and Auto uncheck the other rows, locations uncheck All and Auto, Enter applies, and Escape cancels`, `…unchecking every row checks the window's default…`, `…a click on a row's badge checks or unchecks that row, as a click on its box does` | implemented |
| PICK-10 | WHILE the person types in Filter Agents, THE picker MUST match each location's name and description, MUST keep every location of a machine whose name contains the text, its checked rows staying checked, and MUST NOT set an order of its own. | `extension/vscode/src/ui/pickers/filter.ts` `pickFilter` | `extension/vscode/src/test/pickers.test.ts` `…a search that matches a machine's name keeps every location of that machine…`, `…machine names and counts stay as they were when Filter Agents opened` | implemented |
| PICK-11 | THE extension MUST show running Pins once under every filter. It MUST show all other agents under All, those in workspace folders, their worktrees and subfolders under Auto, and those in the checked folders under manual selection. Filter Agents MUST combine a repository’s main folder and linked worktrees on the same machine in one row, even when panel grouping is off. | `extension/vscode/src/ui/model.ts` `PanelModel.matching`, `PanelModel.shownInThisWorkspace` | `extension/vscode/src/test/model.test.ts` `…Auto shows agents in workspace folders and their worktrees…`, `…checked locations show their agents and stay listed with their opening counts`, `…a worktree listed in Filter Agents brings its repository's row…` | implemented |
| PICK-12 | THE extension MUST keep each workspace's filter in the workspace's state, `{"kind":"auto"}` for Auto and no choice for All; WHERE none is kept, it MUST apply Auto IF the window has a workspace folder, ELSE All, and MUST apply the other WHEN the window's folders change so; MUST read a folder or location an earlier version saved as that location checked once the catalog names its folder, and drop the machine, CLI, state and Pin choices it saved, as if none was kept where none is left; MUST keep a checked location without agents checked; and MUST NOT let the filter change access. A start MUST NOT change the filter, even where the filter then hides its agent, and opening an agent, from its card or Go to Agent, MUST NOT add it to Auto. | `extension/vscode/src/ui/order.ts` `PanelPrefs.filter`, `PanelPrefs.setFilter`; `extension/vscode/src/ui/commands/panel.ts` `registerPanelUi`; `extension/vscode/src/ui/model.ts` `PanelModel.setFilter`, `PanelModel.foldersChanged`; `extension/vscode/src/ui/pickers/filter.ts` `checkedOf` | `extension/vscode/src/test/model.test.ts` `…the filter persists per workspace…`, `…until the person chooses a filter, it is Auto in a window with a folder and All in one without…`, `…a window that gains its first folder with its extensions running on…`, `…checked locations show their agents and stay listed with their opening counts`, `…Auto shows ① an agent in a workspace location…`; `extension/vscode/src/test/pickers.test.ts` `…a locally equivalent saved path opens checked` | implemented |
| PICK-13 | WHEN Filter Agents opens, THE extension MUST draw the agent counts and cached locations immediately, then refresh displayed folders on their own machines according to PICK-55 and preserve the person’s draft selection, search and active row. | `extension/vscode/src/ui/pickers/filter.ts` `pickFilter`; `extension/vscode/src/ui/model.ts` `PanelModel.filterRows`, `PanelModel.count`; `extension/vscode/src/host/framework/catalog.ts` `FrameworkLocations.placeOf`, `FrameworkLocations.locationAt`, which answer from memory | `extension/vscode/src/test/locations.test.ts` `…the watch learns new folders and refreshes the workspace for local arrivals outside it` (a folder not read answers as a plain folder, with no read) | implemented |
| PICK-14 | WHEN the person runs Filter Agents after the agents watch has loaded, THE picker SHOULD show its rows within 0.1 s. | `extension/vscode/src/ui/pickers/filter.ts` `pickFilter` draws at once from `PanelModel` | none; to be measured on release fixtures (`docs/extension/quality/acceptance.md`) | planned |
| PICK-15 | WHEN the person runs New Agent from the panel's title, an empty state or the Command Palette, THE extension MUST show one native Quick Pick titled `New Agent` with the placeholder `Select a CLI to start an agent`, busy and with no rows until it draws its rows once, complete, and MUST NOT ask another machine or redraw a row before the person opens the Location step; each later step MUST have Back to the step before, keeping what was entered, and Escape MUST end New Agent without a start. | `extension/vscode/src/ui/pickers/newAgent.ts` `newAgent`, `initialTarget`; `extension/vscode/src/ui/pickers/stepping.ts` `pickLoaded`, `Flow`; `extension/vscode/src/ui/commands/panel.ts` `registerPanelUi` | `extension/vscode/src/test/pickers.test.ts` `…New Agent opens busy at the known workspace folder…`, `…New Agent checks workspace folders in order and uses home when none exists` | implemented |
| PICK-16 | WHEN New Agent opens without a menu target, THE extension MUST check folders on disk in workspace order and preselect the first existing folder. IF none exists, THEN it MUST preselect this machine's home folder. It MUST NOT ask Facade Framework, show an error or use the panel's filter to make this choice. | `extension/vscode/src/ui/pickers/newAgent.ts` `initialTarget`; `extension/vscode/src/host/framework/catalog.ts` `isFolderOnDisk`; `extension/vscode/src/ui/commands/panel.ts` `registerPanelUi`, which passes New Agent no location | `extension/vscode/src/test/pickers.test.ts` `…New Agent checks workspace folders in order and uses home when none exists`; `extension/vscode/src/test/catalog.test.ts` `…New Agent from the filtered empty panel passes no location to the launch flow` | implemented |
| PICK-17 | WHEN New Agent opens, THE extension MUST display a known start folder from memory and read it again in the background. For an unknown start folder it MUST read its location before listing its CLIs. | `extension/vscode/src/ui/pickers/newAgent.ts` `initialTarget`; `extension/vscode/src/host/framework/catalog.ts` `FrameworkLocations.locationAt`, `FrameworkLocations.readFolder` | `extension/vscode/src/test/pickers.test.ts` `…New Agent checks workspace folders in order and uses home when none exists`, `…New Agent opens busy at the known workspace folder…` | implemented |
| PICK-18 | WHEN New Agent draws the CLI rows of a location, as it opens or as a location is chosen, THE extension MUST draw at once the `cli.list` answer this window keeps for the location's machine and folder and then ask `cli.list` again, the answer replacing the kept one for the next New Agent without redrawing the open picker, and WHERE none is kept MUST ask `cli.list` for the location's folder on its machine before drawing; THE extension MUST keep the last answer for each machine and folder in the window's memory, IF an ask fails, THEN forgetting it; WHEN the workspace has loaded, it MUST ask once for the list of the folder New Agent would open at, unless one is kept; WHEN this machine's facade.json is saved, created or removed, it MUST ask again for every list kept for this machine; it MUST keep a step's answer while the person names the agent or goes Back, MUST list the usable CLIs in the settings file's order with their icons, none in Devin (PICK-57), and names, and MUST highlight the first usable CLI without starting it; THE extension MUST NOT list an entry `cli.list` reports with a problem of its own (SET-9) (PICK-20). | `extension/vscode/src/ui/pickers/newAgent.ts` `newAgent`, `CliLists`, `prefetchClis`, `cliRows`; `extension/vscode/src/ui/pickers/framework.ts` `createFrameworkPickers`; `extension/vscode/src/ui/commands/panel.ts` `registerPanelUi`; `extension/vscode/src/host/framework/index.ts` `activateFramework` | `extension/vscode/src/test/pickers.test.ts` `…New Agent opens busy at the known workspace folder…`, `…New Agent checks workspace folders in order and uses home when none exists`, `…same-name machines keep their canonical selectors…`, `…New Agent lists only the usable CLIs and says each local entry problem once in this window…`, `…New Agent draws the kept CLI list at once, asks again only after drawing, never redraws…`, `…the window's prefetch keeps the list of the folder New Agent opens at…`; `extension/vscode/src/test/catalog.test.ts` `…the panel prefetches New Agent's CLI list once the workspace is loaded and asks again when facade.json changes` | implemented |
| PICK-19 | WHEN New Agent draws its Options, THE extension MUST show `Location` led by the PICK-5 icon and described by its folder, context and machine, with no icon in the description. A worktree to create MUST lead with the worktree icon and be described by the full branch name, `New worktree from {repository}` and the machine. It MUST show `Name` with the draft name or `Automatic` and render names as plain text. In Devin no Options row has an icon (PICK-57). | `extension/vscode/src/ui/pickers/newAgent.ts` `cliRows`, `whereText`; `extension/vscode/src/ui/pickers/launchLocation.ts` `machineNameOf`; `extension/vscode/src/ui/presentation.ts` `plainText` | `extension/vscode/src/test/pickers.test.ts` `…New Agent opens busy at the known workspace folder…`, `…New Agent's rows show $(…)…`, `…in Devin, New Agent shows no icon on any row…` | implemented |
| PICK-20 | New Agent MUST distinguish an empty CLI list from a failed read. Only a successful empty result MUST suggest installing or configuring a CLI. A failed list MUST identify the target machine and the command to retry. An unreadable starting folder MUST point to Location. All three cases MUST preserve Options. On this machine it MUST also offer `Open Settings`. It MUST log read failures. For configuration problems reported by a successful local list it MUST offer `Edit in facade.json` once per problem per window, excluding uninstalled built-ins. | `extension/vscode/src/ui/pickers/newAgent.ts` `cliRows`, `settingsProblemsOf`, `CliLists.unsaid`, `unavailable`, `newAgent`; `extension/vscode/src/host/framework/index.ts` `activateFramework` (`settingsProblem`); `extension/vscode/src/host/human.ts` `WindowHuman.warning` | `extension/vscode/src/test/pickers.test.ts` `…New Agent lists only the usable CLIs and says each local entry problem once in this window…`, `…a problem of the whole settings file is said in Facade Framework's words, not listed`; `No Usable CLI`, `Unavailable: {0}` and `No CLI is available on {0}…`: none | implemented |
| PICK-21 | WHEN the person chooses a CLI, THE extension MUST close the picker and send one `agent.start` with the CLI, the location's folder, the machine's selector for another machine, `worktree` for a worktree to make and `name` only where one was typed; AGENT-4 owns its result. | `extension/vscode/src/ui/pickers/newAgent.ts` `newAgent`, `scopeOf` | `extension/vscode/src/test/pickers.test.ts` `…New Agent opens busy at the known workspace folder…`, `…a start Facade Framework refuses selects no card…` | implemented |
| PICK-22 | WHEN the person chooses `Name`, THE extension MUST open the Input Box `New Agent · Name` holding the current name, with the placeholder `Enter a name or leave blank to use a random name` and no prompt, and WHEN Enter or Back is pressed, MUST return to New Agent with the text trimmed as the name, a blank one leaving it to Facade Framework. | `extension/vscode/src/ui/pickers/newAgent.ts` `newAgent`; `extension/vscode/src/core/names.ts` `normalizeName` | `extension/vscode/src/test/pickers.test.ts` `…New Agent opens busy at the known workspace folder…` | implemented |
| PICK-23 | THE extension MUST NOT read or write a previous start's CLI or folder as New Agent defaults. | `extension/vscode/src/ui/pickers/newAgent.ts` `initialTarget`, `cliRows`, `extension/vscode/src/host/framework/index.ts` `activateFramework` | `extension/vscode/src/test/host.frameworkStart.test.ts` `…local and remote starts leave launch preferences untouched` | implemented |
| PICK-24 | WHEN Location opens, THE extension MUST show workspace locations, current selection and running agents’ folders under machine headings in `New Agent · Location` with `Select where the agent will run`. It MUST combine linked worktrees and their counts under each main folder per PICK-3 to PICK-8, highlight the current folder and restore the prior row on Back. A badge MUST select its row. A plain folder MUST return to New Agent and a repository MUST open PICK-28. | `extension/vscode/src/ui/pickers/launchLocation.ts` `chooseLocation` | `extension/vscode/src/test/pickers.test.ts` `…New Agent opens busy at the known workspace folder…`, `…Location draws cached local and peer folders, updates their kinds in place, keeps the cursor and logs a failed refresh`, `…with the editor's update, the Location step's rows end with a badge…`, `…the Location step combines worktrees…` | implemented |
| PICK-25 | WHEN Location opens, THE extension MUST draw known locations and `New Location...`, then resolve unclassified folders before displaying them, retaining ordinary folders on failure. It MUST skip unchanged redraws. It MUST preserve the active location across updates and log an automatic read failure. IF a folder explicitly selected by the person cannot be read, THEN the picker MUST show the reason and the next step. | `extension/vscode/src/ui/pickers/launchLocation.ts` `chooseLocation`; `extension/vscode/src/ui/pickers/stepping.ts` `pickLoaded`, `Flow.pick`; `extension/vscode/src/ui/pickers/location.ts` `byMachine`; `extension/vscode/src/host/framework/catalog.ts` `FrameworkLocations.refresh`, `FrameworkLocations.readLocations`, `FrameworkLocations.readFolder`; `extension/vscode/src/ui/pickers/newAgent.ts` `newAgent` | `extension/vscode/src/test/pickers.test.ts` `…Location draws cached local and peer folders, updates their kinds in place, keeps the cursor and logs a failed refresh`, `…Location lists the readable workspace folder when the other folder is missing`, `…New Agent opens busy at the known workspace folder…` (the chosen machine's `cli.list`); `extension/vscode/src/test/locations.test.ts` `…a failed workspace read tries each folder and reports the original error if all fail`; a folder that cannot be read keeping what memory has: none | implemented |
| PICK-26 | WHEN the person chooses `New Location...` WHILE the machines watch lists another machine, THE extension MUST ask `New Location · Machine` with the placeholder `Select the machine where the agent will run`, this machine first as `{0} · Local` with no state, then every other machine of the machines watch, labeled with its name and described with its selector where that differs and its state (`Online`, `Connecting`, `Disconnected`, `Sleeping`, `Unavailable` or `Sign-in required`); WHILE it lists none, THE extension MUST use this machine without asking. | `extension/vscode/src/ui/pickers/launchLocation.ts` `newLocation`, `pickMachine`, `stateText` | `extension/vscode/src/test/pickers.test.ts` `…New Agent opens busy at the known workspace folder…`, `…same-name machines keep their canonical selectors…`, `…New Location lists every other machine with its state…` | implemented |
| PICK-27 | WHEN the folder is to be on this machine, THE extension MUST hide the picker and show VS Code's folder dialog titled `New Location` with the button `Select Folder`, opened at the current location where it is on this machine, going back on Cancel; WHEN it is to be on another machine, it MUST ask `New Location · Path · {machine}` with the placeholder `Enter an absolute folder path` and no prompt, MUST say `Enter an absolute folder path` for an empty text and `Enter an absolute folder path` for a relative one, and MUST have Facade Framework read an absolute one on that machine, IF it cannot, THEN keeping the path in the box and saying under it Facade Framework's reason as CALL-13 words it; a folder MUST be read with `location.list` on its machine before it is used, a failure on this machine saying `Facade Code could not read the selected folder: {0}. Check that the folder exists and that you have access to it.`. | `extension/vscode/src/ui/pickers/launchLocation.ts` `folderOn`, `localFolder`, `remoteFolder`; `extension/vscode/src/ui/pickers/stepping.ts` `Flow.aside`, `Flow.text` | `extension/vscode/src/test/pickers.test.ts` `…New Agent opens busy at the known workspace folder…`, `…same-name machines keep their canonical selectors…`, `…an Enter while the check of the same text is under way waits for that check…`, `…New Location lists every other machine with its state…`; the folder dialog: none; `extension/vscode/src/test/locations.test.ts` `…choosing an alias of the main checkout never substitutes another worktree for it` | implemented |
| PICK-28 | WHEN choosing a listed or newly located repository, THE extension MUST show `New Agent · Worktree` with `Select a worktree for {0}`, the main and linked worktrees with their folder names, parents, icons and counts, and `New Worktree...` last. The picker MUST draw its rows once and reuse a complete report from this Location flow. While waiting for the selected repository alone, Location MUST stay busy and accept Back and Escape. On failure the picker MUST offer the known rows. The current checkout MUST be active when present. An existing choice MUST use its exact folder on the selected machine, preserving a typed path when the report cannot identify its checkout. `New Worktree · {repository}` MUST request a nonblank branch name with `Enter a name for the new branch` and defer creation until CLI selection. | `extension/vscode/src/ui/pickers/launchLocation.ts` `chooseLocation`, `folderOn`, `chooseWorktree`, `extension/vscode/src/ui/pickers/stepping.ts` `Flow.pick`, `extension/vscode/src/host/framework/catalog.ts` `FrameworkLocations.refresh` | `extension/vscode/src/test/pickers.test.ts` `…New Agent opens busy at the known workspace folder…`, `…the Location step combines worktrees…`, `…a complete remote report opens at once while other machines load…`, `…same-name machines keep their canonical selectors…`; `extension/vscode/src/test/locations.test.ts` `…choosing an alias of the main checkout never substitutes another worktree for it` | implemented |
| PICK-29 | WHEN the person runs New Agent, THE picker SHOULD draw its rows within 1 s, busy meanwhile. | `extension/vscode/src/ui/pickers/newAgent.ts` `newAgent`; `extension/vscode/src/ui/pickers/stepping.ts` `pickLoaded` | none; to be measured on release fixtures (`docs/extension/quality/acceptance.md`) | planned |
| PICK-30 | WHEN the person runs Resume Agent without a menu target, THE extension MUST show at once one native Quick Pick titled `Resume Agent` with the placeholder `Select an agent or saved session to resume`, busy and with no rows, and MUST keep it busy until every batch has been drawn or has failed. | `extension/vscode/src/ui/pickers/framework.ts` `resumeAgent`; `extension/vscode/src/ui/pickers/stepping.ts` `pickLoaded` | `extension/vscode/src/test/pickers.test.ts` `…named ended-record reads precede the saved scan and batches preserve rows and cursor`, `…home is the only saved-session query with no workspace, and the empty placeholder waits for every batch` | implemented |
| PICK-31 | WHEN Resume Agent opens, THE extension MUST ask at once for ① `agent.resume_list` with `scope` `machine` naming this machine and ② one `agent.resume_list` with `scope` `machine` for each other machine of the machines watch whose state is neither `unreachable` nor `ssh_interaction_required`, keeping the ended agents of both; WHEN ① has answered or failed, it MUST ask for ③ one `agent.resume_list` with `scope` `local`, `folder_scope` `cwd` and `folder` for each of the workspace's folders, not their worktrees, or one without `folder` when no folder is open, at most eight at a time, keeping their saved sessions; a batch of several calls MUST leave out each call that fails, and fail only where all of them do. | `extension/vscode/src/ui/pickers/framework.ts` `resumeAgent`, `eightAtATime`, `answered` | `extension/vscode/src/test/pickers.test.ts` `…named ended-record reads precede the saved scan and batches preserve rows and cursor`, `…saved-session reads use at most eight workspace folders at once…`, `…home is the only saved-session query with no workspace…` | implemented |
| PICK-32 | WHEN global resume candidates arrive, THE extension MUST display local records first, then whole ready peer groups using cached locations or the plain folders. A refresh MUST redraw only changed content. The displayed folders MUST be refreshed according to PICK-55, preserving candidates and the active selection. | `extension/vscode/src/ui/pickers/framework.ts` `resumeAgent`, `refreshPlaces`; `extension/vscode/src/host/framework/catalog.ts` `FrameworkLocations.locationAt`, `FrameworkLocations.readFolder`, `FrameworkLocations.placeOf` | `extension/vscode/src/test/pickers.test.ts` `…named ended-record reads precede the saved scan and batches preserve rows and cursor` | implemented |
| PICK-33 | WHEN the local record request has settled and a batch is ready, THE extension MUST add its rows in their places - the ended agents grouped by machine, this machine's first as `{0} · Local` (`This machine · Local` where it has no name) and the others by name, the newest first within each; the saved sessions after them under `Saved CLI Sessions`, the newest first - and MUST NOT change a row already drawn or move the cursor or the scroll position. | `extension/vscode/src/ui/pickers/framework.ts` `resumeAgent`, `byMachineNewest`, `machineNameOf`; `extension/vscode/src/ui/pickers/stepping.ts` `pickLoaded` | `extension/vscode/src/test/pickers.test.ts` `…named ended-record reads precede the saved scan and batches preserve rows and cursor`; an unnamed machine's group: none | implemented |
| PICK-34 | THE extension MUST list one row for each machine, CLI and session, the one drawn first. | `extension/vscode/src/ui/pickers/framework.ts` `resumeAgent` | `extension/vscode/src/test/pickers.test.ts` `…named ended-record reads precede the saved scan and batches preserve rows and cursor` | implemented |
| PICK-35 | WHEN Resume Agent draws a row, THE extension MUST show its CLI's icon (none in Devin, PICK-57) and no location icon; for an ended agent it MUST label it with its name as PICK-36 says, else its session name, else its title, else `-`, and describe it `{ago} · {folder} · {context} · {session}`, `{session}` being its session name where its row carries one, else its title; for a saved session it MUST label it with its session name, else its title, else `-`, and describe it `{ago} · {folder} · {context}`; it MUST cut a session name or title used as a label after 36 characters with `…` and pass the full text to the editor in the description wherever `{session}` appears, even if the label repeats it. Rows MUST follow PICK-5 for the location and MUST omit the session ID and machine address. `{ago}` MUST follow VS Code's short `fromNow` words in the editor's language: `just now` under 30 rounded seconds, then `{0} seconds ago`, `{0} minute ago`, `{0} hour ago`, `{0} day ago`, `{0} week ago`, `{0} month ago` and `{0} year ago` with their plurals, the unit changing at 60 seconds, 60 minutes, 24 hours, 7 days, 30 days and 365 days and rounded as VS Code rounds; a time ahead of the clock MUST show the language's date and time. | `extension/vscode/src/ui/pickers/framework.ts` `resumeAgent`, `agentDescription`, `rowText`, `agoText`, `sessionLabel`, `SESSION_TITLE_LIMIT`; `extension/vscode/src/webview/protocol.ts` `ago`; `extension/vscode/src/ui/presentation.ts` `agoWords` | `extension/vscode/src/test/pickers.test.ts` `…named ended-record reads precede the saved scan and batches preserve rows and cursor`, `…rows show the native session name where Framework gives it, else the title the CLI set`, `…Resume Agent limits session labels to 36 characters and keeps the full session in descriptions`, `…list ages follow VS Code's short words…`, `…time phrases use the shipped editor-language translations`, `…in Devin, Resume Agent rows show no icon and their descriptions start with their CLI's name…` | implemented |
| PICK-36 | WHERE a nonempty name repeats after case-sensitive trimming within one machine group of Resume Agent or Go to Agent, THE picker MUST label each such agent `{name} · {agent_id}`. Other names MUST appear without an ID. The full reference MUST remain available for search and targeting. | `extension/vscode/src/ui/pickers/framework.ts` `repeatedOnMachine`, `resumeAgent`, `goToAgent` | `extension/vscode/src/test/pickers.test.ts` `…named ended-record reads precede the saved scan and batches preserve rows and cursor` (`Ada` twice on one machine, once on another), `…Go to Agent lists every running agent by machine…` | implemented |
| PICK-37 | WHILE the person types in Resume Agent, THE picker MUST list, besides the rows VS Code's own matching finds, each row that holds every word of the text in its label, its description or its other fields - its CLI's ID and name, complete path, reference, session ID, session name, title and machine name - one word at least in those other fields. | `extension/vscode/src/ui/pickers/framework.ts` `matchesAgentRow`; `extension/vscode/src/ui/pickers/search.ts` `matchesCliSearch`; `extension/vscode/src/ui/pickers/stepping.ts` `pickLoaded` | `extension/vscode/src/test/pickers.test.ts` `…named ended-record reads precede the saved scan and batches preserve rows and cursor` (a session ID and a CLI's ID typed), `…rows show the native session name where Framework gives it, else the title the CLI set` (a saved session's title typed) | implemented |
| PICK-38 | IF a batch fails, THEN THE extension MUST leave it out; IF all requested lists fail, including where there are no peers to query, THEN it MUST close the picker and say `Facade Code could not load agents or saved sessions: {0}. Use Resume Agent to try again.` with batch ①'s reason; WHEN every batch is done and none found a row, THE placeholder MUST say `No agents or saved sessions are available to resume. Use New Agent to start one.`, and MUST NOT say it before. | `extension/vscode/src/ui/pickers/framework.ts` `resumeAgent`; `extension/vscode/src/ui/pickers/stepping.ts` `pickLoaded` | `extension/vscode/src/test/pickers.test.ts` `…all failed batches close the picker and report the local ended-agent error`, `…home is the only saved-session query with no workspace, and the empty placeholder waits for every batch` | implemented |
| PICK-39 | WHEN the person chooses a row, THE extension MUST close the picker and send `agent.resume` with the row's `target` unchanged; AGENT-6 owns its result. | `extension/vscode/src/ui/pickers/framework.ts` `resumeAgent`; `extension/vscode/src/host/framework/index.ts` `activateFramework` | `extension/vscode/src/test/pickers.test.ts` `…named ended-record reads precede the saved scan and batches preserve rows and cursor` | implemented |
| PICK-40 | WHEN the person runs Resume Agent, THE picker SHOULD appear within 0.1 s and draw this machine's batch within 1 s, and MUST accept a choice among the rows drawn while other batches are awaited. | `extension/vscode/src/ui/pickers/stepping.ts` `pickLoaded`; `extension/vscode/src/ui/pickers/framework.ts` `resumeAgent`; batches are PICK-31 | `extension/vscode/src/test/pickers.test.ts` `…saved-session reads use at most eight workspace folders at once and the local batch can be accepted while they load` (a choice among the rows drawn); the times: none, to be measured on release fixtures (`docs/extension/quality/acceptance.md`) | planned |
| PICK-41 | After refreshing the same agents, THE picker MUST skip redraws if the location descriptions are unchanged. WHEN Go to Agent opens, THE extension MUST show its title and `Select a running agent to open its terminal`, draw the running agents as soon as the watch is ready, and refresh their displayed folders according to PICK-55. | `extension/vscode/src/ui/pickers/framework.ts` `goToAgent`, `refreshPlaces`; `extension/vscode/src/ui/pickers/stepping.ts` `pickLoaded`; `extension/vscode/src/ui/commands/panel.ts` `registerPanelUi` | `extension/vscode/src/test/pickers.test.ts` `…Go to Agent lists every running agent by machine…` | implemented |
| PICK-42 | THE extension MUST list in Go to Agent each running managed agent of the agents watch once, grouped by machine, this machine first as `{0} · Local` (`This machine · Local` where it has no name) and the others by name, the newest start first within each; WHILE none runs, its placeholder MUST say `No agents are running. Start a new agent or resume a previous session.`. | `extension/vscode/src/ui/pickers/framework.ts` `goToAgent`, `byMachineNewest`, `machineNameOf` | `extension/vscode/src/test/pickers.test.ts` `…Go to Agent lists every running agent by machine…`, `…with no agent running, Go to Agent says so in its placeholder…` (an unnamed machine) | implemented |
| PICK-43 | WHEN Go to Agent draws a row, THE extension MUST retain the CLI icon (none in Devin, PICK-57), the name and the short ID per PICK-36. An unnamed row MUST use the title as its label under PICK-35's 36-character limit, or `-` without a title. Its description MUST include elapsed time, folder and context, then the full title where present, and no location icon. | `extension/vscode/src/ui/pickers/framework.ts` `goToAgent`, `agentDescription`, `rowText`, `agoText`, `sessionLabel` | `extension/vscode/src/test/pickers.test.ts` `…Go to Agent lists every running agent by machine…`, `…in Devin, Go to Agent rows show no icon and their descriptions start with their CLI's name` | implemented |
| PICK-44 | WHILE the person types in Go to Agent, THE picker MUST match rows as PICK-37 does, the other fields being the CLI's ID and name, the complete path, the reference, the title and the machine's name. | `extension/vscode/src/ui/pickers/framework.ts` `goToAgent`, `matchesAgentRow`; `extension/vscode/src/ui/pickers/search.ts` `matchesCliSearch` | none | implemented |
| PICK-45 | WHEN the person chooses a row of Go to Agent, THE extension MUST close the picker, open that agent's terminal as TAB-4 and TAB-20 say and select its card, and MUST NOT add the agent to the workspace's roster. | `extension/vscode/src/ui/pickers/framework.ts` `goToAgent`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.open` | `extension/vscode/src/test/pickers.test.ts` `…Go to Agent lists every running agent by machine…` | implemented |
| PICK-46 | IF the agents watch cannot be read, THEN THE extension MUST close Go to Agent and say `Facade Code could not load running agents: {0}. Reload the window and try again.`. | `extension/vscode/src/ui/pickers/framework.ts` `goToAgent`; `extension/vscode/src/ui/pickers/stepping.ts` `pickLoaded` | `extension/vscode/src/test/pickers.test.ts` `…where the running agents cannot be read, Go to Agent closes and says why` | implemented |
| PICK-47 | WHEN the person runs Manage Machines, THE extension MUST show `Manage Machines` with the placeholder `Select a machine to manage`: this machine first as `{0} · Local` (`This machine · Local` where it has no name) with no state, then the other machines of the machines watch by name, each described with its state (`Online`, `Connecting`, `Disconnected`, `Sleeping`, `Unavailable` or `Sign-in required`), then under `Options` the row `Add Machine...`, the cursor on the machine last chosen, else this machine. The local, remote and Add Machine rows MUST use the native `device-desktop`, `globe` and `add` icons respectively. | `extension/vscode/src/ui/pickers/framework.ts` `manageMachines`, `machineNameOf`, `machineStateText`, `extension/vscode/src/ui/pickers/location.ts` `machineIcon` | `extension/vscode/src/test/pickers.test.ts` `…Manage Machines lists this machine first as Local…`, `…Add Machine... opens a terminal running Shell's own add…` (an unnamed machine), `extension/vscode/src/test/integration/journey.it.ts` `…Manage Machines keeps native icons…`; the last choice: none | implemented |
| PICK-48 | WHEN a machine is chosen, THE extension MUST show `Manage Machines · {name} (Local)` (with `This machine` if unnamed) or `Manage Machines · {name} ({state})` with Back, its placeholder `Select an action` (or the machine's SSH error where another machine has one), offering `Sign In...` first where this machine's saved SSH connection to it carries a command to sign in (DAPI-38), `Open SSH Terminal` and `Remove...` where that connection exists, and `Rename...` for every machine; THE extension MUST take that connection from this machine's own row of the machines watch. Available actions MUST use the theme icons `sign-in`, `terminal`, `edit` and `trash` as described above. | `extension/vscode/src/ui/pickers/framework.ts` `manageMachine` | `extension/vscode/src/test/pickers.test.ts` `…Manage Machines lists this machine first as Local…`, `…Add Machine... opens a terminal running Shell's own add…`, `…a machine this one saved offers its SSH steps…`, `extension/vscode/src/test/integration/journey.it.ts` `…Manage Machines keeps native icons…`; an SSH error: none | implemented |
| PICK-49 | WHEN the person chooses `Add Machine...`, THE extension MUST ask `Manage Machines · Add` with the placeholder `Enter an SSH destination (user@host). Use --bidirectional to let the host connect back.`, with no separate prompt, saying `Enter an SSH destination` for an empty text, and WHEN Enter is pressed MUST close the picker and open a terminal `Add Machine` running Shell's `facade machine add` with the words typed, `--bidirectional` moved before the others wherever it was typed. | `extension/vscode/src/ui/pickers/framework.ts` `manageMachines`, `addMachineArguments`; `extension/vscode/src/ui/pickers/stepping.ts` `Flow.text`; `extension/vscode/src/host/framework/machines.ts` `facadeShell` | `extension/vscode/src/test/pickers.test.ts` `…Add Machine... opens a terminal running Shell's own add…` | implemented |
| PICK-50 | WHEN the person chooses `Sign In...`, THE extension MUST close the picker and open a terminal `Sign In to {0}` running the window's `facade machine` with the words that follow `facade machine` in the connection's command to sign in; WHEN the person chooses `Open SSH Terminal`, it MUST close the picker and open a terminal `SSH · {0}` running `ssh` with the connection's saved SSH arguments, or with its destination alone where it saved none. | `extension/vscode/src/ui/pickers/framework.ts` `manageMachine`; `extension/vscode/src/host/framework/machines.ts` `facadeShell` | `extension/vscode/src/test/pickers.test.ts` `…a machine this one saved offers its SSH steps…` | implemented |
| PICK-51 | WHEN the person chooses `Rename...`, THE extension MUST ask `Manage Machines · Rename` holding the machine's name, with the placeholder `Enter a new machine name. It appears after @ in agent addresses.`, and no prompt, MUST NOT check the name itself, leaving it to Facade Framework (SHELL-20), and WHEN Enter is pressed on a changed name, trimmed, MUST send `machine.rename` with the machine's selector and that name, the step busy; IF it fails, THEN it MUST say `Facade Code could not rename {0}: {1}.` with the reason and next step from EXT-13; it MUST then return to the machines. | `extension/vscode/src/ui/pickers/framework.ts` `manageMachine`, `step`; `extension/vscode/src/host/framework/index.ts` `activateFramework` | `extension/vscode/src/test/pickers.test.ts` `…Manage Machines lists this machine first as Local…`, `…Add Machine... opens a terminal running Shell's own add…` (an unnamed machine's placeholder) | implemented |
| PICK-52 | WHEN the person chooses `Remove...`, THE extension MUST ask in a modal dialog `Remove the connection to {0}?`, with the detail `Remove Connection deletes the saved connection to {0} and tries to remove this machine’s SSH key from {0}. Access from {0} to this machine stays unchanged.<br><br>Remove Both Connections also tries to remove the reverse connection and revoke SSH access from {0} to this machine.<br><br>Agents on {0} keep running.` and the buttons `Remove Connection` and `Remove Both Connections`, and WHEN one is chosen MUST send `machine.remove` with the machine's selector and the scope `plain` or `bidirectional`, the step busy (SEC-36, SEC-37). WHEN the result's `authorization` is `requires_administrator`, it MUST ask for the permission (PICK-53). IF `there` is `refused`, THEN it MUST warn `Removed the connection to {0}. The remote machine rejected this machine’s SSH key, so Facade Code could not verify the remote settings.`; IF `there` is otherwise not answered, or its `key` failed, it MUST warn `Removed the connection to {0}. Facade Code could not remove this machine’s SSH key from {0}: {1}. The key may still work.`; IF `there.return_connection` failed, or with `bidirectional` `there` is neither answered nor `refused`, it MUST warn `Removed the connection to {0}. Facade Code could not remove the connection from {0} to this machine: {1}.`; IF the permission was not got, it MUST warn `{0} can still sign in to this machine. To remove its SSH key, open a terminal as an administrator and run "{1}".`, `{1}` being `facade machine remove --bidirectional <ID>`. IF `authorization` failed after removal, THEN it MUST report `Removed the connection to {0}. Facade Code could not revoke SSH access from {0} to this machine: {1}.` with `Run 'facade machine remove --bidirectional <ID>' in a terminal.` The saved connection is already gone. IF the call itself fails, THEN it MUST say `Facade Code could not remove the connection to {0}: {1}.` with the reason and next step from EXT-13. It MUST then return to the machines. | `extension/vscode/src/ui/pickers/framework.ts` `manageMachine`, `removeMachine`, `step`; `extension/vscode/src/host/framework/index.ts` `activateFramework` | `extension/vscode/src/test/pickers.test.ts` `…removing a machine asks first, then removes it through Facade Framework…`, `…each button sends its scope, and only what could not be removed is said` | implemented |
| PICK-53 | THE extension MUST run Shell's own `facade machine add` for Add Machine and Sign In in a terminal, with the window's Facade home as `FACADE_HOME`, that the editor does not keep across a restart or a reload (`isTransient`); MUST rename and remove a machine only with Facade Framework's `machine.rename` and `machine.remove`, naming it by its selector, a failure's reason being Facade Framework's as CALL-13 words it; WHERE a removal needs Windows administrator permission, MUST run the bundled `facade machine authorized-keys remove <ID> --ask` with that home, except in a remote window; and MUST NOT change a machine any other way. | `extension/vscode/src/host/framework/machines.ts` `facadeShell`; `extension/vscode/src/host/framework/index.ts` `activateFramework`; `extension/vscode/src/ui/pickers/framework.ts` `manageMachine`, `step` | `extension/vscode/src/test/pickers.test.ts` `…removing a machine asks first, then removes it through Facade Framework…`, `…Add Machine... opens a terminal running Shell's own add…`; `extension/vscode/src/test/host.frameworkMachines.test.ts` `…the permission is asked by the bundled facade…`, `…a file with nothing to remove counts as done…`, `…a remote window…`, `…Add Machine's and Sign In's terminal runs the bundled facade with the window's Facade home, and the editor does not run it again when it restarts` | implemented |
| PICK-54 | THE extension MUST take every folder as a location, with or without Git, as `location.list` reports it on its machine, and MUST say nothing of a missing Git; WHEN the agents watch first reports an agent working in a folder, THE extension MUST read that folder's location once with `location.list` on its machine. | `extension/vscode/src/host/framework/catalog.ts` `FrameworkLocations.agentAt`, `FrameworkLocations.readFolder`; `extension/vscode/src/host/framework/index.ts` `activateFramework` | `extension/vscode/src/test/locations.test.ts` `…the watch learns new folders and refreshes the workspace for local arrivals outside it`, `…a worktree's location names its repository's main folder…` | implemented |
| PICK-55 | WHEN a location-bearing picker or card details opens, except for PICK-28 and PICK-59, THE extension MUST display known locations from memory first and refresh the displayed folders on their machines, updating changed rows without resetting selection. THE extension MUST also refresh workspace folders at startup, when they change, and when a local agent appears outside them. Arrivals during a read MUST share the follow-up read. | `extension/vscode/src/host/framework/catalog.ts` `FrameworkLocations.refresh`, `FrameworkLocations.agentAt`, `FrameworkLocations.readLocations`; `extension/vscode/src/host/framework/index.ts` `activateFramework` | `extension/vscode/src/test/locations.test.ts` `…the watch learns new folders and refreshes the workspace for local arrivals outside it`, `…agents arriving while a read runs…`, `…a failed workspace read tries each folder and reports the original error if all fail`; `extension/vscode/src/test/pickers.test.ts` `…Location lists the readable workspace folder when the other folder is missing` | implemented |
| PICK-56 | IF a folder's read fails, whether read in the background or as a workspace folder read on its own, THEN THE extension MUST keep what memory has for it and write the failure to the `Facade Code` log; IF a workspace folder's read fails AND the folder is not on this machine's disk or is no folder, THEN THE extension MUST give it no locations, write that to the log AND count its read as answered, not failed; IF an automatic refresh fails on startup, on an agent arrival, on a workspace change or while a picker is open, THEN it MUST log the failure and keep the cached locations. | `extension/vscode/src/host/framework/catalog.ts` `FrameworkLocations.readForCatalog`, `FrameworkLocations.readLocations`, `FrameworkLocations`, `folderGone`; `extension/vscode/src/host/framework/index.ts` `activateFramework` | `extension/vscode/src/test/locations.test.ts` `…a workspace folder deleted since the window opened has no locations…`, `…a folder is gone where it is not on the disk or is no folder now…`; `extension/vscode/src/test/pickers.test.ts` `…Location lists the readable workspace folder when the other folder is missing` | implemented |
| PICK-57 | WHERE the editor's name (`vscode.env.appName`) starts with `Devin`, THE extension MUST give no row of New Agent, Resume Agent or Go to Agent an icon, MUST start the description of each Resume Agent and Go to Agent row with its CLI's display name and ` · `, AND MUST show the counts of Filter Agents and the Location step after the rows' descriptions (PICK-8), those rows keeping their icons. | `extension/vscode/src/ui/presentation.ts` `inDevin`; `extension/vscode/src/ui/pickers/newAgent.ts` `cliRows`; `extension/vscode/src/ui/pickers/framework.ts` `resumeAgent`, `goToAgent`, `agentDescription`; `extension/vscode/src/ui/pickers/filter.ts` `pickFilter`; `extension/vscode/src/ui/pickers/launchLocation.ts` `chooseLocation` | `extension/vscode/src/test/pickers.test.ts` `…in Devin, New Agent shows no icon on any row, so that its rows line up, and its Location step says its counts in words…`, `…in Devin, Resume Agent rows show no icon and their descriptions start with their CLI's name…`, `…in Devin, Go to Agent rows show no icon and their descriptions start with their CLI's name`, `…in Devin, Filter Agents says its counts in words…` | implemented |
| PICK-58 | WHEN New Agent Here... runs from a folder heading, THE picker MUST preselect the group's machine and folder, using the main checkout for a repository, and highlight the first usable CLI regardless of card order. It MUST allow edits and wait for a CLI before starting. | `extension/vscode/src/ui/model.ts` `menuLocation`, `extension/vscode/src/ui/pickers/newAgent.ts` `newAgent` | `extension/vscode/src/test/pickers.test.ts` `…New Agent Here…` | implemented |
| PICK-59 | WHEN Resume Agent Here... runs, THE picker MUST name the folder and remote machine where applicable, use only exact folders on that machine per the guide, include linked checkouts only for a folder heading, and display the deduplicated, sorted results once. It MUST preserve the candidate's target. | `extension/vscode/src/ui/pickers/framework.ts` `resumeAgent` | `extension/vscode/src/test/pickers.test.ts` `…Resume Agent Here…` | implemented |

### Invariants

- A row a picker drew never changes while the picker shows: Filter Agents, Go to Agent, Manage Machines and each step
  of New Agent but Location draw once, and Resume Agent and the Location step only add rows.
- Opening Filter Agents asks Facade Framework nothing. New Agent asks another machine only for a direct menu
  target (PICK-58) or in Location, for a folder of that machine's agents that memory does not know and for a location
  the person chose or typed there.
- A location is its machine and path, this machine's paths compared in its file system's letter case, never its
  label; a picker lists a location once.
- The filter changes what the panel shows and nothing else: no access, no launch location, no roster.
- A previous start never changes New Agent's defaults (PICK-23).
- Resume Agent lists each machine, CLI and session once, and sends the chosen row's target as Facade Framework gave it.
- Manage Machines changes a machine only through Facade Framework's `machine.rename` and `machine.remove`, naming it
  by its selector, and Shell's `facade machine add` in a terminal and `facade machine authorized-keys` for a key
  removal that needs administrator permission.
- Every word a picker shows from elsewhere, a CLI's, a folder's, a machine's or a person's, is plain text, never a
  `$(…)` icon.

### Change guide

| To change | Touch | Run | Update |
| --- | --- | --- | --- |
| Filter Agents' rows, counts and selection | `extension/vscode/src/ui/pickers/filter.ts` `pickFilter`, `itemsOf`; `extension/vscode/src/ui/model.ts` `PanelModel.filterRows`, `PanelModel.count`, `PanelModel.matching`, `PanelModel.shownInThisWorkspace`; `extension/vscode/src/ui/order.ts` `PanelPrefs` | `npm run compile`, `npm test` (`pickers.test.ts`, `model.test.ts`) | This file; the l10n bundles for a word |
| Location rows in both pickers: groups, order, names, badges | `extension/vscode/src/ui/pickers/location.ts` `byMachine`, `inPickerOrder`, `locationItem`, `nativeLook`, `badgeButton`; `extension/vscode/src/core/names.ts` `placeText`, `leadingRepository` | The same | This file; DEV-2 for the internal update |
| When locations are read | `extension/vscode/src/host/framework/catalog.ts` `FrameworkLocations`; `extension/vscode/src/host/framework/index.ts` `activateFramework` | `npm test` (`locations.test.ts`, `model.test.ts`, `pickers.test.ts`) | This file; VIEW-33 for a card's details |
| New Agent's start, CLIs and steps | `extension/vscode/src/ui/pickers/newAgent.ts`; `extension/vscode/src/ui/pickers/launchLocation.ts`; `extension/vscode/src/ui/pickers/stepping.ts` `Flow`, `pickLoaded`; for the kept CLI lists, `extension/vscode/src/ui/pickers/framework.ts` `createFrameworkPickers` and `extension/vscode/src/ui/commands/panel.ts` `registerPanelUi` | `npm test` (`pickers.test.ts`, `catalog.test.ts`, `host.frameworkStart.test.ts`) | This file; AGENT-4 for the start; DATA-7 for the workspace's state |
| Resume Agent's batches and rows | `extension/vscode/src/ui/pickers/framework.ts` `resumeAgent`; `extension/vscode/src/ui/pickers/stepping.ts` `pickLoaded`, `LoadedRows` | `npm test` (`pickers.test.ts`) | This file; AGENT-6 for the resume |
| Go to Agent | `extension/vscode/src/ui/pickers/framework.ts` `goToAgent`, `byMachineNewest`, `refreshPlaces` | `npm test` (`pickers.test.ts`) | This file; TAB-20 for the opening |
| Manage Machines | `extension/vscode/src/ui/pickers/framework.ts` `manageMachines`, `manageMachine`, `step`; `extension/vscode/src/host/framework/index.ts` `activateFramework`, for `machine.rename` and `machine.remove`; `extension/vscode/src/host/framework/machines.ts` `facadeShell` | `npm test` (`pickers.test.ts`) | This file; the [Facade Framework interface](interfaces/framework.md) for a call; [SHELL-19](../../framework/spec/interfaces/shell.md) where Shell's add changes |
| A word a person sees | The code above; `extension/l10n/` | `node scripts/l10n.mjs export`, then `node scripts/l10n.mjs check` | EXT-12; the words this file quotes |

Run the commands from `extension/vscode/`. A change to a rule's behavior renames the tests that cover it to cite its PICK-n.

### Pitfalls

- `FrameworkLocations.readFolder` (`extension/vscode/src/host/framework/catalog.ts`) asks `location.list` again for a folder
  memory knows, unless the same read is under way. What memory knows is `FrameworkLocations.locationAt`.
- `FrameworkLocations.locationAt` and `placeOf` answer from memory and never read: `placeOf` gives a folder memory
  does not know as a plain folder. Filter Agents shows those rows immediately and refreshes their locations in the background (PICK-13); a running agent's folder is read when the watch first reports it (`FrameworkLocations.agentAt`,
  PICK-54).
- `FrameworkLocations.refresh` with folders reads the workspace's folders again too, so it is no way to read a few
  unknown folders: Resume Agent reads them with `readFolder` (PICK-32). Without folders it is the workspace's own
  read, the one the Location step makes (PICK-25).
- `nativeLook` (`extension/vscode/src/ui/pickers/location.ts`) must run before a picker's rows are set: it wraps the
  internal `update` so that later item updates carry `alwaysVisible`. The Location step passes `pickLoaded`
  (`extension/vscode/src/ui/pickers/stepping.ts`) an `initial` function that calls `nativeLook` and then builds the first
  rows, which `Flow.pick` sets. The rows it adds later pass `byMachine` the step's `separators`, so that a separator
  already drawn stays the same row.
- The badges are fixed SVG images in VS Code's default badge colors, one for dark themes and one for light; a theme's
  own badge colors do not reach them.
- Each batch keeps one kind of row, whatever its answer holds: ① and ② their ended agents, ③ its saved sessions,
  one call per folder ([LIFE-23](../../framework/spec/lifecycle.md) says what each scope lists). Batch ① names this
  machine by its ID with `scope` `machine`, as ② names the others, and PICK-34 still keeps the row drawn first.
- On Windows a folder in the home folder keeps its full parent path; only the home folder itself is `~`
  (`extension/vscode/src/core/names.ts` `placeText`).
- Equal names sort by their paths with `localeCompare`, so letter case and the editor's language can decide a tie.
- The pickers' unit tests drive fakes (`extension/vscode/src/test/pickers.test.ts`): `NativeInput` records `update` and
  `BrokenInput` throws.
- Where the select-all box shows (PICK-8's fallback), it checks every row at once, and `pickFilter`
  (`extension/vscode/src/ui/pickers/filter.ts`) keeps only the first of All and Auto among the rows newly checked, as when
  one of them is checked by itself (PICK-9).
- `facadeShell` (`extension/vscode/src/host/framework/machines.ts`) opens terminals, and runs the one key removal that needs
  Windows' permission (`removeKey`). Rename and remove are Facade
  Framework's calls, given to the pickers as `renameMachine` and `removeMachine` (`index.ts` `activateFramework`),
  and their failure is Facade Framework's error, not a line Shell wrote. Rename and Remove name a machine by its
  selector, not its name, so machines that share a name stay apart.
- Look for this machine's connection to a machine on this machine's own row of the machines watch, as `manageMachine`
  (`extension/vscode/src/ui/pickers/framework.ts`) does: the other machine's row holds the connections it saved itself.
- The Reference quotes a test by its title without the rule IDs that open it, so that the quote holds while the
  titles move to new IDs.

### Inconsistencies and open questions

1. **All's and Auto's counts (to confirm).** One wording of the decision gives All the description
   `Agents on all reachable machines · {n} agents` and Auto `Agents in this workspace’s folders and worktrees · {n} agents`. PICK-7 and the code (`filter.ts` `counted`)
   give them `Agents on all reachable machines` and `Agents in this workspace’s folders and worktrees` with the count as a badge, ` · {n} agents` only without the internal
   update, and no count at 0. Options: (a) PICK-7; (b) the count always in the description and no badge on these two
   rows.
3. **Saved sessions with no folder open (to confirm).** PICK-31 asks for the home folder's, as before.
6. **The order of other machines.** `New Location · Machine` lists them in the machines watch's order
   (`launchLocation.ts` `pickMachine`), where every other list orders machines by name. Options: by name; keep.
7. **The reason when all of Resume Agent fails.** PICK-38 says batch ①'s reason, so the message is the same however
   the batches race. Options: keep; the first failure's.
9. **The internal update.** The look depends on VS Code applying an unknown Quick Pick property as given, read in
   VS Code 1.148's code but not yet seen in a real editor on Windows.
12. **Go to Agent lists agents it cannot reach.** Its rows are the agents watch's, as the cards are (PICK-42), so an
    agent whose machine cannot be reached is listed, and opening it says `unable to reach {0}` (TAB-20). The earlier
    specification left such a machine out. Options: keep, as the cards do; leave them out.
13. **A workspace folder that cannot be read stays listed.** Where the whole read fails and each folder is read on its
    own, a folder that cannot be read keeps the locations it last reported, its failure in the log (PICK-25, PICK-56;
    `catalog.ts` `readLocations`). A start there then fails with Facade Framework's reason (AGENT-5). A folder gone
    from the disk is the exception: it has no locations. Options: keep, as memory keeps every other folder; leave
    such a folder out of the step.
14. **Response targets.** PICK-14, PICK-29 and PICK-40 stay planned until their times are recorded on release
    fixtures (`docs/extension/quality/acceptance.md`).
15. **Rules without a test:** PICK-44 and PICK-56, and the times of PICK-14, PICK-29 and PICK-40. Parts
    without a test: a workspace
    folder that cannot be read keeping what memory has (PICK-25); the folder dialog (PICK-27); the cursor (PICK-47);
    an SSH error (PICK-48); the Facade home (PICK-53).
