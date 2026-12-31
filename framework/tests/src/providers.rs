//! What CLIs keep on disk and read at their start, as their own sources write and read it: the test
//! CLI stands in for a CLI with these, and scenarios save native sessions with them.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, ensure};
use facade_base::program_resume::TOKEN_VARIABLE;
use serde_json::{Value, json};

use crate::*;

/// The project file whose `[mcp_servers.facade]` Grok Build's runs in a folder share.
const GROK_PROJECT_ENTRY: &str = ".grok/config.toml";
/// The Facade Framework plugin in the folder Oh My Pi's run names with `--plugin-dir`.
const OMP_PLUGIN: &str = "omp-facade";
/// The session-reporting extension Oh My Pi's run names with `--extension`.
const OMP_EXTENSION: &str = "facade-omp.mjs";

/// Where Antigravity reads a run's plugin in a workspace root.
pub const AGY_PLUGIN: &str = ".agents/plugins/facaderun";
/// The workspace root in an Antigravity run's private folder that holds the run's plugin.
pub const AGY_PLUGIN_ROOT: &str = "agy-plugin";
/// The variable that names the settings file of a Qwen Code run.
pub const QWEN_SETTINGS: &str = "QWEN_CODE_SYSTEM_SETTINGS_PATH";

/// A CLI the test CLI stands in for, reading what its run was given as that CLI does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Native {
    Devin,
    Grok,
    Kiro,
    Qoder,
    Omp,
    Kimi,
    Qwen,
}

/// How a run has its CLI report its session.
pub enum Reporter {
    /// Commands of its session-start hooks, for a shell.
    Shell(Vec<String>),
    /// Programs of its session-start hooks, each with its arguments.
    Programs(Vec<Vec<String>>),
    /// The file the run's extension writes.
    File(PathBuf),
    /// The terminal, with the token that signs each report (OSC 7577).
    Terminal(String),
}

impl Native {
    pub fn of(cli: &str) -> Option<Native> {
        Some(match cli {
            "devin" => Native::Devin,
            "grok" => Native::Grok,
            "kiro-cli" => Native::Kiro,
            "qoder" => Native::Qoder,
            "omp" => Native::Omp,
            "kimi" => Native::Kimi,
            "qwen" => Native::Qwen,
            _ => return None,
        })
    }

    /// The option that resumes the session named after it.
    pub fn resume_option(self) -> &'static str {
        match self {
            Native::Devin | Native::Grok | Native::Qoder | Native::Qwen => "--resume",
            Native::Kiro => "--resume-id",
            Native::Omp | Native::Kimi => "--session",
        }
    }

    /// The option that gives a new session the ID Facade Framework picked.
    pub fn new_session_option(self) -> Option<&'static str> {
        match self {
            Native::Grok => Some("-s"),
            Native::Qoder | Native::Qwen => Some("--session-id"),
            Native::Devin | Native::Kiro | Native::Omp | Native::Kimi => None,
        }
    }

    /// The Facade Framework server this run's configuration gives the CLI, as `mcpServers.facade`: from the
    /// plugin, settings file or agent the CLI's arguments name, and from nowhere else.
    pub fn mcp_settings(
        self,
        arguments: &[String],
        home: &Path,
        user: &Path,
        cwd: &Path,
    ) -> anyhow::Result<Option<Value>> {
        let given = |option: &str| option_value(arguments, option).map(Path::new);
        let settings = match self {
            Native::Omp => {
                let Some(plugin) = given("--plugin-dir") else {
                    return Ok(None);
                };
                let plugin = in_run_folder(plugin, home)?;
                ensure!(
                    plugin.file_name().is_some_and(|name| name == OMP_PLUGIN),
                    "{} is not Facade's plugin",
                    plugin.display()
                );
                let manifest = json_file(&plugin.join(".claude-plugin/plugin.json"))?;
                ensure!(
                    manifest["name"].is_string() && manifest.get("mcpServers").is_none(),
                    "the manifest names the plugin and leaves its servers to .mcp.json: {manifest}"
                );
                json_file(&plugin.join(".mcp.json"))?
            }
            Native::Grok => {
                // The project's entry, which the runs in the folder share.
                let file = cwd.join(GROK_PROJECT_ENTRY);
                if !file.is_file() {
                    return Ok(None);
                }
                let text = std::fs::read_to_string(&file)
                    .with_context(|| format!("reading {}", file.display()))?;
                let config: toml::Value = toml::from_str(&text)
                    .with_context(|| format!("{} is not TOML", file.display()))?;
                let Some(server) = config
                    .get("mcp_servers")
                    .and_then(|servers| servers.get("facade"))
                else {
                    return Ok(None);
                };
                let mut server = serde_json::to_value(server)?;
                // Grok Build fills `${NAME}` in a server's variables from its own environment, and
                // leaves a variable it does not have as the literal text.
                if let Some(env) = server.get_mut("env").and_then(Value::as_object_mut) {
                    for value in env.values_mut() {
                        if let Some(name) = value
                            .as_str()
                            .and_then(|text| text.strip_prefix("${")?.strip_suffix('}'))
                            && let Ok(set) = std::env::var(name)
                        {
                            *value = json!(set);
                        }
                    }
                }
                json!({ "mcpServers": { "facade": server } })
            }
            Native::Devin => {
                // The entry the Devin runs in the project share, which holds no run's identity.
                let file = cwd.join(".devin/mcp_config.local.json");
                if !file.is_file() {
                    return Ok(None);
                }
                json_file(&file)?
            }
            Native::Kimi => {
                // The entry the Kimi Code runs in the project share.
                let file = cwd.join(".kimi-code/mcp.json");
                if !file.is_file() {
                    return Ok(None);
                }
                let server = &json_file(&file)?["mcpServers"]["facade_managed"];
                json!({ "mcpServers": { "facade": server } })
            }
            Native::Qoder | Native::Qwen => {
                let Some(file) = given("--mcp-config") else {
                    return Ok(None);
                };
                json_file(&in_run_folder(file, home)?)?
            }
            Native::Kiro => {
                let Some(agent) = kiro_agent(arguments, user, cwd)? else {
                    return Ok(None);
                };
                let name = agent["name"].as_str().context("the agent's name")?;
                json!({ "mcpServers": { "facade": agent["mcpServers"][name] } })
            }
        };
        Ok(Some(settings))
    }

    /// What reports the run's session, from the same configuration.
    pub fn reporter(
        self,
        arguments: &[String],
        home: &Path,
        user: &Path,
        cwd: &Path,
    ) -> anyhow::Result<Option<Reporter>> {
        let given = |option: &str| option_value(arguments, option).map(Path::new);
        Ok(match self {
            Native::Omp => omp_report_file(arguments, home)?.map(Reporter::File),
            Native::Kimi => std::env::var(TOKEN_VARIABLE).ok().map(Reporter::Terminal),
            Native::Devin => match given("--config") {
                Some(file) => {
                    let settings = json_file(&in_run_folder(file, home)?)?;
                    Some(Reporter::Shell(
                        grouped_hooks(&settings["hooks"]["SessionStart"])
                            .filter_map(|hook| Some(hook["command"].as_str()?.to_string()))
                            .collect(),
                    ))
                }
                None => None,
            },
            Native::Qoder => match given("--settings") {
                Some(file) => Some(Reporter::Programs(start_programs(file, home)?)),
                None => None,
            },
            Native::Qwen => match std::env::var_os(QWEN_SETTINGS) {
                Some(file) => Some(Reporter::Programs(start_programs(Path::new(&file), home)?)),
                None => None,
            },
            Native::Grok => {
                let file = cwd.join(".grok/hooks/facade.json");
                if file.is_file() {
                    let settings = json_file(&file)?;
                    Some(Reporter::Shell(
                        grouped_hooks(&settings["hooks"]["SessionStart"])
                            .filter_map(|hook| Some(hook["command"].as_str()?.to_string()))
                            .collect(),
                    ))
                } else {
                    None
                }
            }
            Native::Kiro => kiro_agent(arguments, user, cwd)?.map(|agent| {
                Reporter::Shell(
                    agent["hooks"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|hook| hook["trigger"] == "SessionStart")
                        .filter_map(|hook| Some(hook["action"]["command"].as_str()?.to_string()))
                        .collect(),
                )
            }),
        })
    }

    /// What the CLI gives its session-start hooks on their input, or None where it runs none.
    pub fn hook_input(
        self,
        id: &str,
        source: &str,
        cwd: &Path,
        transcript: Option<&Path>,
    ) -> Option<Value> {
        Some(match self {
            Native::Devin | Native::Kiro | Native::Grok => json!({
                "hook_event_name": "SessionStart", "session_id": id, "source": source,
            }),
            Native::Qoder => json!({
                "hook_event_name": "SessionStart", "session_id": id, "source": source,
                "transcript_path": transcript?, "cwd": cwd, "model": "Auto",
            }),
            Native::Qwen => json!({
                "hook_event_name": "SessionStart", "session_id": id, "source": source,
                "transcript_path": transcript?, "cwd": cwd, "model": "test model",
            }),
            Native::Omp | Native::Kimi => return None,
        })
    }

    /// The file the CLI saves session `id` in, where it names it as it reports it.
    pub fn names_its_file(self) -> bool {
        matches!(self, Native::Qoder | Native::Omp | Native::Qwen)
    }

    /// What the CLI adds to that file for a message and its answer, where it is new or not.
    pub fn saved(self, id: &str, text: &str, cwd: &Path, new: bool) -> String {
        let at = "2026-11-23T00:00:00.000Z";
        match self {
            Native::Qoder => {
                qoder_record(id, "user", text, cwd) + &qoder_record(id, "assistant", "ok", cwd)
            }
            Native::Qwen => {
                qwen_record(id, "user", text, cwd) + &qwen_record(id, "assistant", "ok", cwd)
            }
            _ => {
                let head = match new {
                    true => omp_session_head(id, cwd, "", at),
                    false => String::new(),
                };
                let (user, answer) = (
                    omp_message(1, "user", text, at),
                    omp_message(2, "assistant", "ok", at),
                );
                format!("{head}{user}{answer}")
            }
        }
    }

    /// The placeholder the CLI shows for paste `number` of `text`, where it shows one. Oh My Pi's,
    /// Kimi Code's, Qoder's and Qwen Code's sizes are their sources'; Grok Build's are as recorded
    /// from 2.0.6. Kiro's are the test's own choice, so that both a paste shown whole and a
    /// placeholder are tried.
    pub fn placeholder(self, number: usize, text: &str) -> Option<String> {
        let lines = text.split('\n').count();
        // JavaScript's length: UTF-16 code units.
        let length = text.encode_utf16().count();
        match self {
            Native::Omp if lines > 10 => Some(format!("[Paste #{number}, +{lines} lines]")),
            Native::Omp if length > 1000 => Some(format!("[Paste #{number}, {length} chars]")),
            Native::Qoder if lines > 5 => Some(format!("[Pasted Text: {lines} lines]")),
            Native::Qoder if length > 500 => Some(format!("[Pasted Text: {length} chars]")),
            Native::Grok if text.len() > 10_000 => {
                Some(format!("[Pasted: {} KB]", text.len() / 1000))
            }
            // A final line break starts no line.
            Native::Grok if text.lines().count() >= 4 => {
                Some(format!("[Pasted: {} lines]", text.lines().count()))
            }
            Native::Kimi if lines > 10 => Some(format!("[paste #{number} +{lines} lines]")),
            Native::Kimi if length > 1000 => Some(format!("[paste #{number} {length} chars]")),
            Native::Qwen if lines > 10 || length > 1000 => {
                Some(format!("[Pasted Content {} chars]", text.chars().count()))
            }
            Native::Kiro if lines > 5 => Some(format!("[paste #{number} +{lines} lines]")),
            Native::Kiro if length > 500 => Some(format!("[paste #{number} {length} chars]")),
            _ => None,
        }
    }

    /// What stands before the first row of the input; its other rows start under its text.
    pub fn prompt(self, yolo: bool) -> &'static str {
        match self {
            Native::Devin => "❭ ",
            Native::Grok => "❯ ",
            Native::Kiro => "› ",
            Native::Qwen if yolo => "  * ",
            Native::Qwen => "  > ",
            Native::Qoder if yolo => " * ",
            Native::Qoder => " > ",
            Native::Omp => " ",
            Native::Kimi => "> ",
        }
    }

    /// Whether the input stands between two rules.
    pub fn has_rules(self) -> bool {
        matches!(
            self,
            Native::Devin | Native::Qoder | Native::Omp | Native::Qwen
        )
    }

    /// The dim words an empty input shows.
    pub fn empty_words(self) -> &'static str {
        match self {
            Native::Devin => "Ask Devin to build features, fix bugs, or work on your code",
            Native::Kiro => "ask a question or describe a task ↵",
            Native::Qoder | Native::Qwen => "Type your message or @path/to/file",
            _ => "",
        }
    }
}

fn json_file(file: &Path) -> anyhow::Result<Value> {
    let text =
        std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    serde_json::from_str(&text).with_context(|| format!("{} is not JSON", file.display()))
}

/// The programs of the session-start hooks in the settings `file` of a run, each with its arguments.
pub fn start_programs(file: &Path, home: &Path) -> anyhow::Result<Vec<Vec<String>>> {
    let settings = json_file(&in_run_folder(file, home)?)?;
    let mut programs = Vec::new();
    for hook in grouped_hooks(&settings["hooks"]["SessionStart"]) {
        let mut words: Vec<String> =
            serde_json::from_value(hook["args"].clone()).context("the hook's arguments")?;
        words.insert(0, hook["command"].as_str().context("a command")?.into());
        programs.push(words);
    }
    Ok(programs)
}

/// The hooks of each group of an event.
fn grouped_hooks(event: &Value) -> impl Iterator<Item = &Value> {
    event
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|group| group["hooks"].as_array().into_iter().flatten())
        .filter(|hook| hook["type"] == "command")
}

/// The agent from the workspace's `.kiro/agents` that `--agent` selects, or the saved profile
/// when a resume names none. START-60: Kiro V3 lets a resume select another agent.
pub fn kiro_agent(arguments: &[String], user: &Path, cwd: &Path) -> anyhow::Result<Option<Value>> {
    let name = match (
        option_value(arguments, "--agent"),
        option_value(arguments, "--resume-id"),
    ) {
        (Some(agent), _) => Some(agent.to_string()),
        (None, Some(id)) => {
            let session = json_file(&kiro_session(user, id).join("session.json"))?;
            session["agentMode"].as_str().map(str::to_string)
        }
        (None, None) => None,
    };
    let Some(name) = name else { return Ok(None) };
    let mut found = Vec::new();
    for entry in std::fs::read_dir(cwd.join(".kiro/agents"))? {
        let agent = json_file(&entry?.path())?;
        if agent["name"] == name {
            found.push(agent);
        }
    }
    ensure!(found.len() == 1, "{} agents are named {name}", found.len());
    Ok(found.pop())
}

/// The folder of Kiro's session `id` in the home `user`.
pub fn kiro_session(user: &Path, id: &str) -> PathBuf {
    user.join(".kiro/sessions/0123456789abcdef").join(id)
}

/// The folder of Grok Build's session `id`, as its unified build keeps it.
pub fn grok_session(user: &Path, id: &str) -> PathBuf {
    user.join(".grok/agent-host/sessions").join(id)
}

/// Writes Grok Build's record of session `id` of `cwd`: once a prompt was sent in it, its update
/// time, any title and its store, as Grok Build 2.0.6 keeps them; before that, its start alone.
pub fn save_grok_session(user: &Path, id: &str, cwd: &Path, title: Option<&str>, sent: bool) {
    let folder = grok_session(user, id);
    let mut meta = json!({ "workspacePaths": [cwd], "createdAtMs": 1795392000000u64 });
    if sent {
        meta["updatedAtMs"] = json!(1795392000000u64);
    }
    if let Some(title) = title {
        meta["title"] = json!(title);
    }
    std::fs::create_dir_all(&folder).expect("the session's folder");
    let store = folder.join("session.sqlite");
    if sent && !store.is_file() {
        std::fs::File::create(store).expect("the session's store");
    }
    std::fs::write(folder.join("meta.json"), meta.to_string()).expect("the session's record");
}

/// Saves Kiro's session `id` of `cwd`, named `title` and started with `agent`, if it is not there.
pub fn save_kiro_session(user: &Path, id: &str, cwd: &Path, title: &str, agent: Option<&str>) {
    let folder = kiro_session(user, id);
    if folder.is_dir() {
        return;
    }
    let at = "2026-11-23T00:00:00.000Z";
    let mut session = json!({
        "id": id, "workspacePaths": [cwd], "title": title, "createdAt": at, "lastModifiedAt": at,
    });
    if let Some(agent) = agent {
        session["agentMode"] = json!(agent);
    }
    std::fs::create_dir_all(&folder).expect("the session's folder");
    std::fs::write(folder.join("session.json"), session.to_string()).expect("the session");
    std::fs::write(folder.join("messages.jsonl"), "{}\n").expect("its messages");
}

/// Saves the state of Kimi Code's session `id` of `cwd`, named `title`, as Kimi Code 2.11.1 keeps
/// it.
pub fn save_kimi_session(user: &Path, id: &str, cwd: &Path, title: &str) {
    let folder = user
        .join(".kimi-code/sessions/wd_project_0123456789ab")
        .join(id);
    let state = json!({
        "cwd": cwd, "title": title, "lastPrompt": "the last prompt", "archived": false,
        "updatedAt": 1795392000000u64,
    });
    std::fs::create_dir_all(&folder).expect("the session's folder");
    std::fs::write(folder.join("state.json"), state.to_string()).expect("the session");
}

/// A record of a Qoder transcript.
pub fn qoder_record(id: &str, role: &str, text: &str, cwd: &Path) -> String {
    let record = json!({
        "type": role, "sessionId": id, "cwd": cwd, "timestamp": "2026-11-23T00:00:00.000Z",
        "isSidechain": false,
        "message": { "role": role, "content": [{ "type": "text", "text": text }] },
    });
    format!("{record}\n")
}

/// A record of a Qwen Code transcript, as Qwen Code 0.35.0 keeps it.
pub fn qwen_record(id: &str, role: &str, text: &str, cwd: &Path) -> String {
    let speaker = if role == "user" { "user" } else { "model" };
    let record = json!({
        "type": role, "sessionId": id, "cwd": cwd, "timestamp": "2026-11-23T00:00:00.000Z",
        "message": { "role": speaker, "parts": [{ "text": text }] },
    });
    format!("{record}\n")
}

/// Saves Qwen Code's session `id` of `cwd`, named `name` where it has a name, as Qwen Code 0.35.0
/// keeps it.
pub fn save_qwen_session(user: &Path, id: &str, cwd: &Path, name: &str) {
    let path = cwd.to_string_lossy();
    let path = if cfg!(windows) {
        path.to_lowercase()
    } else {
        path.into_owned()
    };
    let project: String = path
        .encode_utf16()
        .map(|unit| match u8::try_from(unit) {
            Ok(byte) if byte.is_ascii_alphanumeric() => char::from(byte),
            _ => '-',
        })
        .collect();
    let folder = user.join(".qwen/projects").join(project).join("chats");
    let mut text = qwen_record(id, "user", "the first prompt", cwd);
    text += &qwen_record(id, "assistant", "the answer", cwd);
    if !name.is_empty() {
        let title = json!({
            "type": "system", "subtype": "custom_title", "sessionId": id, "cwd": cwd,
            "timestamp": "2026-11-23T00:00:00.000Z",
            "systemPayload": { "customTitle": name, "titleSource": "manual" },
        });
        text += &format!("{title}\n");
    }
    std::fs::create_dir_all(&folder).expect("the project's folder");
    std::fs::write(folder.join(format!("{id}.jsonl")), text).expect("the session");
}

/// The value after the last `option` in `arguments`.
pub fn option_value<'a>(arguments: &'a [String], option: &str) -> Option<&'a str> {
    let at = arguments.iter().rposition(|word| word == option)?;
    arguments.get(at + 1).map(String::as_str)
}

/// `path`, which a run was given, once it is known to lie in a run folder of the Facade home `home`.
pub fn in_run_folder(path: &Path, home: &Path) -> anyhow::Result<PathBuf> {
    let real = path
        .canonicalize()
        .with_context(|| format!("the run names {}, which is not there", path.display()))?;
    ensure!(
        real.starts_with(home.join("framework/runs").canonicalize()?),
        "{} lies outside the run folders",
        path.display()
    );
    Ok(real)
}

/// The session file Oh My Pi's extension in `arguments` reports to: the constant its first line
/// holds. The test CLI runs no JavaScript; it writes there what the extension writes.
pub fn omp_report_file(arguments: &[String], home: &Path) -> anyhow::Result<Option<PathBuf>> {
    let Some(extension) = option_value(arguments, "--extension") else {
        return Ok(None);
    };
    let extension = in_run_folder(Path::new(extension), home)?;
    ensure!(
        extension
            .file_name()
            .is_some_and(|name| name == OMP_EXTENSION),
        "{} is not Facade's extension",
        extension.display()
    );
    let source = std::fs::read_to_string(&extension)?;
    let file = source
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("const reportFile = ")?.strip_suffix(';'))
        .context("the extension's first line names no report file")?;
    let file: PathBuf = serde_json::from_str(file).context("the extension's report file")?;
    in_run_folder(file.parent().context("the report file's folder")?, home)?;
    Ok(Some(file))
}

/// The head of an Oh My Pi session file: the 256-byte line that holds the session's name, then the
/// header.
pub fn omp_session_head(id: &str, cwd: &Path, name: &str, at: &str) -> String {
    let slot = |pad: &str| {
        let slot = json!({ "type": "title", "v": 1, "title": name, "updatedAt": at, "pad": pad });
        format!("{slot}\n")
    };
    let room = 256 - slot("").len();
    let header = json!({ "type": "session", "version": 3, "id": id, "timestamp": at, "cwd": cwd });
    format!("{}{header}\n", slot(&" ".repeat(room)))
}

/// The head of an Oh My Pi session file from before its name had a line of its own.
pub fn omp_legacy_session_head(id: &str, cwd: &Path, name: &str, at: &str) -> String {
    let header = json!({
        "type": "session", "version": 3, "id": id, "title": name, "timestamp": at, "cwd": cwd,
    });
    format!("{header}\n")
}

/// An Oh My Pi session entry of a message by `role`.
pub fn omp_message(entry: u32, role: &str, text: &str, at: &str) -> String {
    let parent = (entry > 1).then(|| format!("{:08x}", entry - 1));
    let message = json!({
        "type": "message", "id": format!("{entry:08x}"), "parentId": parent, "timestamp": at,
        "message": { "role": role, "content": [{ "type": "text", "text": text }] },
    });
    format!("{message}\n")
}

/// The hook lines in `text` that run Facade Framework's launcher `facade`: each whole command as a CLI's
/// settings hold it, the string it stands in or its line.
#[cfg(windows)]
pub fn hook_lines(text: &str, facade: &Path) -> Vec<String> {
    // Inside a JSON string, as the CLIs' files hold them: quoted for Git Bash ('…', Claude Code's
    // hooks) or for cmd.exe (\"…\"), each `\` of the path written `\\`. The line comes back as the
    // shell reads it.
    let path = facade.display().to_string().replace('\\', "\\\\");
    let mut lines = Vec::new();
    let encoded = "powershell.exe -NoProfile -NonInteractive -EncodedCommand ";
    for (start, _) in text.match_indices(encoded) {
        let end = start
            + encoded.len()
            + text[start + encoded.len()..]
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '/' | '='))
                .count();
        let command = &text[start..end];
        if powershell_script(command)
            .is_some_and(|script| script.contains(&facade.display().to_string()))
        {
            lines.push(command.to_string());
        }
    }
    for marker in [
        format!("'{path}' hook "),
        format!("'{path}' 'hook' "),
        format!("\\\"{path}\\\" hook "),
    ] {
        for (at, _) in text.match_indices(&marker) {
            // A string ends at a quote no `\` escapes, or at the end of its line.
            let unescaped_quote = |i: usize| {
                text.as_bytes()[i] == b'\n'
                    || (text.as_bytes()[i] == b'"' && text.as_bytes()[i - 1] != b'\\')
            };
            let start = (1..at)
                .rev()
                .find(|&i| unescaped_quote(i))
                .map_or(0, |i| i + 1);
            let end = (at + 1..text.len())
                .find(|&i| unescaped_quote(i))
                .unwrap_or(text.len());
            lines.push(text[start..end].replace("\\\"", "\"").replace("\\\\", "\\"));
        }
    }
    lines
}

/// The lines in `text` that run `facade` as a hook, each whole between the quotes or line ends
/// around it.
#[cfg(unix)]
pub fn hook_lines(text: &str, facade: &Path) -> Vec<String> {
    let marker = format!("'{}' hook ", facade.display());
    let bounds = |c: char| c == '"' || c == '\n';
    text.match_indices(&marker)
        .map(|(at, _)| {
            let start = text[..at].rfind(bounds).map_or(0, |bound| bound + 1);
            let end = text[at..].find(bounds).map_or(text.len(), |end| at + end);
            text[start..end].trim().to_string()
        })
        .collect()
}

/// Every file under `folder`, at any depth; none where it does not exist.
pub fn files_under(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .flatten()
        .flat_map(|entry| {
            if entry.path().is_dir() {
                files_under(&entry.path())
            } else {
                vec![entry.path()]
            }
        })
        .collect()
}

/// The shell of `home` that runs the hook command `hook` as `cli` does. On Windows Codex's session
/// uses PowerShell, and so does Copilot for the command its hook has for it; Antigravity gives its
/// plugin's hooks to cmd.exe as written; Muse Code's hooks and Antigravity's title command go to
/// `%COMSPEC% /C` as one argument, quoted the standard way.
#[cfg(windows)]
pub fn hook_shell(home: &TestHome, cli: &str, hook: &str) -> Command {
    let script = powershell_script(hook).unwrap_or_default();
    let title = hook.contains(" hook title ") || script.contains("'hook' 'title' ");
    let comspec = std::env::var_os("COMSPEC").unwrap_or_else(|| "cmd.exe".into());
    let powershell = powershell();
    let (program, words, raw): (&std::ffi::OsStr, Vec<&str>, Option<String>) = match cli {
        "claude" | "copilot" if !hook.starts_with("& ") => {
            (SH.as_str().as_ref(), vec!["-c", hook], None)
        }
        _ if cli == "codex" || hook.starts_with("& ") => (
            powershell.as_os_str(),
            vec!["-NoProfile", "-Command", hook],
            None,
        ),
        "agy" if !title => (
            &comspec,
            vec!["/d", "/s", "/c"],
            Some(format!("\"{hook}\"")),
        ),
        _ => (&comspec, vec!["/C", hook], None),
    };
    let mut shell = home.command(program);
    shell.args(words);
    if let Some(raw) = raw {
        std::os::windows::process::CommandExt::raw_arg(&mut shell, raw);
    }
    shell
}

/// The shell of `home` that runs the hook command `hook`.
#[cfg(unix)]
pub fn hook_shell(home: &TestHome, _cli: &str, hook: &str) -> Command {
    let mut shell = home.command(SH.as_str());
    shell.args(["-c", hook]);
    shell
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Oh My Pi overwrites the name in place, so its line always takes the same bytes.
    #[test]
    fn an_omp_session_s_name_line_takes_256_bytes_whatever_it_holds() {
        for name in ["", "fix the build", "修复 👩‍💻 构建"] {
            let head = omp_session_head("id", Path::new("/p"), name, "2026-11-23T00:00:00.000Z");
            assert_eq!(head.find('\n'), Some(255), "{head}");
        }
    }
}
