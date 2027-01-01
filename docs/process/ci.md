# Facade Framework and Facade Extension CI

Use the workflows (`.github/workflows/`) to identify the jobs a change should trigger.
Use the CI checks (`ci/`) to interpret their results and [P0 acceptance](#p0-acceptance)
to find the required journeys. The shadow review cannot authorize a merge.

## When a green check can mislead you

For a same-repository PR, read the **Diagnostic result** and **Blockers** in the CI Gate
shadow review summary. The job can finish successfully after writing a failure or pending
decision. A fork cannot use this review. Its absence says nothing about the fork's tests.

An empty runtime plan can still require the catalog check. Review both sides of renames and
changes to shared inputs. Framework changes can also affect VS Code because it runs Framework.
The acceptance pilots cover Framework and VS Code. Check the JetBrains workflow separately,
including for changes to shared editor inputs.

A catalog row records an obligation. A binding says how to exercise it. Only a matching
receipt shows that the assertion ran and passed. A successful Linux pilot covers its selected
cases only. Keep unbound, skipped and unreported cases visible.

The manual Windows x64 check can stay green when the optional performance tools fail to
build. Before booking a measurement, check that both the stress program and its stand-in
were produced by that run and match the recorded digests.

## Check which revision passed

Match the repository, PR, head, current base, test merge and tree before and after collecting
evidence. The shadow decision needs a head containing that base. Use a clean checkout of
the test merge or the reviewed head with the identical tree. If the base, merge or selected
attempt changes during collection, collect again.

Use the reviewed policy from `main` for hosted inspection. Treat PR files, reports and
archives as data. Never run candidate instructions with reviewer credentials. Match the
registered workflow, triggering event, jobs, runner and attempt independently. A name alone
cannot identify the producer. A required workflow whose filter missed the diff is a gap.

Keep the original archives with the observations. The summary distinguishes replayed pilot
cases from native job and source metadata. To substantiate a full native result, use expanded
review of the matching first-attempt workflows and verify the actual archives, installed
programs and editor results. Missing, duplicate or unexpected receipts leave the result unproven.

Preserve the first failure, its inputs and the failing step. Separate product assertions
from setup, runner and cleanup failures. Rerun a failing test alone (ENG-22). A green rerun
helps diagnose the cause. The shadow and main reviews require a successful first
attempt. A later pass needs separate review of the recovery evidence.

The [GitHub rules for `main`](https://github.com/y5ez3g/facadecode/rules/25134905)
require a pull request but no passing check. GitHub can still merge a failing PR.

Check the landed `main` revision separately. The main observer can report a hold but cannot
stop merges. Escalate a failed required check and keep promotion on hold until the landed
repair or revert passes, including the failing case. A broken verifier does not waive review.

When measuring CI, count eligible candidates independently of runs. A missing, cancelled
or timed-out latest result is a failure. Exclude a cancelled candidate only when a newer
eligible one supersedes it. Separate queue time from execution. Workflow creation does not
establish when a PR became eligible. Report sample size and uncertainty.

## Change coverage without losing a case

Derive the required surface from public contracts and executable registrations independently
of the tests. Compare additions, removals and narrower support against the base. Removing
a test must never remove its obligation. A changed assertion, stage or binding needs explicit
review. For a retirement, show the approved support change and what happens to old callers.

Preserve existing bindings. The catalog comparison requires bindings for new cases and
rejects growth in the pending count. It excludes a narrow set of editor configuration
cases for other built-in CLIs because the fixture uses Claude Code. Keep these cases
visible as pending. This exception grants no coverage for those CLIs.

Verify each case at its real boundary. For a read, check identity and value. For a write,
observe the effect independently. For an event, check delivery to the intended subscriber.
For refusal, check the reason and that state stayed intact. A shared fixture earns each
result only after that case's own assertion.

Exercise allowed and refused calls for each authority and route. Keep local-to-remote,
remote-to-local and remote-to-remote evidence separate. Test platform-specific behavior
on the affected targets. Use the minimum supported editor as well as a current one for
API changes (DEV-3), and the previous installed pair for legacy cutover (WIN-22).

Use fresh test homes, profiles, ports and repositories. Share state only inside a case that
tests sharing. Wait for an observable transition with a deadline. Preserve a sanitized trace
and reproduction inputs on failure. Check cleanup even then. A leaked process or reused
profile can make the next case pass for the wrong reason.

### P0 acceptance

Keep the journey IDs and case suffixes here. The catalog check combines them to detect a
missing case even when the rest of its journey passes. Keep the evidence below independent
of test names. The catalog assigns a stage to each case within a journey.

| Journey | Required behavior and failure evidence | Case ID suffixes |
| --- | --- | --- |
| `framework/p0/start-stop` Start, resolve and stop | The selected CLI, folder and stable agent identity match the request. A failed start leaves no live process or published record. A retry with the original request ID creates one run. Stop selects the exact targets and records per-target results. Running and resumable lists show the current native session label, and resume keeps the full session ID. A managed run receives Facade Framework's tools beside the person's configuration. An unsupported model and effort request is refused before start. | `start-and-resolve`, `failed-start`, `retry`, `targeted-stop`, `native-session-name`, `managed-tools`, `unsupported-choices` |
| `framework/p0/attach` Shell Attach and exit | Attach streams the selected process. Detach restores native terminal state and keeps the process alive. A foreground exit returns the child status. Reconnect uses the same run. Returning from an alternate screen restores the same host page and scrollback. | `stream`, `detach-reconnect`, `foreground-exit`, `alternate-screen` |
| `framework/p0/input-draft` Input and draft protection | Type the expected Unicode and keys. A mixed sequence stays ordered ahead of subsequent input. Rejected input has zero unintended effect. A person's new input cancels a pending probe and draft-safe send leaves the draft intact. | `type`, `invalid-batch`, `draft-protection`, `ordered-sequence` |
| `framework/p0/message-receipt` Message and receipt | Delivery reaches one target with the expected sender and receipt. A deliberately lost response followed by retry with the original ID settles once. Disconnect during raw input reports the supported partial or unknown result. Check immediate inbox acceptance, explicit delivery waits, zero-budget MCP and a linked Shell reply across machines. | `delivery`, `lost-reply`, `raw-disconnect`, `acceptance-and-delivery`, `mcp-zero-wait`, `shell-linked-reply` |
| `framework/p0/guest-reply` Guest reply | A Guest sends and receives through the real MCP connection. Verify the reply points to the original request, arrives once, and cannot be fetched by a different caller. A Guest can retry a timed-out inbox read with the same original message ID. | `correlated-reply`, `wrong-caller` |
| `framework/p0/authority` Authority and peer identity | Verify authorized and refused callers, a mismatched machine identity, and same names on different machines. Refusal preserves the relevant files, agents, routes and inboxes. Claude trust remains with the person for Shell and IDE starts. An agent start confirms only a recognized choice permitted by the destination. | `authorized`, `permission-denied`, `wrong-peer`, `person-claude-trust`, `agent-claude-trust` |
| `framework/p0/remote-execution` Discovery and remote execution | Discover and choose the expected machine. Create a worktree from the remote HEAD, run the CLI in it and reach the same process from Shell and the Facade Extension. Verify route loss and recovery and that the local repository remained intact. Resolve an eligible bare agent name through a saved route. Deliberately lose a cross-machine reply after delivery, then retry with the original ID. Check the same settlement and exactly one delivery. Exercise a real SSH transport on SSH-sensitive changes. | `remote-worktree`, `route-recovery`, `saved-agent-lookup`, `retry-lost-reply`, `real-ssh` |
| `framework/p0/watch` Watch lifecycle | Watch the initial state and a subsequent correlated update. Unwatch releases resources and ends delivery for that watch. Reconnect gives a fresh snapshot and discards stale events. | `snapshot-update`, `unwatch`, `reconnect` |
| `framework/p0/service-recovery` Daemon and Keeper recovery | Replace or restart either service as applicable. Verify original CLI identity, Attach, terminal output and an exactly-once pending effect. Verify resource and process cleanup after the test. | `daemon-restart`, `keeper-recovery`, `pending-effect` |
| `framework/p0/prior-build` Real prior-build compatibility | Negotiate against pinned supported builds. Compatible hot replacement keeps the live process. Disjoint versions refuse before changing state or programs. | `hot-replacement`, `incompatible-version` |
| `extension/p0/activation-shell` Editor activation and Shell handoff | In isolated official VS Code with Facade Framework active, locate the same agent from Shell and the editor. Operate on its original process and worktree. Check that the panel and commands report incompatible startup and an executable that fails to launch. | `framework-handoff`, `activation-failure`, `startup-failure` |
| `extension/p0/pin-reload` Pin, reload and multiple windows | Verify a Pin restores the exact session once. Close one member window and observe the other keeps the same run. A missing session gives the prescribed outcome and an Unpin prevents resurrection. | `resume-framework`, `pinned-reload`, `close-one-window`, `missing-session-unpin` |
| `extension/p0/message-delivery` Draft protection in the editor running Facade Framework | Run a real CLI stand-in through Facade Framework. An explicit delivery wait blocked by a draft never writes to it or delivers after the draft is cleared. | `draft-protection-framework` |
| `extension/p0/remote-host` Facade Extension host reconnect | Test an actual Remote SSH editor host and controlled peer. Disconnect and reconnect. Verify identity, window ownership and pending message settlement. | `ssh-connect`, `ssh-reconnect` |
| `extension/p0/window-replacement` Window replacement and implementation behavior | Verify Window Component activation, exact agent identity and isolation between Facade Framework windows. | `window-activation-framework` |
| `framework/p0/install-upgrade` Facade Framework install and upgrade | Install the candidate archive, start and query a fake CLI, and upgrade a pinned prior installation. An invalid digest or incompatible target preserves the working installation. | `install`, `upgrade`, `bad-archive` |
| `extension/p0/vsix-upgrade` Installed VSIX and upgrade | Install both candidate VSIX components in clean profiles and exercise activation and a real command. Upgrade the pinned prior package. Check the original Pin after confirmed exit and after an explicit live cutover. A stop with unconfirmed exit leaves the candidate pending. | `cutover-live`, `cutover-uncertain`, `install-pair`, `upgrade-pair` |
| `extension/p0/release` Release promotion | The trusted candidate record accounts for every expected signed package. Corrupt, missing, wrong-version or stale-source artifacts block promotion. Verify bytes and the stable pointer after promotion. | `signed-artifacts`, `invalid-artifact`, `stable-pointer` |

## When the installed programs matter

Match every program to its own source revision, target, run, attempt and independent digest.
For an upgrade, keep both builds' evidence. A source test cannot prove that the shipped
installer picked the right files. Use the build instructions at the top of the corresponding
checks in `ci/`.

For a controlled takeover rehearsal, start both builds from the same revision. Raise only
the workspace version and matching lock entries in the higher build. To test refusal,
also apply the Keeper API patch to that build before compiling. Its digest alone cannot
make a pair incompatible. Keep the daemon API compatible so the request reaches the check.

For daemon takeover, keep the keeper, CLI and session, restore the watch and verify the
original receipt and exactly one new delivery. For keeper recovery, keep the daemon and
CLI running. The original Attach watch must still receive output and report the CLI's exit.

Upgrade the previous installation in place with a live session. Check that the keeper, CLI
and session survive. After a refusal, use the original agent again and check that the
installed programs and stored state are intact.

For a remote editor change, identify both endpoints and connect the editor to a workspace
on another host over real SSH. Verify reconnection and cleanup of only this run's resources.
An unavailable host leaves a gap in the evidence.

Compare performance only with the same workload and runner class. If either changes,
measure a verified revision on the new setup and obtain the owner's approval for the
replacement baseline before comparing the candidate.

## What permits publication

For owner-approved source verification, follow DEV-14. Default signed packages can contain
a released Framework. Confirm the requested source and actual checkout before signing and
again when recording evidence. Verification gives no permission to publish, change signing
trust or create a tag.

Verify the installed signed packages against the final archive and VSIX bytes, including the
bundled Framework programs. On Windows, distinguish the vendored ConPTY components from
the newly built programs and check their signatures. On macOS, require signing and
notarization evidence. A release-script fixture cannot prove a production signature.

Keep approval of the exact signing inputs separate from approval to promote the tested
packages. For Framework, follow REL-18 and REL-23. Verify the mirror and read back the
marker and installers before changing GitHub's Latest release (DEV-33). A moved tag or
changed package requires fresh verification and approval.

If publication stops partway, verify existing uploads before resuming. Stop on a mismatch.
Restore an earlier pointer only if that release can still open the stored data safely.
For irreversible migrations or immutable store versions, publish a verified fix instead.
