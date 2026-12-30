//! OSC 7577, the public Program Resume Protocol (START-16):
//! <https://www.superlogical.com/rex/docs/build/program-resume>. With it a program running in a
//! terminal says which command continues its work later. The terminal gives the program a token, and
//! only a report signed with that token counts. The reader runs nothing and opens no path.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::protocol::base64;

/// The variable that gives a program its token.
pub const TOKEN_VARIABLE: &str = "OSC7577_TOKEN";

/// How far a report's time can be from this computer's, as the protocol recommends.
const CLOCK_SKEW_SECONDS: u64 = 60;
/// A report whose `need` lists any other key is refused. Any other unknown key is skipped.
const KEYS: [&str; 7] = ["pid", "time", "mac", "argv", "cwd", "clear", "need"];

/// Reads the reports of one program. The serialized reader contains the private run token.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct ProgramResume {
    token: String,
    /// The process that sent the first valid report, and the time of its last one.
    // A fresh reader explicitly records null. Missing evidence must not reset a live reader.
    #[serde(deserialize_with = "serde::Deserialize::deserialize")]
    sender: Option<(u32, u64)>,
}

impl ProgramResume {
    /// A reader for the program that was given `token`. With an empty one it accepts nothing.
    pub fn new(token: String) -> Self {
        Self {
            token,
            sender: None,
        }
    }

    /// The first valid sender and the latest valid time, including withdrawals (START-16).
    pub fn sender(&self) -> Option<(u32, u64)> {
        self.sender
    }

    /// The command in `report`, the text after `OSC 7577 ;`. None where the report takes the last
    /// command back or is not valid.
    pub fn command(&mut self, report: &str) -> Option<Vec<String>> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
        self.read(report, now.as_secs())
    }

    fn read(&mut self, report: &str, now: u64) -> Option<Vec<String>> {
        let (body, mac) = report.rsplit_once(":mac=")?;
        if !self.signed(body, mac) {
            return None;
        }
        // The keys can come in any order. None can repeat.
        let mut keys = BTreeMap::from([("mac", mac)]);
        for pair in body.split(':') {
            let (key, value) = pair.split_once('=')?;
            let allowed = |byte: u8| byte.is_ascii_alphanumeric() || b"_.,+/=-".contains(&byte);
            if key.is_empty()
                || !key.bytes().all(|byte| byte.is_ascii_lowercase())
                || !value.bytes().all(allowed)
                || keys.insert(key, value).is_some()
            {
                return None;
            }
        }
        let key = |name| keys.get(name).copied();
        let pid = u32::try_from(positive(key("pid")?)?).ok()?;
        let time = positive(key("time")?)?;
        if time.abs_diff(now) > CLOCK_SKEW_SECONDS
            || (self.sender).is_some_and(|(sender, last)| pid != sender || time < last)
            || key("need").is_some_and(|need| need.split(',').any(|name| !KEYS.contains(&name)))
        {
            return None;
        }
        if let Some(cwd) = key("cwd")
            && !Path::new(&text(cwd)?).is_absolute()
        {
            return None;
        }
        let command = match (key("argv"), key("clear")) {
            (Some(argv), None) => Some(argv.split(',').map(text).collect::<Option<_>>()?),
            (None, Some("1")) => None,
            _ => return None,
        };
        // Only a valid report binds the sender or advances the time.
        self.sender = Some((pid, time));
        command
    }

    /// Whether `mac` is the hash of the exact `body` and the token.
    fn signed(&self, body: &str, mac: &str) -> bool {
        let digest = Sha256::digest(format!("{body}:{}", self.token));
        let expected = format!("{digest:x}");
        // Compares all characters even when the first one differs.
        let differences = (expected.bytes().zip(mac.bytes())).fold(0, |all, (a, b)| all | (a ^ b));
        !self.token.is_empty() && mac.len() == expected.len() && differences == 0
    }
}

fn positive(text: &str) -> Option<u64> {
    let digits = !text.starts_with('0') && text.bytes().all(|byte| byte.is_ascii_digit());
    digits.then(|| text.parse().ok())?
}

/// The text that `encoded` holds in Base64, with or without padding. None where it has a control
/// character.
fn text(encoded: &str) -> Option<String> {
    let mut encoded = encoded.to_owned();
    if !encoded.contains('=') {
        let whole = encoded.len().next_multiple_of(4);
        encoded.extend(std::iter::repeat_n('=', whole - encoded.len()));
    }
    let text = String::from_utf8(base64::decode(&encoded).ok()?).ok()?;
    (!text.chars().any(char::is_control)).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "unit-test-osc-token";
    const NOW: u64 = 1_800_000_000;
    /// `kimi -r <id>`, in Base64.
    const ARGV: &str =
        "argv=a2ltaQ==,LXI=,c2Vzc2lvbl8wMTllNDQ4Mi0yYmFlLTdhNDUtYjE5My1hNTY2NGMxOTgyNmE=";
    const COMMAND: [&str; 3] = ["kimi", "-r", "session_019e4482-2bae-7a45-b193-a5664c19826a"];
    /// An absolute folder, in Base64.
    const CWD: &str = if cfg!(windows) {
        "Qzovc2FuZGJveA=="
    } else {
        "L3NhbmRib3g="
    };

    fn reader() -> ProgramResume {
        ProgramResume::new(TOKEN.into())
    }

    fn sealed(body: &str) -> String {
        format!("{body}:mac={:x}", Sha256::digest(format!("{body}:{TOKEN}")))
    }

    fn signed(pid: u32, time: u64, action: &str) -> String {
        sealed(&format!("pid={pid}:time={time}:{action}"))
    }

    /// The example and its hash come from the specification. They show what the hash covers.
    #[test]
    fn the_example_in_the_specification_is_accepted() {
        let mac = "c30603369f98fef581a4098be889175b0c74f0641e49f8b25f4326cb38f97c93";
        let report = format!("pid=74877:time=1795543200:clear=1:mac={mac}");
        let mut reader = ProgramResume::new("dummy-token-replace-me".into());
        assert_eq!(reader.read(&report, 1_795_543_200), None);
        assert_eq!(reader.sender, Some((74877, 1_795_543_200)));
    }

    #[test]
    fn a_report_can_use_every_form_the_protocol_allows() {
        let (at, time) = (format!("{ARGV}:cwd={CWD}"), format!("time={NOW}"));
        for (form, report) in [
            ("plain", signed(3, NOW, &at)),
            ("order", sealed(&format!("{at}:{time}:pid=3"))),
            ("no folder", signed(3, NOW, ARGV)),
            (
                "no padding",
                signed(3, NOW, &ARGV.replace('=', "").replacen("argv", "argv=", 1)),
            ),
            ("a slow clock", signed(3, NOW - 60, &at)),
            ("a fast clock", signed(3, NOW + 60, &at)),
            ("unknown key", signed(3, NOW, &format!("{at}:later=1"))),
            ("known need", signed(3, NOW, &format!("need=cwd:{at}"))),
        ] {
            let command = reader().read(&report, NOW);
            assert_eq!(
                command.as_deref(),
                Some(&COMMAND.map(String::from)[..]),
                "{form}"
            );
        }
    }

    #[test]
    fn an_invalid_report_changes_nothing() {
        let good = signed(3, NOW, ARGV);
        assert_eq!(ProgramResume::new(String::new()).read(&good, NOW), None);
        let mut reader = reader();
        for bad in [
            good.replace("LXI=", "LXM="),
            good.replace(":mac=", ":mac=0"),
            signed(0, NOW, ARGV),
            sealed(&format!("time={NOW}:{ARGV}")),
            sealed(&format!("pid=3:{ARGV}")),
            signed(3, NOW - 61, ARGV),
            signed(3, NOW + 61, ARGV),
            signed(3, NOW, &format!("cwd={CWD}")),
            signed(3, NOW, "clear=0"),
            signed(3, NOW, "clear=1:clear=1"),
            signed(3, NOW, &format!("{ARGV}:clear=1")),
            signed(3, NOW, &format!("{ARGV}:need=cwd,later")),
            signed(3, NOW, &format!("{ARGV}:Later=1")),
            // "bad" and a NUL, Base64 that ends too early, a relative folder and no Base64 at all.
            signed(3, NOW, &ARGV.replace("a2ltaQ==", "YmFkAA==")),
            signed(3, NOW, &ARGV.replace("a2ltaQ==", "a2ltaQ=")),
            signed(3, NOW, &format!("{ARGV}:cwd=a2ltaQ==")),
            signed(3, NOW, &format!("{ARGV}:cwd=!!!!")),
        ] {
            assert_eq!(
                (reader.read(&bad, NOW), reader.sender),
                (None, None),
                "{bad}"
            );
        }
        assert!(reader.read(&signed(9, NOW, ARGV), NOW).is_some());
    }

    /// The first valid report binds the sender. Two reports can share a second.
    #[test]
    fn only_the_first_sender_counts_and_never_an_older_report() {
        let mut reader = reader();
        let mut accepts =
            |pid, time, action| reader.read(&signed(pid, time, action), NOW).is_some();
        assert!(accepts(7, NOW, ARGV));
        assert!(!accepts(7, NOW, "clear=1"));
        assert!(accepts(7, NOW, ARGV));
        assert!(!accepts(8, NOW, ARGV));
        assert!(!accepts(7, NOW + 1, "clear=1"));
        assert!(!accepts(7, NOW, ARGV));
        assert!(accepts(7, NOW + 1, ARGV));
    }
}
