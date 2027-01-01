# facade

Use facade (`framework/crates/facade/`) for Shell behavior, Attach and the local end of SSH.
For CLI-specific decisions use the drivers (`framework/crates/drivers/src/`).

## Keep commands separate from agent identity

Treat a Shell command as a terminal request even when an agent types it. Only a hook uses the
inherited agent identity to find a run. Respect the home named by the hook so a stale environment
cannot change a session in another home (START-67). The session file is the only run file it may change.

Keep record changes behind the daemon API. Help can read the local machine name without waking
the services. A hook may need the saved CLI or process identity to find its run. Neither lookup
gives the Shell authority to edit the store. A hook must leave sleeping services asleep (SHELL-22).

## Distinguish a start from a ready daemon

Asking for status without an agent must wake sleeping services (SHELL-18) but must leave a
running daemon on its current build (NET-37). Following a start must never initiate a second
one. An install-only request must fail if the services are running. Replacing a running build
requires a handover.

The daemon can hold the lock before it can serve requests. A caller that starts it in the
background must still check readiness with `hello`. Preserve the identity and deadline of the
start the editor follows, and the home the relay must connect to. See NET-56 for a start that
crosses Windows login sessions.

Treat startup tickets, readiness, home selection, refusals and upgrade blockers on stdout as
a protocol. Older editors, relays and upgrade clients may call a newer Shell. Preserve the
prefixes and payloads they understand. Send progress to stderr even during a long start.

The installed relay asks for a start each time the daemon lock changes hands. A failed start
also changes the lock holder. For ten seconds after a failure, return that failure to the
relay's detached start request or it can loop indefinitely. A new ordinary command can retry
immediately.

## Protect the person’s keystrokes during Attach

A failed write can still have reached the CLI. Never replay keys already handed to the connection.
For keys still queued or typed during a disconnect, follow TERM-8. Wait for the new snapshot
before sending input to the restored view. Keep connection attempts cancellable.

When the shared grid no longer fits, forwarding the CLI's bytes can wrap text in the wrong
place. Follow TERM-24 before drawing again. Coordinate console mode changes so concurrent
exit and disconnect restore the terminal exactly once (TERM-4).

A terminal can encode a wheel movement as Up or Down. Keep cursor-key mode and mouse
ownership in sync and check for a physical keypress. Otherwise scrolling through history can
recall a command at the prompt (TERM-28 to TERM-31).

Keep filtering replies to Attach's own terminal queries after the first draw (TERM-43).
A reply split after one or two bytes can still look like Escape or Alt+] followed by text.
In that case the rest can reach the CLI as input.

## Check the peer before waking a machine

Check the remote `hello` and API versions before opening a daemon connection. An incompatible
peer must never wake sleeping services. Wake them only when a compatible peer permits it.

An SSH link can outlive the command that added the machine. Keep the saved connection
until the daemon has requested any remote cleanup that removal requires (SEC-48).
Only the Shell can ask for Windows elevation to edit the Administrators key file (SEC-47).
