//! On Windows, the current build must recognize and remove shared project entries that version
//! 0.0.3 created for the same Facade home.
#![cfg(windows)]

use facade_kernel::project::{EntryFormat, ProjectEntry, recover};

/// The entry that gives the tools to the runs of `cli` in one project.
fn tools_entry(
    cli: &facade_kernel::catalog::Cli,
    program: &str,
    facade: &str,
) -> Option<ProjectEntry> {
    recover(cli, None, program, facade).entries.tools
}

#[test]
fn the_same_home_recognizes_and_removes_its_0_0_3_shared_entries() {
    let program = r"C:\test\facade-mcp.exe";
    let facade = r"C:\test\facade.exe";
    let mut formats = Vec::new();
    for cli in facade_drivers::catalog().clis() {
        let Some(current) = tools_entry(cli, program, facade) else {
            continue;
        };
        let previous = current.earlier().unwrap();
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
