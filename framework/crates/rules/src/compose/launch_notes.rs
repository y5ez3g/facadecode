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
    /// What the merged settings set, which they describe themselves.
    settings: Vec<String>,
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
            settings: Vec::new(),
        }
    }

    /// Notes on what the merged settings set, which follow the notes on the CLI's configuration.
    pub(super) fn settings(&mut self, notes: Vec<String>) {
        self.settings.extend(notes);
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
        } else if command.tools == Tools::Injected {
            self.push("Used the existing Facade Framework MCP server from the CLI configuration.");
        }
        self.hooks(&command, settings_applied);
        if asked_to_capture && !command.captures {
            self.push("Kept the CLI's settings because Facade Framework could not add CLI session reporting.");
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
                "COPILOT_CUSTOM_INSTRUCTIONS_DIRS" => {
                    "to load Facade Framework instructions for managed agents from this run's private folder"
                }
                "FACADE_RUN_TOKEN" => "to authenticate the run's relay with a private credential",
                "FAKECLI_SESSION_HOOK" => "to record the test CLI's native session",
                "GROK_PROMPT_SUGGESTIONS" => {
                    "to disable Grok Build's suggested prompts in the input box"
                }
                "GROK_CLAUDE_MCPS_ENABLED" => {
                    "to prevent Grok Build from importing a second facade server from ~/.claude.json. All MCP server imports from ~/.claude.json are disabled for this run"
                }
                "GROK_CURSOR_MCPS_ENABLED" => {
                    "to prevent Grok Build from importing a second facade server from Cursor's mcp.json. All MCP server imports from Cursor's mcp.json are disabled for this run"
                }
                "PI_SKIP_VERSION_CHECK" => {
                    "to skip Pi's version check for this run. Pi may still check configured extension packages for updates"
                }
                "AGY_CLI_DISABLE_AUTO_UPDATE"
                | "DISABLE_AUTOUPDATER"
                | "COPILOT_AUTO_UPDATE"
                | "KIRO_NO_AUTO_UPDATE"
                | "KIMI_CODE_NO_AUTO_UPDATE"
                | "MUSE_NO_AUTO_UPDATE"
                | "OPENCODE_DISABLE_AUTOUPDATE" => {
                    "to disable startup updates or version checks for this run"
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
            self.push("Added a before_agent_start hook to provide Facade Framework instructions to the model.");
        }
        if cli == "muse" && has_tools && settings_applied {
            self.push(
                "Added a SessionStart hook to provide Facade Framework instructions to the model.",
            );
            self.push("Added a PermissionRequest hook to approve Facade Framework tools.");
        }
        if !command.captures {
            return;
        }
        match cli {
            "agy" => self.push("Added a title command to track the CLI session."),
            "grok" if command.new_session.is_some() => self.push("Started a new Grok Build session with an ID assigned by Facade Framework to track the CLI session."),
            "grok" => (),
            "opencode" => self.push("Added a session plugin to track the CLI session."),
            "pi" => self.push("Added a session_start hook to track the CLI session."),
            "fake" => self.push("Added a test hook to record the native conversation."),
            "omp" => {
                self.push("Added session_start, session_switch and session_branch hooks to track the CLI session.");
                self.push(
                    "Added agent and tool approval hooks to report activity and permission requests.",
                );
                if has_tools {
                    self.push(
                        "Added an MCP connection hook to suppress notices for the managed server.",
                    );
                }
            }
            _ => self.push("Added a SessionStart hook to track the CLI session."),
        }
        if cli == "qoder"
            && command.files.iter().any(|(name, contents)| {
                name == "settings.json"
                    && serde_json::from_str::<Value>(contents).is_ok_and(|settings| {
                        settings["hooks"]["UserPromptSubmit"].as_array().is_some()
                    })
            })
        {
            self.push("Added a UserPromptSubmit hook to track the CLI session after workspace trust is accepted.");
        }
    }

    fn files(&mut self, command: &CommandLine) {
        for (name, _) in &command.files {
            self.push(format!("Wrote {name} in this run's private folder. Facade Framework removes it when the agent resumes or is removed."));
        }
    }

    fn configuration(&mut self, command: &CommandLine, settings_applied: bool) {
        let cli = self.rule.cli.as_str();
        if command.tools == Tools::Injected {
            if cli == "claude" && settings_applied {
                self.push("Set disabledMcpjsonServers for this run so Claude Code uses the managed facade entry.");
            }
            let permission_applied = match cli {
                "agy" | "devin" | "omp" => settings_applied,
                "kiro-cli" => command.project_entry.is_some(),
                "claude" | "codex" | "copilot" | "kimi" | "opencode" | "qoder" => true,
                "grok" => self.policy.yolo.is_none(),
                _ => false,
            };
            if permission_applied {
                self.push("Configured the CLI to allow Facade Framework tools for this run.");
            }
        }
        if cli == "kiro-cli" && command.project_entry.is_some() {
            self.push("Added the shared facade agent profile at .kiro/agents/facade.json where it was missing. Kiro reads agent profiles from its own and the project's folders. Sessions launched outside Facade Framework can see this profile, but its MCP server starts only in a Facade Framework run. After the last run using it in this folder ends, Facade Framework removes the file it added if it has not been changed.");
        } else if let Some(entry) = &command.project_entry {
            self.push(format!(
                "Added the facade MCP server to {} where it was missing. Runs of this CLI in this folder share the entry because the CLI reads MCP servers only from its own and the project's configuration files. The entry contains no run credentials, so its server does not start in sessions launched outside Facade Framework. After the last run using it ends, Facade Framework restores the original file if it is unchanged, or removes only its own entry from an edited file.",
                entry.file.display()
            ));
        }
        if settings_applied && cli == "omp" {
            self.push("Set mcp.shared to false so MCP servers run inside this Oh My Pi process.");
            self.push(concat!(
                "Set mcp.idleStopMinutes to 0 for this Oh My Pi run. All MCP servers in this process ",
                "stay running while idle, including configured and imported servers."
            ));
            self.push("Set paste.largeMenuThreshold to 0 so long pastes go directly into the Oh My Pi editor as attachments.");
        }
        self.lines.append(&mut self.settings);
        if settings_applied && self.policy.unattended {
            match cli {
                "omp" => self.push("Disabled Oh My Pi's update check, automatic updates, and marketplace plugin updates for this run."),
                "devin" | "qoder" => self.push("Disabled automatic CLI updates for this run."),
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
            "claude" if settings_applied => self.push("Configured Claude Code to skip the dangerous mode confirmation because YOLO is on."),
            "grok" => self.push("Configured Grok Build to trust the starting folder because YOLO is on. Grok Build saves this trust in trusted_folders.toml in its home folder, and future sessions in the starting folder inherit it."),
            "codex" | "kiro-cli" | "muse" => self.push("Configured the CLI to trust the starting folder because YOLO is on."),
            "devin" => self.push("Bypassed Devin's workspace trust check because YOLO is on."),
            "agy" | "qoder" if settings_applied => self.push("Configured the CLI to trust the starting folder for this run because YOLO is on."),
            "pi" => self.push("Enabled Pi's startup approval option because YOLO is on."),
            _ => (),
        }
        if cli == "codex" {
            self.push("Set the model migration notice overrides for this run because YOLO is on.");
        }
    }
}
