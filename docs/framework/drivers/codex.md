# Codex

Change Codex behavior in the driver (`framework/crates/drivers/src/codex/`).
For shared launch policy, see SEC-2 to SEC-4 and START-20.

## Make tools available on the first request

| ID | Rule |
| --- | --- |
| START-26 | WHEN Codex starts, THE wiring MUST give the server through `-c mcp_servers.facade.*` with approval mode `approve`, a 10-second startup grace and a trusted `SessionStart` hook in one `-c hooks=`. |

Codex can send the first request while the relay is still starting. Its default one-second wait can
leave every Facade tool out of that request. START-26 extends this wait. Increasing the timeout
for a tool call cannot make a missing tool available.

The run needs its own settings. With `-c` overrides, Codex already bypasses its background
service. Keep `--no-daemon` explicit or Codex warns about the bypass under the prompt on every run.

Keep server overrides local to the run. Codex merges a person's existing `facade` entry field by
field. A saved `url` can survive alongside the command supplied by the run. The Codex source
suggests it will reject this combination. We have not observed it. Leave the person's settings
intact. START-18 covers a missing relay.

Approving Facade tools does not identify the caller. A person's own server can start a relay
without the run token. Accept that relay for this run only if Codex started it directly and
each call names the run's canonical session UUID (SEC-25). A nested session can share the server.

## Preserve the person’s hooks and sessions

Codex ties trust to the hook definition, its group position and the source of the settings.
Merge the person's hook overrides first and append Facade's group last. Trust only that group.
Inserting it first moves the other groups and can invalidate their approvals. Hooks in `hooks.json`
still need their own one-time review.

Codex identifies command-line settings by a synthetic name. It uses `/<session-flags>/config.toml`
on Unix and `C:\<session-flags>\config.toml` on Windows, even for a project on another drive.
Deriving this name from the project path makes Codex look up a different trust entry.
Codex does not document its hook trust format, so a change to that format could prevent
Facade Framework from recording the session ID.

The Codex thread index can omit sessions that have rollout files. Use rollouts to fill gaps
in the Resume list, but give the index priority for a known ID. Otherwise an archived session
can reappear just because its rollout file still exists.

## Leave interactive choices to the person

Choosing `Use existing model` changes the person's future Codex launches. Codex saves the choice.
Only confirm on an unattended start or resume with YOLO on, at most once before the input box
appears (SEC-4). A restored conversation can resemble the question. Leave sign-in and update
prompts to the person.

The model change notice and both resume questions (archive and folder choice) lack complete
live evidence. If they appear during an approved run, record the choices, hint, selection and
waiting state. Keep the current model and check for stray keys. Do not change settings or
sessions or launch again to provoke a prompt (FW-317, FW-469).

The bottom line can show `shell mode` or confirmation keys while the rest of the screen
still resembles a message prompt. Hold delivery in either case (MSG-59).

## Recognize the end of a turn

Codex can report `working` after a turn ends because a background command is still running.
Override `working` with idle only when the finished turn appears above the background command
count. The count alone cannot tell whether the turn has ended.

## Keep Enter separate from the last character

On Windows, allow for the time Codex needs to read console input. Count UTF-16 code units.
An emoji can take two units. For direct typing followed by Enter, add the transfer allowance to the settling
delay. For automatic delivery, wait for both the transfer estimate and the settled input box
(MSG-34). A quiet screen alone cannot prove the console has drained.

Even with this wait, a busy Codex may read the last character and Enter together and insert
a line break instead of submitting. We inferred this from the source and have not observed it.
Use MSG-35 to confirm an automatic delivery. Sending Enter alone proves nothing.
