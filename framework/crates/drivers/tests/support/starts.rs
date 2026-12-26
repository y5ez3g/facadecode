//! What the tests in the CLIs' folders ask of their starts and their sessions.

use facade_base::test_folder::TestFolder;
use facade_kernel::catalog::Env;
use facade_kernel::launch::{GivenTools, LaunchOrigin, Run, plan};
use facade_kernel::mcp::Relay;
use facade_kernel::session::canonical_id;

use crate::screens::find;

/// Whether a start of `cli` by a person, with nothing configured, is given Facade Framework's tools.
pub fn given_tools(cli: &str) -> GivenTools {
    let home = TestFolder::new(&format!("start-{cli}"));
    let folder = home.join("run");
    let env =
        Env::from(["HOME", "USERPROFILE"].map(|name| (name.into(), home.to_string_lossy().into())));
    let run = Run {
        cli: find(cli),
        words: &[],
        resume: None,
        origin: LaunchOrigin::Person,
        unattended: false,
        yolo: false,
        cwd: &home,
        folder: &folder,
        env: &env,
        facade: "/opt/facade",
        session_file: Some(&folder.join("session")),
        relay: Some(Relay {
            program: "/opt/facade-mcp",
            credential: "sample-credential",
            agent: "a3",
            home: "/home/.facade",
            instructions: "You are Facade agent #a3.",
        }),
    };
    plan(&run, || true).unwrap().tools
}

/// Which of `texts` `cli` takes as one of its session IDs.
pub fn session_ids<'a>(cli: &str, texts: &[&'a str]) -> Vec<&'a str> {
    let cli = find(cli);
    let mut taken = texts.to_vec();
    taken.retain(|text| canonical_id(cli, text).as_deref() == Some(*text));
    taken
}
