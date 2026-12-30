//! Validation and formatting for Shell selectors and public MCP addresses.

mod selector;

use crate::model::agent::AgentRef;

pub use selector::*;

pub fn is_machine_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(name_letter) && bytes.all(|byte| name_letter(byte) || byte == b'-')
}

fn name_letter(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit()
}

fn is_number(input: &str, prefix: char) -> bool {
    input.strip_prefix(prefix).is_some_and(|number| {
        !number.is_empty() && number.bytes().all(|digit| digit.is_ascii_digit())
    })
}

fn compact_id(machine_id: &str) -> String {
    machine_id.replace('-', "").to_ascii_lowercase()
}

/// Selects this machine by its full ID without hyphens.
pub fn machine_id_selector(machine_id: &str) -> String {
    format!("id:{}", compact_id(machine_id))
}

/// The first eight hex digits of the full machine ID. It can be shared by several machines.
pub fn short_machine_id(machine_id: &str) -> String {
    compact_id(machine_id).chars().take(8).collect()
}

/// Derives the machine's initial name from the part of its hostname before its first dot.
pub fn default_machine_name(hostname: &str) -> String {
    let mut name = String::new();
    let mut gap = false;
    for letter in hostname.chars().take_while(|letter| *letter != '.') {
        let letter = letter.to_ascii_lowercase();
        if letter.is_ascii_lowercase() || letter.is_ascii_digit() {
            if gap && !name.is_empty() {
                name.push('-');
            }
            name.push(letter);
            gap = false;
        } else {
            gap = true;
        }
    }
    if name.is_empty() {
        "machine".into()
    } else {
        name
    }
}

impl AgentRef {
    pub fn exact_address(&self) -> String {
        format!(
            "#{}@{}",
            self.agent_id,
            machine_id_selector(&self.machine_id)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::selector;
    use crate::model::machine::MachineIdentity;

    #[test]
    fn command_reply_addresses_round_trip_with_or_without_the_legacy_prefix() {
        use selector::{
            AddressError, CommandReplyAddress, format_command_reply_address,
            parse_command_reply_address,
        };

        let canonical = format_command_reply_address("m42", "devbox");
        assert_eq!(canonical, "c42@devbox");
        for address in [canonical.as_str(), "#c42@devbox", "c42", "#c42"] {
            let machine = address
                .contains('@')
                .then(|| selector::parse_machine_selector("devbox").unwrap());
            assert_eq!(
                parse_command_reply_address(address),
                Ok(Some(CommandReplyAddress {
                    number: "42",
                    machine
                }))
            );
        }
        assert_eq!(parse_command_reply_address("c42-worker@devbox"), Ok(None));
        assert_eq!(
            parse_command_reply_address("c42@bad_host"),
            Err(AddressError::InvalidMachine)
        );
    }

    /// Each additional machine makes the previous selector ambiguous. The displayed selector must
    /// still identify only the first machine.
    #[test]
    fn a_machine_is_shown_by_its_name_or_the_first_id_that_only_it_has() {
        for (full, last) in [
            // A UUID with uppercase letters cannot match a machine name. In the second case, the ID
            // has no letters, so only the `id:` prefix resolves the ambiguity.
            (
                "1234abcd-1234-4123-8123-123456789012",
                "1234ABCD-1234-4123-8123-123456789012",
            ),
            (
                "12345678-1234-4123-8123-123456789012",
                "id:12345678123441238123123456789012",
            ),
        ] {
            let (short, compact) = (&full[..8], full.replace('-', ""));
            let alike = format!("{short}-2222-4222-8222-222222222222");
            let machines = [
                (full, "gpu"),
                ("734b9912-1234-4abc-8def-123456789abc", "gpu"),
                (alike.as_str(), "lab"),
                ("33333333-3333-4333-8333-333333333333", full),
                ("44444444-4444-4444-8444-444444444444", compact.as_str()),
            ]
            .map(|(machine_id, name)| MachineIdentity {
                machine_id: machine_id.into(),
                name: name.into(),
            });
            for (others, expected) in ["gpu", short, full, &compact, last].into_iter().enumerate() {
                let visible = &machines[..=others];
                let shown = selector::display_machine_selector(&machines[0], visible).unwrap();
                assert_eq!(shown, expected);
                let parsed = selector::parse_machine_selector(&shown).unwrap();
                assert!(parsed.matches(&machines[0]));
                assert!(visible[1..].iter().all(|other| !parsed.matches(other)));
            }
        }
    }

    #[test]
    fn public_agent_and_message_numbers_accept_the_legacy_hash() {
        use selector::{AddressError, AgentAddress, AgentKey, MessageAddress};

        for input in ["a42", "#a42"] {
            assert_eq!(
                selector::parse_agent_address(input),
                Ok(AgentAddress::Local(AgentKey::Number("a42")))
            );
        }
        assert_eq!(
            selector::parse_agent_address("42"),
            Err(AddressError::BareAgentNumber)
        );
        let machine = selector::parse_machine_selector("id:3f9a2c1da1").unwrap();
        for input in ["a42@id:3f9a2c1da1", "#a42@id:3f9a2c1da1"] {
            assert_eq!(
                selector::parse_agent_address(input),
                Ok(AgentAddress::Qualified {
                    agent: AgentKey::Number("a42"),
                    machine,
                    literal_name: None,
                })
            );
        }
        for input in ["m42", "#m42", "m42@id:3f9a2c1da1", "#m42@id:3f9a2c1da1"] {
            assert_eq!(
                selector::parse_message_address(input),
                Ok(MessageAddress {
                    message_id: "m42",
                    machine: input.contains('@').then_some(machine),
                })
            );
        }
    }

    /// The command line prints a17@gpu and m42@gpu; with or without `#`, they are addresses.
    #[test]
    fn printed_addresses_are_read_back() {
        assert_eq!(
            selector::parse_agent_address("\u{feff}a17@gpu\u{feff}"),
            Ok(selector::AgentAddress::Qualified {
                agent: selector::AgentKey::Number("a17"),
                machine: selector::parse_machine_selector("gpu").unwrap(),
                literal_name: None,
            })
        );
        assert_eq!(
            selector::parse_agent_address("\u{85}a17\u{85}"),
            Ok(selector::AgentAddress::Local(selector::AgentKey::Name(
                "\u{85}a17\u{85}"
            )))
        );
    }
}
