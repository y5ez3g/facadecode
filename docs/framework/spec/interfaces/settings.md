# Settings

## Guide

`facade.json` in the Facade home holds a machine's settings for Facade Framework: YOLO, the pool of agent names and
the CLI entries, which edit the built-in CLIs or add others, including bare programs. This document is the file's
contract: where it is, how it is created, every field, how it is validated, and how older files keep working,
among them files written for Facade Extension 0.1.5. What YOLO allows is in [security](../security.md); how a start
uses an entry is in [startup](../startup.md). The file Facade Framework writes when there is none is the template
[`settings.jsonc`](../../../../framework/crates/base/src/settings.jsonc), which holds the defaults and
explains each built-in.

```mermaid
flowchart TD
  F["facade.json"] -->|missing| T["write the template once"]
  F --> P{"read as JSON with comments"}
  P -->|file problem| X["every start, resume and CLI list refused, with each problem's line and column"]
  P --> E["entries: built-ins first, then added CLIs in file order"]
  E -->|entry problem| Y["only that entry refused"]
  E -->|"enabled: false"| H["hidden; starts refused"]
  E --> S["start, resume, cli.list, start_agent"]
```

Each launch reads the settings of the machine it runs on when it starts or resumes; a running agent keeps what it
read. Nothing rewrites an existing file.

### Rules

1. **SET-1** Each Facade home has one settings file, `facade.json` at its root. A start or resume reads the file of
   the machine it runs on at that moment; a running agent keeps the settings it started with.
2. **SET-2** A missing file is written once from the template: whole or not at all, readable by its user alone,
   never over a file another process made first. If it cannot be written, the template's defaults apply. An
   existing file, even an empty one, is never rewritten. The template can leave a built-in out, which then has its
   defaults.
3. **SET-3** The file is JSON with comments and trailing commas; a byte order mark is ignored. An empty file, or one
   with only spaces or comments, means every default.
4. **SET-4** The top level is one object with up to four settings: `yolo`, `names`, `clis` and `$schema`.
5. **SET-5** A problem with the file as a whole blocks every start, resume and CLI list. Each problem is reported with
   the file, line and column; an unreadable file gives its real reason. If the file is not valid JSON with comments,
   Facade Framework reports only the first syntax error, with its line and column.
6. **SET-6** A key of `clis` that is a built-in's ID edits that built-in: what the entry leaves out keeps the
   built-in's default. Any other key adds a CLI, which runs by the rule of the built-in its `type` names, or as a
   bare program with type `custom`. Entries never borrow from each other. Built-ins appear first, in the
   `order` set by their rule files, followed by added CLIs in settings file order.
7. **SET-7** An entry has up to eight fields: `type`, `icon`, `program`, `args`, `env`, `model`, `effort` and
   `enabled`. Any other field is a problem.
8. **SET-8** An added CLI's name needs a visible character, no space at either end, no control character, and must
   differ from every built-in's ID and display name, ignoring case.
9. **SET-9** A problem in an entry disables only that entry, and is said by its setting path, such as
   `clis["Codex · work"].args[2]`, and the value it received there: a number, `true`, `false` and `null` as
   written, and a string, an array or an object as "a string", "an array" or "an object". Only a setting whose
   values are a fixed list (`yolo`, `type`, `icon`, `enabled`) shows the string it received, quoted and cut with an
   ellipsis after 40 characters. Problems come before `enabled`: a disabled
   entry with a problem is still listed with it; a valid disabled entry is hidden and refuses starts. Only a faulty
   build can contain an invalid built-in rule. The daemon lists the affected built-in after the built-ins with valid
   rules. The daemon reports the same error for the built-in entry and each added entry of that type. The
   error gives the rule file name, line, column and full path to the key, in that order. For example,
   `claude.json:12:3: launch.args[1]` identifies the second item in the argument list. If the JSON reader can
   identify only the containing object, the error gives the path to that object.
10. **SET-10** In `env`, a string sets a variable, `null` removes it and an absent name inherits it.
    `${env:NAME}` inside a value reads `NAME` from the environment the start comes with; a missing `NAME` makes the
    entry unusable. On Windows names compare without case. What `env` sets or removes is for the entry's own CLI
    alone: an agent that CLI starts, from its tools or its terminal, gets those variables back as START-57 says.
11. **SET-11** `args` are literal strings added to the CLI's command line, with no shell or expansion. For a built-in
    type, they are read as the CLI reads them: an option that takes several values, as Copilot's `--excluded-tools`,
    takes each argument up to the next option. An option that overrides Facade Framework's own choices or that the
    driver refuses for managed runs is a problem. A positional argument is also a problem because Facade Framework
    supplies the task and working folder. A `custom` program gets its `args` unchanged.
12. **SET-12** `model` and `effort` are kept only for types that take them from Facade Framework; `custom` and
    `opencode` take neither, and Devin and Grok Build (`grok`) take no effort. A start's own model or effort wins over
    the entry's; a blank value is a problem.
13. **SET-13** `program` is a name looked up on the run's `PATH`, or a path; without it the type's own program is
    used. A `custom` entry needs one. A program that cannot be found is reported with the `PATH` searched and the
    setting to change.
14. **SET-14** An entry's `command` is read as `program`, as files written for Facade Extension 0.1.5 have it. An
    entry with both keys reports a conflict and asks to keep `program`.
15. **SET-15** An added entry whose name a newer built-in now uses (for example `grok` or `kiro-cli`) keeps its own
    type when that type is `custom` or one of the earlier built-ins: `claude`, `codex`, `agy`, `muse`, `opencode`
    or `pi`.
16. **SET-16** A resume runs the entry its agent started with, with the entry's current program, arguments and
    environment. A resume whose entry is gone, turned off, wrong or of another type is refused.
17. **SET-17** The Shell's start and resume, MCP `start_agent` and the CLI lists of `facade status` and
    `list_agents` use the same reading, validation and refusal.
18. **SET-18** Cursor's CLI (`agent`) is no longer built in, and nothing migrates its entry: Grok Build (`grok`)
    takes its place among the built-ins and in the template. A `clis.agent` entry now adds a CLI named `agent`, so
    one that edited Cursor's (no `type`, or `"type": "agent"`) is one unavailable entry with its problem, and one of
    type `custom` still runs its own program.
19. **SET-19** Each built-in CLI's rule file starts with `format`, a whole number that identifies the format
    version. The kernel checks it before reading the other fields. If the version is unsupported, the kernel
    reports only the version it found and the one this build supports. It skips further checks, including
    checks for unknown keys. The version increases whenever a change would cause an earlier build to reject or
    misinterpret a rule file.

### Top-level settings

| Setting | Value | Default | Meaning |
| --- | --- | --- | --- |
| `yolo` | `true` or `false` | `true` | Each CLI's no-approval mode and reach of every agent, or each CLI's own approvals and the agent's own creation tree ([security](../security.md)) |
| `names` | Array of nonblank strings, each trimmed | The template's built-in names | Names for agents started without one |
| `clis` | Object of entries by name | `{}` | Edits built-ins or adds CLIs |
| `$schema` | String | absent | Editor metadata; its value is not used |

### Entry fields

| Field | Value | Default |
| --- | --- | --- |
| `type` | A built-in ID (`claude`, `codex`, `agy`, `muse`, `opencode`, `pi`, `devin`, `grok`, `kiro-cli`, `qoder`, `omp`, `copilot`) or `custom` | A built-in's own key: that type, and no other. An added CLI: required |
| `icon` | A built-in ID (`grok` for Grok Build), or one of 16 robots `facade-red` … `facade-graphite` | The type's icon; `facade-pearl` for `custom` |
| `program` | A program name or path, nonblank, without NUL | The type's program on `PATH`; required for `custom` |
| `args` | Array of strings without NUL | `[]` |
| `env` | Object of variable names to a string or `null` | `{}` |
| `model` | Nonblank string, for types that take it | The CLI's own |
| `effort` | Nonblank string, for types that take it | The CLI's own |
| `enabled` | `true` or `false` | `true` |

### Problems

| Scope | Problems | Effect |
| --- | --- | --- |
| The file | Unreadable; not JSON with comments; a key twice in one object, at any depth; the root not an object; an unknown top-level key; a wrong type for `yolo`, `names`, `clis` or `$schema`; a `names` member that is not a string or is blank | No start, resume or CLI list on this machine |
| One entry | A bad name; not an object; an unknown field; a wrong type or value; a missing or changed `type`; a `custom` entry without `program`; a refused argument; a `model` or `effort` the type does not take; a missing `${env:…}` variable; a program that cannot be found | That entry only |

### Older files

| Written by | What it holds | How it reads now |
| --- | --- | --- |
| Facade Extension 0.1.5 | `"command": "..."` in an entry | As `program`; the file is left as it is |
| Any version | Both `command` and `program` | A problem in that entry: keep `program` |
| A version before a CLI became built in | An added entry named like the new built-in, with type `custom` or an earlier built-in | Keeps its own type and program |
| A version with Cursor's CLI built in | `clis.agent` editing Cursor's entry, or `"type": "agent"` | An added CLI named `agent` with a problem: `clis.agent.type is missing. Set it to one of: …`, or `… must be one of …; received "agent"`; listed as unavailable. Nothing migrates to `grok` |

### Scenarios

- You write `{"yolo": false, "clis": {"pi": {"enabled": false}}}`. New agents use each CLI's own approvals, and Pi
  no longer appears among the CLIs you can start.
- You write `{"clis": {"aider": {"type": "custom", "program": "aider", "args": ["--model", "sonnet"]}}}` and run
  `facade start aider`. Facade Framework runs `aider --model sonnet` in a terminal and adds only the environment
  every run gets (START-1).
- Your file still has `{"clis": {"tool": {"type": "custom", "command": "my tool"}}}` from Facade Extension 0.1.5.
  `facade start tool` runs `my tool`.
- You write `{"yolo": "false"}`. Every start fails with `facade.json` line 1's problem: `yolo must be true or false;
  received "false"`.
- You give `clis.codex.args` the value `[42]`. Codex starts are refused with the path `clis.codex.args[0]`; Claude
  still starts.

### Why it works this way

- One file per home and machine: a remote start uses the settings of the machine it runs on, where its programs and
  keys are.
- Problems name the path and show the value received, so a person finds what they wrote, except a string of a
  free-form setting: values there can be keys and tokens, and problems reach models through `start_agent`.
- A bad entry disables only itself, so one mistake does not stop every CLI.
- The file is never rewritten, so comments and formatting a person wrote stay theirs.

### Not done

- No per-call or per-entry YOLO.
- No reload of running agents when the file changes.
- No migration that rewrites `command` to `program`, and none from Cursor's `agent` entry to Grok Build's `grok`.
- No API keys or provider URLs as fields: each CLI's own configuration, or `env`, holds them.

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| SET-1 | WHEN a start or resume runs, THE daemon of the executing machine MUST read that home's `facade.json`, and the run MUST keep what it read. | `framework/crates/base/src/settings.rs` `settings_file`, `read` | `framework/tests/tests/configuration.rs` `facade_home_selects_only_its_own_settings_and_agents`; `framework/tests/tests/yolo.rs` `each_launch_reads_yolo_from_the_settings_file_and_keeps_it_for_its_run` | implemented |
| SET-2 | WHEN the file is missing, THE daemon MUST write the template whole or not at all, private to the user, and MUST NOT replace a file created first by another process; IF the write fails, THEN the template's defaults MUST apply. | `framework/crates/base/src/settings.rs` `create_missing`, `TEMPLATE` | `framework/crates/base/src/settings.rs` `a_missing_file_holds_every_default_and_an_unreadable_one_says_why` | implemented |
| SET-3 | WHEN the file is read, THE reader MUST accept comments, trailing commas and a byte order mark, and MUST treat an empty or comment-only file as every default. | `framework/crates/base/src/settings.rs` `parse` | `framework/crates/base/src/settings.rs` `a_file_of_nothing_holds_every_default`, `the_settings_read_as_the_file_says_with_comments_and_trailing_commas` | implemented |
| SET-4 | IF the top level is not one object, or holds a key other than `yolo`, `names`, `clis` and `$schema`, or a value of the wrong type, THEN THE reader MUST report a file problem. | `framework/crates/base/src/settings.rs` `parse`, `SETTINGS`, `read_names` | `framework/crates/base/src/settings.rs` `each_whole_file_problem_is_said_with_where_it_is`; `framework/tests/tests/configuration.rs` `schema_is_metadata_and_a_non_string_schema_blocks_launch` | implemented |
| SET-5 | WHILE the file has a problem as a whole, THE daemon MUST refuse every start and resume and list no CLI, saying each problem once with its line and column. IF the file is not valid JSON with comments, THEN THE daemon MUST report only the first syntax error, with its line and column. | `framework/crates/base/src/settings.rs` `parse`, `for_each_repeated_key`, `location_in` | `framework/tests/tests/configuration.rs` `a_file_wrong_as_a_whole_lists_no_cli_and_says_its_problems_once`; `framework/crates/base/src/settings.rs` `a_key_twice_in_one_object_is_a_problem_at_any_depth`, `problems_are_placed_as_the_editor_places_them` | implemented |
| SET-6 | WHEN entries are read, THE kernel MUST list the built-ins first by increasing `order` in their rule files and the added CLIs in file order; an added CLI MUST NOT read fields of another entry. | `framework/crates/drivers/build.rs`, `framework/crates/kernel/src/interface/entries.rs` `read`, `Entry::read` | `framework/crates/drivers/tests/entries.rs` `every_built_in_in_order_then_the_added_clis_in_the_file_s_order`, `an_added_cli_stands_alone` | implemented |
| SET-7 | IF an entry holds a field other than the eight, THEN THE kernel MUST report it as that entry's problem, listing the fields in order. | `framework/crates/kernel/src/interface/entries.rs` `FIELDS`, `Reader::fill` | `framework/crates/drivers/tests/entries.rs` `an_entry_s_fields_as_written`, `a_value_of_the_wrong_kind_is_said_by_its_place_and_kind_in_the_order_read` | implemented |
| SET-8 | IF an added CLI's name is blank to the eye, has a space at either end or a control character, or equals a built-in's ID or name ignoring case, THEN THE kernel MUST report a problem. | `framework/crates/kernel/src/interface/entries.rs` `Reader::check_name` | `framework/crates/drivers/tests/entries.rs` `a_name_is_seen_has_no_space_at_either_end_no_control_character_and_is_no_built_in_s`; `framework/tests/tests/configuration.rs` `a_name_of_the_editor_s_spaces_alone_is_blank` | implemented |
| SET-9 | WHEN an entry has a problem, THE daemon MUST refuse only that entry's starts, name the setting path and the value received, showing a string only for a fixed-choice setting, and list it even when `enabled` is false; WHEN a valid entry is disabled, THE daemon MUST hide it and refuse its starts. IF a built-in rule is invalid, THEN THE daemon MUST report the error for the built-in entry and every added entry of that type and MUST list and select all other entries as it would if that built-in were absent. THE rule error MUST give the file name, line, column and full path to the key, in that order. IF the JSON reader can identify only the containing object, THEN THE error MUST give the path to that object in place of the key path. | `framework/crates/kernel/src/interface/entries.rs` `read`, `select`, `Entry::listed` | `framework/tests/tests/configuration.rs` `an_entry_wrong_or_turned_off_refuses_its_own_starts_alone`, `a_turned_off_entry_that_is_wrong_is_listed_with_what_is_wrong`; `framework/crates/drivers/tests/entries.rs` `one_entry_wrong_leaves_the_others_and_a_program_s_args_are_its_own`; `framework/crates/kernel/src/interface/mod.rs` `set_9_a_rule_that_cannot_be_read_takes_out_its_own_cli_alone`, `set_9_an_error_in_a_rule_file_names_its_key_and_place` | implemented |
| SET-10 | WHEN a start builds an entry's environment, THE kernel MUST set strings, remove `null` names and expand `${env:NAME}` from the start's environment; IF `NAME` is missing, THEN the entry MUST be refused. WHEN a launch reuses the environment of that entry's CLI, THE daemon MUST take back what the entry set or removed (START-57). | `framework/crates/kernel/src/interface/entries.rs` `Reader::env`; `framework/crates/kernel/src/interface/entries.rs` `Entry::environment`, `Entry::problems_with`; `framework/crates/kernel/src/interface/environment.rs` `entry_changes()` | `framework/crates/drivers/tests/entries.rs` `an_entry_s_env_reads_the_environment_it_starts_with`; `framework/tests/tests/configuration.rs` `an_agent_starts_agents_with_its_own_environment`, `framework/tests/tests/yolo/launch.rs` `codex_agents_a_driver_starts_get_the_daemon_s_codex_home_and_no_key` | implemented |
| SET-11 | WHEN an entry for a built-in CLI specifies `args`, THE kernel MUST parse them as the CLI does. WHERE an option takes multiple values, THE kernel MUST treat each following argument up to the next option as a value of that option. IF an argument overrides a choice that Facade Framework manages, is an option the driver refuses for managed runs or is neither an option nor an option's value, THEN THE kernel MUST report the path to that argument. IF the driver refuses an option, THEN THE kernel MUST also report the driver's reason. | `framework/crates/kernel/src/interface/entries.rs` `Reader::args`; `framework/crates/kernel/src/interface/launch.rs` `Cli::problems_at`; `framework/crates/drivers/src/pi/launch.rs` `setting`, and the same function in the `launch.rs` of omp; each rule file's `arguments.variadic` | `framework/crates/drivers/src/pi/launch.rs` `an_option_only_a_standalone_launch_takes_is_refused_for_what_the_run_needs`, and the same test in the `launch.rs` of omp; `framework/crates/drivers/src/codex/launch.rs` `an_argument_that_is_no_option_s_value_is_refused`, and the same test in the `launch.rs` of claude, `framework/crates/drivers/src/copilot/launch.rs` `copilot_s_list_options_take_every_value_up_to_the_next_option`; `framework/crates/drivers/src/qoder/launch.rs` `qoder_s_options_take_as_many_values_as_its_help_gives_them`; `framework/tests/tests/configuration.rs` `an_entry_s_args_are_merged_as_their_cli_reads_them` | implemented |
| SET-12 | IF an entry's or a start's `model` or `effort` is for a type that does not take it, or is blank, THEN THE daemon MUST refuse it; WHEN both give one, the start's MUST win. | `framework/crates/kernel/src/interface/entries.rs` `Reader::choice`; `framework/crates/kernel/src/interface/entries.rs` `Entry::choice_refusal`, `Entry::choices` | `framework/crates/drivers/tests/entries.rs` `model_and_effort_are_taken_by_the_built_ins_that_take_them`, `a_start_s_choice_wins_and_a_type_without_one_refuses_it`; `framework/tests/tests/configuration.rs` `start_agent_refuses_a_blank_model_or_effort` | implemented |
| SET-13 | IF an entry's program cannot be found, THEN THE daemon MUST name the program, the `PATH` searched and the setting to change. | `framework/crates/kernel/src/interface/entries.rs` `Entry::find_program`, `Entry::program_setting` | `framework/crates/drivers/tests/entries.rs` `a_program_not_on_the_path_says_which_path_and_names_the_program`; `framework/tests/tests/configuration.rs` `an_entry_s_program_that_cannot_run_is_said_by_its_setting` | implemented |
| SET-14 | WHEN an entry has `command` and no `program`, THE kernel MUST read `command` as the program; IF it has both, THEN THE kernel MUST report a conflict asking to keep `program`. | `framework/crates/kernel/src/interface/entries.rs` `Reader::fill` | `framework/crates/drivers/tests/entries.rs` `reads_legacy_programs_and_reports_conflicting_keys`; `framework/tests/tests/configuration.rs` `an_entry_s_command_runs_in_place_of_its_type_s_program` | implemented |
| SET-15 | WHEN an added entry's key is now a newer built-in's ID and its type is `custom` or an earlier built-in, THE kernel MUST keep the entry's own type. | `framework/crates/kernel/src/interface/entries.rs` `uses_previous_type`, `framework/crates/kernel/src/interface/mod.rs` `Cli::legacy_entry` | `framework/crates/drivers/tests/entries.rs` `a_configured_entry_can_keep_its_type_when_a_new_rule_takes_its_name` | implemented |
| SET-16 | WHEN an agent resumes, THE daemon MUST use its original entry as configured now, and MUST refuse a gone, disabled, wrong or retyped entry. | `framework/crates/daemon/src/control/resume.rs` `resume_agent`; `framework/crates/kernel/src/interface/entries.rs` `select` | `framework/tests/tests/configuration.rs` `a_resume_runs_its_start_s_args_and_refuses_an_entry_retyped_or_gone`, `a_resume_refuses_an_entry_turned_off_or_wrong` | implemented |
| SET-17 | THE Shell, MCP `start_agent` and the CLI lists MUST use the same entry selection and refusal. | `framework/crates/kernel/src/interface/entries.rs` `select`; `framework/crates/daemon/src/control/launch/mod.rs` | `framework/tests/tests/configuration.rs` `start_agent_and_the_cli_catalog_use_the_settings_file`, `a_start_an_entry_refuses_names_the_entry` | implemented |
| SET-18 | WHERE an entry is keyed `agent`, THE kernel MUST read it as an added CLI: IF it has no valid `type`, THEN it MUST be listed as unavailable with its problem; THE kernel MUST NOT migrate it to `grok`. | `framework/crates/drivers/build.rs` `registrations`; `framework/crates/kernel/src/interface/entries.rs` `Reader::added_type` | `framework/crates/drivers/tests/entries.rs` `an_entry_s_type_is_its_built_in_s_or_one_it_names`, `a_configured_entry_can_keep_its_type_when_a_new_rule_takes_its_name` | implemented |
| SET-19 | WHEN the kernel reads a built-in CLI's rule file, THE kernel MUST check `format` before reading the other fields. IF `format` is missing, THEN THE kernel MUST reject the file and report the missing key and the supported version. IF `format` is present but is not a number, THEN THE kernel MUST reject the file and report that `format` must be a whole number. IF `format` is a number other than the supported version, THEN THE kernel MUST reject the file and report both versions. IF the version check fails, THEN THE kernel MUST NOT report errors in other fields. | `framework/crates/kernel/src/interface/mod.rs` `check_format` | `framework/crates/kernel/src/interface/mod.rs` `set_19_a_rule_file_in_another_format_is_refused_for_its_version`; `framework/crates/drivers/src/lib.rs` `every_rule_file_reads_with_its_name_and_a_unique_program` | implemented |

### Invariants

- Facade Framework never rewrites an existing settings file.
- A problem shows a string of the file only for a fixed-choice setting, at most its first 40 characters, and no part
  of an array or object.
- The built-in entries exist whatever `clis` holds.
- A running agent is never changed by a settings change.

### Change guide

- Top-level settings and the reader: `framework/crates/base/src/settings.rs`. The template:
  `framework/crates/base/src/settings.jsonc`. Entries: `framework/crates/kernel/src/interface/entries.rs`.
  Each built-in's choices and refused arguments: `framework/crates/drivers/src/<cli>/<cli>.json`.
- Run `cargo test -p facade-base --lib settings`, `cargo test -p facade-drivers --test entries` and
  `cargo test -p facade-scenarios --test configuration --test yolo`.
- A new setting or field changes a published file format: keep older files readable (SET-14, SET-15) and update
  this file and the template together.

### Pitfalls

- A CLI that becomes built in can take the name of a person's existing entry; SET-15 keeps such entries working.
- A key or token written where a setting takes another kind of value, such as `args` given as one string, would
  reach the model through `start_agent` if a problem showed it; such a problem says "a string" (SET-9).

### Inconsistencies and open questions

- SET-18 has no test that reads a `clis.agent` entry itself; the tests cover a missing type and an old type
  (`cursor`, `kiro`) on another key. Option: add the `agent` key to `an_entry_s_type_is_its_built_in_s_or_one_it_names`.
