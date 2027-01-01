# VS Code workspace agents

Use AGENT to decide who joins a workspace, which window may restore a Pin and when to
notify the person. See [storage](../interfaces/storage.md) for saved data and
[terminals](terminals.md) for tabs.

## Rules

### The roster

| ID | Rule |
| --- | --- |
| AGENT-1 | THE extension MUST keep one roster for each workspace, shared by every window of it, MUST read and save it under its lock, and WHEN another window saves it, MUST take the saved roster, watching its folder and, IF the watch fails, polling it every second; WHEN the agents watch reports a change that leaves the roster the window follows as it is and drops no agent, THE extension MUST NOT take the lock or read the roster. |
| AGENT-2 | WHEN Facade Framework accepts a start or resume of a window of the workspace, or restores one of its Pins, THE extension MUST add the agent to the roster; WHEN an agent is pinned, it MUST add it; WHEN the person opens an agent, or the watch reports one, its creator on the roster included, it MUST NOT add it. |
| AGENT-3 | WHEN a machine's complete agents list no longer holds an agent of the roster, or the agents watch reports its record removed or expired, THE extension MUST drop it from the roster unless it is pinned; WHILE its machine cannot be reached, THE extension MUST keep it. |

### A start and a resume

| ID | Rule |
| --- | --- |
| AGENT-4 | WHEN Facade Framework accepts a person's New Agent start, THE extension MUST add the agent to the roster, select its card and open its tab in front with the focus; each start MUST carry a new `request_id`. |
| AGENT-5 | IF Facade Framework refuses a person's start, THEN THE extension MUST NOT show a card, add the agent to the roster or open a tab, and MUST show one error notification `Facade Code could not start {0}: {1}.` with the CLI's name and the reason, with `Edit in facade.json` IF the refusal is `configuration_invalid` for a start on this machine. |
| AGENT-6 | WHEN Facade Framework accepts a person's resume from Resume Agent, THE extension MUST add the agent to the roster, select its card and open its tab in front with the focus; a resume of an agent of this machine MUST carry the window's terminal environment and every resume an 80×24 first size. |
| AGENT-7 | IF Facade Framework refuses a person's resume, THEN THE extension MUST NOT show a card, and MUST show one error notification `Facade Code could not resume {0}: {1}.` with the row's name and the reason, with `Edit in facade.json` IF the refusal is `configuration_invalid` for a resume on this machine. |
| AGENT-8 | IF the tab of a start or resume that Facade Framework accepted does not open, THEN THE extension MUST keep the agent's card and roster entry, MUST NOT select the card, and MUST show one error notification, TAB-24's `Facade Code could not open {0}: {1}.`, alone. |

### Names

| ID | Rule |
| --- | --- |
| AGENT-9 | THE extension MUST address every operation by `{machine_id, agent_id}`, never by a name, and WHERE a notification names one agent, MUST name it by its trimmed name, by `{name} · {reference}` where another card has the same name, and by its CLI's name where the name is blank. |
| AGENT-10 | WHEN the person runs Rename Agent, THE extension MUST open the Input Box titled `Rename Agent · {0}` with the agent's reference, or `Rename Agent` where it has none, holding the agent's name, with the placeholder `Enter a new name or leave blank to use a random name` and no prompt; WHEN Enter is pressed with a changed name while the agent's card is there, it MUST send `agent.rename` for that agent with the trimmed text; IF that fails, THEN it MUST say `Facade Code could not rename {0}: {1}.`. |
| AGENT-11 | WHEN the person renames an agent's tab, THE extension MUST NOT rename the agent (TAB-12). |

### Stop Agent and an agent's end

| ID | Rule |
| --- | --- |
| AGENT-12 | WHEN the person runs Stop Agent, THE extension MUST send one `agent.stop` naming that agent alone, without asking first. |
| AGENT-13 | WHEN Facade Framework reports the agent of a Stop Agent stopped, or the stop failed as `ended`, THE extension MUST remove that agent's Pin from this workspace's roster; IF it reports another failure, THEN THE extension MUST keep the Pin and say `Facade Code could not stop {0}: {1}.` with the reason, and IF it reports neither, THEN with `Facade Code could not confirm whether {0} stopped. Check whether the agent is still running before trying again.`. |
| AGENT-14 | WHEN an agent ends, however it ends, THE extension MUST remove its card and close its tab, and MUST keep its roster entry and its Pin, AGENT-13 aside. |
| AGENT-15 | WHEN the agents watch reports that an agent with a card in this window, which Auto shows, has ended `crashed`, THE extension MUST show one error notification `{0} ended unexpectedly: {1}.` with the code, `{0} ended unexpectedly: {1}.` with the signal, or `{0} ended unexpectedly.`, with `Resume` IF the agent has a session, then `View Output`, and MUST write it to the log; THE extension MUST NOT notify another end. |
| AGENT-16 | WHEN the person chooses `Resume`, THE extension MUST resume that agent with `agent.resume`, add it to the roster and open its tab, and IF that fails, THEN say `Facade Code could not resume {0}: {1}.`; WHEN the person chooses `View Output`, it MUST open `agent.screen`'s text of that agent as a read-only document titled `{0} · Output`, and IF that fails, THEN say `Facade Code could not open {0}: {1}.`. |

### Pin and Unpin

| ID | Rule |
| --- | --- |
| AGENT-17 | WHEN the person pins a running managed agent, from Pin Agent, its card’s menu or its tab's pin, THE extension MUST save a Pin of it in the roster; WHEN the person unpins it, from Unpin Agent, the card menu, the tab's unpin or a close of its tab showing its pin mark, THE extension MUST remove its Pin; THE extension MUST offer Pin for every managed agent's card and MUST NOT start, stop or resume anything for a Pin or an Unpin. |
| AGENT-18 | THE extension MUST treat a Pin or an Unpin as done only once the roster has saved it; IF it cannot be saved, THEN THE extension MUST leave the Pin as it was and say `Facade Code could not pin {0}: {1}.` or `Facade Code could not unpin {0}: {1}.`. |
| AGENT-19 | WHEN a Pin is saved, THE extension MUST keep its ID, the agent's machine ID and number, CLI, session where reported, folder, location and name, and, where this window started the agent, the start's arguments, model and effort; WHEN the agents watch reports a pinned agent's name or session changed, THE extension MUST save them in its Pin; THE roster MUST keep its Pins' order. |
| AGENT-20 | THE roster MUST hold at most one Pin for each agent: WHEN a pinned agent is pinned again, THE extension MUST change nothing, and WHEN a restored Pin comes back as an agent another Pin holds, THE extension MUST keep that Pin and drop the restored one. |
| AGENT-21 | THE extension MUST remove a Pin only for an Unpin (AGENT-17), the person's Stop Agent in its workspace (AGENT-13), a missing saved session (AGENT-29) or a removed record (AGENT-30), and MUST keep it for every other end of its agent, a window's reload or close, a tab closed without its pin mark and the record's expiry. |
| AGENT-22 | WHERE a running agent has no session yet, THE extension MUST let it be pinned and save its Pin without a session, and WHEN the agents watch reports its session, MUST save it in the Pin; WHEN the answer of this window's start arrives after the agent was pinned, THE extension MUST save the start's arguments, model and effort in its Pin. |

### Pin restoration

| ID | Rule |
| --- | --- |
| AGENT-23 | WHEN a window has read the roster and the agents watch's first snapshot, THE extension MUST restore the workspace's Pins once for that opening; WHILE a window of the last round still runs, a window that opens MUST take that round's outcome and MUST NOT restore again; THE window MUST then open its running pinned agents' tabs (TAB-36). |
| AGENT-24 | WHEN Pins are restored, THE extension MUST take them in the roster's order and, for each, ask `agent.inspect` for its agent, then MUST take a running agent; repeat the Pin's unconfirmed restart (AGENT-26); resume an ended agent with a session by its reference; resume the Pin's session in the Pin's folder on its machine where the record expired; and ELSE start the Pin's CLI on its machine in its folder with its name and its kept arguments, model and effort; calls on this machine MUST carry the window's terminal environment. |
| AGENT-25 | BEFORE a Pin's resume, THE extension MUST take the running managed agent of the agents watch with the Pin's machine, CLI and session; IF the resume's answer is lost (a connection error, or `unavailable` with the outcome unknown), THEN it MUST wait for the next snapshot and take that agent, ELSE resume once more; IF a resume of an agent fails as `unavailable` and the agent now runs, THEN it MUST take it. |
| AGENT-26 | BEFORE a Pin without a session is started, THE extension MUST save the start's request ID, `start-<Unix time in milliseconds>-<32 hexadecimal digits>`, in the Pin under the roster's lock and start only IF no other request is saved there; IF Facade Framework refuses it as `invalid_argument`, `invalid_settings` or `configuration_invalid`, THEN it MUST clear the request; WHILE a request remains saved in the Pin, each later restoration MUST send the same start again with that `request_id` WHERE the request was sent less than an hour before, and ELSE MUST fail the Pin with `the previous start could not be confirmed within one hour`; IF the request carries no time or a future one, or is no longer the Pin's, THEN it MUST fail the Pin with `the previous start could not be confirmed` instead; a started agent MUST count only IF it is a managed agent on the Pin's machine with its CLI and folder. |
| AGENT-27 | WHEN a Pin's agent comes back, THE extension MUST keep the Pin's ID and place and save in it the agent's reference, folder, name and session, MUST put that agent in the earlier one's place on the roster, and MUST clear the Pin's saved restart request once its reference changes. |
| AGENT-28 | IF a Pin cannot be restored, THEN THE extension MUST keep it without a card, and THE window that performed the round MUST show one error notification `Facade Code could not resume pinned agent {0}: {1}.` with the Pin's name or its CLI's name and the reason, and the button `Unpin`, which removes the Pin, and MUST write it to the log; other windows MUST NOT show it. |
| AGENT-29 | IF a Pin's resume fails as `session_not_found`, THEN THE extension MUST remove the Pin, and the agent's roster entry where Facade Framework has no record of it, and MUST show the information notification `Facade Code unpinned {0} because its saved session is no longer available. Start a new agent.`. |
| AGENT-30 | IF Facade Framework reports a Pin's agent `removed`, by `record_removal` at restoration or a `removed` change in the agents watch, THEN THE extension MUST remove the Pin and the agent's roster entry without a notification. |

### Pins carried from 0.1.5

| ID | Rule |
| --- | --- |
| AGENT-31 | WHEN Pins are restored, THE extension MUST restore each Pin carried from 0.1.5 after the workspace's own Pins, on this machine, only IF its folder is absolute and its environment is the window's; for a Pin with a saved session it MUST take a running agent with the Pin's CLI, folder and session, ELSE resume that session from `agent.resume_list` of its folder; WHERE the Pin has no saved session, or that list does not hold it or Facade Framework answers `session_not_found`, it MUST start the Pin's CLI again in its folder with its name by AGENT-26's procedure, keeping the request ID in the carried Pins; WHEN Facade Framework confirms the agent, it MUST save it as the Pin with the same ID, without a session the new agent does not hold, and WHERE the resume started a new agent, rename it to the Pin's saved name. |
| AGENT-32 | IF a carried Pin's entry is not one of 0.1.5's built-ins `agy`, `claude`, `codex`, `muse`, `opencode` and `pi`, THEN THE extension MUST restore it only WHILE `facade.json` gives that entry exactly the built-in `type` the Pin recorded, and otherwise MUST NOT restore it and MUST log `the saved CLI type {0} could not be verified for {1}`. |
| AGENT-33 | IF a carried Pin fails, THEN THE extension MUST keep it waiting and report the failure once, with AGENT-28's notification IF Facade Framework refused it or the previous start could not be confirmed, ELSE in the log; WHILE the upgrade from 0.1.5 defers it, THE window MUST try it again every 4 seconds and, once it is back, open its tab. |

## Who belongs to the workspace?

Identify the workspace by its file, otherwise its first folder, otherwise VS Code's key
for a window without a folder (DATA-2). Windows for the same workspace in the same
Facade home share the roster under one lock, even across profiles. Window filters and tab
positions belong in VS Code workspace state because each window can choose its own (DATA-7).

| Record | Joins | Leaves |
| --- | --- | --- |
| Member | Accepted start or resume here, including Resume after a crash, Pin restoration or pinning | A complete snapshot for its machine omits it or the watch reports removal or expiry. Protect pinned agents and never prune on a missing machine snapshot (AGENT-3, AGENT-30). |
| Pin, in roster order | Pin Agent, the card menu or the tab's Pin action | AGENT-21, AGENT-29 and AGENT-30 |

Opening a tab or seeing an agent in the watch adds nothing (AGENT-2). Pins show across
filters. Membership alone does not change Auto (PICK-11). Following creators used to pull
a pinned orchestrator's entire tree into Auto across machines. A helper can still appear
by folder without joining the roster (owner decision, 2026-12-02).

Wait for legacy membership import before pruning. If reading another window's save fails,
log the error and keep the previous roster. A working folder watch waits for the next save,
local change or reload. Polling retries at the next tick. Replacing the whole file at once
keeps readers from observing a half-written roster.

## Stop, removal and notification

- The person's confirmed Stop removes the Pin alone. Keep membership for a later resume.
  Other stops and exits keep the Pin so the agent can return next time (owner decision,
  2026-11-30). A failed Stop can still finish later (LIFE-12). In that case the Pin stays.
  Resume Agent makes a mistaken stop reversible without a question on every stop.
- This extension never calls `agent.remove`. Another client can remove the record. An
  explicit `removed` report clears the Pin and membership silently (AGENT-30). Expiry
  and loss of connectivity do not prove deliberate removal.
- A crash can lose work. Offer recovery without restarting automatically. Normal exits,
  stops and requests for attention need no extra notification (EXT-8, VIEW-23).
  Log crash notifications, Pin restoration failures and failed Pin or Unpin actions
  from a tab. Follow EXT-13 for the recovery step.
- For AGENT-15, fill the reason with `exit code {0}` or `stopped by signal {0}`.
  The open failure in AGENT-16 uses the output document title as its target.
  A failed restoration offers Unpin alone, even for a configuration error (AGENT-28).
  The local settings action in AGENT-5 and AGENT-7 belongs to a person's start or resume.

## How to avoid a second start

A reloaded window can overlap its previous host. Check PID and start time together.
Only one window restores Pins and reports failures per opening. An ordinary restoration
failure (AGENT-28) leaves the Pin without a card until the next opening. A retry loop
would repeat the notification. Only the deferred upgrade below retries automatically.

- Look for the live session first (AGENT-25). A lost answer can hide a successful
  start. For a Pin without a session, save the request under lock before sending it.
  Reuse that ID only within the original hour (AGENT-26,
  DAPI-28). A request without a
  trustworthy time cannot be replayed safely.
- The watch can show a card before the start reply. Update a Pin created in that gap.
  After reload, launch settings may be missing unless a previous Pin kept them.
  Restore tabs in roster order (TAB-36). Resume alone does not create a Pin.

## Which Pins from 0.1.5 can be restored?

Restore carried Pins after the workspace's own Pins (WIN-25, WIN-30). They have no
Framework agent ID. Prove the environment (local or the same remote kind), machine,
CLI, folder and session before adopting a run. A renamed entry must still identify
the same built-in type (AGENT-32). Guessing could resume a private session in another CLI.

A carried Pin with no saved session or a lost session starts again in its folder with
its name and a saved request ID. While waiting for proof that the old run ended, retry
only the deferred upgrade every four seconds. Report refusals and unconfirmed starts
after the round. Log other failures and never report the same waiting Pin twice (AGENT-33).

## Limits of the saved identity

- Only a running card can be pinned. Custom programs can be pinned but always start
  anew because they have no resumable session (START-24, LIFE-24).
- A Pin follows its agent across session changes. Pinning again does not reorder it
  or merge it with another Pin for the same session (AGENT-20).
- A regular Pin stores the entry key. A resume can reject a changed type (SET-16).
  A fresh start can instead run another CLI if that key now names a different type.
  The saved model and effort can override later edits to `facade.json` (AGENT-24).
  Review [compatibility](../../../framework/engineering.md#compatibility-contracts)
  before changing a saved field.
