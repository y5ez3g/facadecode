//! The visible changes made by the CLI's assembled launch plan.

use std::collections::BTreeMap;

use facade_base::system::env_var;
use serde_json::Value;

use super::{CommandLine, LaunchPolicy, Rule, Tools};

pub(super) struct Notes<'a> {
    rule: &'a Rule,
    environment: &'a BTreeMap<String, String>,
    policy: LaunchPolicy<'a>,
    lines: Vec<String>,
}

impl<'a> Notes<'a> {
    pub(super) fn new(
        rule: &'a Rule,
        environment: &'a BTreeMap<String, String>,
        policy: LaunchPolicy<'a>,
    ) -> Self {
        Self {
            rule,
            environment,
            policy,
            lines: Vec::new(),
        }
    }

    pub(super) fn arguments(&mut self, added: &[String]) {
        self.lines.extend(self.rule.arguments.describe_added(added));
    }

    pub(super) fn settings_arguments(&mut self, added: &[String]) {
        // OMP's merge keeps the person's config flags first and adds its own last.
        let added = if self.rule.cli == "omp" && added.len() >= 2 {
            &added[added.len() - 2..]
        } else {
            added
        };
        self.arguments(added);
    }

    pub(super) fn finish(
        mut self,
        mut command: CommandLine,
        mcp_server: Option<String>,
        settings_applied: bool,
        asked_to_capture: bool,
    ) -> CommandLine {
        self.environment_changes(&command);
        if let Some(server) = mcp_server {
            self.push(format!("Configured the {server} MCP server to start and stop agents, send and read messages, and read or type into their terminals."));
            if self.rule.cli == "claude" {
                self.push("This run's facade MCP server takes precedence over a same-name entry in the project or a parent folder.");
            }
            if self.rule.cli == "copilot" {
                self.push(
                    "Copilot omits Facade's MCP server instructions from its default system prompt.",
                );
            }
        } else if command.tools == Tools::Injected {
            self.push("Used the existing Facade MCP server from the CLI configuration.");
        }
        self.hooks(&command, settings_applied);
        if asked_to_capture && !command.captures {
            self.push("Left the CLI's settings in effect because Facade could not add native conversation reporting.");
        }
        self.files(&command);
        self.configuration(&command, settings_applied);
        self.lines.extend(command.launch_warnings.iter().cloned());
        command.launch_notes = self.lines;
        command
    }

    fn push(&mut self, message: impl Into<String>) {
        self.lines.push(message.into());
    }

    fn environment_changes(&mut self, command: &CommandLine) {
        let mut values: BTreeMap<&str, &str> = command
            .env
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        values.extend(
            command
                .launch_env
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str())),
        );
        for (name, value) in values {
            if env_var(self.environment, name) == Some(value) {
                continue;
            }
            let purpose = match name.to_ascii_uppercase().as_str() {
                "OPENCODE_CONFIG_CONTENT" => "to supply the run's MCP server and tool permissions",
                "OPENCODE_CLI_CONFIG_CONTENT" => "to load the run's session reporting plugin",
                "XDG_CONFIG_HOME" | "APPDATA" => "to load the run's private CLI configuration",
                "FACADE_DEVIN_ORIGINAL_CONFIG_HOME" => {
                    "to restore the original config directory for a child launch"
                }
                "FACADE_RUN_TOKEN" => "to authenticate the run's relay with a private credential",
                "FAKECLI_SESSION_HOOK" => "to record the test CLI's native session",
                "PI_SKIP_VERSION_CHECK" => {
                    "to skip Pi's own version check for this unattended launch. Pi may still check configured extension packages for updates"
                }
                "AGY_CLI_DISABLE_AUTO_UPDATE"
                | "DISABLE_AUTOUPDATER"
                | "COPILOT_AUTO_UPDATE"
                | "KIRO_NO_AUTO_UPDATE"
                | "MUSE_NO_AUTO_UPDATE"
                | "OPENCODE_DISABLE_AUTOUPDATE" => {
                    "to suppress startup updates or version checks for an unattended launch"
                }
                _ => "for the run's CLI configuration",
            };
            self.push(format!("Set {name} {purpose}."));
        }
    }

    fn hooks(&mut self, command: &CommandLine, settings_applied: bool) {
        let cli = self.rule.cli.as_str();
        let has_tools = command.tools == Tools::Injected;
        if cli == "pi" && has_tools {
            self.push("Added a before_agent_start hook to give the model Facade's instructions.");
        }
        if cli == "muse" && has_tools && settings_applied {
            self.push("Added a SessionStart hook to give the model Facade's instructions.");
            self.push("Added a PermissionRequest hook to approve Facade's own tools.");
        }
        if !command.captures {
            return;
        }
        match cli {
            "agy" => self.push("Added a title command to record the native conversation."),
            "agent" => self.push("Added a sessionStart hook to record the native conversation."),
            "opencode" => self.push("Added a session plugin to record the native conversation."),
            "pi" => self.push("Added a session_start hook to record the native conversation."),
            "fake" => self.push("Added a test hook to record the native conversation."),
            "omp" => {
                self.push("Added session_start, session_switch and session_branch hooks to record the native conversation.");
                self.push(
                    "Added agent and tool approval hooks to report work and permission prompts.",
                );
                if has_tools {
                    self.push(
                        "Added an MCP connection hook to quiet notices for the managed server.",
                    );
                }
            }
            _ => self.push("Added a SessionStart hook to record the native conversation."),
        }
        if cli == "qoder"
            && command.files.iter().any(|(name, contents)| {
                name == "settings.json"
                    && serde_json::from_str::<Value>(contents).is_ok_and(|settings| {
                        settings["hooks"]["UserPromptSubmit"].as_array().is_some()
                    })
            })
        {
            self.push("Added a UserPromptSubmit hook to record the native conversation after workspace trust.");
        }
    }

    fn files(&mut self, command: &CommandLine) {
        for (name, _) in &command.files {
            self.push(format!("Wrote {name} in the run's private folder. Facade removes it when the agent resumes or is removed."));
        }
        if !command.config_links.is_empty() {
            self.push(format!("Linked {} existing configuration entries into the run's private profile. Facade removes these links when the agent resumes or is removed.", command.config_links.len()));
        }
        if let Some((file, _)) = &command.workspace_file {
            self.push(format!(
                "Wrote {} in the workspace. Facade removes its copy when the run ends.",
                file.display()
            ));
        }
    }

    fn configuration(&mut self, command: &CommandLine, settings_applied: bool) {
        let cli = self.rule.cli.as_str();
        if command.tools == Tools::Injected {
            if cli == "claude" && settings_applied {
                self.push("Set disabledMcpjsonServers in the run settings so Claude uses the managed facade entry.");
            }
            let permission_applied = match cli {
                "agy" | "devin" | "omp" => settings_applied,
                "kiro-cli" => command.workspace_file.is_some(),
                "claude" | "codex" | "copilot" | "opencode" | "qoder" => true,
                _ => false,
            };
            if permission_applied {
                self.push("Configured the CLI to allow Facade's own tools for this run.");
            }
        }
        if let Some(entry) = &command.project_entry {
            self.push(format!(
                "Added Facade's facade server to {} in the workspace where it is missing. The Devin runs in this folder share it, because Devin on Windows reads MCP servers only from its own and the project's files. It holds no run's identity, so a Devin session you start there yourself sees a facade server that does not start. Facade takes it out after the last of those runs.",
                entry.file.display()
            ));
        }
        if settings_applied && cli == "omp" {
            self.push("Set mcp.shared to false so MCP servers run inside this OMP process.");
            self.push(concat!(
                "Set mcp.idleStopMinutes to 0 to disable MCP idle shutdown for this OMP run only. ",
                "All MCP servers in this process stay running while idle, including servers ",
                "you configured and servers OMP imported."
            ));
            self.push("Set paste.largeMenuThreshold to 0 so long pastes go directly into the OMP editor as attachments.");
            if command.files.iter().any(|(name, contents)| {
                name == "omp-settings.yaml"
                    && serde_json::from_str::<Value>(contents)
                        .is_ok_and(|settings| settings.get("disabledExtensions").is_some())
            }) {
                self.push(concat!(
                    "Set disabledExtensions to mcp:facade so OMP does not start the facade server ",
                    "it imports from .codex/config.toml in the starting folder, which would join as a Guest. ",
                    "This run's list replaces a disabledExtensions list in your OMP settings."
                ));
            }
        }
        if settings_applied && self.policy.unattended {
            match cli {
                "omp" => self.push("Disabled OMP's update check, automatic updates, and marketplace plugin updates for this unattended launch."),
                "devin" | "qoder" => self.push("Disabled the CLI's automatic updates in the run settings for this unattended launch."),
                _ => (),
            }
        }
        if cli == "kiro-cli" && self.rule.launch.args.iter().any(|arg| arg == "--v3") {
            self.push("With --v3, Kiro can migrate existing V2 agent profiles and create backups if automatic agent upgrades are enabled.");
        }
        if self.policy.startup_folder().is_none() {
            return;
        }
        match cli {
            "claude" if settings_applied => self.push("Configured Claude to skip the dangerous mode confirmation because YOLO is on for this unattended launch."),
            "agent" => self.push("Configured Cursor to trust the starting folder because YOLO is on for this unattended launch. For a new workspace, Cursor saves a .workspace-trusted marker in its data directory. Later Cursor sessions there inherit that trust."),
            "codex" | "kiro-cli" | "muse" => self.push("Configured the CLI to trust the starting folder because YOLO is on for this unattended launch."),
            "devin" => self.push("Bypassed Devin's workspace trust check because YOLO is on for this unattended launch."),
            "agy" | "qoder" if settings_applied => self.push("Configured the CLI to trust the starting folder in the run settings because YOLO is on for this unattended launch."),
            "pi" => self.push("Enabled Pi's startup approval option because YOLO is on for this unattended launch."),
            _ => (),
        }
        if cli == "codex" {
            self.push("Set the model migration notice overrides for this unattended YOLO launch.");
        }
    }
}
