//! The MCP server entry that Devin runs share in a project folder. Devin reads server entries only
//! from user and project configuration files. The driver adds the shared entry alongside the
//! person's own entries in `.devin/mcp_config.local.json`. The entry does not identify a run. Devin
//! passes its environment, including the run credential, to each server it starts.

use std::fs;
use std::io::ErrorKind;

use facade_base::files::replace_file;
use facade_kernel::interface::launch::Project;
use facade_kernel::interface::mcp::{SERVER, launcher};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};

/// The project's personal MCP file, which holds the shared server entry.
pub(super) const PROJECT_FILE: &str = ".devin/mcp_config.local.json";

/// Builds the shared server entry for the relay `program` in the Facade home `home`.
pub(super) fn shared_server(program: &str, home: &str) -> Value {
    let (command, args) = launcher(program);
    json!({ "command": command, "args": args, "env": { "FACADE_HOME": home } })
}

/// Whether `server` matches the shared entry for `program` and `home`. Also accepts the entry
/// without a home path because runs started by 0.1.0 or 0.1.1 may still use it (SEC-42, START-67).
pub(super) fn is_shared(server: &Value, program: &str, home: &str) -> bool {
    let mut ours = shared_server(program, home);
    *server == ours || {
        ours.as_object_mut().map(|ours| ours.shift_remove("env"));
        *server == ours
    }
}

/// Adds the shared server entry to the project file if it is missing. On failure, leaves the file
/// unchanged and returns `Err` with the reason.
pub(super) fn add(project: &Project<'_>) -> Result<(), String> {
    let file = project.folder.join(PROJECT_FILE);
    if file.is_symlink() {
        return Err(format!(
            "{} is a symbolic link. The link was left unchanged. Facade Framework tools are unavailable for this run",
            file.display()
        ));
    }
    let bytes = match fs::read(&file) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(format!("Could not read {}: {error}", file.display())),
    };
    let added = with_server(bytes.as_deref(), project)
        .map_err(|why| {
            format!(
                "{} {why}. The configuration was left unchanged. Facade Framework tools are unavailable for this run",
                file.display()
            )
        })?;
    let Some(text) = added else {
        return Ok(());
    };
    file.parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| replace_file(&file, text.as_bytes()))
        .map_err(|error| format!("{} could not be written: {error}", file.display()))
}

/// Removes the shared server entry and preserves the person's settings. Deletes the file if it
/// contained only the shared entry.
pub(super) fn take_out(project: &Project<'_>) -> Result<(), String> {
    let file = project.folder.join(PROJECT_FILE);
    if file.is_symlink() {
        return Ok(());
    }
    let bytes = match fs::read(&file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "could not read {} to take the facade server out of it: {error}",
                file.display()
            ));
        }
    };
    let changed = match without_server(&bytes, project) {
        None => return Ok(()),
        Some(rest) if rest.is_empty() => fs::remove_file(&file).map(|()| {
            // Remove the folder only if it is empty. Skip symbolic links because Windows can delete
            // a link even when its target is not empty.
            let folder = file.parent().filter(|folder| !folder.is_symlink());
            let _ = folder.map(fs::remove_dir);
        }),
        Some(rest) => replace_file(&file, rest.as_bytes()),
    };
    changed.map_err(|error| {
        format!(
            "could not take the facade server out of {}: {error}",
            file.display()
        )
    })
}

/// Inserts the shared server entry into the file contents in `bytes`, or builds a new file if
/// `bytes` is `None`. Preserves the original text byte for byte. Returns `Ok(None)` if the entry is
/// already present.
fn with_server(
    bytes: Option<&[u8]>,
    project: &Project<'_>,
) -> Result<Option<String>, &'static str> {
    const UNREADABLE: &str = "is not a plain JSON object that Facade Framework can update without losing existing content";
    let server = shared_server(project.facade_mcp, project.home);
    let Some(bytes) = bytes else {
        return Ok(Some(format!("{{{}}}\n", member(&server, false, true))));
    };
    let config: Map<String, Value> = serde_json::from_slice(bytes).map_err(|_| UNREADABLE)?;
    let servers = match config.get("mcpServers") {
        None => None,
        Some(Value::Object(servers)) => Some(servers),
        Some(_) => return Err("has an mcpServers value that is not an object"),
    };
    match servers.and_then(|servers| servers.get(SERVER)) {
        None => {}
        Some(theirs) if is_shared(theirs, project.facade_mcp, project.home) => return Ok(None),
        Some(_) => {
            return Err(
                "defines a facade server that does not match this Facade Framework installation",
            );
        }
    }
    let (text, top, in_servers) = places(bytes).ok_or(UNREADABLE)?;
    let last = servers.unwrap_or(&config).is_empty();
    let member = member(&server, in_servers.is_some(), last);
    let (before, after) = text.split_at(in_servers.unwrap_or(top));
    Ok(Some(format!("{before}{member}{after}")))
}

/// Returns the text in `bytes` without the shared server entry. An empty string means the file can
/// be deleted. Returns `None` if the file has no matching entry.
fn without_server(bytes: &[u8], project: &Project<'_>) -> Option<String> {
    let mut config: Map<String, Value> = serde_json::from_slice(bytes).ok()?;
    let servers = config.get_mut("mcpServers")?.as_object_mut()?;
    if !is_shared(servers.get(SERVER)?, project.facade_mcp, project.home) {
        return None;
    }
    let server = shared_server(project.facade_mcp, project.home);
    if let Some((text, top, in_servers)) = places(bytes) {
        for (at, within) in [(Some(top), false), (in_servers, true)] {
            let Some((before, after)) = at.map(|at| text.split_at(at)) else {
                continue;
            };
            for last in [false, true] {
                let Some(after) = after.strip_prefix(&*member(&server, within, last)) else {
                    continue;
                };
                let rest = format!("{before}{after}");
                // If someone appended a member after the server entry, removing the entry could
                // leave a stray comma.
                if serde_json::from_str::<Map<String, Value>>(&rest).is_ok() {
                    return Some(if rest == "{}\n" { String::new() } else { rest });
                }
            }
        }
    }
    // The file was reformatted or an earlier version wrote the entry. Remove the server by key.
    servers.shift_remove(SERVER);
    if servers.is_empty() && config.len() == 1 {
        return Some(String::new());
    }
    Some(format!("{:#}\n", Value::Object(config)))
}

/// Returns the JSON text in `bytes` and the byte offsets just inside the opening braces of the
/// outer object and, if present, `mcpServers`. Returns `None` if `mcpServers` appears more than
/// once in the outer object.
fn places(bytes: &[u8]) -> Option<(&str, usize, Option<usize>)> {
    #[derive(Deserialize)]
    struct Config<'a> {
        #[serde(borrow, rename = "mcpServers")]
        servers: Option<&'a RawValue>,
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let config: Config = serde_json::from_str(text).ok()?;
    let at = |part: &str| part.as_ptr() as usize - text.as_ptr() as usize + 1;
    let servers = config.servers.map(|servers| at(servers.get()));
    Some((text, at(text.trim_start()), servers))
}

/// Formats `server` as the first member of `mcpServers`. If `within` is false, includes the
/// enclosing `mcpServers` member too. If `last` is true, omits the trailing comma.
fn member(server: &Value, within: bool, last: bool) -> String {
    match (within, last) {
        (true, true) => format!("\n    \"{SERVER}\": {server}\n  "),
        (true, false) => format!("\n    \"{SERVER}\": {server},"),
        (false, true) => format!("\n  \"mcpServers\": {{\"{SERVER}\": {server}}}\n"),
        (false, false) => format!("\n  \"mcpServers\": {{\"{SERVER}\": {server}}},"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{built_in, by_system, link_folder, project, scratch, write};

    /// START-39, SEC-42. Devin runs in the same folder share a server entry. After the last run
    /// ends, the file matches the original byte for byte. Cleanup removes any file and folder
    /// created for the entry.
    #[test]
    fn the_server_goes_in_beside_the_person_s_and_comes_out() {
        let devin = built_in("devin");
        for theirs in [
            None,
            Some("{}"),
            Some("{ \"mcpServers\": {} }"),
            Some("{\"note\":\"{\\\"mcpServers\\\": {\"}"),
            Some(
                "{\n\t\"mcpServers\": {\n\t\t\"db\": { \"command\": \"db\" }\n\t},\n\t\"note\": 1\n}\n",
            ),
            Some("{\r\n  \"mcpServers\": {\r\n    \"db\": {}\r\n  }\r\n}\r\n"),
        ] {
            let folder = scratch("devin-in-and-out");
            let (project, file) = (project(&folder), folder.join(PROJECT_FILE));
            assert_eq!(devin.on_start(&project, false), Ok(Vec::new()));
            assert!(!folder.join(".devin").exists(), "a run without the tools");
            if let Some(theirs) = theirs {
                write(file.clone(), theirs);
            }
            for _ in 0..2 {
                assert_eq!(devin.on_start(&project, true), Ok(Vec::new()));
            }
            let text = fs::read_to_string(&file).unwrap();
            let mut config: Value = serde_json::from_str(&text).unwrap();
            let server = config["mcpServers"]["facade"].take();
            assert_eq!(server, shared_server("/opt/facade-mcp", "/home/.facade"));
            assert_eq!(text.matches("--run-credential").count(), 1, "{text}");
            // The daemon cleans up again at each start. By then the file is the person's alone.
            for _ in 0..2 {
                assert_eq!(devin.on_end(&project, 0), Ok(()));
                assert_eq!(fs::read_to_string(&file).ok().as_deref(), theirs);
                assert_eq!(folder.join(".devin").exists(), theirs.is_some());
            }
        }
    }

    /// START-69. If the person adds settings or reformats the file while Devin is running, cleanup
    /// removes only the shared server entry.
    #[test]
    fn a_file_changed_meanwhile_loses_only_the_server() {
        let devin = built_in("devin");
        let folder = scratch("devin-changed");
        let (project, file) = (project(&folder), folder.join(PROJECT_FILE));
        write(file.clone(), "{\"mcpServers\": {}}");
        devin.on_start(&project, true).unwrap();
        let shared = fs::read_to_string(&file).unwrap();
        let grown = shared.replace("\n  }}", ",\n    \"db\": {}\n  }, \"note\": 1}");
        assert_ne!(grown, shared);
        let grown: Value = serde_json::from_str(&grown).unwrap();
        let mut left = grown.clone();
        left["mcpServers"].as_object_mut().unwrap().remove("facade");
        for text in [grown.to_string(), format!("{grown:#}\n")] {
            fs::write(&file, &text).unwrap();
            assert_eq!(devin.on_start(&project, true), Ok(Vec::new()));
            assert_eq!(fs::read_to_string(&file).unwrap(), text);
            assert_eq!(devin.on_end(&project, 0), Ok(()));
            let text = fs::read_to_string(&file).unwrap();
            assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), left);
        }
    }

    /// SEC-42, START-67. A new run reuses the server entry that 0.1.1 wrote without a Facade home
    /// path. The driver removes the entry after the last run ends.
    #[test]
    fn start_67_a_new_run_shares_the_server_that_0_1_1_wrote() {
        let devin = built_in("devin");
        let server = by_system(
            r#"{"command":"/bin/sh","args":["-c","token=$FACADE_RUN_TOKEN\nunset FACADE_RUN_TOKEN\ncase $token in *[!0-9a-f]*) exit 1;; ????????????????????????????????????????????????????????????????) ;; *) exit 1;; esac\nif [ -n \"$token\" ]; then exec \"$1\" --run-credential \"$token\"; fi\nexec \"$1\"","facade-mcp","/opt/facade-mcp"]}"#,
            r#"{"command":"/opt/facade-mcp","args":["--run-credential-from-env"]}"#,
        );
        let folder = scratch("devin-0-1-1");
        let (project, file) = (project(&folder), folder.join(PROJECT_FILE));
        for (before, left) in [
            (format!("{{\"mcpServers\":{{\"facade\":{server}}}}}"), None),
            (
                format!("{{\"note\":1,\"mcpServers\":{{\"facade\":{server}}}}}"),
                Some(json!({ "note": 1, "mcpServers": {} })),
            ),
        ] {
            write(file.clone(), &before);
            assert_eq!(devin.on_start(&project, true), Ok(Vec::new()));
            assert_eq!(fs::read_to_string(&file).unwrap(), before);
            assert_eq!(devin.on_end(&project, 0), Ok(()));
            let text = fs::read_to_string(&file).ok();
            assert_eq!(text.map(|text| serde_json::from_str(&text).unwrap()), left);
        }
    }

    /// START-69, SEC-42. If the driver cannot add the server entry, it leaves the file unchanged
    /// and returns the reason. This includes a file with an edited `facade` entry.
    #[test]
    fn a_file_that_cannot_take_the_server_stays_as_it_is() {
        let devin = built_in("devin");
        let plain = "is not a plain JSON object that Facade Framework can update without losing existing content";
        let theirs =
            "defines a facade server that does not match this Facade Framework installation";
        let changed = shared_server("/opt/facade-mcp", "/home/another");
        let changed = json!({ "mcpServers": { "facade": changed } }).to_string();
        for (text, why) in [
            (&*changed, theirs),
            (r#"{"mcpServers":{"facade":{"command":"mine"}}}"#, theirs),
            (
                r#"{"mcpServers":[]}"#,
                "has an mcpServers value that is not an object",
            ),
            ("{ // a comment\n}", plain),
            ("[]", plain),
            ("", plain),
        ] {
            let folder = scratch("devin-refused");
            let (project, file) = (project(&folder), folder.join(PROJECT_FILE));
            write(file.clone(), text);
            let why = format!(
                "{} {why}. The configuration was left unchanged. Facade Framework tools are unavailable for this run",
                file.display()
            );
            assert_eq!(devin.on_start(&project, true), Err(why));
            assert_eq!(devin.on_end(&project, 0), Ok(()));
            assert_eq!(fs::read_to_string(&file).unwrap(), text);
        }
    }

    /// If the driver cannot read the file, the run gets no tools. Cleanup returns an error for the
    /// daemon to log because the server entry may still be present.
    #[test]
    fn a_file_that_cannot_be_read_is_reported() {
        let folder = scratch("devin-unread");
        let (project, file) = (project(&folder), folder.join(PROJECT_FILE));
        fs::create_dir_all(&file).unwrap();
        let (error, file) = (fs::read(&file).unwrap_err(), file.display());
        assert_eq!(
            built_in("devin").on_start(&project, true),
            Err(format!("Could not read {file}: {error}"))
        );
        assert_eq!(
            built_in("devin").on_end(&project, 0),
            Err(format!(
                "could not read {file} to take the facade server out of it: {error}"
            ))
        );
    }

    /// START-69. If the parent folder is a symbolic link, cleanup preserves the link even when the
    /// target folder is empty.
    #[test]
    fn a_link_in_place_of_the_folder_stays() {
        let devin = built_in("devin");
        let folder = scratch("devin-linked-folder");
        let (project, link) = (project(&folder), folder.join(".devin"));
        let theirs = folder.join("theirs");
        fs::create_dir(&theirs).unwrap();
        link_folder(&theirs, &link);
        assert_eq!(devin.on_start(&project, true), Ok(Vec::new()));
        assert_eq!(fs::read_dir(&theirs).unwrap().count(), 1);
        assert_eq!(devin.on_end(&project, 0), Ok(()));
        assert!(link.is_symlink());
        assert_eq!(fs::read_dir(&theirs).unwrap().count(), 0);
    }

    /// START-69. If the project file is a symbolic link, the driver leaves the link and its target
    /// intact, even if the target already contains the shared server entry.
    #[cfg(unix)]
    #[test]
    fn a_link_in_place_of_the_file_stays() {
        let devin = built_in("devin");
        let shared = crate::test_support::shared_texts("devin", "/opt/facade").concat();
        for theirs in ["{}", &shared] {
            let folder = scratch("devin-link");
            let (project, file) = (project(&folder), folder.join(PROJECT_FILE));
            let target = folder.join("theirs.json");
            write(target.clone(), theirs);
            fs::create_dir(folder.join(".devin")).unwrap();
            std::os::unix::fs::symlink(&target, &file).unwrap();
            let why = format!(
                "{} is a symbolic link. The link was left unchanged. Facade Framework tools are unavailable for this run",
                file.display()
            );
            let (started, ended) = (devin.on_start(&project, true), devin.on_end(&project, 0));
            assert!(file.is_symlink(), "the link to {theirs:?} is gone");
            assert_eq!(fs::read_to_string(target).unwrap(), theirs);
            assert_eq!((started, ended), (Err(why), Ok(())));
        }
    }

    #[cfg(unix)]
    #[test]
    fn sec_43_the_server_starts_only_with_a_run_s_credential() {
        crate::test_support::starts_only_a_run_s_relay("devin", PROJECT_FILE, "/mcpServers/facade");
    }
}
