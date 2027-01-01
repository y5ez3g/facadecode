# Set up another API

Configure a provider for one CLI in `facade.json`. For VS Code behavior use [client rules](vscode/rules.md).
For precedence and validation see [Framework settings](../../framework/spec/interfaces/settings.md).

## Using another API

Facade Extension has no settings for CLIs, providers or keys. To run a CLI against another API, add an entry for it to
`facade.json`, under a name of your own and with the CLI's `type`, holding the variables and arguments the CLI reads as
its own configuration (SET-6, SET-10 to SET-12). New Agent lists the entry beside the built-in CLIs
(PICK-18), and Edit in facade.json opens the file (CMD-11); Facade Framework's
template there holds the commented examples `Claude · Other`, `Codex · Other` and `Aider`.

A key written in the file is stored there in plain text; `${env:NAME}` keeps it out
(SET-10). A start from this window on this machine comes with the
editor's terminal environment (TAB-39).

**Claude Code** speaks only Anthropic's API, so the service needs an Anthropic-compatible address:

```json
{
  "clis": {
    "Claude · work": {
      "type": "claude",
      "model": "my-large-model",
      "env": {
        "ANTHROPIC_BASE_URL": "https://api.example.com/anthropic",
        "ANTHROPIC_AUTH_TOKEN": "${env:WORK_API_KEY}",
        "ANTHROPIC_API_KEY": null,
        "ANTHROPIC_DEFAULT_OPUS_MODEL": "my-large-model",
        "ANTHROPIC_DEFAULT_SONNET_MODEL": "my-large-model",
        "ANTHROPIC_DEFAULT_HAIKU_MODEL": "my-small-model"
      }
    }
  }
}
```

| Value | Why |
| --- | --- |
| `model` | The model the agent starts with (SET-12) |
| `ANTHROPIC_BASE_URL` | The service's Anthropic-compatible address |
| `ANTHROPIC_AUTH_TOKEN` | The service's key, here read from `WORK_API_KEY` |
| `ANTHROPIC_API_KEY: null` | Removes an Anthropic key set elsewhere, so Claude Code neither uses it nor sends it to the service |
| The three default-model variables | Claude Code asks for models in three tiers; each must name a model the service has |

For a model Claude Code does not know, the template's `Claude · Other` also sets `CLAUDE_CODE_MAX_CONTEXT_TOKENS` to
the model's context window; set it again when you change models. See START-25
for how the Claude Code driver handles a `--settings` option in `args`.

**Codex** chooses where requests go through a model provider, which the service must serve with the OpenAI Responses
API. An entry can define one in its arguments, as the template's `Codex · Other` does, with no other file:

```json
{
  "clis": {
    "Codex · Other": {
      "type": "codex",
      "model": "my-model",
      "args": [
        "-c", "model_provider=provider",
        "-c", "model_context_window=1000000",
        "-c", "model_providers.provider.name=Provider",
        "-c", "model_providers.provider.base_url=https://api.example.com/v1",
        "-c", "model_providers.provider.wire_api=responses",
        "-c", "model_providers.provider.env_key=PROVIDER_API_KEY"
      ],
      "env": { "PROVIDER_API_KEY": "${env:WORK_API_KEY}" }
    }
  }
}
```

| Option | What it does |
| --- | --- |
| `model_provider=provider` | Selects the provider the next options define; `provider` is only its name |
| `model_context_window` | The model's context window in tokens; set it to your model's |
| `model_providers.provider.name` | The provider's display name |
| `model_providers.provider.base_url` | The service's OpenAI-compatible address |
| `model_providers.provider.wire_api=responses` | The Responses API format |
| `model_providers.provider.env_key` | The variable Codex reads the key from: its name, never its value, is in the arguments |

These options apply to this entry's agents alone; nothing is written to Codex's configuration. With `env_key` the key
is in the agent's environment, where Codex's shell snapshots may copy it. A Codex profile whose provider runs a
command for its key keeps it out of the environment instead:

```json
{ "clis": { "Codex · work": { "type": "codex", "args": ["--profile", "work"] } } }
```

The profile is Codex's own file `work.config.toml` in its home folder, `~/.codex` by default:

```toml
model_provider = "work"
model = "my-model"

[model_providers.work]
name = "Work API"
base_url = "https://api.example.com/v1"
wire_api = "responses"

[model_providers.work.auth]
command = "cat"
args = ["/absolute/path/to/private-key-file"]
```

The command prints the key; `cat` works on macOS and Linux, and Windows needs a command of its own. Codex refuses
`auth` together with `env_key`, `experimental_bearer_token` or `requires_openai_auth` in one provider. A key file the
command reads is still readable by the agent.

**Other CLIs** keep their own provider settings, sign-in and prompts:

| Type | Where another API is set | In the entry |
| --- | --- | --- |
| `agy` | Antigravity's own sign-in and settings | `"args": ["--settings", "/path/to/agy-settings.json"]`, merged with Facade Framework's (START-28) |
| `muse` | `--base-url` for the provider's address; `muse auth` stores the key | `"args": ["--base-url", "https://api.example.com/v1"]` |
| `pi` | The provider's key variable and a `provider/model` model | `"model": "openrouter/my-model", "env": {"OPENROUTER_API_KEY": "${env:WORK_API_KEY}"}` |
| `opencode` | OpenCode's own `opencode.json`, or `OPENCODE_CONFIG` | `"env": {"OPENCODE_CONFIG": "/path/to/opencode.json"}` |
| `custom` | The program's own arguments and environment | `"args": ["--config", "/path/to/program.json"]` |

Which arguments an entry may hold is SET-11's: give a model as
`model`, not as an option of the CLI's.
