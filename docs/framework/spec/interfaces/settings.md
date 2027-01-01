# Settings

Use SET for `facade.json`, precedence and compatibility. See [security](../security.md) for trust and [startup](../lifecycle.md#start-a-cli-and-release-its-first-prompt) for launch behavior.
The shared template (`framework/crates/base/src/settings.jsonc`) and `framework/crates/drivers/src/<cli>/settings.jsonc` explain choices to users.

## Rules

| ID | Rule |
| --- | --- |
| SET-1 | WHEN a start or resume runs, THE daemon of the executing machine MUST read that home's `facade.json`, and the run MUST keep what it read. |
| SET-2 | WHEN the file is missing, THE daemon MUST write the template whole or not at all, private to the user, and MUST NOT replace a file created first by another process; IF the write fails, THEN the template's defaults MUST apply. |
| SET-3 | WHEN the file is read, THE reader MUST accept comments, trailing commas and a byte order mark, and MUST treat an empty or comment-only file as every default. |
| SET-4 | IF the top level is not one object, or holds a key other than `yolo`, `names`, `clis` and `$schema`, or a value of the wrong type, THEN THE reader MUST report a file problem. |
| SET-5 | WHILE the file has a problem as a whole, THE daemon MUST refuse every start and resume and list no CLI, saying each problem once with its line and column. IF the file is not valid JSON with comments, THEN THE daemon MUST report only the first syntax error, with its line and column. |
| SET-6 | WHEN entries are read, THE kernel MUST list the built-ins first by increasing `order` in their rule files and the added CLIs in file order; an added CLI MUST NOT read fields of another entry. |
| SET-7 | IF an entry holds a field other than the eight, THEN THE kernel MUST report it as that entry's problem, listing the fields in order. |
| SET-8 | IF an added CLI's name is blank to the eye, has a space at either end or a control character, or equals a built-in's ID or name ignoring case, THEN THE kernel MUST report a problem. |
| SET-9 | WHEN an entry has a problem, THE daemon MUST refuse starts for that entry alone, report the setting path and the value received, and list the entry even if `enabled` is `false`. WHEN reporting a received string, THE settings reader MUST show its contents only for settings with fixed choices (`yolo` and an entry's `type`, `icon` and `enabled`). It MUST report any other string as "a string". WHEN a valid entry is disabled, THE daemon MUST hide it and refuse starts for it. IF a built-in rule is invalid, THEN THE daemon MUST report the error for the built-in entry and every added entry of that type. It MUST list and select all other entries as if that built-in were absent. THE rule error MUST give the file name, line, column and full path to the key, in that order. IF the JSON reader can identify only the containing object, THEN THE error MUST give the path to that object in place of the key path. |
| SET-10 | WHEN a start builds an entry's environment, THE kernel MUST set strings, remove `null` names and expand `${env:NAME}` from the start's environment; IF `NAME` is missing, THEN the entry MUST be refused. WHEN a launch reuses the environment of that entry's CLI, THE daemon MUST take back what the entry set or removed (START-57). |
| SET-11 | WHEN an entry for a built-in CLI specifies `args`, THE kernel MUST parse the arguments as the CLI does. WHERE an option takes multiple values, THE kernel MUST treat each following argument up to the next option as a value of that option. IF an argument specifies a choice that Facade Framework manages (an option reserved by the rule, a key the CLI's driver manages for `-c` or `--config`, or the option terminator `--`), THEN THE kernel MUST report the argument's path and say "…, which Facade Framework manages. Remove this argument". IF the driver refuses an option for managed runs, THEN THE kernel MUST report the argument's path and the driver's reason. IF an argument is neither an option nor an option's value, THEN THE kernel MUST report its path. |
| SET-12 | IF an entry's or a start's `model` or `effort` is for a type that does not take it, or is blank, THEN THE daemon MUST refuse it; WHEN both give one, the start's MUST win. |
| SET-13 | IF an entry's program cannot be found, THEN THE daemon MUST name the program, the `PATH` searched and the setting to change. |
| SET-14 | WHEN an entry has `command` and no `program`, THE kernel MUST read `command` as the program; IF it has both, THEN THE kernel MUST report a conflict asking to keep `program`. |
| SET-15 | WHEN an added entry's key is now a newer built-in's ID and its type is `custom` or an earlier built-in, THE kernel MUST keep the entry's own type. |
| SET-16 | WHEN an agent resumes, THE daemon MUST use its original entry as configured now, and MUST refuse a gone, disabled, wrong or retyped entry. |
| SET-17 | THE Shell, MCP `start_agent` and the CLI lists MUST use the same entry selection and refusal. |
| SET-18 | WHERE an entry is keyed `agent`, THE kernel MUST read it as an added CLI: IF it has no valid `type`, THEN it MUST be listed as unavailable with its problem; THE kernel MUST NOT migrate it to `grok`. |
| SET-19 | WHEN the kernel reads a built-in CLI's rule file, THE kernel MUST check `format` before reading the other fields. IF `format` is missing, THEN THE kernel MUST reject the file and report the missing key and the supported version. IF `format` is present but is not a number, THEN THE kernel MUST reject the file and report that `format` must be a whole number. IF `format` is a number other than the supported version, THEN THE kernel MUST reject the file and report both versions. IF the version check fails, THEN THE kernel MUST NOT report errors in other fields. |

### Details

- (SET-2) Facade Framework leaves existing files untouched, even if they are empty. Built-in CLIs omitted from the
  template use their defaults.
- (SET-5) The entire file is also invalid if it cannot be read, if any object at any depth has a duplicate key or if
  `names` contains a blank string.
- (SET-6) A built-in CLI keeps its default for each omitted field. An added CLI with a built-in `type` uses that
  type's driver and rule file.
- (SET-9) For a setting with fixed choices, the error quotes the string value. If the string exceeds 40 characters,
  the error shows the first 40 followed by an ellipsis. For arrays and objects, the error gives only the type. Other
  strings, arrays and objects can contain credentials such as API keys, and `start_agent` can show the error to a model.
  In a rule error, `claude.json:12:3: launch.args[1]` identifies the second argument.
- (SET-10) On Windows, environment variable names are case-insensitive.
- (SET-11) A built-in CLI's `args` cannot contain positional arguments because Facade Framework supplies the task and
  working folder. A `custom` program receives `args` unchanged.
- (SET-12) `custom` and `opencode` accept neither `model` nor `effort`. `devin`, `grok`, `kimi` and `qwen` do not accept
  `effort`.
- (SET-14) Facade Extension 0.1.5 wrote `command`.
- (SET-15) The earlier built-ins are `claude`, `codex`, `agy`, `muse`, `opencode` and `pi`.
- (SET-18) Cursor's CLI used the key `agent` when it was built in. An `agent` entry with `type` set to `custom` still
  runs its own program.
- (SET-19) The rule file's `format` number increases when an older build would reject or misread the new format.

## Fields

| Setting | Value | Default |
| --- | --- | --- |
| `yolo` | `true` or `false` | `true` |
| `names` | Array of nonblank strings, each trimmed | The built-in names |
| `clis` | Object of entries by name | `{}` |
| `$schema` | String for editors; its value is not used | absent |

| Field | Value | Default |
| --- | --- | --- |
| `type` | A built-in ID (`claude`, `codex`, `agy`, `muse`, `opencode`, `pi`, `devin`, `grok`, `kiro-cli`, `qoder`, `omp`, `copilot`, `kimi`, `qwen`) or `custom` | A built-in entry uses its own ID and accepts no other, except as SET-15 allows. An added entry requires `type`. |
| `icon` | A built-in ID (`grok` for Grok Build) or one of 16 robot icons from `facade-red` to `facade-graphite` | The type's icon, or `facade-pearl` for `custom` |
| `program` | A program name or path, nonblank, without NUL | The type's program on `PATH`; required for `custom` |
| `args` | Array of strings without NUL | `[]` |
| `env` | Object mapping each variable name to a string or `null` | `{}` |
| `model` | Nonblank string, for types that take it | The CLI's own |
| `effort` | Nonblank string, for types that take it | The CLI's own |
| `enabled` | `true` or `false` | `true` |

## Not done

- No per-call or per-entry YOLO.
- No reload of running agents when the file changes.
- No migration that rewrites `command` to `program`, and none from Cursor's `agent` entry to Grok Build's `grok`.
- No API keys or provider URLs as fields: each CLI's own configuration, or `env`, holds them.

## Change guide

- A new setting or field changes a published file format. Keep older files readable (SET-14, SET-15), and change this
  page and the template together.
- Check both the CLI rule and launch code under `framework/crates/drivers/src/`. Exercise
  settings parsing, driver entries, configuration and both YOLO settings.
