//! Stores and delivers messages, including notices from Facade Framework.

// Message numbers, states, outcomes and inboxes.
pub(crate) mod messages;

// Delivery and replies. `delivery` sends notices, and `notices` reports failures from `delivery`.
pub(crate) mod command_replies;
pub(crate) mod delivery;
pub(crate) mod notices;
pub(crate) mod result_waits;
