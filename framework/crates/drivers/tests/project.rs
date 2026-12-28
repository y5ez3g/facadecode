//! The current build must recognize and remove the shared project entries that earlier versions
//! created for the same Facade home.

use facade_drivers::test_support::powershell_script;
use facade_kernel::interface::hooks::HookHost;
use facade_kernel::interface::tools::recover;
#[cfg(windows)]
use facade_kernel::interface::tools::{EntryFormat, ProjectEntry};

/// The entry that gives the tools to the runs of `cli` in one project.
#[cfg(windows)]
fn tools_entry(
    cli: &facade_kernel::interface::Cli,
    program: &str,
    facade: &str,
) -> Option<ProjectEntry> {
    let host = HookHost {
        facade,
        home: Some(r"C:\test"),
    };
    recover(cli, None, program, host).entries.tools
}

/// Returns the entry's `text` with any encoded PowerShell hook command replaced by its decoded
/// script.
fn readable(text: &str) -> String {
    let script = |part: &str| powershell_script(part.split_once("-EncodedCommand ")?.1);
    text.split('"')
        .map(|part| script(part).unwrap_or(part.into()))
        .collect::<Vec<String>>()
        .join("\"")
}

/// SEC-42, START-67: runs that 0.1.1 started keep their entries, which name no home. A new run
/// beside them shares those, and they come out once the last run ends.
#[test]
fn start_67_a_new_run_shares_the_entries_0_1_1_wrote_without_the_home() {
    let host = HookHost {
        facade: "/opt/facade",
        home: Some("/home/.facade"),
    };
    let mut files = Vec::new();
    for cli in facade_drivers::catalog().clis() {
        let entries = recover(cli, None, "/opt/facade-mcp", host).entries;
        for current in entries.tools.into_iter().chain(entries.session) {
            let file = &current.file;
            let fresh = current.add(file, None).unwrap().unwrap();
            assert!(readable(&fresh).contains("/home/.facade"), "{fresh}");
            let before = current
                .earlier()
                .next()
                .unwrap()
                .add(file, None)
                .unwrap()
                .unwrap();
            let text = readable(&before);
            assert!(!text.contains("/home/.facade"), "{text}");
            assert!(!text.contains("-EncodedCommand"), "decoded: {text}");
            assert_eq!(
                current.add(file, Some(before.as_bytes())),
                Ok(None),
                "shared"
            );
            assert!(current.take_out(before.as_bytes()).unwrap().1, "{before}");
            files.push(file.clone());
        }
    }
    let expected = [
        ".devin/mcp_config.local.json",
        ".grok/config.toml",
        ".grok/hooks/facade.json",
        ".kiro/agents/facade.json",
    ];
    files.sort();
    assert_eq!(files, expected.map(std::path::PathBuf::from));
}

#[cfg(windows)]
#[test]
fn the_same_home_recognizes_and_removes_its_0_0_3_shared_entries() {
    let program = r"C:\test\facade-mcp.exe";
    let facade = r"C:\test\facade.exe";
    let mut formats = Vec::new();
    for cli in facade_drivers::catalog().clis() {
        let Some(current) = tools_entry(cli, program, facade) else {
            continue;
        };
        let previous = current.earlier().last().unwrap();
        let format = current.format();
        formats.push(format);
        let file = &current.file;
        let original = match format {
            EntryFormat::Json => Some(br#"{"note":"mine"}"#.as_slice()),
            EntryFormat::Toml => Some(b"note = \"mine\"\n".as_slice()),
            EntryFormat::Whole => None,
        };
        let before = previous.add(file, original).unwrap().unwrap();
        assert!(before.contains("powershell.exe"));
        assert!(current.is_in(before.as_bytes()));
        assert_eq!(current.add(file, Some(before.as_bytes())), Ok(None));
        let (rest, empty) = current.take_out(before.as_bytes()).unwrap();
        assert_eq!(empty, original.is_none());
        assert_eq!(rest.contains("mine"), original.is_some());
        assert!(!rest.contains("powershell.exe"));
        let fresh = current.add(file, original).unwrap().unwrap();
        assert!(fresh.contains("--run-credential-from-env"));
        let foreign = tools_entry(cli, r"C:\other\facade-mcp.exe", facade).unwrap();
        if format == EntryFormat::Toml {
            let saved = toml::to_string(&toml::from_str::<toml::Table>(&before).unwrap()).unwrap();
            assert!(current.take_out(saved.as_bytes()).is_some());
            assert!(foreign.take_out(saved.as_bytes()).is_none());
        }
    }
    for format in [EntryFormat::Json, EntryFormat::Toml, EntryFormat::Whole] {
        assert!(formats.contains(&format), "{format:?}");
    }
}
