//! Kimi Code loads its own settings and credentials. It reads MCP servers only from its user and
//! project files, so runs in the same project folder share a server entry. It reads session hooks
//! only from the person's own settings, so its session comes from the terminal (OSC 7577).

use std::path::PathBuf;

use facade_base::files::SharedFiles;
use facade_base::model::error::ErrorBody;
use facade_kernel::interface::launch::{Launch, LaunchPlan, Project, Run};

use super::Driver;
use super::tools::{add, for_launch, recover, take_out};

/// The variables of every run. The screen is read in full-screen mode and without suggestions in
/// the input box. The first message can wait for Kimi Code's servers. The last variable turns on
/// the state reports (OSC 7501).
const SETTINGS: [(&str, &str); 4] = [
    ("KIMI_CODE_TUI_FULL_SCREEN", "1"),
    ("KIMI_CODE_EXPERIMENTAL_PROMPT_PREDICTION", "0"),
    ("KIMI_MCP_STARTUP_WAIT_MS", "8000"),
    ("PI_PROGRAM_STATUS", "1"),
];

impl Launch for Driver {
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        let settings = SETTINGS.map(|(name, value)| (name.to_owned(), value.to_owned()));
        plan.env.settings.extend(settings);
        let files = for_launch(run.cwd, run.env);
        if let Ok(files) = &files {
            plan.shared_files = files.clone();
        }
        if let Some(relay) = plan.give_tools(run, |relay| files.map(|_| relay)) {
            plan.share_tools(&relay);
        }
        plan.captures = run.session_file.is_some();
        Ok(())
    }

    fn on_start(
        &self,
        project: &Project<'_>,
        shared_tools: Option<bool>,
        files: &mut SharedFiles,
    ) -> Result<Vec<String>, String> {
        match shared_tools {
            Some(true) => add(project, files.paths())?,
            Some(false) => {}
            None => recover(project.folder, files)?,
        }
        Ok(Vec::new())
    }

    fn on_end(&self, project: &Project<'_>, unused: &[PathBuf]) -> Result<(), String> {
        take_out(project, unused)
    }
}
