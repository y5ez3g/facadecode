//! The words of every notice: what it is about, what happened and, where there is something to do,
//! the next step. What an agent waits for, its error and its exit are worded in `base/model/agent`.

use facade_base::model::message::{Delivery, DeliveryFailure, TextWritten};

/// `waits` says what the CLI waits for and what to do about it.
pub(super) fn blocked(agent: &str, waits: &str) -> String {
    format!("Agent {agent} · Blocked\n{waits}")
}

pub(super) fn error(agent: &str, error: &str) -> String {
    format!("Agent {agent} · Error\n{error}\nUse `read_screen` to review the latest output.")
}

pub(super) fn ended(agent: &str, ended: &str) -> String {
    format!("Agent {agent} · Ended\n{ended}\nUse `read_screen` to review the final output.")
}

/// MSG-23. `Not delivered` says that the message cannot arrive any more: nothing of it was typed, no
/// Enter was pressed, and it was `withdrawn` from the inbox or its recipient ended. Any other failure
/// may have left it, or part of it, with the CLI. Only a Guest that ends takes its inbox along.
pub(super) fn send_failed(message: &str, to: &str, delivery: &Delivery, withdrawn: bool) -> String {
    let untouched =
        delivery.text_written == TextWritten::None && delivery.enter_written == Some(false);
    let (title, what) = match delivery.reason.filter(|_| untouched) {
        Some(DeliveryFailure::InputDraft) if withdrawn => (
            "Not delivered",
            "A draft in the message box blocked delivery.\n\
             Use `read_screen` to check that the box is empty before resending.",
        ),
        Some(DeliveryFailure::InputInteraction) if withdrawn => (
            "Not delivered",
            "An open dialog blocked delivery.\n\
             Use `read_screen` to check that the dialog has closed before resending.",
        ),
        Some(DeliveryFailure::InputUnknown) if withdrawn => (
            "Not delivered",
            "Facade could not determine whether the message box was empty.\n\
             Use `read_screen` to check the message box before resending.",
        ),
        Some(DeliveryFailure::Timeout) if withdrawn => (
            "Not delivered",
            "Delivery timed out.\nUse `send_message` to try again.",
        ),
        Some(DeliveryFailure::Ended) if withdrawn => (
            "Not delivered",
            "The Guest disconnected before reading the message.\n\
             Ask the user for the recipient’s new address. Use `send_message` to try again.",
        ),
        Some(DeliveryFailure::Ended) => (
            "Not delivered",
            "The agent exited before delivery.\n\
             Use `read_screen` to review the final output.",
        ),
        _ => (
            "Delivery unconfirmed",
            "Facade could not confirm whether the CLI received the message.\n\
             Use `read_screen` to check the terminal. Resend if the message did not arrive.",
        ),
    };
    format!("Message {message} to {to} · {title}\n{what}")
}

#[cfg(test)]
mod tests {
    use facade_base::model::message::DeliveryStatus;

    use super::*;

    /// MSG-23. The title and the advice follow what the typist recorded, not only the reason. The
    /// first cases are the records its own tests give for a symbol that it typed beside a draft.
    #[test]
    fn only_a_message_that_cannot_arrive_is_called_not_delivered() {
        use DeliveryFailure::*;
        use TextWritten::{Full, None as Nothing, Partial, Unknown as Amount};
        let resend = "before resending";
        let check = "Resend if the message did not arrive.";
        for (what, reason, text_written, enter_written, withdrawn, title, advice) in [
            (
                "the symbol was taken back",
                InputDraft,
                Nothing,
                Some(false),
                true,
                "Not delivered",
                resend,
            ),
            (
                "the symbol stayed",
                InputDraft,
                Partial,
                Some(false),
                false,
                "Delivery unconfirmed",
                check,
            ),
            (
                "the message stayed in the inbox",
                InputDraft,
                Nothing,
                Some(false),
                false,
                "Delivery unconfirmed",
                check,
            ),
            (
                "a dialog was open",
                InputInteraction,
                Nothing,
                Some(false),
                true,
                "Not delivered",
                resend,
            ),
            (
                "no empty box was found",
                InputUnknown,
                Nothing,
                Some(false),
                true,
                "Not delivered",
                resend,
            ),
            (
                "a ready box was never typed in",
                Timeout,
                Nothing,
                Some(false),
                true,
                "Not delivered",
                "Use `send_message` to try again.",
            ),
            (
                "the recipient ended first",
                Ended,
                Nothing,
                Some(false),
                false,
                "Not delivered",
                "The agent exited before delivery.",
            ),
            (
                "a Guest left with the message unread",
                Ended,
                Nothing,
                Some(false),
                true,
                "Not delivered",
                "The Guest disconnected before reading the message.",
            ),
            (
                "the recipient ended during the paste",
                Ended,
                Partial,
                Some(false),
                false,
                "Delivery unconfirmed",
                check,
            ),
            (
                "a restart cut the paste off",
                Ended,
                Amount,
                None,
                false,
                "Delivery unconfirmed",
                check,
            ),
            (
                "the amount typed is unknown",
                SubmissionUnconfirmed,
                Amount,
                None,
                false,
                "Delivery unconfirmed",
                check,
            ),
            (
                "no Enter followed the text",
                SubmissionUnconfirmed,
                Full,
                Some(false),
                false,
                "Delivery unconfirmed",
                check,
            ),
            (
                "the box did not clear",
                SubmissionUnconfirmed,
                Full,
                Some(true),
                false,
                "Delivery unconfirmed",
                check,
            ),
            (
                "a question took the input",
                InteractionAfterWrite,
                Full,
                Some(false),
                false,
                "Delivery unconfirmed",
                check,
            ),
            (
                "a later build's reason",
                Unknown,
                Nothing,
                Some(false),
                true,
                "Delivery unconfirmed",
                check,
            ),
        ] {
            let delivery = Delivery {
                status: DeliveryStatus::Failure,
                reason: Some(reason),
                seen: None,
                text_written,
                enter_written,
                deadline: None,
                delivered_via: None,
                delivered_at: None,
            };
            let text = send_failed("m1", "Cedar (a2)", &delivery, withdrawn);
            let first = format!("Message m1 to Cedar (a2) · {title}\n");
            assert!(text.starts_with(&first), "{what}: {text}");
            assert!(text.contains(advice), "{what}: {text}");
            let resending = |text: &str| text.to_lowercase().contains("resend");
            assert_eq!(resending(&text), resending(advice), "{what}: {text}");
        }
    }
}
