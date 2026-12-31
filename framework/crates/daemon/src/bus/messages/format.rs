//! A stored message in the public format.

use facade_base::api_v1::daemon as wire;
use facade_base::model::message::{Message, sender_role_label};

use crate::bus::Bus;

impl Bus {
    pub(crate) fn public_message(message: Message) -> wire::Message {
        let from_name = sender_role_label(&message.from)
            .map(str::to_owned)
            .or(message.from_name);
        wire::Message {
            message_id: message.message_id,
            message_ref: message.message_ref.map(wire::MessageRef::from),
            from: message.from,
            from_name,
            from_machine_id: message.from_machine_id,
            to: message.to,
            text: message.text,
            reply_to: message.reply_to,
            reply_to_machine_id: message.reply_to_machine_id,
            at: message.at,
            delivery: message.delivery,
        }
    }
}
