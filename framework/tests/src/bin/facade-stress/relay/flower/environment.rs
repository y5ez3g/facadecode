//! The flower tool's isolated profiles and installed programs (ENG-23, ENG-24). Runtime lookup
//! uses the same program and wrapper readers as a run, without inheriting login configuration.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, ensure};
use facade_base::programs;
use facade_scenarios::{PASSED_THROUGH, home_variables};

pub(super) type Environment = Vec<(OsString, OsString)>;

/// Apply the Host's isolation boundary before a version probe or gateway creates a profile.
/// Unlike a prepared Facade home, this root is still empty and has no facade.json yet.
pub(super) fn check_root(root: &Path) -> Result<()> {
    let login = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .context("flower needs the login home to verify its isolation")?;
    // Spelled as the root is, without Windows' `\\?\` prefix, so that the paths compare.
    let login = facade_base::files::real_path(&PathBuf::from(login))?;
    let daily = login.join(".facade");
    let resolved_daily = facade_base::files::real_path(&daily).unwrap_or_else(|_| daily.clone());
    ensure!(
        root != login && !root.starts_with(daily) && !root.starts_with(resolved_daily),
        "flower needs a separate test root"
    );
    Ok(())
}

/// Lookup by name also recognizes Windows' case-insensitive environment keys.
pub(super) fn passed() -> Environment {
    [
        "PATH",
        "USER",
        "LOGNAME",
        "SHELL",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "TZ",
        "FACADE_TEST_LINK_PROGRAMS",
    ]
    .into_iter()
    .chain(PASSED_THROUGH.iter().copied())
    .filter_map(|name| std::env::var_os(name).map(|value| (name.into(), value)))
    .collect()
}

/// Every writable profile and temporary directory stays under this component's own stage.
pub(super) fn profile(home: &Path) -> Result<Environment> {
    let temporary = home.join("tmp");
    fs::create_dir_all(&temporary)?;
    // home_variables shares these locations with TestHome. Create them fallibly first, before
    // its existing infallible helper, so a setup error returns to the flower controller.
    #[cfg(windows)]
    for part in ["AppData/Roaming", "AppData/Local", "ProgramData"] {
        fs::create_dir_all(home.join(part))?;
    }
    let mut environment = vec![("HOME".into(), home.as_os_str().to_owned())];
    environment.extend(
        home_variables(home)
            .into_iter()
            .map(|(name, value)| (name.into(), value.into())),
    );
    for name in ["TEMP", "TMP", "TMPDIR"] {
        environment.push((name.into(), temporary.as_os_str().to_owned()));
    }
    Ok(environment)
}

fn text(environment: &[(OsString, OsString)]) -> BTreeMap<String, String> {
    environment
        .iter()
        .map(|(name, value)| {
            (
                name.to_string_lossy().into_owned(),
                value.to_string_lossy().into_owned(),
            )
        })
        .collect()
}

pub(super) fn resolve(
    named: &Path,
    environment: &[(OsString, OsString)],
    folder: &Path,
) -> Result<PathBuf> {
    let environment = text(environment);
    let named = named.to_str().context("the program's path is not UTF-8")?;
    let folder_text = folder
        .to_str()
        .context("the program's folder is not UTF-8")?;
    let program = programs::program_of(named, &environment, folder_text);
    let path = facade_base::system::env_var(&environment, "PATH");
    let found = if Path::new(&program).is_absolute() {
        programs::runnable(Path::new(&program)).then(|| PathBuf::from(&program))
    } else {
        programs::on_path(&program, path, folder)
    };
    let program = found.with_context(|| format!("find the flower program {named}"))?;
    Ok(std::path::absolute(program)?)
}

pub(super) fn command(
    named: &Path,
    cli: Option<&facade_kernel::interface::Cli>,
    environment: &[(OsString, OsString)],
    folder: &Path,
) -> Result<Command> {
    let program = resolve(named, environment, folder)?;
    let variables = text(environment);
    let words = match cli {
        Some(cli) => cli
            .command(Some(&program), &variables, folder)
            .context("the flower program is missing")?,
        None => programs::direct_command(&program, &variables, folder),
    };
    let (program, args) = words.split_first().context("the flower program is empty")?;
    let mut command = Command::new(program);
    command
        .args(args)
        .env_clear()
        .envs(environment.iter().cloned())
        .current_dir(folder);
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;
    use facade_scenarios::TestHome;

    #[test]
    fn eng_23_profiles_keep_state_and_temporary_folders_inside_each_seat() -> Result<()> {
        let home = TestHome::new("flower-profiles");
        let stages = [
            home.folder().join("seat one"),
            home.folder().join("seat two"),
        ];
        for stage in stages {
            let variables = profile(&stage)?;
            for (name, path) in &variables {
                assert!(Path::new(path).starts_with(&stage), "{name:?}: {path:?}");
                assert!(Path::new(path).is_dir(), "{name:?}: {path:?}");
            }
            let environment = text(&variables);
            assert!(environment.contains_key("HOME"));
            #[cfg(windows)]
            for name in ["USERPROFILE", "APPDATA", "LOCALAPPDATA", "ProgramData"] {
                assert!(environment.contains_key(name), "{name}");
            }
        }
        Ok(())
    }

    #[test]
    fn an_installed_native_program_runs_from_a_path_with_spaces() -> Result<()> {
        let home = TestHome::new("flower-program");
        let folder = home.folder().join("installed programs");
        facade_scenarios::install_program(
            &folder,
            "probe",
            &facade_scenarios::test_binaries().fakecli,
        );
        let stage = home.folder().join("isolated profile");
        let mut variables = passed();
        variables.extend(profile(&stage)?);
        variables.push(("PATH".into(), folder.into()));
        let output = command(Path::new("probe"), None, &variables, &stage)?
            .arg("--version")
            .output()?;
        assert!(
            output.status.success(),
            "{}",
            facade_scenarios::stderr(&output)
        );
        assert_eq!(facade_scenarios::stdout(&output).trim(), "2.1.4");
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn an_npm_wrapper_uses_the_isolated_profiles_explicit_runtime_path() -> Result<()> {
        let home = TestHome::new("flower-npm-runtime");
        let bin = home.folder().join("installed wrappers");
        let runtimes = home.folder().join("native runtimes");
        fs::create_dir_all(&bin)?;
        // The fake native Node only echoes its arguments. No installed Node or CLI runs.
        facade_scenarios::install_script(&runtimes, "node", "#!/bin/sh\nprintf '%s\\n' \"$@\"\n");
        let wrapper = bin.join("cli.cmd");
        let script = bin.join("cli.js");
        fs::write(&wrapper, "@echo off\r\nnode \"%~dp0\\cli.js\" %*\r\n")?;
        fs::write(&script, "fixture; not evaluated")?;
        let stage = home.folder().join("seat profile");
        let mut variables = passed();
        variables.extend(profile(&stage)?);
        variables.push(("PATH".into(), std::env::join_paths([&bin, &runtimes])?));
        let mut probe = command(Path::new("cli"), None, &variables, &stage)?;
        assert_eq!(Path::new(probe.get_program()), runtimes.join("node.exe"));
        let output = probe.arg("--version").output()?;
        assert!(
            output.status.success(),
            "{}",
            facade_scenarios::stderr(&output)
        );
        let output = facade_scenarios::stdout(&output);
        assert_eq!(
            output.lines().collect::<Vec<_>>(),
            [script.to_str().unwrap(), "--version"]
        );
        Ok(())
    }
}
