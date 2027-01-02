# Antigravity

Change Antigravity behavior in the driver (`framework/crates/drivers/src/agy/`).
See the [shared launch policy](README.md#how-facade-framework-starts-a-cli) for trust and unattended starts.

## Make tools available on the first turn

Antigravity loads servers only from plugins or global settings. Use a private plugin to leave the
workspace and global settings alone. The model sees plugin rules but receives no server instructions.
Allow only the run's `facaderun_facade` tools in addition to the person's rules.

Without `FACADE_RUN_TOKEN` the launcher starts a guest relay. A person's own plugin can load
`facade_facade` alongside the run's tools without warning (START-18). For a tokenless relay to act
as this agent, Antigravity must start it directly and each call must name this conversation (SEC-25).

Antigravity connects when a turn begins or the `/mcp` panel opens. A turn that starts too early
runs without tools to its end. Open the panel before the first message, even on resume (START-47).

A completion list can echo the command elsewhere. Require fresh evidence on the cursor row.
After a timeout, release the keyboard but keep messages waiting while the command or panel is visible.

**What does not work instead.** Tried with Antigravity 1.6.5 on 2026-12-29, each time without `/mcp`:

- Waiting before the first message. After 20 seconds, no server had connected (one session).
- A text in the run's plugin that tells the model where the tools are. In the first turn, the model still did not call
  them and left the answer to a subagent (two sessions).
- A `PreInvocation` hook in the run's plugin that holds the first model call. The tools connected after 2.2 seconds and
  the hook returned after 2.7 seconds, but the model did not use them in the whole turn (one new conversation). A
  `SessionStart` hook was not tried.

Antigravity's documentation, change log and `--help` name no setting that makes the first turn wait.

## Track the main conversation

On resume, use the ID already saved at launch (START-16). The plugin reports new conversations
only. For older runs, save the ID before forwarding a title request to the person's command,
which can take too long. Keep answering `instructions` as well (START-27).

## Distinguish a sign-in check from work

Hold messages in Bash mode. A sign-in spinner can coincide with a working report. Keep the card
at startup until the next Working report after the spinner clears (START-45). A sign-in question
takes effect immediately, even if only Enter remains (MSG-30).

## Known limits

- **Changing conversations.** Switching to an older conversation inside Antigravity leaves the
  previous ID on record until you start a new one. If Antigravity picks the session itself
  (for example, with `-c`), Facade Framework may never learn its ID.
- **Settings that cannot be merged.** Without run settings (START-28), Antigravity gets neither the
  YOLO settings nor the rule allowing Facade tools. The session hook belongs to the plugin.
- **Antigravity's sign-in check.** Antigravity shows `Signing in...` while it checks the saved sign-in. Facade Framework
  treats that screen as part of the start (START-45). If Antigravity shows the same line again after the person chooses
  a sign-in method, the agent shows Starting instead of Waiting for you. If Antigravity asks you to sign in later,
  the card may show the request only when Antigravity draws the sign-in screen. We identified this possibility
  by reading the code and have not seen it in use.
- **Work during the check.** If Antigravity begins a task while the sign-in spinner is still on the last
  nonblank line, the card can miss the start of that task. A resumed conversation or a start with an initial
  prompt could be affected. We have not seen this in a recording. If the work report arrives before the
  spinner appears, the card can still show `Working` during the check.

## Rules

| ID | Rule |
| --- | --- |
| START-27 | WHEN Antigravity starts, THE daemon MUST place the run's plugin under `<run>/agy-plugin` and pass that folder to Antigravity with `--add-dir`, MUST write nothing to the workspace, MUST name the plugin `facaderun` and MUST pass the credential in `FACADE_RUN_TOKEN`. THE plugin MUST report sessions through `SessionStart`. THE driver MUST accept a report only when `conversationId` is a valid UUID equal to `rootConversationId`. THE Shell MUST keep handling title commands installed by earlier versions. WHEN an instructions hook from an earlier version specifies an `instructions.md` file, THE Shell MUST read the file only if it is in the managed agent's sole run folder in the Facade home selected for that hook. |
| START-28 | WHEN Antigravity starts, THE wiring MUST merge the person's settings and permission rules with Facade's into `<run>/settings.json` and MUST leave the person's title settings unchanged. IF the person's settings cannot be read, THEN it MUST add no run settings. |
| START-47 | WHEN Antigravity starts or resumes with Facade Framework's tools, THE driver MUST have `/mcp` typed only where the cursor's row up to the cursor, followed by the command, matches `own.panel.typed`, MUST require a new echo of it on the cursor's row for 200 ms before Enter, even if the row moves, and MUST have the panel closed with Escape once one complete frame shows the panel open and the run's server ready (START-73). WHILE the command or the panel remains on the screen, THE driver MUST keep messages waiting. |
