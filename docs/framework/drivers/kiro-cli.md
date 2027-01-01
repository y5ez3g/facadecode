# Kiro

Change Kiro behavior in the driver (`framework/crates/drivers/src/kiro-cli/`).
See the [shared launch policy](README.md#how-facade-framework-starts-a-cli) for trust and unattended starts.

## Keep the person's profile and trust choices

The command is `kiro-cli chat --v3`. Facade Framework's tools and its session hook both live in an agent file, which
only V3 reads. If you have Kiro's automatic agent upgrade on, Kiro may replace your V2 agent configuration with a V3 one
and keep a backup.

Kiro has no one-time sandbox switch that we found. On an unattended start with YOLO on,
accept the trust-all-tools warning once. Never select “don't ask again”. Kiro can still ask
before writes under `.git`, `.vscode` and sensitive `.kiro` folders. Leave those and sign-in to
the person. `KIRO_NO_AUTO_UPDATE` is undocumented. Kiro documents `app.disableAutoupdates`.

A nonempty `KIRO_MODE` or `chat.defaultAgent` counts as a selection. An empty project default
can override a personal default (START-36). Preserve an existing selection and leave symlinks,
unmanaged agent files and files in use from another Facade home alone (START-18).

Only remove a shared agent file the integration created, still unchanged, after its last user
exits (START-39). The file alone grants no run token to a separate Kiro. For tokenless relay
identity, require exactly `bun` then `node` between Kiro and the relay (SEC-25).

## Recognize saved and live sessions

An explicit profile has no Facade session hook. Use the reported resume command (START-16).
For the shared agent we also observed `session_id` in the startup hook, though Kiro documents
it only for another hook. Keep recognizing older agent files and hooks while runs from 0.1.0
and 0.1.1 can resume (START-36, START-60).

Kiro hides the cursor but leaves its position in the input box. Exclude placeholder text from
the card. Hold delivery in shell mode and while a shell command is still running.

## Known limits

- **Restored text.** With YOLO on, `facade resume -d` can mistake a restored conversation for a startup
  question and press Enter (SEC-4). Resume in the foreground to avoid this risk.
- **Another Kiro in the same folder.** If the agent starts another Kiro session with the `facade` agent in the same
  folder, that session can inherit `FACADE_RUN`. The hook can then write the second session's ID to this run's session
  file. Read from the code, not seen in use.
- **Another agent named `facade`.** If you define one in a different file in the same folder, Facade Framework does not
  detect the conflict.
- **A run with an agent of your own** still counts as using the shared file. The file stays until that run ends too.
- **Shared project files.** If two Facade homes start their first Kiro run in the same folder at the same
  time, a shared entry can disappear too soon (START-39). This risk is inferred from the code.
  Check [startup limits](../spec/lifecycle.md#startup-limits) before changing cleanup.

## Rules

| ID | Rule |
| --- | --- |
| START-36 | WHEN Kiro starts with no agent, profile, mode or default agent selected, THE CLI's driver MUST select `--agent facade` and supply the shared `.kiro/agents/facade.json` as in START-39. THE agent MUST give the model the MCP server's instructions and include a `SessionStart` hook. THE CLI's driver MUST set `FACADE_RUN` in Kiro's environment to the path of the run's folder. THE hook MUST first locate the managed agent's sole run folder in the Facade home specified by the hook command. WHERE the hook command names the CLI, THE hook MUST record the session only if `FACADE_RUN` points to that folder. WHERE a hook command from Facade Framework 0.1.0 or 0.1.1 omits the CLI's name, THE hook MUST record the session without checking `FACADE_RUN`. IF the person selected a profile or mode, THEN Kiro MUST start without Facade's tools. |
| START-60 | WHEN Kiro resumes, THE CLI's driver MUST read the saved profile only where the person gave no `--agent`, `--profile` or `--mode`. WHERE the saved name is `facade` or the legacy `facade-<16 lowercase hex digits>`, THE CLI's driver MUST select `--agent facade` if it can supply the shared entry. |
