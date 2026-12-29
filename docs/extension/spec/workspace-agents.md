# Workspace agents

## Guide

Facade Extension shows every running agent that Facade Framework holds, and each workspace also keeps a list of its
own: the agents it started or resumed, and its Pins. This document covers that list, the
roster; what a person's start and resume add to it and what the window then shows; names and Rename Agent; Stop Agent;
what an agent's end changes, and the one end that is notified, a crash; Pin and Unpin, what a Pin keeps and what
removes it; and Pin restoration, which brings a workspace's pinned agents back when a window opens, the Pins carried
from 0.1.5 included.

Facade Framework owns the agents themselves: their numbers, names, sessions, stops and resumes
([lifecycle](../../framework/spec/lifecycle.md)). Facade Extension owns what a workspace remembers of them and how a
window shows it. The pickers that send a start or a resume are [pickers](pickers.md) ([PICK-21](pickers.md),
[PICK-39](pickers.md)); the cards are the panel's ([VIEW-9](panel.md)); agent tabs and their pin marks are the
terminals' ([TAB-1](terminals.md), [TAB-26](terminals.md)); the files are [storage](interfaces/storage.md), and the
words are those of the [glossary](../glossary.md).

A window that opens restores its workspace's Pins once:

```mermaid
flowchart TD
    open["A window opens:<br/>the roster read, the first agents snapshot"] --> round{"This opening's Pins<br/>restored by another window?"}
    round -- "yes" --> take["Take that window's outcome"]
    round -- "no" --> each["Each Pin in the roster's order:<br/>agent.inspect of its agent"]
    each -- "running" --> keep["Take the running agent"]
    each -- "record removed" --> drop["Remove the Pin, without a word"]
    each -- "ended, with a session" --> resume["agent.resume of the agent"]
    each -- "record expired, the Pin has a session" --> saved["agent.resume of the Pin's session"]
    each -- "no session" --> restart["Save the request in the Pin, then agent.start,<br/>or send the unconfirmed request again"]
    resume -- "session gone" --> gone["Remove the Pin and say so"]
    saved -- "session gone" --> gone
    resume -- "refused or failed" --> fail["Keep the Pin and say why, with Unpin"]
    saved -- "refused or failed" --> fail
    restart -- "refused or failed" --> fail
    keep --> tabs["The running pinned agents' tabs open (TAB-36)"]
    resume -- "back" --> tabs
    saved -- "back" --> tabs
    restart -- "back" --> tabs
    take --> tabs
```

### Rules

**The roster**

1. **AGENT-1** Each workspace keeps one roster: its list of agents and its Pins. Every window of the workspace reads
   and saves the same roster, each change under its lock, and each window follows the others' changes as they are
   saved. A report of the agents watch that changes nothing of the roster the window follows takes no lock and reads
   no file; one that drops an agent reads the saved roster.
2. **AGENT-2** An agent joins the roster when the workspace starts or resumes it: a person's start or resume in one of
   its windows, a Resume from a crash notification, and Pin restoration; so does every agent pinned there. An agent
   another agent starts does not join for its creator, at any depth. Opening an agent, from its card or Go to Agent,
   adds nothing, and neither does a report of it in the agents watch. Auto does not read the roster: it shows the
   agents in the workspace's folders and its pinned agents ([PICK-11](pickers.md)).
3. **AGENT-3** An agent stays on the roster until Facade Framework no longer has its record: it leaves once the
   complete list of its machine no longer holds it, or the agents watch reports its record removed or expired. It
   stays while its machine cannot be reached, and a pinned agent stays while its Pin does.

**A start and a resume**

4. **AGENT-4** When Facade Framework accepts a person's start from New Agent ([PICK-21](pickers.md)), Facade Extension
   adds the agent to the roster, selects its card and opens its agent tab in front, with the focus
   ([TAB-1](terminals.md)). Each start carries a request ID of its own.
5. **AGENT-5** A start Facade Framework refuses makes no card, no roster entry and no tab. One error notification says
   `Could not start {0}: {1}.`, the CLI's name and Facade Framework's reason, with `Edit in facade.json` where this
   machine's settings file caused it.
6. **AGENT-6** When Facade Framework accepts a person's resume from Resume Agent ([PICK-39](pickers.md)), Facade
   Extension adds the agent to the roster, selects its card and opens its tab in front, with the focus. Facade
   Framework resumes an ended agent as itself and a saved CLI session as a new agent
   ([LIFE-25](../../framework/spec/lifecycle.md), [LIFE-27](../../framework/spec/lifecycle.md)).
7. **AGENT-7** A resume Facade Framework refuses makes no card. One error notification says
   `Could not resume {0}: {1}.`, the row's name and Facade Framework's reason, with `Edit in facade.json` where this
   machine's settings file caused it.
8. **AGENT-8** Where the tab of an accepted start or resume does not open, the agent runs on with its card, not
   selected, and its place on the roster, and one error notification says [TAB-24](terminals.md)'s
   `Could not open {0}: {1}.` alone, the agent's name and the reason.

**Names**

9. **AGENT-9** Names are Facade Framework's ([LIFE-9](../../framework/spec/lifecycle.md),
   [LIFE-19](../../framework/spec/lifecycle.md)): every operation of Facade Extension names an agent by its machine
   and number, never by its name. Where a notification names one agent, `{0}` is its name; `{name} · {reference}`,
   such as `Ada · a3@devbox`, where another card has the same name; and its CLI's name where it has none.
10. **AGENT-10** Rename Agent, on a card's menu for that card or in the Command Palette for the selected card, opens
    the Input Box `Rename Agent · {0}`, `{0}` the agent's reference, or `Rename Agent` without one, holding the
    agent's name, its placeholder `Enter a new name or leave blank to use a random name`. Enter renames that agent with
    the text trimmed, a blank one leaving the name to Facade Framework ([LIFE-19](../../framework/spec/lifecycle.md));
    an unchanged name, Escape or an agent gone meanwhile renames nothing. A failure says `Could not rename {0}: {1}.`.
11. **AGENT-11** A person's rename of an agent's tab names that tab alone ([TAB-12](terminals.md)): the agent keeps
    its name, which in the editor only Rename Agent changes.

**Stop Agent and an agent's end**

12. **AGENT-12** Stop Agent, on a card's menu for that card or in the Command Palette for the selected card, stops
    that agent at once, without a question. Facade Framework stops it ([LIFE-12](../../framework/spec/lifecycle.md)),
    and Resume Agent can bring it back ([PICK-31](pickers.md)).
13. **AGENT-13** Once Facade Framework reports the agent stopped, or ended already, Stop Agent removes the agent's Pin
    from this workspace; another workspace's Pin of it stays. Where Facade Framework reports another failure, the Pin
    stays, and the notification says `Could not stop {0}: {1}.`, with Facade Framework's reason, or
    `Facade Code did not confirm the agent stopped` where it reports neither.
14. **AGENT-14** However an agent ends, its card leaves the panel ([VIEW-9](panel.md)) and its tab closes
    ([TAB-1](terminals.md)). The end changes neither its place on the roster nor its Pin: an agent that exits by itself,
    crashes, or is stopped from the command line or by another agent keeps its Pin, and the workspace resumes it when it
    next opens.
15. **AGENT-15** When an agent that Auto shows in this window ([PICK-11](pickers.md)) ends `crashed`
    ([LIFE-15](../../framework/spec/lifecycle.md)), one error notification says
    `{0} ended unexpectedly: exit code {1}.`, `{0} ended unexpectedly: stopped by signal {1}.` with the signal, or
    `{0} ended unexpectedly.` where neither is known, with `Resume` where the agent has a session, and `View Output`. No
    other end is notified.
16. **AGENT-16** `Resume` resumes that agent, adds it to the roster and opens its tab; a failure says
    `Could not resume {0}: {1}.`. `View Output` opens the agent's last screen as Facade Framework gives it
    ([DAPI-18](../../framework/spec/interfaces/daemon-api.md)), in a read-only document titled `{0} · Output`; a
    failure says `Could not open {0} · Output: {1}.`.

**Pin and Unpin**

17. **AGENT-17** A Pin keeps an agent on the workspace's list of agents to resume when it reopens. A person pins a
    running agent with Pin Agent in the Command Palette, the card’s menu ([VIEW-21](panel.md)) or the tab's own
    pin ([TAB-26](terminals.md)), from the moment its card shows, a custom program's too. Unpin Agent, the card menu,
    the tab's unpin and the person's close of a tab showing its pin mark ([TAB-26](terminals.md)) unpin it. Pin and
    Unpin start, stop and resume nothing; the tab's pin mark follows ([TAB-26](terminals.md)).
18. **AGENT-18** A Pin or an Unpin holds once the roster has saved it. Where it cannot be saved, the Pin stays as it
    was, and the notification says `Could not pin {0}: {1}.` or `Could not unpin {0}: {1}.`.
19. **AGENT-19** A Pin keeps the agent's machine and number, its CLI, its session where the CLI has reported one, its
    folder, its location and its name, and, where this window started the agent, the start's arguments, model and
    effort. It follows the agent's name and session as the agents watch reports them. The roster keeps its Pins in an
    order, which Move Up and Move Down change ([VIEW-42](panel.md)).
20. **AGENT-20** An agent has one Pin in a workspace. Pinning a pinned agent changes nothing, and a restoration that
    comes back as an agent another Pin holds keeps that Pin and drops its own. Facade Framework gives a session to one
    agent ([LIFE-26](../../framework/spec/lifecycle.md)), so this is also one Pin per session.
21. **AGENT-21** Four things remove a Pin: an Unpin (AGENT-17), the person's Stop Agent in its workspace (AGENT-13), a
    saved session its CLI no longer has (AGENT-29), and Facade Framework reporting the agent's record removed
    (AGENT-30). Every other end keeps it: the CLI's own exit, a crash, a stop from the command line or by another
    agent, a tab hidden or closed without its pin mark, a window's reload or close, and the record's expiry.
22. **AGENT-22** A running agent can be pinned before its CLI reports a session: the Pin then holds none, and takes the
    session and the name once the agents watch reports them. A Pin made before the start's answer arrives takes the
    start's arguments, model and effort when it does.

**Pin restoration**

23. **AGENT-23** When a window opens, once it has read the roster and the agents watch's first snapshot, it restores
    the workspace's Pins, once. The windows of a workspace open together share one round: the first performs it and
    the others take its outcome; a new round starts only once no window of the last one still runs. Each window then
    opens its running pinned agents' tabs by [TAB-36](terminals.md)'s procedure.
24. **AGENT-24** Each Pin is restored in the roster's order, from what Facade Framework says of its agent: a running
    agent is taken as it is; an ended agent with a session is resumed as itself
    ([LIFE-25](../../framework/spec/lifecycle.md)); where its record has expired, Facade Framework resumes the Pin's
    session in the Pin's folder as a new agent ([LIFE-27](../../framework/spec/lifecycle.md)); and a Pin without a
    session starts its CLI again on its machine, in its folder, with its name and its kept start settings, or sends
    its unconfirmed start again (AGENT-26).
25. **AGENT-25** A resume takes the agent already running with the Pin's machine, CLI and session where the agents
    watch shows one. Where a resume's answer is lost, the window waits for the agents watch's next snapshot, takes the
    running agent with that session, and else resumes once more: Facade Framework never runs one session twice
    ([LIFE-24](../../framework/spec/lifecycle.md), [LIFE-28](../../framework/spec/lifecycle.md)).
26. **AGENT-26** A Pin without a session saves its restart's request ID, which records when it was sent, before the
    start, so that only one window starts it. A refusal of the request itself frees the Pin for the next opening.
    After any other failure, each later opening sends the same start again with that request ID, which Facade
    Framework answers with the first start's outcome ([DAPI-28](../../framework/spec/interfaces/daemon-api.md)). From
    an hour after the request was sent, the opening fails the Pin instead with
    `the previous start could not be confirmed within one hour`; a request an earlier build saved, without a
    time, fails it with `the previous start could not be confirmed`.
27. **AGENT-27** A restored Pin points to the agent that came back: it keeps its ID and its place, takes the agent's
    reference, folder, name and session, and that agent takes the earlier one's place on the roster.
28. **AGENT-28** A Pin that cannot be restored stays, with no card. The window that performed the round says
    `Could not resume pinned agent {0}: {1}.`, the Pin's name, or its CLI's name, and the reason, with the button
    `Unpin`, which removes the Pin. Each failure is said once per round, in that window alone; the next opening tries
    the Pin again.
29. **AGENT-29** Where Facade Framework answers that the Pin's saved session is gone, the Pin is removed, and an
    information notification says `Facade Code unpinned {0} because its saved session is no longer available. Start a new agent.`.
30. **AGENT-30** Where Facade Framework reports the Pin's agent removed, at restoration or in the agents watch, the
    Pin and the agent's place on the roster go without a word.

**Pins carried from 0.1.5**

31. **AGENT-31** A Pin carried from 0.1.5 ([WIN-25](window.md), [WIN-30](window.md)) is restored in the same round,
    after the workspace's own Pins, on this machine, and only in a window of the environment it was saved in.
    Facade Extension takes a running agent with the Pin's exact CLI, folder and saved session, or resumes that
    session there. A Pin without a saved session, or whose session is no longer among its folder's saved sessions,
    starts its CLI again there with its name, by AGENT-26's procedure. Once Facade Framework confirms the agent, the
    carried Pin becomes an ordinary Pin of it, with the same ID. Where resuming a saved session created a new agent,
    the agent gets the Pin's saved name back.
32. **AGENT-32** A carried Pin of an entry that 0.1.5 added under a name of its own is restored only while
    `facade.json` still gives that entry the built-in type the Pin recorded; otherwise it is not restored, and the log
    says why.
33. **AGENT-33** A carried Pin that fails stays waiting and is reported once: with AGENT-28's notification and `Unpin`
    where Facade Framework refused it or the previous start could not be confirmed, else in the log. Where the upgrade from
    0.1.5 asks it to wait, the window tries it again every 4 seconds and opens its tab once it is back.

### The roster

A workspace is the editor's workspace file, else its first folder, else, for a window without a folder, the key that VS
Code keeps for that window ([storage](interfaces/storage.md), [DATA-2](interfaces/storage.md)). Its roster is one file
in the Facade home, so every window of the workspace on this machine shares it, whatever its editor profile. What each
window keeps for itself, such as its filter and its tab places, is in VS Code's workspace state instead
([DATA-7](interfaces/storage.md)).

| The roster holds | Joins | Leaves |
| --- | --- | --- |
| Members: the agents the workspace started or resumed, and its pinned agents | A person's start or resume in a window of the workspace; a crash notification's Resume; Pin restoration; a Pin | Facade Framework's complete list of its machine no longer holds it, or the watch reports its record removed or expired; never while it is pinned or its machine is unreachable |
| Pins, in order | Pin Agent, the card menu, the tab's pin | AGENT-21 |

Pins stay visible across all filters ([PICK-11](pickers.md)). Membership alone does not affect Auto. Opening an
agent from its card or Go to Agent adds it to nothing, so a look at another workspace's agent leaves Auto as it was.

### A start and a resume

| Event | Card | Roster | Tab | Words |
| --- | --- | --- | --- | --- |
| New Agent's start accepted | Appears, selected | Joins | Opens in front, focused | - |
| New Agent's start refused | None | - | None | `Could not start {0}: {1}.`, `Edit in facade.json` where this machine's settings file caused it |
| Resume Agent's resume accepted | Appears, selected | Joins | Opens in front, focused | - |
| Resume Agent's resume refused | None | - | None | `Could not resume {0}: {1}.`, `Edit in facade.json` likewise |
| Accepted, but the tab does not open | Appears, not selected | Joins | Not shown | `Could not open {0}: {1}.`, the agent's name (AGENT-8) |

`{0}` of a start is the CLI's name; of a resume, the row's name: an ended agent's name (`{name} · {reference}` where
another ended agent shares it, its CLI's name where it has none), or a saved session's title, else its CLI's name.
A start on this machine sends the window's terminal environment, and so does a resume of an agent of this machine
([TAB-39](terminals.md)).

### Names

Names are Facade Framework's, a blank one's included ([LIFE-9](../../framework/spec/lifecycle.md),
[LIFE-19](../../framework/spec/lifecycle.md)); the cards, tabs and Pins take each new name from the agents watch.
Facade Extension adds one thing, the name a notification gives an agent:

| The agent | `{0}` |
| --- | --- |
| Named, and no other card has its name | `Ada` |
| Another card has the same name | `Ada · a3@devbox` |
| No name | Its CLI's name, such as `Codex` |

```text
Rename Agent
[ Ada                                          ]
Rename a3@devbox
```

### Stop Agent and an agent's end

| The end Facade Framework reports | Card and tab | Pin | Notification |
| --- | --- | --- | --- |
| `stopped`, by the person's Stop Agent in this workspace | Leave | Removed from this workspace | None; a failure says `Could not stop {0}: {1}.` |
| `stopped` otherwise: from the command line, by another agent, or by Stop Agent in another workspace | Leave | Kept | None |
| `normal` | Leave | Kept | None |
| `crashed` | Leave | Kept | Where Auto shows it: `{0} ended unexpectedly: …`, with `Resume` and `View Output` |
| `terminal_closed`, or none | Leave | Kept | None |

The reasons are Facade Framework's ([LIFE-15](../../framework/spec/lifecycle.md),
[LIFE-17](../../framework/spec/lifecycle.md)), and so is how long it keeps an ended agent's record
([LIFE-20](../../framework/spec/lifecycle.md)): meanwhile Resume Agent lists the agent, and a Pin brings it back when
the workspace next opens.

### Pins

A Pin is the workspace's intent to have an agent back when it reopens. It is saved in the roster before the person
sees it, and changes nothing else: it starts, stops and resumes nothing.

| A Pin keeps | From |
| --- | --- |
| Its ID, `pin-` and 32 hexadecimal digits | Made when the agent is pinned, kept for good |
| The agent's machine and number | Its reference; a restoration that brings back another agent changes it |
| Its CLI, by the entry's key | The agent's record |
| Its session | The agent's record, once the CLI reports it |
| Its folder and location | The agent's folder; the location as the card has it |
| Its name | The agent's record, followed as it changes |
| The start's arguments, model and effort | A start of this window: the record's model and effort, else those the start asked for |
| A restart's request ID, which records when it was sent | While a restart of a Pin without a session is unconfirmed (AGENT-26) |

| Removes a Pin | Keeps a Pin |
| --- | --- |
| Unpin Agent, the card menu, the tab's unpin | The CLI's own exit, a crash |
| The person's close of a tab showing its pin mark ([TAB-26](terminals.md)) | A stop from the command line or by another agent |
| The person's Stop Agent in its workspace | A tab hidden, or closed without its pin mark |
| Its saved session gone, found at restoration | A window's reload or close |
| Facade Framework reporting its record removed | The record's expiry ([LIFE-20](../../framework/spec/lifecycle.md)) |

### Pin restoration

Each window opening restores the workspace's Pins in one round, after the roster and the agents watch's first snapshot
are read. The windows of the workspace that are open share the round: a window that opens while another one of the
workspace runs takes that round's outcome, so a Pin is never restored twice, and only the window that restored it
reports a failure. Every call names the Pin's machine; reaching it is Facade Framework's
([NET-29](../../framework/spec/network.md)).

| What Facade Framework says of the Pin's agent | What restoration does |
| --- | --- |
| Running | Takes it |
| Ended, with a session | `agent.resume` of the agent ([LIFE-25](../../framework/spec/lifecycle.md)) |
| Its record expired, and the Pin has a session | `agent.resume` of the Pin's session in the Pin's folder ([LIFE-27](../../framework/spec/lifecycle.md)) |
| Ended or expired, and the Pin has no session | `agent.start` of its CLI in its folder, with its name and start settings, the request saved in the Pin first |
| An earlier restart of the Pin unconfirmed | `agent.start` again with the saved request ID ([DAPI-28](../../framework/spec/interfaces/daemon-api.md)); from an hour after it was sent, fails: `the previous start could not be confirmed within one hour`; a request without a time fails: `the previous start could not be confirmed` |
| Its record removed | Removes the Pin, without a word |
| A resume answers that the session is gone | Removes the Pin: `Facade Code unpinned {0} because its saved session is no longer available. Start a new agent.` |
| Anything else fails | Keeps the Pin: `Could not resume pinned agent {0}: {1}.`, with `Unpin` |

A Pin that comes back points to the agent that came back, and its tab then opens by [TAB-36](terminals.md)'s procedure,
in the roster's order. A Pin that fails keeps no card and waits for the next opening: no loop tries it again meanwhile.

### Pins carried from 0.1.5

The upgrade from 0.1.5 carries a workspace's Pins into its roster as Pins that wait for their agents
([WIN-25](window.md), [WIN-30](window.md)). Pin restoration then restores each, after the workspace's own Pins. A
carried Pin names no Facade Framework agent, only its environment (`local`, or the remote's kind, such as
`ssh-remote`), its CLI, its folder and its session, so Facade Extension restores it only where it can prove the
match: in a window of that environment, on this machine, with an agent of that CLI, folder and session. An entry that
0.1.5 added under a name of its own, such as `"Codex · work"`, ran the built-in its `type` named; the Pin is restored
only while `facade.json` still gives that entry the same type, so that a session is never resumed by another CLI.
A carried Pin without a saved session, or whose session is gone, starts its CLI again in its folder with its name, as
a Pin without a session does, its start's request ID kept with the carried Pins. The upgrade can ask a carried Pin to
wait until it has confirmed that 0.1.5's agent ended. The window then tries it again every 4 seconds.

### Words

| Words | Kind | Buttons | When |
| --- | --- | --- | --- |
| `Could not start {0}: {1}.` | Error | `Edit in facade.json` where this machine's settings file caused it | A start refused (AGENT-5) |
| `Could not resume {0}: {1}.` | Error | `Edit in facade.json` likewise, from Resume Agent | A resume refused (AGENT-7, AGENT-16) |
| `Could not open {0}: {1}.` | Error | - | An accepted start's or resume's tab did not open (AGENT-8); the words are [TAB-24](terminals.md)'s |
| `Could not rename {0}: {1}.` | Error | - | AGENT-10 |
| `Could not stop {0}: {1}.` | Error | - | AGENT-13; `{1}` can be `Facade Code did not confirm the agent stopped` |
| `{0} ended unexpectedly: exit code {1}.`, `{0} ended unexpectedly: stopped by signal {1}.`, `{0} ended unexpectedly.` | Error | `Resume` with a session, `View Output` | AGENT-15 |
| `{0} · Output` | Document title | - | AGENT-16 |
| `Could not open {0} · Output: {1}.` | Error | - | AGENT-16 |
| `Could not pin {0}: {1}.`, `Could not unpin {0}: {1}.` | Error | - | AGENT-18, AGENT-28 |
| `Could not resume pinned agent {0}: {1}.` | Error | `Unpin` | AGENT-28, AGENT-33; `{1}` can be `the previous start could not be confirmed` or `the previous start could not be confirmed within one hour` |
| `Facade Code unpinned {0} because its saved session is no longer available. Start a new agent.` | Information | - | AGENT-29 |

Every one is VS Code's own notification, one line in [EXT-10](overview.md)'s presentation. The crash notification, Pin
restoration's and a tab's failed Pin or Unpin are written to the log too.

### Scenarios

- You start Codex from New Agent. Its card appears selected and its tab opens in front; the agent is on the roster,
  so Auto shows it wherever it works.
- You open an agent of another workspace from Go to Agent. Its tab opens; your workspace's Auto does not show it.
- An agent of yours starts two helpers with `start_agent`. Both join the roster, and Auto shows them.
- You pin `Ada` before Claude Code has sent its first message. The Pin holds no session yet; once the CLI reports
  one, the Pin takes it.
- You stop `Ada` with Stop Agent. Its card and tab leave, and its Pin goes; Resume Agent still lists it.
- `facade stop ada` stops a pinned agent from a terminal. Its card leaves and its Pin stays. When you next open the
  workspace, `Ada` is resumed and its tab opens.
- A pinned agent crashes with exit code 1. Its card leaves and you see `Ada ended unexpectedly: exit code 1.`, with
  Resume and View Output. View Output shows its last screen as `Ada · Output`.
- You open the workspace in two windows at once. One resumes the Pins; the other takes its outcome and opens the
  same agents' tabs. A Pin that failed is reported once, in the first window.
- You reopen the workspace once a pinned agent's record has expired. The Pin's session is resumed in its folder,
  and the Pin follows the agent that comes back.
- The pinned agent's session was deleted by its CLI. On the next opening you see
  `Removed Pin for Ada because its saved session is no longer available.`
- The restart of a Pin without a session gets no answer, and you reload the window. The reload sends the same start
  again with its request ID, and the Pin takes the one agent Facade Framework started for it.
- You reopen the workspace a day after such a restart got no answer. You see
  `Could not resume pinned agent Ada: the previous start could not be confirmed within one hour.`; Unpin clears it.

### Why it works this way

- The roster is a file in the Facade home, not VS Code's workspace state. VS Code keeps that state per window and
  profile, so the windows of one workspace could not share their Pins, and every window that uses the Facade home
  reaches the file under one lock.
- Opening an agent adds nothing, so Auto keeps what the workspace made: a look at another workspace's agent does not
  bring that agent into this one for good.
- An agent another agent starts does not join (owner, 2026-12-02): following creators brought a pinned
  orchestrator's whole tree, on every machine, into the workspace and its Auto. A helper that works in the
  workspace's folders shows there by its folder.
- The person's Stop Agent removes the Pin and every other end keeps it (owner, 2026-11-30): a person who stops an
  agent does not want it back, and an agent that exited, crashed or was stopped elsewhere comes back when the
  workspace reopens.
- Stop Agent asks nothing: an agent stopped by mistake comes back through Resume Agent, and with many agents a
  question each time would be tiresome.
- A crash is the one end that is notified, because work may be lost and `Resume` brings the agent back. The person's
  own stop needs no news, and the panel stays quiet ([EXT-8](overview.md)).
- One round per opening, shared by the workspace's windows, so that two windows that open together never resume one
  Pin twice or report one failure twice.
- A restart is saved in the Pin before it is sent: an answer can be lost after Facade Framework has started the
  agent, and a later opening must not start a second one. A refusal of the request proves that nothing started. A
  later opening sends the same request ID, which Facade Framework answers with the first outcome only within its
  window ([DAPI-28](../../framework/spec/interfaces/daemon-api.md)); past the hour, or for an earlier build's request
  with no time to check, the Pin waits for the person.
- A Pin that fails waits for the next opening instead of a retry loop: a failure that a retry would fix is rare,
  and a loop would repeat its notification.
- A carried Pin is restored only where the match is proven, because resuming the wrong session, or a session with
  another CLI, would lose work that the person meant to keep.

### Not done

- No automatic restart of an agent that crashed or was stopped while a window is open: a crash notification offers
  Resume, and Pins are restored only when a window opens.
- No retry of a failed Pin until the next opening.
- No new read of the saved roster after a read of another window's save fails while the folder is watched: the
  failure is logged, and the window keeps the roster it had until the next save, a change of its own or a reload
  (polling, where the watch failed, reads again at its next tick). A report reads the roster only where it changes a
  Pin's name or session or drops an agent (AGENT-1); saves replace the file in one step, so a reader sees the old
  roster or the new one.
- No Pin of an ended agent: only a running agent's card can be pinned. Resume Agent pins nothing, and a resumed
  agent keeps the Pin it had.
- No question before Stop Agent, and no stop of every agent at once.
- No removal of an agent's record: nothing in Facade Extension calls `agent.remove`.
- No name rule of the extension's own: names are Facade Framework's ([LIFE-9](../../framework/spec/lifecycle.md)).
- No notification of a normal exit, a stop or an agent that needs the person: the panel's dot says that
  ([VIEW-23](panel.md)).

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| AGENT-1 | THE extension MUST keep one roster for each workspace, shared by every window of it, MUST read and save it under its lock, and WHEN another window saves it, MUST take the saved roster, watching its folder and, IF the watch fails, polling it every second; WHEN the agents watch reports a change that leaves the roster the window follows as it is and drops no agent, THE extension MUST NOT take the lock or read the roster. | `extension/vscode/src/host/framework/workspace.ts` `openFrameworkWorkspace`, `FrameworkWorkspace.edit`, `FrameworkWorkspace.reconcile`, `FrameworkWorkspace.watchRoster`, `FrameworkWorkspace.refresh` | `extension/vscode/src/test/host.frameworkWorkspace.test.ts` `keeps equal numbers distinct and removes records only from an authoritative machine view`, `…falls back and retries a transient roster read…`, `an agent's report that changes no Pin and drops no agent takes no lock and reads no roster…`; `extension/vscode/src/test/integration/frameworkMultiWindow.ts` `sameWorkspace` | implemented |
| AGENT-2 | WHEN Facade Framework accepts a start or resume of a window of the workspace, or restores one of its Pins, THE extension MUST add the agent to the roster; WHEN an agent is pinned, it MUST add it; WHEN the person opens an agent, or the watch reports one, its creator on the roster included, it MUST NOT add it. | `extension/vscode/src/host/framework/workspace.ts` `FrameworkWorkspace.show`, `FrameworkWorkspace.reconcile`, `FrameworkWorkspace.savePin`, `FrameworkWorkspace.replacePin`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.show`, `FrameworkAgents.open` | `extension/vscode/src/test/host.frameworkWorkspace.test.ts` `keeps equal numbers distinct and removes records only from an authoritative machine view`; `extension/vscode/src/test/integration/journey.it.ts` `…Auto shows an agent in a workspace subfolder and not one elsewhere, Go to Agent opening it changing nothing…`; `extension/vscode/src/test/integration/frameworkMultiWindow.ts` `frameworkMultiWindow` | implemented |
| AGENT-3 | WHEN a machine's complete agents list no longer holds an agent of the roster, or the agents watch reports its record removed or expired, THE extension MUST drop it from the roster unless it is pinned; WHILE its machine cannot be reached, THE extension MUST keep it. | `extension/vscode/src/host/framework/workspace.ts` `FrameworkWorkspace.reconcile`, `FrameworkWorkspace.forget`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.replaceRecords`, `FrameworkAgents.change`, `FrameworkAgents.reconcile` | `extension/vscode/src/test/host.frameworkWorkspace.test.ts` `keeps equal numbers distinct and removes records only from an authoritative machine view` | implemented |
| AGENT-4 | WHEN Facade Framework accepts a person's New Agent start, THE extension MUST add the agent to the roster, select its card and open its tab in front with the focus; each start MUST carry a new `request_id`. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.start`, `FrameworkAgents.startRecord`, `FrameworkAgents.show`, `FrameworkAgents.attach`; `extension/vscode/src/ui/pickers/newAgent.ts` `newAgent` | `extension/vscode/src/test/integration/journey.it.ts` `New Agent with the preselected CLI creates the card and terminal at once, and its CLI runs in the folder`; `extension/vscode/src/test/host.frameworkStart.test.ts` `…local and remote starts leave launch preferences untouched` | implemented |
| AGENT-5 | IF Facade Framework refuses a person's start, THEN THE extension MUST NOT show a card, add the agent to the roster or open a tab, and MUST show one error notification `Could not start {0}: {1}.` with the CLI's name and the reason, with `Edit in facade.json` IF the refusal is `configuration_invalid` for a start on this machine. | `extension/vscode/src/ui/pickers/newAgent.ts` `newAgent`; `extension/vscode/src/host/framework/index.ts` `activateFramework` (`withSettingsError`); `extension/vscode/src/host/human.ts` `WindowHuman.error` | `extension/vscode/src/test/pickers.test.ts` `…a start Facade Framework refuses selects no card…`; `extension/vscode/src/test/host.frameworkStart.test.ts` `…local and remote starts leave launch preferences untouched` | implemented |
| AGENT-6 | WHEN Facade Framework accepts a person's resume from Resume Agent, THE extension MUST add the agent to the roster, select its card and open its tab in front with the focus; a resume of an agent of this machine MUST carry the window's terminal environment and every resume an 80×24 first size. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.resume`, `FrameworkAgents.requestResume`, `FrameworkAgents.show`; `extension/vscode/src/ui/pickers/framework.ts` `resumeAgent` | `extension/vscode/src/test/integration/journey.it.ts` `…Resuming opens the saved cwd and exact session ID…`; `extension/vscode/src/test/integration/framework.it.ts` `…a stop from the command line and a crash keep the Pin…` | implemented |
| AGENT-7 | IF Facade Framework refuses a person's resume, THEN THE extension MUST NOT show a card, and MUST show one error notification `Could not resume {0}: {1}.` with the row's name and the reason, with `Edit in facade.json` IF the refusal is `configuration_invalid` for a resume on this machine. | `extension/vscode/src/ui/pickers/framework.ts` `resumeAgent`, `settingsFileCaused`; `extension/vscode/src/host/framework/index.ts` `activateFramework` (`withSettingsError`) | `extension/vscode/src/test/host.human.test.ts` `…an error is one line with no Show, and Edit in facade.json only where the settings file caused it` (the notification alone); the refusal: none | implemented |
| AGENT-8 | IF the tab of a start or resume that Facade Framework accepted does not open, THEN THE extension MUST keep the agent's card and roster entry, MUST NOT select the card, and MUST show one error notification, TAB-24's `Could not open {0}: {1}.`, alone. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.show`, `openFailure`; `extension/vscode/src/ui/pickers/newAgent.ts` `newAgent`; `extension/vscode/src/ui/pickers/framework.ts` `resumeAgent` | `extension/vscode/src/test/host.frameworkStart.test.ts` `…an accepted start whose tab fails reports only the open failure`, `…an accepted resume whose tab fails reports only the open failure and keeps its running card and roster entry` | implemented |
| AGENT-9 | THE extension MUST address every operation by `{machine_id, agent_id}`, never by a name, and WHERE a notification names one agent, MUST name it by its trimmed name, by `{name} · {reference}` where another card has the same name, and by its CLI's name where the name is blank. | `extension/vscode/src/ui/presentation.ts` `agentTarget`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.targetOf`; `extension/vscode/src/ui/commands/agent.ts` `agentActions` | `extension/vscode/src/test/commands.test.ts` `…a Pin or Unpin from a card that fails says…` | implemented |
| AGENT-10 | WHEN the person runs Rename Agent, THE extension MUST open the Input Box titled `Rename Agent · {0}` with the agent's reference, or `Rename Agent` where it has none, holding the agent's name, with the placeholder `Enter a new name or leave blank to use a random name` and no prompt; WHEN Enter is pressed with a changed name while the agent's card is there, it MUST send `agent.rename` for that agent with the trimmed text; IF that fails, THEN it MUST say `Could not rename {0}: {1}.`. | `extension/vscode/src/ui/commands/agent.ts` `agentActions` (`renameAgent`), `targetOf`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.rename`; `extension/vscode/src/core/names.ts` `normalizeName` | `extension/vscode/src/test/commands.test.ts` `…a card's menu names its exact run…`; the failure: none | implemented |
| AGENT-11 | WHEN the person renames an agent's tab, THE extension MUST NOT rename the agent (TAB-12). | `extension/vscode/src/host/terminal/agentPty.ts` `AgentPty.shown`; `extension/vscode/src/host/terminal/agentTerminals.ts` `AgentTerminals.observeNames` | `extension/vscode/src/test/agentPty.test.ts` `…a title the person gives the tab is theirs until it closes…` | implemented |
| AGENT-12 | WHEN the person runs Stop Agent, THE extension MUST send one `agent.stop` naming that agent alone, without asking first. | `extension/vscode/src/ui/commands/agent.ts` `agentActions` (`stopAgent`), `targetOf`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.stop`, `FrameworkAgents.stopReference` | `extension/vscode/src/test/commands.test.ts` `…a card's menu names its exact run…`; `extension/vscode/src/test/integration/journey.it.ts` `Stop Agent ends the targeted process and leaves a second editor agent running` | implemented |
| AGENT-13 | WHEN Facade Framework reports the agent of a Stop Agent stopped, or the stop failed as `ended`, THE extension MUST remove that agent's Pin from this workspace's roster; IF it reports another failure, THEN THE extension MUST keep the Pin and say `Could not stop {0}: {1}.` with the reason, and IF it reports neither, THEN with `Facade Code did not confirm the agent stopped`. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.stopReference`; `extension/vscode/src/ui/commands/agent.ts` `agentActions` (`stopAgent`); `extension/vscode/src/host/framework/workspace.ts` `FrameworkWorkspace.removePin` | `extension/vscode/src/test/integration/framework.it.ts` `…a stop from the command line and a crash keep the Pin…`; `extension/vscode/src/test/integration/frameworkMultiWindow.ts` `personStop`, `missingSessionUnpin`; the failure: none; `extension/vscode/src/test/host.frameworkAgentPins.test.ts` `…Stop removes a Pin just saved by another window…` | implemented |
| AGENT-14 | WHEN an agent ends, however it ends, THE extension MUST remove its card and close its tab, and MUST keep its roster entry and its Pin, AGENT-13 aside. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.render`, `FrameworkAgents.change` | `extension/vscode/src/test/integration/framework.it.ts` `…a stop from the command line and a crash keep the Pin…`; `extension/vscode/src/test/integration/frameworkMultiWindow.ts` `frameworkMultiWindow`; `extension/vscode/src/test/integration/frameworkWindowDriver.ts` `closeAfterStops` | implemented |
| AGENT-15 | WHEN the agents watch reports that an agent with a card in this window, which Auto shows, has ended `crashed`, THE extension MUST show one error notification `{0} ended unexpectedly: exit code {1}.` with the code, `{0} ended unexpectedly: stopped by signal {1}.` with the signal, or `{0} ended unexpectedly.`, with `Resume` IF the agent has a session, then `View Output`, and MUST write it to the log; THE extension MUST NOT notify another end. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.change`, `FrameworkAgents.reportCrash`; `extension/vscode/src/host/framework/index.ts` `activateFramework` (`shownInThisWorkspace`) | none | implemented |
| AGENT-16 | WHEN the person chooses `Resume`, THE extension MUST resume that agent with `agent.resume`, add it to the roster and open its tab, and IF that fails, THEN say `Could not resume {0}: {1}.`; WHEN the person chooses `View Output`, it MUST open `agent.screen`'s text of that agent as a read-only document titled `{0} · Output`, and IF that fails, THEN say `Could not open {0} · Output: {1}.`. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.reportCrash`, `FrameworkAgents.viewOutput` | none | implemented |
| AGENT-17 | WHEN the person pins a running managed agent, from Pin Agent, its card’s menu or its tab's pin, THE extension MUST save a Pin of it in the roster; WHEN the person unpins it, from Unpin Agent, the card menu, the tab's unpin or a close of its tab showing its pin mark, THE extension MUST remove its Pin; THE extension MUST offer Pin for every managed agent's card and MUST NOT start, stop or resume anything for a Pin or an Unpin. | `extension/vscode/src/ui/commands/agent.ts` `agentActions` (`setPinned`); `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.setPinned`, `FrameworkAgents.tabPinned`, `FrameworkAgents.markedTabClosed`; `extension/vscode/src/host/framework/agentFacts.ts` `agentFacts` (`pinnable`); `extension/vscode/src/host/framework/workspace.ts` `FrameworkWorkspace.savePin`, `FrameworkWorkspace.removePin` | `extension/vscode/src/test/host.frameworkAgentPins.test.ts` `a Pin from either surface saves and updates the other…`; `extension/vscode/src/test/integration/journey.it.ts` `…a Contact card's menu pins and unpins only its own agent's session`; `extension/vscode/src/test/commands.test.ts` `…a card's menu names its exact run…` | implemented |
| AGENT-18 | THE extension MUST treat a Pin or an Unpin as done only once the roster has saved it; IF it cannot be saved, THEN THE extension MUST leave the Pin as it was and say `Could not pin {0}: {1}.` or `Could not unpin {0}: {1}.`. | `extension/vscode/src/ui/commands/agent.ts` `agentActions` (`setPinned`); `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.tabPinned`, `FrameworkAgents.markedTabClosed`; `extension/vscode/src/host/framework/workspace.ts` `FrameworkWorkspace.edit` | `extension/vscode/src/test/host.frameworkAgentPins.test.ts` `a Pin from either surface saves and updates the other…`; `extension/vscode/src/test/commands.test.ts` `…a Pin or Unpin from a card that fails says…` | implemented |
| AGENT-19 | WHEN a Pin is saved, THE extension MUST keep its ID, the agent's machine ID and number, CLI, session where reported, folder, location and name, and, where this window started the agent, the start's arguments, model and effort; WHEN the agents watch reports a pinned agent's name or session changed, THE extension MUST save them in its Pin; THE roster MUST keep its Pins' order. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.pinFor`; `extension/vscode/src/host/framework/workspace.ts` `FrameworkWorkspace.reconcile`, `FrameworkWorkspace.reorderPins`; `extension/vscode/src/core/ports.ts` `FrameworkPin` | `extension/vscode/src/test/host.frameworkWorkspace.test.ts` `startup settings and the one restart attempt survive another window, and the Pin follows the new reference and session…` | implemented |
| AGENT-20 | THE roster MUST hold at most one Pin for each agent: WHEN a pinned agent is pinned again, THE extension MUST change nothing, and WHEN a restored Pin comes back as an agent another Pin holds, THE extension MUST keep that Pin and drop the restored one. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.setPinned`; `extension/vscode/src/host/framework/workspace.ts` `FrameworkWorkspace.savePin`, `FrameworkWorkspace.replacePin` | `extension/vscode/src/test/commands.test.ts` `…a card's menu names its exact run…` (a pinned card is not pinned again); the dropped Pin: none | implemented |
| AGENT-21 | THE extension MUST remove a Pin only for an Unpin (AGENT-17), the person's Stop Agent in its workspace (AGENT-13), a missing saved session (AGENT-29) or a removed record (AGENT-30), and MUST keep it for every other end of its agent, a window's reload or close, a tab closed without its pin mark and the record's expiry. | `extension/vscode/src/host/framework/workspace.ts` `FrameworkWorkspace.removePin`, `FrameworkWorkspace.forget`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.stopReference`, `FrameworkAgents.change`, `FrameworkAgents.recoverPins` | `extension/vscode/src/test/integration/framework.it.ts` `…a stop from the command line and a crash keep the Pin…`; `extension/vscode/src/test/integration/frameworkMultiWindow.ts` `missingSessionUnpin`, `frameworkMultiWindow` | implemented |
| AGENT-22 | WHERE a running agent has no session yet, THE extension MUST let it be pinned and save its Pin without a session, and WHEN the agents watch reports its session, MUST save it in the Pin; WHEN the answer of this window's start arrives after the agent was pinned, THE extension MUST save the start's arguments, model and effort in its Pin. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.start`, `FrameworkAgents.setPinned`, `FrameworkAgents.pinFor`; `extension/vscode/src/host/framework/workspace.ts` `FrameworkWorkspace.reconcile`, `FrameworkWorkspace.replacePin` | `extension/vscode/src/test/host.frameworkWorkspace.test.ts` `startup settings and the one restart attempt survive another window…`; `extension/vscode/src/test/integration/conversionDriver.ts` `activate` (`the Pin to take the session`) | implemented |
| AGENT-23 | WHEN a window has read the roster and the agents watch's first snapshot, THE extension MUST restore the workspace's Pins once for that opening; WHILE a window of the last round still runs, a window that opens MUST take that round's outcome and MUST NOT restore again; THE window MUST then open its running pinned agents' tabs (TAB-36). | `extension/vscode/src/host/framework/workspace.ts` `PinRestoreRound`, `FrameworkWorkspace.restorePinsOnce`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.loadWorkspace`, `FrameworkAgents.restorePins`; `extension/vscode/src/host/framework/index.ts` `activateFramework`; `extension/vscode/src/host/framework/workspace.ts` `FrameworkWorkspace.hasPin`; `extension/vscode/src/host/framework/pinRestore.ts` `resumePin` | `extension/vscode/src/test/host.frameworkWorkspace.test.ts` `keeps equal numbers distinct and removes records only from an authoritative machine view`; `extension/vscode/src/test/integration/frameworkMultiWindow.ts` `frameworkMultiWindow`; `extension/vscode/src/test/host.frameworkAgentPins.test.ts` `…restoration skips a session unpinned by another window during inspection…` | implemented |
| AGENT-24 | WHEN Pins are restored, THE extension MUST take them in the roster's order and, for each, ask `agent.inspect` for its agent, then MUST take a running agent; repeat the Pin's unconfirmed restart (AGENT-26); resume an ended agent with a session by its reference; resume the Pin's session in the Pin's folder on its machine where the record expired; and ELSE start the Pin's CLI on its machine in its folder with its name and its kept arguments, model and effort; calls on this machine MUST carry the window's terminal environment. | `extension/vscode/src/host/framework/pinRestore.ts` `restoreFrameworkPins`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.recoverPins`, `FrameworkAgents.startPinned`, `FrameworkAgents.requestResume` | `extension/vscode/src/test/frameworkTerminals.test.ts` `Pin recovery adopts running sessions, reconciles lost Resume replies…`; `extension/vscode/src/test/integration/framework.it.ts` `…a stop from the command line and a crash keep the Pin…`; `extension/vscode/src/test/integration/run.ts` `frameworkWindowLifetime` | implemented |
| AGENT-25 | BEFORE a Pin's resume, THE extension MUST take the running managed agent of the agents watch with the Pin's machine, CLI and session; IF the resume's answer is lost (a connection error, or `unavailable` with the outcome unknown), THEN it MUST wait for the next snapshot and take that agent, ELSE resume once more; IF a resume of an agent fails as `unavailable` and the agent now runs, THEN it MUST take it. | `extension/vscode/src/host/framework/pinRestore.ts` `resumePin`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.runningWithSession`, `FrameworkAgents.reconnected`, `FrameworkAgents.recoverPins` (`resumeExisting`), `mayHaveRun` | `extension/vscode/src/test/frameworkTerminals.test.ts` `Pin recovery adopts running sessions, reconciles lost Resume replies…` | implemented |
| AGENT-26 | BEFORE a Pin without a session is started, THE extension MUST save the start's request ID, `start-<Unix time in milliseconds>-<32 hexadecimal digits>`, in the Pin under the roster's lock and start only IF no other request is saved there; IF Facade Framework refuses it as `invalid_argument`, `invalid_settings` or `configuration_invalid`, THEN it MUST clear the request; WHILE a request remains saved in the Pin, each later restoration MUST send the same start again with that `request_id` WHERE the request was sent less than an hour before, and ELSE MUST fail the Pin with `the previous start could not be confirmed within one hour`; IF the request carries no time or a future one, or is no longer the Pin's, THEN it MUST fail the Pin with `the previous start could not be confirmed` instead; a started agent MUST count only IF it is a managed agent on the Pin's machine with its CLI and folder. | `extension/vscode/src/host/framework/workspace.ts` `FrameworkWorkspace.beginPinRestart`, `FrameworkWorkspace.clearPinRestart`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.startPinned`, `START_REQUEST_WINDOW_MS`, `FrameworkAgents.recoverPins` (`restart`); `extension/vscode/src/host/framework/pinRestore.ts` `restoreFrameworkPins` | `extension/vscode/src/test/host.frameworkWorkspace.test.ts` `startup settings and the one restart attempt survive another window…`; `extension/vscode/src/test/frameworkTerminals.test.ts` `Pin recovery adopts running sessions, reconciles lost Resume replies…`; `extension/vscode/src/test/host.frameworkPinRestore.test.ts` `…a lost Pin restart reuses its request ID and an expired restart sends nothing` | implemented |
| AGENT-27 | WHEN a Pin's agent comes back, THE extension MUST keep the Pin's ID and place and save in it the agent's reference, folder, name and session, MUST put that agent in the earlier one's place on the roster, and MUST clear the Pin's saved restart request once its reference changes. | `extension/vscode/src/host/framework/workspace.ts` `FrameworkWorkspace.replacePin`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.recoverPins` (`opened`), `FrameworkAgents.pinFor` | `extension/vscode/src/test/host.frameworkWorkspace.test.ts` `startup settings and the one restart attempt survive another window…`, `keeps equal numbers distinct and removes records only from an authoritative machine view` | implemented |
| AGENT-28 | IF a Pin cannot be restored, THEN THE extension MUST keep it without a card, and THE window that performed the round MUST show one error notification `Could not resume pinned agent {0}: {1}.` with the Pin's name or its CLI's name and the reason, and the button `Unpin`, which removes the Pin, and MUST write it to the log; other windows MUST NOT show it. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.restorePins`, `FrameworkAgents.reportPinFailure`; `extension/vscode/src/host/framework/workspace.ts` `PinRestoreRound.restore` | `extension/vscode/src/test/frameworkTerminals.test.ts` `Pin recovery adopts running sessions, reconciles lost Resume replies…` (the failure); the words: none | implemented |
| AGENT-29 | IF a Pin's resume fails as `session_not_found`, THEN THE extension MUST remove the Pin, and the agent's roster entry where Facade Framework has no record of it, and MUST show the information notification `Facade Code unpinned {0} because its saved session is no longer available. Start a new agent.`. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.recoverPins` (`expired`); `extension/vscode/src/host/framework/pinRestore.ts` `restoreFrameworkPins` | `extension/vscode/src/test/integration/frameworkMultiWindow.ts` `missingSessionUnpin`; `extension/vscode/src/test/frameworkTerminals.test.ts` `Pin recovery adopts running sessions, reconciles lost Resume replies…` | implemented |
| AGENT-30 | IF Facade Framework reports a Pin's agent `removed`, by `record_removal` at restoration or a `removed` change in the agents watch, THEN THE extension MUST remove the Pin and the agent's roster entry without a notification. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.recoverPins` (`lookup`, `removed`), `FrameworkAgents.change`; `extension/vscode/src/host/framework/workspace.ts` `FrameworkWorkspace.forget` | `extension/vscode/src/test/frameworkTerminals.test.ts` `Pin recovery adopts running sessions, reconciles lost Resume replies…`; the watch's `removed`: none | implemented |
| AGENT-31 | WHEN Pins are restored, THE extension MUST restore each Pin carried from 0.1.5 after the workspace's own Pins, on this machine, only IF its folder is absolute and its environment is the window's; for a Pin with a saved session it MUST take a running agent with the Pin's CLI, folder and session, ELSE resume that session from `agent.resume_list` of its folder; WHERE the Pin has no saved session, or that list does not hold it or Facade Framework answers `session_not_found`, it MUST start the Pin's CLI again in its folder with its name by AGENT-26's procedure, keeping the request ID in the carried Pins; WHEN Facade Framework confirms the agent, it MUST save it as the Pin with the same ID, without a session the new agent does not hold, and WHERE the resume started a new agent, rename it to the Pin's saved name. | `extension/vscode/src/host/framework/legacyRecovery.ts` `recoverLegacyPin`, `matchesLegacyPin`, `confirmsLegacyResume`, `verifyLegacyRestart`, `LegacySessionGone`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.recoverLegacyPins`, `FrameworkAgents.restartLegacyPin`, `FrameworkAgents.restoreLegacyPinName`; `extension/vscode/src/host/framework/workspace.ts` `FrameworkWorkspace.importLegacyPin`, `FrameworkWorkspace.beginLegacyPinResume`, `FrameworkWorkspace.beginLegacyPinRestart`, `FrameworkWorkspace.clearLegacyPinRestart`; `extension/vscode/src/host/legacyCutover.ts` `legacyPinMigration`; `extension/vscode/src/host/editorEnvironment.ts` `editorEnvironment` | `extension/vscode/src/test/host.legacyCutover.test.ts` `a carried Pin without a saved session, or whose session is gone, starts again by AGENT-26…`; `extension/vscode/src/test/host.frameworkWorkspace.test.ts` `a carried Pin without a saved session keeps one restart request ID…`; `extension/vscode/src/test/host.legacyPinRecovery.test.ts` `a carried Pin without a saved session waits for the legacy agents it holds…`; `extension/vscode/src/test/host.legacyCutover.test.ts` `a previously confirmed shared Pin retries exact inspection after a disconnect…`, `reconciles a lost exact Facade Framework resume only after that reference starts a newer run…`, `persists an ambiguous resume and refuses a late-discovered session holder…`; `extension/vscode/src/test/host.frameworkWorkspace.test.ts` `an interrupted v1 conversion corroborates a different workspace Pin…` | implemented |
| AGENT-32 | IF a carried Pin's entry is not one of 0.1.5's built-ins `agy`, `claude`, `codex`, `muse`, `opencode` and `pi`, THEN THE extension MUST restore it only WHILE `facade.json` gives that entry exactly the built-in `type` the Pin recorded, and otherwise MUST NOT restore it and MUST log `Could not verify the saved CLI type {0} for legacy entry {1}.`. | `extension/vscode/src/host/framework/legacyRecovery.ts` `verifyBuiltIn`, `LEGACY_BUILT_INS` | none | implemented |
| AGENT-33 | IF a carried Pin fails, THEN THE extension MUST keep it waiting and report the failure once, with AGENT-28's notification IF Facade Framework refused it or the previous start could not be confirmed, ELSE in the log; WHILE the upgrade from 0.1.5 defers it, THE window MUST try it again every 4 seconds and, once it is back, open its tab. | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.recoverLegacyPins`, `FrameworkAgents.recheckLegacyPins`; `extension/vscode/src/host/framework/workspace.ts` `FrameworkWorkspace.reportLegacyPinFailure`, `FrameworkWorkspace.pendingLegacyPins` | `extension/vscode/src/test/host.legacyCutover.test.ts` `preserves a pending Pin through a reference conflict and never imports it again after Unpin…`; the retry: none | implemented |

### Invariants

- The roster names agents by machine ID and number only; a name or a title never identifies an agent.
- A Pin changes only through the roster's lock, and a Pin or an Unpin is shown only once it is saved.
- An agent's end changes no Pin; only an Unpin, the person's Stop Agent, a missing session and a removed record do.
- An agent has at most one Pin in a workspace.
- A workspace's Pins are restored at most once per opening, whatever the number of its windows, and a failure is
  reported by one window.
- A Pin's restart never starts two agents: its request is saved first, a saved request blocks a new one, and a
  repeat sends the same request ID, within the hour ([DAPI-28](../../framework/spec/interfaces/daemon-api.md)).
- Pin restoration never starts a second run of a session: it looks for the running agent first and Facade Framework
  refuses a repeat ([LIFE-24](../../framework/spec/lifecycle.md)).
- Opening an agent writes nothing to the roster.

### Change guide

| To change | Touch | Run | Update |
| --- | --- | --- | --- |
| The roster: members, sharing, the watch | `extension/vscode/src/host/framework/workspace.ts` `FrameworkWorkspace` (`show`, `reconcile`, `forget`, `edit`, `watchRoster`) | `npm run compile`, `npm test` (`host.frameworkWorkspace.test.ts`) | This file; [storage](interfaces/storage.md) for the file's format |
| A start or a resume and its words | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.start`, `FrameworkAgents.resume`, `FrameworkAgents.show`; `extension/vscode/src/ui/pickers/newAgent.ts`; `extension/vscode/src/ui/pickers/framework.ts` `resumeAgent` | `npm test` (`pickers.test.ts`, `host.frameworkStart.test.ts`) | This file; [pickers](pickers.md) |
| Rename Agent, Stop Agent, Pin and Unpin from a command | `extension/vscode/src/ui/commands/agent.ts` `agentActions`; `extension/vscode/src/ui/commands/panel.ts` `registerPanelUi` | `npm test` (`commands.test.ts`) | This file; CMD-4, CMD-5 for where a command is offered |
| What a Pin keeps, and what removes it | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.pinFor`, `FrameworkAgents.setPinned`, `FrameworkAgents.stopReference`, `FrameworkAgents.change`; `extension/vscode/src/core/ports.ts` `FrameworkPin` | `npm test` (`host.frameworkAgentPins.test.ts`, `host.frameworkWorkspace.test.ts`) | This file; [storage](interfaces/storage.md); the compatibility review of [engineering](../../framework/islands/engineering.md#compatibility-contracts) for a stored field |
| The crash notification | `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.reportCrash`, `FrameworkAgents.viewOutput` | `npm test` | This file |
| Pin restoration | `extension/vscode/src/host/framework/pinRestore.ts` `restoreFrameworkPins`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.recoverPins`, `FrameworkAgents.restorePins`; `extension/vscode/src/host/framework/workspace.ts` `PinRestoreRound` | `npm test` (`frameworkTerminals.test.ts`, `host.frameworkWorkspace.test.ts`) | This file |
| Carried 0.1.5 Pins | `extension/vscode/src/host/framework/legacyRecovery.ts`; `extension/vscode/src/host/framework/agents.ts` `FrameworkAgents.recoverLegacyPins`; `extension/vscode/src/host/legacyCutover.ts` `legacyPinMigration` | `npm test` (`host.legacyPinRecovery.test.ts`, `host.legacyCutover.test.ts`) | This file; WIN-30 |
| A word a person sees | The code above; `extension/l10n/` | `node scripts/l10n.mjs export`, then `node scripts/l10n.mjs check` | EXT-12; the words this file quotes |

Run the commands from `extension/vscode/`. The editor journeys that cover this page are in `src/test/integration/`
(`framework.it.ts`, `journey.it.ts`, `frameworkMultiWindow.ts`), run by `npm run test:integration` alone when the
work asks for them. A change to a rule's behavior renames the tests that cover it to cite its AGENT-n.

### Pitfalls

- `FrameworkAgents.render` makes a card for every running managed agent of every machine; the panel's filter, not
  the roster, decides which ones show. The roster only feeds Auto's ② and ③.
- The roster drops a member only once its 0.1.5 membership is imported (`FrameworkAgents.loadWorkspace` sets
  `pruning`), and only from a machine's complete list: a remote machine whose snapshot is missing drops nothing.
- `FrameworkAgents.launches`, the start settings a Pin keeps, lives in memory: a Pin made after a reload of the
  window that started the agent keeps none, unless an earlier Pin of the agent had them.
- `FrameworkAgents.start` replaces a Pin made before the start's answer: the agents watch can show the card first.
- `FrameworkWorkspace.forget` removes the roster entry, the Pin and a hidden entry at once; `removePin` removes the
  Pin alone. The Stop Agent path must keep the member, so that the agent stays in Auto when it is resumed.
- Stop Agent removes the Pin only on Facade Framework's answer. Where that answer is a failure while the stop goes on
  ([LIFE-12](../../framework/spec/lifecycle.md)), the person is told the stop failed and the Pin stays, so the agent
  comes back at the next opening.
- `PinRestoreRound` tells a live window by its extension host's process ID and start time. A reload that starts the
  new host before the old one has exited joins the old round and restores nothing.
- `restoreFrameworkPins` calls `resumeSession` only for a Pin with a session: its `no saved session was found` is
  never said.
- `FrameworkAgents.startPinned` reads the hour from the saved request ID,
  `start-<Unix time in milliseconds>-<32 hexadecimal digits>`: a request in another format, as an earlier build
  saved it, is never sent again.
- Carried Pins report through two paths: Facade Framework refusals and an unconfirmed start come as notifications
  after the round, every other error goes to the log (`FrameworkAgents.recoverLegacyPins`), and once a failure is
  reported (`FrameworkWorkspace.reportLegacyPinFailure`) it is never reported again while the Pin waits.
- Until the rename, test titles cite the rules of the earlier documents, not AGENT-n.

### Inconsistencies and open questions

1. **Opening an agent adds nothing (for the owner).** AGENT-2 says what the code does: `FrameworkAgents.open` never
   calls `FrameworkWorkspace.show`. Facade Framework's glossary ("workspace") and the earlier product text say
   that the workspace remembers the agents "opened or started there". Options: keep, and change the glossary; or
   remember opened agents too.
2. **A removed record removes the Pin (for the owner).** AGENT-30: the code forgets a Pin whose agent Facade Framework
   reports `removed` (`FrameworkAgents.change`, `FrameworkAgents.recoverPins`), though nothing in 0.1.6 calls
   `agent.remove`, the removal of [LIFE-21](../../framework/spec/lifecycle.md). The earlier text named only Unpin,
   the person's Stop Agent and a deleted session. Options: keep, for a record removed by another client; or keep the
   Pin.
3. **Custom programs and start settings (for the owner).** AGENT-17: every managed agent can be pinned
   (`agentFacts` sets `pinnable: true`), a custom program too, though Facade Framework never resumes one
   ([LIFE-24](../../framework/spec/lifecycle.md), [START-24](../../framework/spec/startup.md)): its Pin always starts
   the program again as a new agent. AGENT-24: a Pin without a session starts its CLI with the model and effort
   recorded at its start, sent as the start's own choices, so a later change in `facade.json` does not reach it. The
   earlier text gave a custom program no Pin and a restart the entry's settings as they are now. Options: keep; no
   Pin for a custom program; restart with the entry as it is now.
4. **No `Edit in facade.json` on a Pin's failure.** AGENT-28 offers `Unpin` alone. The earlier text offered
   `Edit in facade.json` where the CLI's entry refused the restoration or its program could not start. Options: keep;
   add it where the refusal is `configuration_invalid` on this machine, as AGENT-5 does.
5. **One Pin per session.** The earlier text moved the Pin last when a card whose session was pinned was pinned
   again, and replaced another Pin when a CLI switched to a pinned session. AGENT-20: pinning a pinned agent changes
   nothing, and a Pin follows its own agent's session.
6. **A Pin without a session follows its entry's type.** A Pin made in 0.1.6 keeps its CLI by the entry's key
   alone (AGENT-19), with no type. Where its agent has ended with a session, it comes back by a resume, which Facade
   Framework refuses for an entry now of another type ([SET-16](../../framework/spec/interfaces/settings.md),
   [LIFE-24](../../framework/spec/lifecycle.md)). A Pin without a session comes back by `agent.start` of that key
   (AGENT-24), which runs the entry as `facade.json` has it then
   ([SET-1](../../framework/spec/interfaces/settings.md)): where an added entry, such as `"Codex · work"`, has
   another `type` by then, the Pin comes back as another CLI. Only a Pin carried from 0.1.5 checks the type, while
   it waits (AGENT-32). The earlier text refused that restoration: `This agent ran X; it cannot be restored with it.`
   Options: keep; record the entry's type in the Pin and restart only while `facade.json` still gives the entry that
   type, as AGENT-32 does.
7. **Rules without a test:** AGENT-15, AGENT-16 and AGENT-32. Parts without a test: a refused resume
   (AGENT-7), the failures of AGENT-10 and AGENT-13, the dropped Pin of AGENT-20, the
   notification's words of AGENT-28, the watch's `removed` of AGENT-30 and the retry of AGENT-33.
