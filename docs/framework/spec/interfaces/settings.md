# Settings

This page defines the fields in `facade.json`, the settings file for a Facade home. It covers file creation, validation
and compatibility with older files. See [security](../security.md) for YOLO permissions and [startup](../startup.md) for
how a launch uses an entry.

Read this page before you change a setting, an entry field or an error message. The
[`settings.jsonc`](../../../../framework/crates/base/src/settings.jsonc) template gives the defaults and explains them
to the person who edits the file. Each built-in CLI's section comes from
`framework/crates/drivers/src/<cli>/settings.jsonc`.

## Rules

| ID | Rule | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| SET-1 | WHEN a start or resume runs, THE daemon of the executing machine MUST read that home's `facade.json`, and the run MUST keep what it read. | `framework/crates/base/src/settings.rs` `settings_file`, `read` | `framework/tests/tests/configuration.rs` `facade_home_selects_only_its_own_settings_and_agents`; `framework/tests/tests/yolo.rs` `each_launch_reads_yolo_from_the_settings_file_and_keeps_it_for_its_run` | implemented |
| SET-2 | WHEN the file is missing, THE daemon MUST write the template whole or not at all, private to the user, and MUST NOT replace a file created first by another process; IF the write fails, THEN the template's defaults MUST apply. | `framework/crates/base/src/settings.rs` `create_missing`, `template`; `framework/crates/kernel/src/interface/mod.rs` `Catalog::settings_template` | `framework/crates/base/src/settings.rs` `a_missing_file_holds_every_default_and_an_unreadable_one_says_why`, `the_template_names_the_clis_it_is_given` | implemented |
| SET-3 | WHEN the file is read, THE reader MUST accept comments, trailing commas and a byte order mark, and MUST treat an empty or comment-only file as every default. | `framework/crates/base/src/settings.rs` `parse` | `framework/crates/base/src/settings.rs` `a_file_of_nothing_holds_every_default`, `the_settings_read_as_the_file_says_with_comments_and_trailing_commas` | implemented |
| SET-4 | IF the top level is not one object, or holds a key other than `yolo`, `names`, `clis` and `$schema`, or a value of the wrong type, THEN THE reader MUST report a file problem. | `framework/crates/base/src/settings.rs` `parse`, `SETTINGS`, `read_names` | `framework/crates/base/src/settings.rs` `each_whole_file_problem_is_said_with_where_it_is`; `framework/tests/tests/configuration.rs` `schema_is_metadata_and_a_non_string_schema_blocks_launch` | implemented |
| SET-5 | WHILE the file has a problem as a whole, THE daemon MUST refuse every start and resume and list no CLI, saying each problem once with its line and column. IF the file is not valid JSON with comments, THEN THE daemon MUST report only the first syntax error, with its line and column. | `framework/crates/base/src/settings.rs` `parse`, `for_each_repeated_key`, `location_in` | `framework/tests/tests/configuration.rs` `a_file_wrong_as_a_whole_lists_no_cli_and_says_its_problems_once`; `framework/crates/base/src/settings.rs` `a_key_twice_in_one_object_is_a_problem_at_any_depth`, `problems_are_placed_as_the_editor_places_them` | implemented |
| SET-6 | WHEN entries are read, THE kernel MUST list the built-ins first by increasing `order` in their rule files and the added CLIs in file order; an added CLI MUST NOT read fields of another entry. | `framework/crates/drivers/build.rs`, `framework/crates/kernel/src/interface/entries.rs` `read`, `Entry::read` | `framework/crates/drivers/tests/entries.rs` `every_built_in_in_order_then_the_added_clis_in_the_file_s_order`, `an_added_cli_stands_alone` | implemented |
| SET-7 | IF an entry holds a field other than the eight, THEN THE kernel MUST report it as that entry's problem, listing the fields in order. | `framework/crates/kernel/src/interface/entries.rs` `FIELDS`, `Reader::fill` | `framework/crates/drivers/tests/entries.rs` `an_entry_s_fields_as_written`, `a_value_of_the_wrong_kind_is_said_by_its_place_and_kind_in_the_order_read` | implemented |
| SET-8 | IF an added CLI's name is blank to the eye, has a space at either end or a control character, or equals a built-in's ID or name ignoring case, THEN THE kernel MUST report a problem. | `framework/crates/kernel/src/interface/entries.rs` `Reader::check_name` | `framework/crates/drivers/tests/entries.rs` `a_name_is_seen_has_no_space_at_either_end_no_control_character_and_is_no_built_in_s`; `framework/tests/tests/configuration.rs` `a_name_of_the_editor_s_spaces_alone_is_blank` | implemented |
| SET-9 | WHEN an entry has a problem, THE daemon MUST refuse starts for that entry alone, report the setting path and the value received, and list the entry even if `enabled` is `false`. WHEN reporting a received string, THE settings reader MUST show its contents only for settings with fixed choices (`yolo` and an entry's `type`, `icon` and `enabled`). It MUST report any other string as "a string". WHEN a valid entry is disabled, THE daemon MUST hide it and refuse starts for it. IF a built-in rule is invalid, THEN THE daemon MUST report the error for the built-in entry and every added entry of that type. It MUST list and select all other entries as if that built-in were absent. THE rule error MUST give the file name, line, column and full path to the key, in that order. IF the JSON reader can identify only the containing object, THEN THE error MUST give the path to that object in place of the key path. | `framework/crates/kernel/src/interface/entries.rs` `read`, `select`, `Entry::listed`, `Reader::fill`, `Reader::added_type`; `framework/crates/base/src/settings.rs` `Json::shown`, `Json::shown_choice` | `framework/tests/tests/configuration.rs` `an_entry_wrong_or_turned_off_refuses_its_own_starts_alone`, `a_turned_off_entry_that_is_wrong_is_listed_with_what_is_wrong`; `framework/crates/drivers/tests/entries.rs` `one_entry_wrong_leaves_the_others_and_a_program_s_args_are_its_own`, `a_problem_never_shows_a_string_of_a_free_form_setting`; `framework/crates/kernel/src/interface/mod.rs` `set_9_a_rule_that_cannot_be_read_takes_out_its_own_cli_alone`, `set_9_an_error_in_a_rule_file_names_its_key_and_place` | implemented |
| SET-10 | WHEN a start builds an entry's environment, THE kernel MUST set strings, remove `null` names and expand `${env:NAME}` from the start's environment; IF `NAME` is missing, THEN the entry MUST be refused. WHEN a launch reuses the environment of that entry's CLI, THE daemon MUST take back what the entry set or removed (START-57). | `framework/crates/kernel/src/interface/entries.rs` `Reader::env`; `framework/crates/kernel/src/interface/entries.rs` `Entry::environment`, `Entry::problems_with`; `framework/crates/kernel/src/interface/environment.rs` `entry_changes()` | `framework/crates/drivers/tests/entries.rs` `an_entry_s_env_reads_the_environment_it_starts_with`; `framework/tests/tests/configuration.rs` `an_agent_starts_agents_with_its_own_environment`, `framework/tests/tests/yolo/launch.rs` `codex_agents_a_driver_starts_get_the_daemon_s_codex_home_and_no_key` | implemented |
| SET-11 | WHEN an entry for a built-in CLI specifies `args`, THE kernel MUST parse the arguments as the CLI does. WHERE an option takes multiple values, THE kernel MUST treat each following argument up to the next option as a value of that option. IF an argument specifies a choice that Facade Framework manages (an option reserved by the rule, a key the CLI's driver manages for `-c` or `--config`, or the option terminator `--`), THEN THE kernel MUST report the argument's path and say "…, which Facade Framework manages. Remove this argument". IF the driver refuses an option for managed runs, THEN THE kernel MUST report the argument's path and the driver's reason. IF an argument is neither an option nor an option's value, THEN THE kernel MUST report its path. | `framework/crates/kernel/src/interface/entries.rs` `Reader::args`; `framework/crates/kernel/src/interface/launch.rs` `Cli::problems_at`; `framework/crates/drivers/src/pi/launch.rs` `setting`, and the same function in the `launch.rs` of omp; each rule file's `arguments.variadic` | `framework/crates/drivers/src/codex/launch.rs` `an_option_facade_sets_or_decides_is_refused_in_every_spelling_its_cli_takes`, and the same test in the `launch.rs` of agy, claude, muse, opencode and pi; `framework/crates/drivers/src/codex/launch.rs` `a_configuration_override_of_a_key_facade_sets_is_refused`, and the same test in the `launch.rs` of muse; `framework/crates/drivers/src/pi/launch.rs` `an_option_only_a_standalone_launch_takes_is_refused_for_what_the_run_needs`, and the same test in the `launch.rs` of omp; `framework/crates/drivers/src/codex/launch.rs` `an_argument_that_is_no_option_s_value_is_refused`, and the same test in the `launch.rs` of claude; `framework/crates/drivers/src/copilot/launch.rs` `copilot_s_list_options_take_every_value_up_to_the_next_option`; `framework/crates/drivers/src/qoder/launch.rs` `qoder_s_options_take_as_many_values_as_its_help_gives_them`; `framework/tests/tests/configuration.rs` `an_entry_s_args_are_merged_as_their_cli_reads_them` | implemented |
| SET-12 | IF an entry's or a start's `model` or `effort` is for a type that does not take it, or is blank, THEN THE daemon MUST refuse it; WHEN both give one, the start's MUST win. | `framework/crates/kernel/src/interface/entries.rs` `Reader::choice`; `framework/crates/kernel/src/interface/entries.rs` `Entry::choice_refusal`, `Entry::choices` | `framework/crates/drivers/tests/entries.rs` `model_and_effort_are_taken_by_the_built_ins_that_take_them`, `a_start_s_choice_wins_and_a_type_without_one_refuses_it`; `framework/tests/tests/configuration.rs` `start_agent_refuses_a_blank_model_or_effort` | implemented |
| SET-13 | IF an entry's program cannot be found, THEN THE daemon MUST name the program, the `PATH` searched and the setting to change. | `framework/crates/kernel/src/interface/entries.rs` `Entry::find_program`, `Entry::program_setting` | `framework/crates/drivers/tests/entries.rs` `a_program_not_on_the_path_says_which_path_and_names_the_program`; `framework/tests/tests/configuration.rs` `an_entry_s_program_that_cannot_run_is_said_by_its_setting` | implemented |
| SET-14 | WHEN an entry has `command` and no `program`, THE kernel MUST read `command` as the program; IF it has both, THEN THE kernel MUST report a conflict asking to keep `program`. | `framework/crates/kernel/src/interface/entries.rs` `Reader::fill` | `framework/crates/drivers/tests/entries.rs` `reads_legacy_programs_and_reports_conflicting_keys`; `framework/tests/tests/configuration.rs` `an_entry_s_command_runs_in_place_of_its_type_s_program` | implemented |
| SET-15 | WHEN an added entry's key is now a newer built-in's ID and its type is `custom` or an earlier built-in, THE kernel MUST keep the entry's own type. | `framework/crates/kernel/src/interface/entries.rs` `uses_previous_type`, `framework/crates/kernel/src/interface/mod.rs` `Cli::legacy_entry` | `framework/crates/drivers/tests/entries.rs` `a_configured_entry_can_keep_its_type_when_a_new_rule_takes_its_name` | implemented |
| SET-16 | WHEN an agent resumes, THE daemon MUST use its original entry as configured now, and MUST refuse a gone, disabled, wrong or retyped entry. | `framework/crates/daemon/src/control/resume.rs` `resume_agent`; `framework/crates/kernel/src/interface/entries.rs` `select` | `framework/tests/tests/configuration.rs` `a_resume_runs_its_start_s_args_and_refuses_an_entry_retyped_or_gone`, `a_resume_refuses_an_entry_turned_off_or_wrong` | implemented |
| SET-17 | THE Shell, MCP `start_agent` and the CLI lists MUST use the same entry selection and refusal. | `framework/crates/kernel/src/interface/entries.rs` `select`; `framework/crates/daemon/src/control/launch/mod.rs` | `framework/tests/tests/configuration.rs` `start_agent_and_the_cli_catalog_use_the_settings_file`, `a_start_an_entry_refuses_names_the_entry` | implemented |
| SET-18 | WHERE an entry is keyed `agent`, THE kernel MUST read it as an added CLI: IF it has no valid `type`, THEN it MUST be listed as unavailable with its problem; THE kernel MUST NOT migrate it to `grok`. | `framework/crates/drivers/build.rs` `registrations`; `framework/crates/kernel/src/interface/entries.rs` `Reader::added_type` | `framework/crates/drivers/tests/entries.rs` `an_entry_s_type_is_its_built_in_s_or_one_it_names`, `a_configured_entry_can_keep_its_type_when_a_new_rule_takes_its_name` | implemented |
| SET-19 | WHEN the kernel reads a built-in CLI's rule file, THE kernel MUST check `format` before reading the other fields. IF `format` is missing, THEN THE kernel MUST reject the file and report the missing key and the supported version. IF `format` is present but is not a number, THEN THE kernel MUST reject the file and report that `format` must be a whole number. IF `format` is a number other than the supported version, THEN THE kernel MUST reject the file and report both versions. IF the version check fails, THEN THE kernel MUST NOT report errors in other fields. | `framework/crates/kernel/src/interface/mod.rs` `check_format` | `framework/crates/kernel/src/interface/mod.rs` `set_19_a_rule_file_in_another_format_is_refused_for_its_version`; `framework/crates/drivers/src/lib.rs` `every_rule_file_reads_with_its_name_and_a_unique_program` | implemented |

### Details

Facts the rules above do not state:

- **SET-2** Facade Framework leaves existing files untouched, even if they are empty. Built-in CLIs omitted from the
  template use their defaults.
- **SET-5** The entire file is also invalid if it cannot be read, if any object at any depth has a duplicate key or if
  `names` contains a blank string.
- **SET-6** A built-in CLI keeps its default for each omitted field. An added CLI with a built-in `type` uses that
  type's driver and rule file.
- **SET-9** For a setting with fixed choices, the error quotes the string value. If the string exceeds 40 characters,
  the error shows the first 40 followed by an ellipsis. For arrays and objects, the error gives only the type. Other
  strings, arrays and objects can contain credentials such as API keys, and `start_agent` can show the error to a model.
  In a rule error, `claude.json:12:3: launch.args[1]` identifies the second argument.
- **SET-10** On Windows, environment variable names are case-insensitive.
- **SET-11** A built-in CLI's `args` cannot contain positional arguments because Facade Framework supplies the task and
  working folder. A `custom` program receives `args` unchanged.
- **SET-12** `custom` and `opencode` accept neither `model` nor `effort`. `devin`, `grok`, `kimi` and `qwen` do not accept
  `effort`.
- **SET-14** Facade Extension 0.1.5 wrote `command`.
- **SET-15** The earlier built-ins are `claude`, `codex`, `agy`, `muse`, `opencode` and `pi`.
- **SET-18** Cursor's CLI used the key `agent` when it was built in. An `agent` entry with `type` set to `custom` still
  runs its own program.
- **SET-19** The rule file's `format` number increases when an older build would reject or misread the new format.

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
- When changing which arguments a built-in CLI accepts, check both `framework/crates/drivers/src/<cli>/<cli>.json` and
  the driver's Rust code.
- Run the `settings` unit tests of `facade-base`, the `entries` test of `facade-drivers`, and the scenarios
  `configuration` and `yolo`.
