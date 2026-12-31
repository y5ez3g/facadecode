//! The `messages` table: every message of the last 30 days and what became of it. Its columns are
//! named after the protocol's `Message`, and values are kept by their protocol names. `paste`
//! records the first message number in a started paste. Recovery leaves the text in place
//! and ignores the old `paste_draft` column (MSG-41). New writes leave it NULL.
//! `result_owed` is only read: 0.1.0 and 0.1.1 set it on a start's prompt whose failure its sender
//! is to be told, as `notify_failure` says now. New writes leave it NULL, and with it `call_id`,
//! `result`, `result_owed_machine_id`, `from_window`, `human_windows` and `request_window_id`, which
//! those versions name in their queries.
//!
//! `request_id` keeps the sender's own ID of the send, where it gave one. The same sender's same ID
//! within the hour finds the message again through `messages_request`, in the transaction that
//! would keep a new one, so that two calls with one ID keep one message. A withdrawal with a
//! request ID keeps only its receipt. Confirmed command replies are also kept as receipts,
//! hidden from inbox and history reads. `notify_failure` keeps the decision to tell an Inbox
//! send's or a start prompt's verified sender of its failure, for a daemon that takes over while the
//! delivery is pending.
//!
//! A message takes its number in the transaction that writes it, so no message lacks one and no
//! number goes to two. Deleting messages never lowers the counter. A value this build does not
//! know reads as the protocol's `unknown` or `unrecognized`, never as `pending`; a row that cannot
//! be read at all is logged, skipped and left as it is.

use std::sync::Arc;

use facade_base::model::agent::AgentRef;
use facade_base::model::message::{Delivery, Message, MessageRef, message_number};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::records::store::Store;
use crate::records::{log, time_limits};

/// A timeout after writing the full text records a paste that 0.0.5 confirmed cleared.
const UNSUBMITTED_NOTICE: &str = "\"from\" = 'facade' AND status = 'failure' \
    AND (enter_written = 0 OR (reason = 'timeout' AND text_written = 'full'))";
/// The columns a message is read from and written to, in order.
const COLUMNS: &str = "number, \"from\", from_name, \"to\", text, reply_to, at, status, reason, \
                       text_written, enter_written, deadline, delivered_via, delivered_at, paste, \
                       result_owed, from_machine_id, reply_to_machine_id, withdrawn, \
                       command_line_reply, notify_failure, seen";

/// Creates the `messages` table and its indexes, along with the `send_routes` table. Keeps the
/// unused `messages_undelivered` index to preserve the storage format.
pub(super) fn add_table(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(
        "CREATE TABLE messages (
			number INTEGER PRIMARY KEY,
			\"from\" TEXT NOT NULL,
			from_name TEXT,
			\"to\" TEXT NOT NULL,
			text TEXT NOT NULL,
			reply_to INTEGER,
			at TEXT NOT NULL,
			status TEXT NOT NULL,
			reason TEXT,
			text_written TEXT NOT NULL,
			enter_written INTEGER,
			deadline TEXT,
			delivered_via TEXT,
			delivered_at TEXT,
			paste INTEGER,
			from_window TEXT,
			call_id TEXT,
			result_owed INTEGER,
			result_owed_machine_id TEXT,
			result TEXT,
			request_id TEXT,
			request_window_id TEXT,
			human_windows TEXT,
			from_machine_id TEXT,
			reply_to_machine_id TEXT,
			private_receipt INTEGER NOT NULL DEFAULT 0,
			withdrawn INTEGER NOT NULL DEFAULT 0,
			command_line_reply INTEGER NOT NULL DEFAULT 0,
			notify_failure INTEGER NOT NULL DEFAULT 0,
			paste_header INTEGER,
			paste_draft BLOB
		);
		CREATE INDEX messages_inbox ON messages (\"to\", number);
		CREATE INDEX messages_undelivered ON messages (\"to\", number) WHERE status != 'success';
		CREATE INDEX messages_request ON messages
		    (\"from\", from_machine_id, \"to\", request_id, at) WHERE request_id IS NOT NULL;
		CREATE TABLE send_routes (
			sender TEXT NOT NULL,
			request_id TEXT NOT NULL,
			target TEXT NOT NULL,
			machine_id TEXT NOT NULL,
			agent_id TEXT NOT NULL,
			reply_message_id TEXT,
			reply_machine_id TEXT,
			at TEXT NOT NULL,
			PRIMARY KEY (sender, request_id, target)
		);",
    )
}

/// MSG-54, STORE-5: what Facade Framework saw of the recipient's input, so that a replayed
/// request gets the same delivery as the first.
pub(super) fn migrate_delivery_seen(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch("ALTER TABLE messages ADD COLUMN seen TEXT;")
}

/// MSG-11. Keep the 0.0.2 heading version for daemons that still reconstruct pastes.
const SENDER_LABELS: i64 = 2;

/// The first recipient and checked reply of a send, retained by its originating machine.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SendRoute {
    pub(crate) recipient: AgentRef,
    pub(crate) reply: Option<MessageRef>,
}

/// A locally resolved route that becomes durable with its first message.
pub(crate) struct SendRouteBinding {
    pub(crate) target: String,
    pub(crate) route: SendRoute,
}

fn keep_send_route(
    connection: &Connection,
    sender: &str,
    request_id: &str,
    target: &str,
    route: &SendRoute,
) -> rusqlite::Result<(SendRoute, bool)> {
    let inserted = connection.execute(
        "INSERT INTO send_routes
        (sender,request_id,target,machine_id,agent_id,reply_message_id,reply_machine_id,at)
        VALUES (?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(sender,request_id,target) DO UPDATE SET
        at=excluded.at, machine_id=excluded.machine_id, agent_id=excluded.agent_id,
        reply_message_id=excluded.reply_message_id, reply_machine_id=excluded.reply_machine_id
        WHERE at < ?9",
        params![
            sender,
            request_id,
            target,
            route.recipient.machine_id,
            route.recipient.agent_id,
            route.reply.as_ref().map(|reply| &reply.message_id),
            route.reply.as_ref().map(|reply| &reply.machine_id),
            facade_base::time::iso_now(),
            time_limits::send_route_cutoff()
        ],
    )?;
    if inserted != 0 {
        return Ok((route.clone(), false));
    }
    let retained = connection.query_row(
        "SELECT machine_id, agent_id, reply_message_id, reply_machine_id FROM send_routes
        WHERE sender = ?1 AND request_id = ?2 AND target = ?3",
        params![sender, request_id, target],
        read_send_route,
    )?;
    Ok((retained, true))
}

fn read_send_route(row: &Row<'_>) -> rusqlite::Result<SendRoute> {
    let reply_id: Option<String> = row.get(2)?;
    let reply_machine: Option<String> = row.get(3)?;
    Ok(SendRoute {
        recipient: AgentRef {
            machine_id: row.get(0)?,
            agent_id: row.get(1)?,
        },
        reply: reply_id
            .zip(reply_machine)
            .map(|(message_id, machine_id)| MessageRef {
                message_id,
                machine_id,
            }),
    })
}

/// The sender's request ID and the earliest timestamp that can match it. The table sets the
/// one-hour cutoff before waiting for the connection, so the wait cannot shift the cutoff.
#[derive(Clone, Copy, Debug)]
struct RequestId<'a> {
    id: &'a str,
    since: &'a str,
}

/// The origin of a command-line send that requested a reply.
pub(crate) struct CommandRequest {
    pub(crate) origin_machine: String,
    pub(crate) request_id: String,
}

/// What keeping a message with a request ID found: the message kept now, or the one its sender
/// kept with that ID before.
#[derive(Debug)]
pub(crate) enum Kept {
    New(Message),
    Earlier(KeptMessage),
}

#[cfg(test)]
impl Kept {
    /// The message kept now, or found.
    pub(super) fn into_message(self) -> Message {
        match self {
            Kept::New(message) => message,
            Kept::Earlier(kept) => kept.message,
        }
    }
}

/// A kept message, with the paste it went in once its paste began, and whether its sender is to be
/// told if it fails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KeptMessage {
    pub(crate) message: Message,
    pub(crate) paste: Option<u64>,
    pub(crate) notify_failure: bool,
    pub(crate) withdrawn: bool,
}

/// A message deleted from the store: its number and recipient.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Gone {
    number: u64,
    pub(crate) to: String,
}

/// What a settlement wrote.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Settlement {
    pub(crate) settled: Vec<u64>,
}

/// A read of eligible pending mail, or of history as well when paging or reading the tail.
pub(crate) struct InboxPage<'a> {
    pub(crate) machine_id: &'a str,
    pub(crate) after: Option<u64>,
    pub(crate) last: Option<usize>,
    pub(crate) limit: usize,
    pub(crate) reply_to: Option<(&'a str, u64)>,
    pub(crate) now: &'a str,
}

/// The number of message `message`, which the table numbered.
pub(crate) fn number_of(message: &Message) -> u64 {
    message_number(&message.message_id).expect("a numbered message")
}

/// A value's protocol name, as `serde` writes it.
fn name<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(name)) => name,
        _ => unreachable!("a protocol value is written as a name"),
    }
}

/// A value read from its protocol name. A name this build does not know reads as the type's own
/// fallback.
fn named<T: DeserializeOwned>(name: String) -> rusqlite::Result<T> {
    serde_json::from_value(serde_json::Value::String(name)).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, err.into())
    })
}

fn read_message(row: &Row) -> rusqlite::Result<KeptMessage> {
    let number: i64 = row.get("number")?;
    let reply_to: Option<i64> = row.get("reply_to")?;
    let reason: Option<String> = row.get("reason")?;
    let seen: Option<String> = row.get("seen")?;
    let via: Option<String> = row.get("delivered_via")?;
    let paste: Option<i64> = row.get("paste")?;
    let result_owed: Option<i64> = row.get("result_owed")?;
    let delivery = Delivery {
        status: named(row.get("status")?)?,
        reason: reason.map(named).transpose()?,
        seen: seen.map(named).transpose()?,
        text_written: named(row.get("text_written")?)?,
        enter_written: row.get("enter_written")?,
        deadline: row.get("deadline")?,
        delivered_via: via.map(named).transpose()?,
        delivered_at: row.get("delivered_at")?,
    };
    Ok(KeptMessage {
        message: Message {
            message_id: format!("m{number}"),
            message_ref: None,
            from: row.get("from")?,
            from_name: row.get("from_name")?,
            from_machine_id: row.get("from_machine_id")?,
            to: row.get("to")?,
            text: row.get("text")?,
            reply_to: reply_to.map(|reply| format!("m{reply}")),
            reply_to_machine_id: row.get("reply_to_machine_id")?,
            command_line_reply: row.get("command_line_reply")?,
            at: row.get("at")?,
            delivery,
        },
        paste: paste.map(|paste| paste as u64),
        withdrawn: row.get("withdrawn")?,
        notify_failure: row.get("notify_failure")? || result_owed.is_some(),
    })
}

/// Takes the next message number, in `connection`'s transaction.
fn take_number(connection: &Connection) -> rusqlite::Result<i64> {
    connection.query_row(
        "UPDATE message_numbers SET next = next + 1 RETURNING next - 1",
        [],
        |row| row.get(0),
    )
}

/// Writes `message` as message `number`, with its send's request ID where it had one.
fn write(
    connection: &Connection,
    number: i64,
    message: &Message,
    request: Option<RequestId<'_>>,
    notify_failure: bool,
) -> rusqlite::Result<()> {
    let delivery = &message.delivery;
    let reply_to = message
        .reply_to
        .as_deref()
        .and_then(|reply| reply.strip_prefix('m')?.parse::<i64>().ok());
    connection.execute(
        &format!(
            "INSERT INTO messages ({COLUMNS}, request_id) VALUES
             (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, NULL, NULL,
              NULLIF(?15, (SELECT machine_id FROM machine)), ?16, 0, ?17, ?18, ?19, ?20)"
        ),
        params![
            number,
            message.from,
            message.from_name,
            message.to,
            message.text,
            reply_to,
            message.at,
            name(&delivery.status),
            delivery.reason.as_ref().map(name),
            name(&delivery.text_written),
            delivery.enter_written,
            delivery.deadline,
            delivery.delivered_via.as_ref().map(name),
            delivery.delivered_at,
            message.from_machine_id,
            message.reply_to_machine_id,
            message.command_line_reply,
            notify_failure,
            delivery.seen.as_ref().map(name),
            request.map(|request| request.id),
        ],
    )?;
    Ok(())
}

/// The message this caller kept for `to` with the same request ID within its hour.
fn find_request(
    connection: &Connection,
    from_machine_id: Option<&str>,
    from: &str,
    to: &str,
    request: RequestId,
) -> rusqlite::Result<Option<KeptMessage>> {
    let mut statement = connection.prepare(&format!(
        "SELECT {COLUMNS} FROM messages WHERE \"from\" = ?1
         AND from_machine_id IS NULLIF(?2, (SELECT machine_id FROM machine)) AND \"to\" = ?3
         AND request_id = ?4 AND at >= ?5 ORDER BY number LIMIT 1"
    ))?;
    let mut rows = statement.query(params![
        from,
        from_machine_id,
        to,
        request.id,
        request.since
    ])?;
    rows.next()?.map(read_message).transpose()
}

/// Writes `message` under the next number, in `connection`'s transaction. Returns it with its ID.
pub(super) fn insert(
    connection: &Connection,
    message: &Message,
    notify_failure: bool,
) -> rusqlite::Result<Message> {
    let number = take_number(connection)?;
    write(connection, number, message, None, notify_failure)?;
    Ok(Message {
        message_id: format!("m{number}"),
        ..message.clone()
    })
}

/// Deletes `owner`'s inbox, in `connection`'s transaction. The messages it sent stay. Returns what
/// it deleted.
pub(super) fn delete_inbox(
    connection: &Connection,
    owner: &str,
    since: &str,
) -> rusqlite::Result<Vec<Gone>> {
    let mut archived = {
        let mut statement = connection.prepare(
            "UPDATE messages SET private_receipt = 1, text = '', from_name = NULL,
             reply_to = NULL, reply_to_machine_id = NULL
             WHERE \"to\" = ?1 AND withdrawn = 0 AND private_receipt = 0
             AND status <> 'pending' AND request_id IS NOT NULL AND at >= ?2
             RETURNING number",
        )?;
        statement
            .query_map(params![owner, since], |row| {
                Ok(Gone {
                    number: row.get::<_, i64>(0)? as u64,
                    to: owner.to_owned(),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    archived.extend(delete_returning(
        connection,
        "\"to\" = ?1 AND withdrawn = 0 AND private_receipt = 0",
        owner,
    )?);
    Ok(archived)
}

/// Deletes the messages `filter` selects with `value`, returning each.
fn delete_returning(
    connection: &Connection,
    filter: &str,
    value: &str,
) -> rusqlite::Result<Vec<Gone>> {
    let mut statement = connection.prepare(&format!(
        "DELETE FROM messages WHERE {filter} RETURNING number, \"to\", (withdrawn OR private_receipt)"
    ))?;
    let mut rows = statement.query([value])?;
    let mut gone = Vec::new();
    while let Some(row) = rows.next()? {
        if !row.get::<_, bool>(2)? {
            gone.push(Gone {
                number: row.get::<_, i64>(0)? as u64,
                to: row.get(1)?,
            });
        }
    }
    Ok(gone)
}

pub(super) fn recipient_there(connection: &Connection, recipient: &str) -> rusqlite::Result<bool> {
    connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM agents WHERE agent_id = ?1 AND exit_at IS NULL) \
         OR EXISTS (SELECT 1 FROM guests WHERE agent_id = ?1)",
        [recipient],
        |row| row.get(0),
    )
}

/// Preserves a withdrawn request's original settlement and discards its contents.
fn hide_withdrawal(connection: &Connection, number: u64) -> rusqlite::Result<()> {
    let number = number as i64;
    let kept = connection.execute(
        "UPDATE messages SET withdrawn = 1, text = '', from_name = NULL, reply_to = NULL,
         reply_to_machine_id = NULL WHERE number = ?1 AND request_id IS NOT NULL",
        [number],
    )?;
    if kept == 0 {
        connection.execute("DELETE FROM messages WHERE number = ?1", [number])?;
    }
    Ok(())
}

/// Writes message `number`'s delivery where its row satisfies `condition`. Returns whether a row
/// changed.
fn write_delivery(
    connection: &Connection,
    number: u64,
    delivery: &Delivery,
    condition: &str,
) -> rusqlite::Result<bool> {
    let changed = connection.execute(
        &format!(
            "UPDATE messages SET status = ?2, reason = ?3, text_written = ?4, enter_written = ?5, \
             deadline = ?6, delivered_via = ?7, delivered_at = ?8, seen = ?9 \
             WHERE number = ?1 AND withdrawn = 0 AND private_receipt = 0 AND ({condition})"
        ),
        params![
            number as i64,
            name(&delivery.status),
            delivery.reason.as_ref().map(name),
            name(&delivery.text_written),
            delivery.enter_written,
            delivery.deadline,
            delivery.delivered_via.as_ref().map(name),
            delivery.delivered_at,
            delivery.seen.as_ref().map(name),
        ],
    )?;
    Ok(changed == 1)
}

/// The handle of the `messages` table, which the daemon's messages own: they number, keep, settle,
/// read and expire messages here. Every method blocks.
#[derive(Clone)]
pub(crate) struct MessageTable(Arc<Store>);

/// The messages, by number, that settling their deliveries also takes out of their inbox.
pub(crate) enum Withdrawal<'a> {
    /// Those among these whose paste has yet to start.
    Unstarted(&'a [u64]),
    /// These, whose reserved paste wrote nothing. Only messages with a reserved paste are settled.
    UnissuedPaste(&'a [u64]),
}

impl MessageTable {
    pub(super) fn new(store: Arc<Store>) -> MessageTable {
        MessageTable(store)
    }

    /// Commits a message number before a start or a command reply goes to another machine.
    pub(crate) fn reserve_result_number(&self) -> anyhow::Result<u64> {
        self.0.with(
            || "reserve a result message number".to_string(),
            |connection| take_number(connection).map(|number| number as u64),
        )
    }

    /// Reads the retained target, taking the cutoff under the connection lock.
    pub(crate) fn send_target(
        &self,
        sender: &str,
        request_id: &str,
        target: &str,
    ) -> anyhow::Result<Option<SendRoute>> {
        use rusqlite::OptionalExtension;
        self.0.with(
            || "read the original send recipient".into(),
            |connection| {
                connection
                    .query_row(
                        "SELECT machine_id, agent_id, reply_message_id, reply_machine_id FROM send_routes
                WHERE sender = ?1 AND request_id = ?2 AND target = ?3 AND at >= ?4",
                        params![sender, request_id, target, time_limits::send_route_cutoff()],
                        read_send_route,
                    )
                    .optional()
            },
        )
    }

    /// Keeps the first resolved target for retries on this machine, including after takeover.
    /// Samples the cutoff inside the transaction after dating a new route.
    pub(crate) fn keep_send_target(
        &self,
        sender: &str,
        request_id: &str,
        target: &str,
        route: &SendRoute,
    ) -> anyhow::Result<(SendRoute, bool)> {
        self.0.transaction(
            || "save the original send recipient".into(),
            |connection| keep_send_route(connection, sender, request_id, target, route),
        )
    }

    /// Assigns the next number and saves `message` with `request_id`, if supplied, in one
    /// transaction. If the same sender used that ID for the same recipient within the past hour,
    /// returns the original message without assigning a new number or saving another message.
    pub(crate) fn insert_message(
        &self,
        message: &Message,
        request_id: Option<&str>,
        notify_failure: bool,
        binding: Option<&SendRouteBinding>,
    ) -> anyhow::Result<Kept> {
        let since = time_limits::an_hour_ago();
        let request = request_id.map(|id| RequestId { id, since: &since });
        self.0
            .transaction(
                || "save a message".to_string(),
                |transaction| {
                    if let Some(binding) = binding {
                        let request = request.expect("a route binding belongs to a request ID");
                        let (pinned, _) = keep_send_route(
                            transaction,
                            &message.from,
                            request.id,
                            &binding.target,
                            &binding.route,
                        )?;
                        if pinned != binding.route {
                            return Ok(None);
                        }
                    }
                    if let Some(request) = request
                        && let Some(earlier) = find_request(
                            transaction,
                            message.from_machine_id.as_deref(),
                            &message.from,
                            &message.to,
                            request,
                        )?
                    {
                        return Ok(Some(Kept::Earlier(earlier)));
                    }
                    let number = take_number(transaction)?;
                    write(transaction, number, message, request, notify_failure)?;
                    Ok(Some(Kept::New(Message {
                        message_id: format!("m{number}"),
                        ..message.clone()
                    })))
                },
            )?
            .ok_or_else(|| anyhow::anyhow!("the retained send route changed before saving"))
    }

    /// The message this caller kept for `to` with the same request ID within its hour.
    pub(crate) fn find_request(
        &self,
        from_machine_id: &str,
        from: &str,
        to: &str,
        request_id: &str,
    ) -> anyhow::Result<Option<KeptMessage>> {
        let since = time_limits::an_hour_ago();
        let request = RequestId {
            id: request_id,
            since: &since,
        };
        self.0.with(
            || "read messages".to_string(),
            |connection| find_request(connection, Some(from_machine_id), from, to, request),
        )
    }

    /// Finds the origin and request ID of an exact marked send, including a retained withdrawal.
    pub(crate) fn command_request(
        &self,
        owner: &str,
        number: u64,
    ) -> anyhow::Result<Option<CommandRequest>> {
        self.0.with(
            || format!("read the command-line request for #m{number} in {owner}'s inbox"),
            |connection| {
                connection
                    .query_row(
                        "SELECT COALESCE(from_machine_id, (SELECT machine_id FROM machine)), request_id
                         FROM messages WHERE number = ?1 AND \"to\" = ?2 AND command_line_reply = 1
                         AND \"from\" = 'command_line' AND request_id IS NOT NULL",
                        params![number as i64, owner],
                        |row| {
                            Ok(CommandRequest {
                                origin_machine: row.get(0)?,
                                request_id: row.get(1)?,
                            })
                        },
                    )
                    .optional()
            },
        )
    }

    /// Keeps a confirmed reply at its reserved number as a private request receipt.
    pub(crate) fn keep_command_reply(
        &self,
        message: &Message,
        request_id: Option<&str>,
    ) -> anyhow::Result<Message> {
        let since = time_limits::an_hour_ago();
        let request = request_id.map(|id| RequestId { id, since: &since });
        self.0.transaction(
            || "save a command-line reply receipt".to_string(),
            |transaction| {
                if let Some(request) = request
                    && let Some(earlier) = find_request(
                        transaction,
                        message.from_machine_id.as_deref(),
                        &message.from,
                        &message.to,
                        request,
                    )?
                {
                    return Ok(earlier.message);
                }
                let number = number_of(message) as i64;
                write(transaction, number, message, request, false)?;
                transaction.execute(
                    "UPDATE messages SET private_receipt = 1 WHERE number = ?1",
                    [number],
                )?;
                Ok(message.clone())
            },
        )
    }

    /// Looks up a message in its owner's inbox without changing delivery state.
    pub(crate) fn inbox_message(
        &self,
        owner: &str,
        number: u64,
    ) -> anyhow::Result<Option<KeptMessage>> {
        self.0.with(
            || format!("read #m{number} in {owner}'s inbox"),
            |connection| {
                connection
                    .query_row(
                        &format!(
                            "SELECT {COLUMNS} FROM messages WHERE number = ?1 AND \"to\" = ?2 AND withdrawn = 0 AND private_receipt = 0"
                        ),
                        params![number as i64, owner],
                        read_message,
                    )
                    .optional()
            },
        )
    }

    /// Begins the delivery of prompt `number`, kept with no deadline while its CLI starts: gives it
    /// `deadline`. Returns whether the prompt was still pending without one.
    pub(crate) fn begin_prompt(&self, number: u64, deadline: &str) -> anyhow::Result<bool> {
        let changed = self.0.with(
            || format!("begin the delivery of #m{number}"),
            |connection| {
                connection.execute(
                    "UPDATE messages SET deadline = ?2 WHERE number = ?1 AND status = 'pending' \
                     AND withdrawn = 0 AND private_receipt = 0 AND deadline IS NULL",
                    params![number as i64, deadline],
                )
            },
        )?;
        Ok(changed == 1)
    }

    /// MSG-10, MSG-11, MSG-41. Persist the grant and heading before the first byte.
    pub(crate) fn begin_paste(&self, numbers: &[u64]) -> anyhow::Result<()> {
        let Some(first) = numbers.first() else {
            return Ok(());
        };
        self.0.transaction(
            || format!("record that #m{first}'s paste began"),
            |transaction| {
                for number in numbers {
                    transaction.execute(
                        "UPDATE messages SET paste = ?1, paste_header = ?3, paste_draft = NULL \
                         WHERE number = ?2 AND withdrawn = 0 AND private_receipt = 0",
                        params![*first as i64, *number as i64, SENDER_LABELS],
                    )?;
                }
                Ok(())
            },
        )
    }

    /// Releases a paste the daemon knows was never issued. Pending messages keep their deadlines.
    pub(crate) fn release_unissued_paste(&self, numbers: &[u64]) -> anyhow::Result<()> {
        let Some(first) = numbers.first() else {
            return Ok(());
        };
        self.0.transaction(
            || format!("release #m{first}'s unissued paste"),
            |transaction| {
                for number in numbers {
                    transaction.execute(
                        "UPDATE messages SET paste = NULL WHERE number = ?1 AND paste = ?2 \
                         AND status = 'pending' AND withdrawn = 0 AND private_receipt = 0",
                        params![*number as i64, *first as i64],
                    )?;
                }
                Ok(())
            },
        )
    }

    /// Writes, in one transaction, each delivery whose message is still pending, and the
    /// `withdrawal`. A message settled before, or deleted with its recipient's inbox, is left as it
    /// is.
    pub(crate) fn settle_messages(
        &self,
        settled: &[(u64, &Delivery)],
        withdrawal: Withdrawal<'_>,
    ) -> anyhow::Result<Settlement> {
        self.write_deliveries(settled, "status = 'pending'", withdrawal)
    }

    /// Commits unstarted deliveries and notices whose automatic submission did not occur.
    pub(crate) fn record_unstarted_reads(
        &self,
        read: &[(u64, &Delivery)],
    ) -> anyhow::Result<Settlement> {
        self.write_deliveries(
            read,
            &format!("(status = 'pending' AND paste IS NULL) OR ({UNSUBMITTED_NOTICE})"),
            Withdrawal::Unstarted(&[]),
        )
    }

    fn write_deliveries(
        &self,
        deliveries: &[(u64, &Delivery)],
        condition: &str,
        withdrawal: Withdrawal<'_>,
    ) -> anyhow::Result<Settlement> {
        self.0.transaction(
            || "save the delivery of messages".to_string(),
            |transaction| {
                let mut written = Settlement::default();
                for (number, delivery) in deliveries {
                    let (withdraw, eligible) = match withdrawal {
                        Withdrawal::UnissuedPaste(withdraw) => (
                            withdraw.contains(number),
                            "status = 'pending' AND paste IS NOT NULL",
                        ),
                        Withdrawal::Unstarted(numbers) if numbers.contains(number) => {
                            (true, "status = 'pending' AND paste IS NULL")
                        }
                        Withdrawal::Unstarted(_) => (false, condition),
                    };
                    if !write_delivery(transaction, *number, delivery, eligible)? {
                        continue;
                    }
                    written.settled.push(*number);
                    if withdraw {
                        hide_withdrawal(transaction, *number)?;
                    }
                }
                Ok(written)
            },
        )
    }

    /// The first `limit` messages `filter` selects with `values`, or all of them, by number; a row
    /// this build cannot read is logged and skipped.
    fn select(
        &self,
        filter: &str,
        limit: Option<usize>,
        values: impl rusqlite::Params,
    ) -> anyhow::Result<Vec<KeptMessage>> {
        let limit = limit
            .map(|limit| format!(" LIMIT {limit}"))
            .unwrap_or_default();
        self.0.with(
            || "read messages".to_string(),
            |connection| {
                let mut statement = connection.prepare(&format!(
                    "SELECT {COLUMNS} FROM messages WHERE withdrawn = 0 AND private_receipt = 0 AND ({filter}) ORDER BY number{limit}"
                ))?;
                let mut rows = statement.query(values)?;
                let mut messages = Vec::new();
                while let Some(row) = rows.next()? {
                    match read_message(row) {
                        Ok(message) => messages.push(message),
                        Err(err) => {
                            let number = row
                                .get::<_, i64>(0)
                                .map_or("with no number".to_string(), |n| format!("#m{n}"));
                            log(
                                "warn",
                                &format!(
                                    "skipping message {number} that this build cannot read: {err}"
                                ),
                            );
                        }
                    }
                }
                Ok(messages)
            },
        )
    }

    fn select_messages(
        &self,
        filter: &str,
        limit: Option<usize>,
        values: impl rusqlite::Params,
    ) -> anyhow::Result<Vec<Message>> {
        let kept = self.select(filter, limit, values)?;
        Ok(kept.into_iter().map(|kept| kept.message).collect())
    }

    /// Message `number`, if it is kept.
    pub(crate) fn message(&self, number: u64) -> anyhow::Result<Option<Message>> {
        Ok(self
            .select_messages("number = ?1", None, [number as i64])?
            .pop())
    }

    /// Selects only messages this owner can take, plus delivered history on an explicit history
    /// read. Filters run before the page limit so an earlier unrelated message cannot block a reply.
    pub(crate) fn readable_inbox(
        &self,
        owner: &str,
        page: &InboxPage<'_>,
    ) -> anyhow::Result<Vec<Message>> {
        let history = page.after.is_some() || page.last.is_some() || page.reply_to.is_some();
        let (reply_machine, reply_number) = page.reply_to.unzip();
        let values = params![
            owner,
            page.after.unwrap_or(0) as i64,
            page.now,
            history,
            reply_number.map(|number| number as i64),
            page.machine_id,
            reply_machine,
        ];
        let eligible = format!(
            "\"to\" = ?1 AND number > ?2 \
            AND ((status = 'pending' AND paste IS NULL AND (deadline IS NULL OR deadline > ?3)) \
                 OR ({UNSUBMITTED_NOTICE}) \
                 OR (?4 AND (status = 'success' OR (\"from\" = 'facade' AND status = 'failure')))) \
            AND (?5 IS NULL OR (reply_to = ?5 AND COALESCE(reply_to_machine_id, ?6) = ?7))"
        );
        match page.last {
            Some(last) => self.select_messages(
                &format!("number IN (SELECT number FROM messages WHERE withdrawn = 0 AND private_receipt = 0 AND ({eligible}) ORDER BY number DESC LIMIT {last})"),
                None,
                values,
            ),
            None => self.select_messages(&eligible, Some(page.limit), values),
        }
    }

    /// Every kept message of `owner`'s inbox, by number.
    #[cfg(test)]
    pub(crate) fn inbox(&self, owner: &str) -> anyhow::Result<Vec<Message>> {
        self.select_messages("\"to\" = ?1", None, [owner])
    }

    /// The messages still pending, by number, each with the paste it went in.
    pub(crate) fn pending_messages(&self) -> anyhow::Result<Vec<KeptMessage>> {
        self.select("status = 'pending'", None, [])
    }

    /// Deletes the messages sent before `before`, a time as `facade_base::time` writes it. Returns
    /// what it deleted.
    pub(crate) fn expire_messages(&self, before: &str) -> anyhow::Result<Vec<Gone>> {
        self.0.with(
            || "delete expired messages".to_string(),
            |connection| {
                let since = time_limits::an_hour_ago();
                connection.execute(
                    "DELETE FROM send_routes WHERE at < ?1",
                    [time_limits::send_route_cutoff()],
                )?;
                connection.execute(
                    "DELETE FROM messages WHERE (withdrawn OR private_receipt) AND at < ?1",
                    [since],
                )?;
                delete_returning(connection, "at < ?1", before)
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use facade_base::model::message::{DeliveredVia, DeliveryFailure, DeliveryStatus, TextWritten};

    use super::*;
    use crate::test_support::message;

    /// A test's own framework folder, deleted when it is dropped.
    struct Facade(PathBuf);

    impl Facade {
        fn new(test: &str) -> Facade {
            let dir =
                std::env::temp_dir().join(format!("facade-messages-{test}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Facade(dir)
        }

        fn open(&self) -> Arc<Store> {
            Store::open(&self.0, &[]).unwrap().store
        }
    }

    impl Drop for Facade {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// What became of a message, without its times.
    fn became(
        message: &Message,
    ) -> (
        DeliveryStatus,
        Option<DeliveryFailure>,
        TextWritten,
        Option<bool>,
        Option<DeliveredVia>,
    ) {
        let delivery = &message.delivery;
        (
            delivery.status,
            delivery.reason,
            delivery.text_written,
            delivery.enter_written,
            delivery.delivered_via,
        )
    }

    fn numbers(messages: &[Message]) -> Vec<String> {
        messages
            .iter()
            .map(|message| message.message_id.clone())
            .collect()
    }

    /// Returns the timestamp for `minutes` minutes ago in the format used for stored messages.
    fn minutes_ago(minutes: u64) -> String {
        let ago = std::time::Duration::from_secs(minutes * 60);
        facade_base::time::iso_time(std::time::SystemTime::now() - ago)
    }

    /// Sets the send time of message `number` to `at`.
    fn send_at(store: &Store, number: u64, at: &str) {
        let changed = store.connection.lock().unwrap().execute(
            "UPDATE messages SET at = ?1 WHERE number = ?2",
            params![at, number as i64],
        );
        assert_eq!(changed.unwrap(), 1);
    }

    fn failure(reason: DeliveryFailure) -> Delivery {
        Delivery {
            status: DeliveryStatus::Failure,
            reason: Some(reason),
            text_written: TextWritten::None,
            enter_written: Some(false),
            ..message(0, "").delivery
        }
    }

    fn read_at(at: &str) -> Delivery {
        Delivery {
            status: DeliveryStatus::Success,
            reason: None,
            seen: None,
            text_written: TextWritten::None,
            enter_written: Some(false),
            deadline: None,
            delivered_via: Some(DeliveredVia::ReadByRecipient),
            delivered_at: Some(at.into()),
        }
    }

    #[test]
    fn msg_41_a_new_paste_leaves_no_legacy_proof_and_old_bytes_are_ignored() {
        let framework = Facade::new("paste-without-proof");
        let store = framework.open();
        let table = store.message_table();
        store.insert_message(&message(0, "a2"), None).unwrap();
        table.begin_paste(&[1]).unwrap();
        let empty: bool = store
            .connection
            .lock()
            .unwrap()
            .query_row(
                "SELECT paste_header = 2 AND paste_draft IS NULL FROM messages WHERE number = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(empty);
        for bytes in [vec![7; 32], [[7; 32].as_slice(), &[1, 3, 0, 0, 0]].concat()] {
            store
                .connection
                .lock()
                .unwrap()
                .execute(
                    "UPDATE messages SET paste_draft = ?1 WHERE number = 1",
                    [bytes],
                )
                .unwrap();
            let pending = table.pending_messages().unwrap();
            assert_eq!(pending.len(), 1);
            assert_eq!(pending[0].message.message_id, "m1");
            assert_eq!(pending[0].paste, Some(1));
        }
    }

    #[test]
    fn msg_10_a_paste_grant_survives_whole_or_not_at_all() {
        let framework = Facade::new("paste-grant");
        {
            let store = framework.open();
            for _ in 0..2 {
                store.insert_message(&message(0, "a2"), None).unwrap();
            }
            store
                .connection
                .lock()
                .unwrap()
                .execute_batch(
                    "CREATE TRIGGER refuse_paste BEFORE UPDATE OF paste ON messages \
                 WHEN NEW.number = 2 BEGIN SELECT RAISE(ABORT, 'refuse paste'); END;",
                )
                .unwrap();
            assert!(store.message_table().begin_paste(&[1, 2]).is_err());
        }
        {
            let store = framework.open();
            let table = store.message_table();
            assert!(
                table
                    .select_messages("paste = ?1", None, [1])
                    .unwrap()
                    .is_empty()
            );
            store
                .connection
                .lock()
                .unwrap()
                .execute_batch("DROP TRIGGER refuse_paste")
                .unwrap();
            table.begin_paste(&[1, 2]).unwrap();
        }
        let table = framework.open().message_table();
        assert_eq!(
            numbers(&table.select_messages("paste = ?1", None, [1]).unwrap()),
            ["m1", "m2"]
        );
    }

    #[test]
    fn a_request_id_keeps_one_message_per_sender_and_recipient_within_the_hour() {
        let framework = Facade::new("send-request");
        let route = SendRoute {
            recipient: AgentRef {
                machine_id: "remote-machine".into(),
                agent_id: "a2".into(),
            },
            reply: Some(MessageRef {
                machine_id: "origin-machine".into(),
                message_id: "m7".into(),
            }),
        };
        {
            let store = framework.open();
            let (_, replay) = store
                .message_table()
                .keep_send_target("a1", "r1", "helper", &route)
                .unwrap();
            assert!(!replay);
        }
        let store = framework.open();
        let retained = store
            .message_table()
            .send_target("a1", "r1", "helper")
            .unwrap()
            .unwrap();
        assert_eq!(retained.recipient, route.recipient);
        assert_eq!(retained.reply, route.reply);
        let sent = |to: &str| Message {
            at: minutes_ago(0),
            ..message(0, to)
        };
        let keep = |message: &Message| store.insert_message(message, Some("r1")).unwrap();
        assert!(matches!(
            keep(&sent("a2")),
            Kept::New(first) if first.message_id == "m1"
        ));
        let again = keep(&sent("a2"));
        assert!(
            matches!(
                &again,
                Kept::Earlier(kept) if kept.message.message_id == "m1" && kept.message.to == "a2"
            ),
            "the first as it was: {again:?}"
        );
        assert_eq!(
            keep(&Message {
                from: "a4".into(),
                ..sent("a2")
            })
            .into_message()
            .message_id,
            "m2",
            "another sender's own"
        );
        let found = store.find_request("a1", "a2", "r1").unwrap();
        assert_eq!(found.map(|kept| kept.message.message_id), Some("m1".into()));
        let table = store.message_table();
        let stopped = failure(DeliveryFailure::Timeout);
        assert_eq!(
            table
                .settle_messages(&[(1, &stopped)], Withdrawal::Unstarted(&[1]))
                .unwrap()
                .settled,
            [1]
        );
        assert!(table.message(1).unwrap().is_none());
        assert!(table.inbox_message("a2", 1).unwrap().is_none());
        assert_eq!(numbers(&table.inbox("a2").unwrap()), ["m2"]);
        send_at(&store, 1, &minutes_ago(59));
        let repeated = store.find_request("a1", "a2", "r1").unwrap().unwrap();
        assert!(repeated.withdrawn);
        assert!(repeated.message.text.is_empty());
        assert_eq!(repeated.message.message_id, "m1");
        assert_eq!(repeated.message.delivery, stopped);
        assert!(matches!(keep(&sent("a2")),
                Kept::Earlier(kept) if kept.withdrawn && kept.message.message_id == "m1"));
        send_at(&store, 1, &minutes_ago(61));
        assert!(store.find_request("a1", "a2", "r1").unwrap().is_none());
        assert!(matches!(keep(&sent("a2")), Kept::New(new) if new.message_id == "m3"));
        assert!(matches!(keep(&sent("a3")), Kept::New(new) if new.message_id == "m4"));
    }

    /// The first local Shell send keeps its route, message and number together (DAPI-28, MSG-2,
    /// MSG-10).
    #[test]
    fn a_local_shell_send_and_its_route_and_number_survive_together() {
        let framework = Facade::new("shell-route");
        let message = Message {
            from: "command_line".into(),
            from_name: None,
            at: minutes_ago(0),
            ..message(0, "a2")
        };
        let request = "routed";
        let binding = SendRouteBinding {
            target: "worker".into(),
            route: SendRoute {
                recipient: AgentRef {
                    machine_id: "local".into(),
                    agent_id: "a2".into(),
                },
                reply: None,
            },
        };
        let retained = |routes: &MessageTable| {
            routes
                .send_target(&message.from, request, &binding.target)
                .unwrap()
        };
        {
            let store = framework.open();
            assert_eq!(
                store
                    .insert_message(&message, None)
                    .unwrap()
                    .into_message()
                    .message_id,
                "m1"
            );
            store
                .connection
                .lock()
                .unwrap()
                .execute_batch(
                    "CREATE TRIGGER refuse BEFORE INSERT ON messages BEGIN \
                     SELECT RAISE(ABORT, 'refused'); END;",
                )
                .unwrap();
            // The pin and counter update ran, but the inbox insert was interrupted.
            assert!(
                store
                    .message_table()
                    .insert_message(&message, Some(request), false, Some(&binding))
                    .is_err()
            );
        }
        {
            let store = framework.open();
            let routes = store.message_table();
            assert!(retained(&routes).is_none());
            assert!(routes.message(2).unwrap().is_none());
            store
                .connection
                .lock()
                .unwrap()
                .execute_batch("DROP TRIGGER refuse")
                .unwrap();
            assert!(matches!(
                routes.insert_message(&message, Some(request), false, Some(&binding)).unwrap(),
                Kept::New(kept) if kept.message_id == "m2"
            ));
        }
        let routes = framework.open().message_table();
        assert!(retained(&routes).is_some_and(|route| route == binding.route));
        let retry = Message {
            text: "changed retry text".into(),
            ..message.clone()
        };
        assert!(
            matches!(routes.insert_message(&retry, Some(request), false, None).unwrap(),
                     Kept::Earlier(kept) if kept.message.message_id == "m2" && kept.message.text == message.text)
        );
        assert!(routes.message(3).unwrap().is_none());
    }

    /// Every field of a message, its delivery and its paste survive a reopen.
    #[test]
    fn a_message_its_delivery_and_its_paste_survive_a_reopen() {
        let framework = Facade::new("reopen");
        let store = framework.open();
        let command = Message {
            from: "command_line".into(),
            from_name: None,
            reply_to: Some("m9".into()),
            command_line_reply: true,
            text: "two\nlines\tand a tab".into(),
            ..message(0, "a2")
        };
        let from_elsewhere = Message {
            from_machine_id: Some("another-machine".into()),
            ..message(0, "a3")
        };
        let kept = [
            store
                .insert_message(&command, Some("command-request"))
                .unwrap()
                .into_message(),
            store
                .insert_message(&message(0, "a2"), None)
                .unwrap()
                .into_message(),
            store
                .message_table()
                .insert_message(&from_elsewhere, None, true, None)
                .unwrap()
                .into_message(),
        ];
        store.message_table().begin_paste(&[1, 2]).unwrap();
        let unconfirmed = Delivery {
            text_written: TextWritten::Unknown,
            enter_written: None,
            ..failure(DeliveryFailure::SubmissionUnconfirmed)
        };
        assert_eq!(
            store.settle_messages(&[(2, &unconfirmed)]).unwrap().settled,
            [2]
        );
        drop(store);
        let store = framework.open();
        let table = store.message_table();
        let request = table.command_request("a2", 1).unwrap().unwrap();
        assert_eq!(request.request_id, "command-request");
        assert_eq!(request.origin_machine, store.test_machine_id());
        let pending = store.message_table().pending_messages().unwrap();
        assert_eq!(
            pending,
            [
                KeptMessage {
                    message: kept[0].clone(),
                    paste: Some(1),
                    notify_failure: false,
                    withdrawn: false,
                },
                KeptMessage {
                    message: kept[2].clone(),
                    paste: None,
                    notify_failure: true,
                    withdrawn: false,
                }
            ]
        );
        assert_eq!(
            store.message_table().message(2).unwrap().unwrap(),
            Message {
                delivery: unconfirmed.clone(),
                ..kept[1].clone()
            }
        );
        assert_eq!(
            numbers(
                &store
                    .message_table()
                    .select_messages("paste = ?1", None, [1])
                    .unwrap()
            ),
            ["m1", "m2"],
            "a paste's messages, whatever became of each"
        );
    }

    /// Only a pending message can be settled, so the first settlement wins. A read delivers only
    /// waiting messages. It skips failed messages and those being pasted.
    #[test]
    fn a_settlement_changes_only_a_pending_message_and_a_read_only_a_waiting_one() {
        let store = Store::in_memory();
        for to in ["a2", "a2", "a2", "a2"] {
            store
                .insert_message(&message(0, to), None)
                .unwrap()
                .into_message();
        }
        let table = store.message_table();
        table.begin_paste(&[4]).unwrap();
        let timeout = failure(DeliveryFailure::Timeout);
        assert_eq!(
            store
                .settle_messages(&[(1, &timeout), (2, &timeout)])
                .unwrap()
                .settled,
            [1, 2]
        );
        assert_eq!(
            store
                .settle_messages(&[(1, &read_at("t"))])
                .unwrap()
                .settled,
            Vec::<u64>::new(),
            "settled before"
        );
        let read = |numbers: &[u64], at| {
            let delivery = read_at(at);
            let reads: Vec<_> = numbers.iter().map(|number| (*number, &delivery)).collect();
            table.record_unstarted_reads(&reads).unwrap().settled
        };
        assert_eq!(read(&[1, 3, 4], "t"), [3]);
        assert_eq!(read(&[3], "later"), Vec::<u64>::new(), "delivered before");
        assert_eq!(
            store
                .message(3)
                .unwrap()
                .unwrap()
                .delivery
                .delivered_at
                .as_deref(),
            Some("t")
        );
        assert_eq!(
            became(&table.message(2).unwrap().unwrap()).1,
            Some(DeliveryFailure::Timeout)
        );
    }

    /// A start's prompt from #a1 to #a2, kept with no deadline yet.
    fn prompt() -> Message {
        let pending = Delivery {
            deadline: None,
            ..message(0, "a2").delivery
        };
        Message {
            delivery: pending,
            ..message(0, "a2")
        }
    }

    /// The store saves a start's prompt with the agent's record, as one message with one number. Its
    /// delivery begins once, by getting a deadline.
    #[test]
    fn a_prompt_is_kept_with_its_agent_and_begins_once() {
        let store = Store::in_memory();
        let agents = store.agent_table();
        let agent = crate::test_support::record("a2");
        let kept = agents.insert_with_prompt(&agent, &prompt(), true).unwrap();
        assert_eq!(kept.message_id, "m1");
        let pending = KeptMessage {
            message: kept.clone(),
            paste: None,
            notify_failure: true,
            withdrawn: false,
        };
        assert_eq!(store.message_table().pending_messages().unwrap(), [pending]);
        let deadline = "2026-11-11T00:00:29.500Z";
        assert!(store.begin_prompt(1, deadline).unwrap());
        assert!(
            !store.begin_prompt(1, "2026-11-11T00:01:00.000Z").unwrap(),
            "its delivery begins once"
        );
        let begun = store.message_table().message(1).unwrap().unwrap();
        assert_eq!(begun.delivery.deadline.as_deref(), Some(deadline));
        assert!(
            agents.insert_with_prompt(&agent, &prompt(), true).is_err(),
            "a record already kept"
        );
        let next = store.insert_message(&message(0, "a1"), None).unwrap();
        assert_eq!(next.into_message().message_id, "m2");
    }

    /// 0.1.0 and 0.1.1 kept a prompt's sender to tell as the number of a result. After an upgrade the
    /// prompt they left pending is reported to its sender like any other message.
    #[test]
    fn a_prompt_that_owed_a_result_is_reported_as_a_message() {
        let store = Store::in_memory();
        store
            .agent_table()
            .insert_with_prompt(&crate::test_support::record("a2"), &prompt(), false)
            .unwrap();
        let reported = || store.message_table().pending_messages().unwrap()[0].notify_failure;
        assert!(!reported(), "a person's prompt");
        store
            .connection
            .lock()
            .unwrap()
            .execute("UPDATE messages SET result_owed = 2", [])
            .unwrap();
        assert!(reported());
    }

    /// An inbox page lists messages available to its owner, oldest first. A request for replies
    /// includes replies already delivered and skips any being pasted.
    #[test]
    fn an_inbox_page_holds_what_its_owner_can_take() {
        let store = Store::in_memory();
        let machine_id = store.test_machine_id();
        for (to, from_machine_id, reply) in [
            ("a2", Some("another-machine".into()), true),
            ("a3", None, true),
            ("a2", Some(machine_id.clone()), true),
            ("a2", None, true),
            ("a2", None, false),
        ] {
            store
                .insert_message(
                    &Message {
                        from_machine_id,
                        reply_to: reply.then(|| "m9".into()),
                        ..message(0, to)
                    },
                    None,
                )
                .unwrap()
                .into_message();
        }
        store.settle_messages(&[(3, &read_at("t"))]).unwrap();
        assert_eq!(
            numbers(&store.message_table().inbox("a2").unwrap()),
            ["m1", "m3", "m4", "m5"]
        );
        let table = store.message_table();
        table.begin_paste(&[4]).unwrap();
        let page = InboxPage {
            machine_id: &machine_id,
            after: None,
            last: None,
            limit: 3,
            reply_to: None,
            now: "2026-11-10T00:00:01.000Z",
        };
        assert_eq!(
            numbers(&table.readable_inbox("a2", &page).unwrap()),
            ["m1", "m5"]
        );
        let page = InboxPage {
            limit: 1,
            reply_to: Some((&machine_id, 9)),
            ..page
        };
        assert_eq!(numbers(&table.readable_inbox("a2", &page).unwrap()), ["m1"]);
        let page = InboxPage {
            after: Some(1),
            ..page
        };
        assert_eq!(
            numbers(&table.readable_inbox("a2", &page).unwrap()),
            ["m3"],
            "a delivered reply remains readable by its original message"
        );
    }

    /// Deleting an agent deletes its inbox in the same transaction; what it sent stays in its
    /// recipients' inboxes.
    #[test]
    fn an_agent_s_inbox_goes_with_its_record_and_what_it_sent_stays() {
        let store = Store::in_memory();
        store
            .agent_table()
            .insert(&crate::test_support::record("a1"))
            .unwrap();
        store
            .insert_message(&message(0, "a1"), None)
            .unwrap()
            .into_message();
        store
            .insert_message(
                &Message {
                    from: "a1".into(),
                    ..message(0, "a2")
                },
                None,
            )
            .unwrap()
            .into_message();
        store.agent_table().delete("a1", None).unwrap();
        assert!(store.message_table().inbox("a1").unwrap().is_empty());
        assert_eq!(numbers(&store.message_table().inbox("a2").unwrap()), ["m2"]);
        store.delete_inbox("a2").unwrap();
        assert!(store.message_table().message(2).unwrap().is_none());
    }

    /// Expiry deletes the messages sent before a time and never lowers the counter.
    #[test]
    fn expiry_deletes_by_when_a_message_was_sent_and_numbers_go_on() {
        let store = Store::in_memory();
        let days_ago = |days: u64| minutes_ago(days * 24 * 60);
        for days in [4, 2] {
            store
                .insert_message(
                    &Message {
                        at: days_ago(days),
                        ..message(0, "a2")
                    },
                    None,
                )
                .unwrap()
                .into_message();
        }
        let table = store.message_table();
        let number = table.reserve_result_number().unwrap();
        let reply = Message {
            at: minutes_ago(0),
            reply_to: Some("m1".into()),
            delivery: Delivery {
                delivered_via: Some(DeliveredVia::ReturnedToRequest),
                ..read_at("2026-11-10T00:00:00.000Z")
            },
            ..message(number, "#c1")
        };
        let keep_reply = || {
            table
                .keep_command_reply(&reply, Some("confirmed-reply"))
                .unwrap()
        };
        assert_eq!(keep_reply(), reply);
        assert!(table.message(number).unwrap().is_none());
        assert!(table.inbox("#c1").unwrap().is_empty());
        let receipt_kept = || -> bool {
            store
                .connection
                .lock()
                .unwrap()
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM messages WHERE number = ?1 AND private_receipt)",
                    [number as i64],
                    |row| row.get(0),
                )
                .unwrap()
        };
        send_at(&store, number, &minutes_ago(59));
        assert_eq!(
            table.expire_messages(&days_ago(3)).unwrap(),
            [Gone {
                number: 1,
                to: "a2".into()
            }]
        );
        assert!(table.message(1).unwrap().is_none() && table.message(2).unwrap().is_some());
        assert!(receipt_kept(), "the receipt answers a retry for its hour");
        assert_eq!(keep_reply().message_id, reply.message_id);
        send_at(&store, number, &minutes_ago(61));
        table.expire_messages(&days_ago(1)).unwrap();
        assert!(!receipt_kept());
        assert_eq!(
            store
                .insert_message(&message(0, "a2"), None)
                .unwrap()
                .into_message()
                .message_id,
            "m4"
        );
    }

    /// A value this build does not know reads as unknown, never as pending; a row that cannot be
    /// decoded is skipped and kept as it is.
    #[test]
    fn values_this_build_does_not_know_read_as_unknown_and_an_unreadable_row_stays_as_it_is() {
        let store = Store::in_memory();
        for _ in 0..3 {
            store
                .insert_message(&message(0, "a2"), None)
                .unwrap()
                .into_message();
        }
        {
            let connection = store.connection.lock().unwrap();
            connection
                .execute(
                    "UPDATE messages SET status = 'archived', reason = 'eaten', \
                     text_written = 'some', delivered_via = 'pigeon' WHERE number = 1",
                    [],
                )
                .unwrap();
            connection
                .execute("UPDATE messages SET at = X'FF' WHERE number = 2", [])
                .unwrap();
        }
        let unknown = store.message_table().message(1).unwrap().unwrap();
        assert_eq!(
            became(&unknown),
            (
                DeliveryStatus::Unknown,
                Some(DeliveryFailure::Unknown),
                TextWritten::Unrecognized,
                Some(false),
                Some(DeliveredVia::Unknown)
            )
        );
        assert_eq!(
            numbers(&store.message_table().inbox("a2").unwrap()),
            ["m1", "m3"],
            "the unreadable m2 is skipped"
        );
        assert_eq!(
            store.message_table().pending_messages().unwrap().len(),
            1,
            "only m3 is pending"
        );
        let kept: Vec<u8> = store
            .connection
            .lock()
            .unwrap()
            .query_row("SELECT at FROM messages WHERE number = 2", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(kept, [0xFF], "the row is not rewritten");
    }
}
