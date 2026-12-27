//! Which build of Facade Framework this is, and which build takes over from which.
//!
//! A test of a debug build can have a program play another build: it runs the program through a
//! script of its own and names the build in `FACADE_TEST_BUILD`, the script in
//! `FACADE_TEST_PROGRAM`.

use std::{cmp::Ordering, path::PathBuf};

use sha2::{Digest, Sha256};

/// The package version of every Facade Framework program in this build.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Orders stable builds by version line, version and source commit time. The Framework line
/// starts again at 0.0.1 and sorts after the builds from before the split, including 0.1.x.
/// Build hashes identify sources without affecting their rank.
pub fn compare_builds(left: &str, right: &str) -> Option<Ordering> {
    Some(build_order(left)?.cmp(&build_order(right)?))
}

fn build_order(build: &str) -> Option<(bool, [u64; 3], Option<u64>)> {
    let version = version_of(build)?;
    let Some((_, source)) = build.split_once('+') else {
        return Some((false, version, None));
    };
    if source == "framework.dev" {
        return Some((true, version, None));
    }
    let (framework, source) = source
        .strip_prefix("framework.")
        .map_or((false, source), |source| (true, source));
    let (time, hash) = match source.split_once('.') {
        Some((time, hash)) if time.bytes().all(|byte| byte.is_ascii_digit()) => {
            (Some(time.parse().ok()?), hash)
        }
        None if !framework => (None, source),
        _ => return None,
    };
    if hash.is_empty() || !hash.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return None;
    }
    Some((framework, version, time))
}

/// Whether this is a valid build of the Framework line after the product versions split.
pub fn is_framework_build(build: &str) -> bool {
    build_order(build).is_some_and(|(framework, _, _)| framework)
}

/// The source commit time in a valid dated build, regardless of its version line.
pub fn build_time(build: &str) -> Option<u64> {
    build_order(build)?.2
}

/// A name a pre-split 0.1.x installation can order ahead of its current build. Use it only
/// to hand the actual Framework binaries to pre-split code for installation or takeover.
/// The replacement daemon installs and reports its marked Framework identity.
pub fn legacy_handover_build(framework: &str, legacy: &str) -> Option<String> {
    if !is_framework_build(framework) {
        return None;
    }
    let (false, [0, 1, _], time) = build_order(legacy)? else {
        return None;
    };
    let hash = format!(
        "frameworkhandover{:x}",
        Sha256::digest(framework.as_bytes())
    );
    if legacy
        .rsplit_once('.')
        .is_some_and(|(_, suffix)| suffix == hash)
    {
        return Some(legacy.to_owned());
    }
    let time = time.map_or(Some(0), |time| time.checked_add(1))?;
    Some(format!("{}+{time}.{hash}", build_version(legacy)))
}

/// Whether a running Facade Framework of build `running` can hand over to the newer build
/// (NET-36, LIFE-43).
pub fn takes_over(newer: &str, running: &str) -> bool {
    compare_builds(newer, running) == Some(Ordering::Greater) && !needs_own_home(newer, running)
}

/// Whether `build` is a development build, which has no source commit time, and newer than the
/// release `installed`. It cannot replace the release (LIFE-43), so it runs only in a home of its
/// own.
pub fn needs_own_home(build: &str, installed: &str) -> bool {
    compare_builds(build, installed) == Some(Ordering::Greater)
        && build_time(build).is_none()
        && build_time(installed).is_some()
}

/// The version `build` names, its three numbers before any `+` (`[0, 2, 1]` for `0.2.1+4f2a`).
/// None unless there are exactly three numbers.
pub fn version_of(build: &str) -> Option<[u64; 3]> {
    let numbers: Vec<u64> = build_version(build)
        .split('.')
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    numbers.try_into().ok()
}

/// This build's identity: [`VERSION`] and the Framework marker, followed by the source commit
/// time and hash from `FACADE_BUILD` or `dev`. In a test, the build the test has it play.
pub fn build_id() -> String {
    if let Some(played) = played() {
        return played.build.clone();
    }
    let commit = option_env!("FACADE_BUILD").unwrap_or_default();
    if commit.is_empty() {
        format!("{VERSION}+framework.dev")
    } else {
        format!("{VERSION}+framework.{commit}")
    }
}

/// The version text in a build ID, including any pre-release suffix.
pub fn build_version(build: &str) -> &str {
    build.split_once('+').map_or(build, |(version, _)| version)
}

/// This build's version without its commit.
pub fn version() -> String {
    build_version(&build_id()).to_owned()
}

/// The program a service installs to run as this one: this program, or in a test, the test's
/// script.
pub fn this_program() -> std::io::Result<PathBuf> {
    match played() {
        Some(played) => Ok(played.program.clone()),
        None => std::env::current_exe(),
    }
}

/// Reads the build a test has this program play, and clears both variables, so that a program
/// this one starts plays it only when started through the test's script too. Without them, a
/// test that cannot run a script, as on Windows, names the build in a file beside the program
/// ([`TEST_BUILD_SUFFIX`]). Call it first thing in `main`, while no other thread runs. A release
/// build ignores both variables and the file.
pub fn take_test_build() {
    #[cfg(debug_assertions)]
    {
        let build = std::env::var("FACADE_TEST_BUILD").unwrap_or_default();
        let program = std::env::var_os("FACADE_TEST_PROGRAM");
        // SAFETY: no other thread runs yet to read the environment meanwhile.
        unsafe {
            std::env::remove_var("FACADE_TEST_BUILD");
            std::env::remove_var("FACADE_TEST_PROGRAM");
        }
        let played = match program {
            Some(program) if !build.is_empty() => Some(Played {
                build,
                program: program.into(),
            }),
            _ => played_by_file(),
        };
        let _ = PLAYED.set(played);
    }
}

/// What a debug build's program appends to its own file name for the file that names the build a
/// test has it play: line 1 the build, and an optional line 2 the absolute path of a log, to which
/// the program first appends its arguments, joined by single spaces. `install` and
/// `point_launchers_at` carry the file with the program.
pub const TEST_BUILD_SUFFIX: &str = ".test-build";

/// The build that the file beside this program has it play, with this program as its own; None
/// without the file.
#[cfg(debug_assertions)]
fn played_by_file() -> Option<Played> {
    use std::io::Write;
    let program = std::env::current_exe().ok()?;
    let mut name = program.file_name()?.to_os_string();
    name.push(TEST_BUILD_SUFFIX);
    let text = std::fs::read_to_string(program.with_file_name(name)).ok()?;
    let mut lines = text.lines().map(str::trim);
    let build = lines.next().filter(|build| !build.is_empty())?.to_string();
    if let Some(log) = lines.next().filter(|log| !log.is_empty()) {
        let words: Vec<String> = std::env::args_os()
            .skip(1)
            .map(|word| word.to_string_lossy().into_owned())
            .collect();
        let opened = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(log);
        if let Ok(mut log) = opened {
            let _ = writeln!(log, "{}", words.join(" "));
        }
    }
    Some(Played { build, program })
}

/// The build a test has this program play, and the script that runs it. Only a debug build makes
/// one.
#[cfg_attr(not(debug_assertions), allow(dead_code))]
struct Played {
    build: String,
    program: PathBuf,
}

#[cfg(debug_assertions)]
static PLAYED: std::sync::OnceLock<Option<Played>> = std::sync::OnceLock::new();

#[cfg(debug_assertions)]
fn played() -> Option<&'static Played> {
    PLAYED.get()?.as_ref()
}

/// A release build never plays another.
#[cfg(not(debug_assertions))]
fn played() -> Option<&'static Played> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A build's version is its three numbers before any `+`.
    #[test]
    fn a_build_s_version_is_its_numbers() {
        assert_eq!(version_of("0.2.1"), Some([0, 2, 1]));
        assert_eq!(version_of("0.10.0+4f2a"), Some([0, 10, 0]));
        assert!(version_of("0.10.0") > version_of("0.9.9"));
        for build in ["", "0.2", "0.2.1.4", "x.2.1", "0.2.1-rc"] {
            assert_eq!(version_of(build), None, "{build}");
        }
    }

    /// A build takes over from a running one where both versions are three numbers and its own are
    /// higher: never from a pre-release, and never as one.
    #[test]
    fn a_build_takes_over_from_a_lower_version_alone() {
        assert!(takes_over("0.2.1", "0.2.0"));
        assert!(takes_over("0.10.0", "0.9.9+4f2a"));
        for (newer, running) in [
            ("0.2.0", "0.2.0"),
            ("0.2.0+b", "0.2.0+a"),
            ("0.1.9", "0.2.0"),
            ("0.2.0", "0.2.0-rc1"),
            ("0.2.1-rc1", "0.2.0"),
        ] {
            assert!(!takes_over(newer, running), "{newer} over {running}");
        }
    }

    /// Only another development build hands over to a development build. One that is no newer than
    /// a release uses the release as it is, as any older build does.
    #[test]
    fn life_43_a_development_build_replaces_only_a_development_build() {
        let (release, development) = ("0.1.1+framework.1700000000.a", "0.1.2+framework.dev");
        assert!(needs_own_home(development, release));
        assert!(!takes_over(development, release));
        for (newer, running) in [
            ("0.1.3+framework.dev", development),
            ("0.1.2+framework.1700000001.b", release),
            ("0.1.2+framework.1700000001.b", development),
        ] {
            assert!(takes_over(newer, running), "{newer} over {running}");
            assert!(!needs_own_home(newer, running), "{newer} over {running}");
        }
        assert!(!needs_own_home("0.1.1+framework.dev", release));
    }

    #[test]
    fn framework_restarts_its_version_numbers_ahead_of_the_legacy_line() {
        for (new, old) in [
            ("0.0.1+framework.1.a", "0.1.99+999999.old"),
            ("0.0.1+framework.dev", "0.1.6+framework"),
            ("0.0.2+framework.1.a", "0.0.1+framework.999999.old"),
            ("0.1.0+framework.1.a", "0.1.6+999999.28030b7d7"),
            ("0.1.6+framework.1.a", "0.1.6+999999.e677786f"),
            ("0.1.6+framework.1.a", "0.1.0+framework.999999.old"),
            ("0.1.7", "0.1.6+999999.old"),
        ] {
            assert_eq!(compare_builds(new, old), Some(Ordering::Greater));
            assert_eq!(compare_builds(old, new), Some(Ordering::Less));
        }
        assert_eq!(
            compare_builds("0.0.1+framework.1.a", "0.0.1+framework.1.b"),
            Some(Ordering::Equal)
        );
        assert!(takes_over("0.0.1+framework.1.a", "0.0.1+framework.dev"));
        assert!(is_framework_build("0.1.6+framework.dev"));
        assert!(!is_framework_build("0.1.6+framework"));
        assert_eq!(build_time("0.0.1+framework.dev"), None);
        assert_eq!(build_time("0.0.1+framework.42.a"), Some(42));
        for invalid in ["0.0.1+framework.2", "0.0.1-rc1+framework.1.a"] {
            assert_eq!(compare_builds(invalid, invalid), None);
        }
    }

    #[test]
    fn the_legacy_install_name_sorts_between_the_old_and_actual_build() {
        let old = "0.1.6+1795920106.28030b7d7";
        let new = "0.0.1+framework.1795925000.a";
        let handover = legacy_handover_build(new, old).unwrap();
        assert_eq!(version_of(&handover), Some([0, 1, 6]));
        assert_eq!(build_time(&handover), Some(1795920107));
        assert!(!is_framework_build(&handover));
        assert!(takes_over(&handover, old));
        assert!(takes_over(new, &handover));
        assert_eq!(legacy_handover_build(new, &handover), Some(handover));
        assert_eq!(legacy_handover_build(old, old), None);
        assert_eq!(legacy_handover_build(new, new), None);
    }
}
