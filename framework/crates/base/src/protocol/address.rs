//! Validation and formatting for Shell selectors and public MCP addresses.

pub mod mcp;
pub mod selector;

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

#[cfg(test)]
mod tests {
    use super::{mcp::*, selector};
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

    /// A name a person gives is refused exactly when a reference reads it as a number or an
    /// address (LIFE-9): every form the parsers read as something else, and no other name.
    #[test]
    fn a_name_that_reads_as_a_number_or_an_address_is_refused() {
        for name in [
            "a5",
            "#a5",
            " a5 ",
            "5",
            "c5",
            "#c5",
            "c5@gpu",
            "a5@gpu",
            "#a5@gpu",
            "Nova@gpu",
            "Nova@3f9a2c1d",
            "a5@Bad_Host",
            "c5@bad_host",
        ] {
            assert_eq!(
                selector::refused_name(name),
                Some(format!(
                    "Facade Framework treats {} as a number or an address. Choose a different name",
                    name.trim()
                )),
                "{name:?}"
            );
        }
        for name in [
            "", "  ", "c1x", "cat", "codex", "a5x", "ax", "m17", "#Nova", "Nova", "my agent",
            "@gpu", "me@",
        ] {
            assert_eq!(selector::refused_name(name), None, "{name:?}");
        }
    }

    #[test]
    fn id_selectors_are_the_shortest_that_select_one_machine() {
        let machines = [
            ("3f9a2c1d-a120-4abc-8def-123456789abc", "gpu"),
            ("3f9a2c1d-a220-4abc-8def-123456789abc", "gpu"),
            ("734b9912-1234-4abc-8def-123456789abc", "lab"),
        ]
        .map(|(machine_id, name)| MachineIdentity {
            machine_id: machine_id.into(),
            name: name.into(),
        });
        for (machine, expected) in
            machines
                .iter()
                .zip(["id:3f9a2c1da1", "id:3f9a2c1da2", "id:734b9912"])
        {
            let printed = machine_id_selector(&machine.machine_id, &machines);
            assert_eq!(printed, expected);
            let selector = parse_machine_selector(&printed).unwrap();
            assert!(selector.matches(machine));
            assert_eq!(
                machines
                    .iter()
                    .filter(|other| selector.matches(other))
                    .count(),
                1
            );
        }
        assert_eq!(
            display_machine_selector(&machines[0], &machines),
            "id:3f9a2c1da1"
        );
        assert_eq!(display_machine_selector(&machines[2], &machines), "lab");

        let numeric = "12345678-1234-4123-8123-123456789012";
        let compact = "12345678123441238123123456789012";
        let machines = [
            (numeric, "gpu"),
            ("12345678-2222-4222-8222-222222222222", "gpu"),
            ("33333333-3333-4333-8333-333333333333", numeric),
            ("44444444-4444-4444-8444-444444444444", compact),
        ]
        .map(|(machine_id, name)| MachineIdentity {
            machine_id: machine_id.into(),
            name: name.into(),
        });
        assert_eq!(
            selector::display_machine_selector(&machines[0], &machines[..3]),
            Ok(compact.into())
        );
        let explicit = selector::display_machine_selector(&machines[0], &machines).unwrap();
        assert_eq!(explicit, format!("id:{compact}"));
        let parsed = selector::parse_machine_selector(&explicit).unwrap();
        assert!(parsed.matches(&machines[0]));
        assert!(machines[1..].iter().all(|machine| !parsed.matches(machine)));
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
        let a17 = AgentAddress::Qualified {
            agent: "a17",
            machine: MachineSelector::Name("gpu"),
            literal_name: None,
        };
        assert_eq!(parse_agent_address("a17@gpu"), Ok(a17));
        assert_eq!(parse_agent_address("#a17@gpu"), Ok(a17));
        assert_eq!(
            parse_agent_address("a17@id:3f9a2c1d"),
            Ok(AgentAddress::Qualified {
                agent: "a17",
                machine: MachineSelector::IdPrefix("3f9a2c1d"),
                literal_name: None,
            })
        );
        assert_eq!(
            parse_agent_address("Pixel@gpu"),
            Ok(AgentAddress::Qualified {
                agent: "Pixel",
                machine: MachineSelector::Name("gpu"),
                literal_name: Some("Pixel@gpu"),
            })
        );
        assert_eq!(parse_agent_address("a17"), Ok(AgentAddress::Local("a17")));
        let m42 = MessageAddress {
            message_id: "m42",
            machine: Some(MachineSelector::Name("gpu")),
        };
        assert_eq!(parse_message_address("m42@gpu"), Ok(m42));
        assert_eq!(parse_message_address("#m42@gpu"), Ok(m42));
        assert_eq!(
            parse_message_address("x@gpu"),
            Err(AddressError::InvalidMessage)
        );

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
