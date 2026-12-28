//! Selects a release, runs its standalone installer and presents the result.

use std::cmp::Ordering;
use std::io::{self, IsTerminal as _, Write as _};
use std::path::Path;
use std::process::Stdio;

use anyhow::{Context, anyhow, bail, ensure};
use facade_base::api_v1::daemon::AgentLabel;
use facade_base::{install, paths};

use crate::output::{println_or_end, single_line};

pub(crate) fn run(version: Option<&str>) -> anyhow::Result<()> {
    let home = paths::facade_home()?;
    let launcher = install::launcher("facade")?;
    let selected = install::selected_build().filter(|_| launcher.is_file());
    if let Some(version) = version {
        let build = install::release_build(version)
            .map_err(|error| {
                anyhow!(
                    "Could not verify the build ID for release {version}: {error:#}.\n  Tip: {}",
                    matching_package()
                )
            })?
            .with_context(|| {
                format!(
                    "Could not update Facade Framework to {version}. The release was not found on GitHub or facadecode.com (HTTP 404).\n  \
                     Tip: Check the version, or run 'facade upgrade' to install the latest release."
                )
            })?;
        if let Some(current) = selected.as_deref() {
            let rank = facade_base::build::compare(&build, current).with_context(|| {
                format!(
                    "Could not compare the selected build {current} at {}",
                    launcher.display()
                )
            })?;
            if rank != Ordering::Greater {
                return up_to_date(current, &launcher);
            }
        }
        return install_version(&build, &home, selected.as_deref());
    }

    let current = selected.clone().unwrap_or_else(facade_base::build::id);
    if let Some(build) = install::latest_stable(&current)
        .context("Could not check for updates from GitHub or facadecode.com")?
    {
        return install_version(&build, &home, selected.as_deref());
    }

    up_to_date(&current, &launcher)
}

fn up_to_date(current: &str, launcher: &Path) -> anyhow::Result<()> {
    if io::stdout().is_terminal() {
        present(
            launcher,
            &format!(
                "Facade Framework {} is already installed{}.",
                facade_base::build::version_text(current),
                build_note(current)
            ),
        );
        return Ok(());
    }
    if let Some(bin) = launcher.parent().filter(|_| launcher.is_file()) {
        println_or_end!(
            "Facade Framework {current} is already up to date in {}.",
            bin.display()
        );
    } else {
        println_or_end!("Facade Framework {current} is already up to date.");
    }
    Ok(())
}

fn matching_package() -> &'static str {
    if cfg!(windows) {
        "Please use the latest installer with -Package and the matching release archive."
    } else {
        "Please use the latest installer with --package and the matching release archive."
    }
}

fn install_version(build: &str, home: &Path, previous: Option<&str>) -> anyhow::Result<()> {
    let version = facade_base::build::version_text(build);
    ensure!(
        facade_base::build::commit_time(build).is_some(),
        "Could not verify a dated build ID for release {version}.\n  Tip: {}",
        matching_package()
    );
    let output = install::upgrade_command(version, build, home)?
        .env("FACADE_UPGRADE_REPORT", "1")
        .env("FACADE_UPGRADE_ASSET_REPORT", "1")
        .stdin(Stdio::inherit())
        .output()
        .context("Could not update Facade Framework because the installer could not start")?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut installed = None;
    let mut asset_error = None;
    let mut download_error = None;
    let mut refused = false;
    let mut blockers = Vec::new();
    let mut diagnostics = Vec::new();
    for line in stdout.lines() {
        if let Some(payload) = line.strip_prefix("facade-upgrade-asset-error ") {
            asset_error = payload
                .split_once(' ')
                .map(|(asset, status)| (asset, http_status(status)));
        } else if let Some(status) = line.strip_prefix("facade-upgrade-download-error ") {
            download_error = Some(status);
        } else if line == "facade-upgrade-installer-refused" {
            refused = true;
        } else if let Some(payload) = line.strip_prefix("facade-upgrade-blockers ") {
            if let Ok(agents) = serde_json::from_str::<Vec<AgentLabel>>(payload) {
                blockers = agents;
            }
        } else if is_install_receipt(line) {
            installed = Some(line);
        } else {
            diagnostics.push(line);
        }
    }

    if !output.status.success() {
        if refused {
            bail!(
                "Could not update Facade Framework to {build}. The installer cannot verify the exact build ID.\n  Tip: {}",
                matching_package()
            );
        }
        if let Some((asset, Some(status))) = asset_error {
            return Err(asset_http_error(version, asset, status));
        }
        if asset_error.is_none()
            && download_error.is_none()
            && blockers.is_empty()
            && let Some(failure) =
                install::legacy_package_failure(version, &String::from_utf8_lossy(&output.stderr))
            && let Some(status) = failure.http_status
        {
            return Err(asset_http_error(version, &failure.asset, status));
        }
    }

    let _ = io::stderr().write_all(&output.stderr);
    for line in diagnostics {
        eprintln!("{line}");
    }
    if output.status.success() {
        let receipt = installed.context(
            "Could not confirm the Facade Framework update. The installer reported no result.",
        )?;
        match receipt_parts(receipt) {
            Some((installed, selected, bin)) if io::stdout().is_terminal() => {
                let launcher = Path::new(bin).join(if cfg!(windows) {
                    "facade.exe"
                } else {
                    "facade"
                });
                let headline = if installed {
                    updated(previous, selected)
                } else {
                    format!(
                        "Facade Framework {} is already installed{}.",
                        facade_base::build::version_text(selected),
                        build_note(selected)
                    )
                };
                present(&launcher, &headline);
            }
            _ => println_or_end!("{receipt}"),
        }
        return Ok(());
    }
    if let Some((asset, None)) = asset_error {
        bail!(
            "Could not update Facade Framework to {version} because {asset} could not be downloaded."
        );
    }
    if let Some(status) = download_error {
        if http_status(status).is_some() {
            bail!(
                "Could not update Facade Framework. The installer download returned HTTP {status}."
            );
        }
        bail!("Could not update Facade Framework because the installer could not be downloaded.");
    }
    if !blockers.is_empty() {
        let agents = blockers
            .iter()
            .map(|agent| {
                format!(
                    "{} ({})",
                    single_line(&agent.name),
                    single_line(&agent.address)
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        bail!(
            "Could not update Facade Framework while incompatible agents are running.\n  \
             Tip: Stop these agents before trying again: {agents}."
        );
    }
    bail!(
        "Could not update Facade Framework. The installer failed ({}).",
        output.status
    );
}

fn http_status(status: &str) -> Option<u16> {
    if matches!(status.as_bytes(), [b'1'..=b'5', b'0'..=b'9', b'0'..=b'9']) {
        status.parse().ok()
    } else {
        None
    }
}

fn asset_http_error(version: &str, asset: &str, status: u16) -> anyhow::Error {
    anyhow!(
        "Could not update Facade Framework to {version}. The download of {asset} returned HTTP {status}."
    )
}

fn is_install_receipt(line: &str) -> bool {
    receipt_parts(line).is_some()
}

/// The installer's receipt: whether it installed, the BUILD the home selects and its program folder.
fn receipt_parts(line: &str) -> Option<(bool, &str, &str)> {
    let line = line.strip_suffix('.')?;
    let (installed, receipt, separator) = match line.strip_prefix("Installed ") {
        Some(rest) => (true, rest, " in "),
        None => (false, line, " is already up to date in "),
    };
    let (build, bin) = receipt
        .strip_prefix("Facade Code Framework ")
        .or_else(|| receipt.strip_prefix("Facade "))?
        .split_once(separator)?;
    (facade_base::build::compare(build, build).is_some() && !bin.is_empty())
        .then_some((installed, build, bin))
}

/// The check mark and arrow the installer draws: plain ones in an older Windows console window.
fn marks() -> (&'static str, &'static str) {
    if cfg!(windows) && std::env::var_os("WT_SESSION").is_none() {
        ("OK", "->")
    } else {
        ("\u{2714}", "\u{2192}")
    }
}

/// What the installer tells a person: a check mark and its headline, then where the Shell is.
fn present(launcher: &Path, headline: &str) {
    println_or_end!("\n{} {headline}", marks().0);
    if launcher.is_file() {
        println_or_end!("  Location: {}", facade_base::settings::shown(launcher));
    }
}

/// `Updated Facade Framework 0.1.5 → 0.1.6 (build e13e14f).`, or for the same version, its two builds.
fn updated(previous: Option<&str>, selected: &str) -> String {
    let version = facade_base::build::version_text(selected);
    let arrow = marks().1;
    match previous.map(|previous| (previous, facade_base::build::version_text(previous))) {
        None => format!(
            "Installed Facade Framework {version}{}.",
            build_note(selected)
        ),
        Some((_, before)) if before != version => {
            format!(
                "Updated Facade Framework {before} {arrow} {version}{}.",
                build_note(selected)
            )
        }
        Some((previous, _)) => format!(
            "Updated Facade Framework {version} (build {} {arrow} {}).",
            short_build(previous),
            short_build(selected)
        ),
    }
}

/// `e13e14f` for the BUILD 0.1.6+1795665988.e13e14faa…, or nothing for a bare version.
fn short_build(build: &str) -> &str {
    let Some((_, tail)) = build.split_once('+') else {
        return "";
    };
    let id = tail.rsplit('.').next().unwrap_or(tail);
    id.get(..7).unwrap_or(id)
}

/// ` (build e13e14f)`, or nothing for a bare version.
fn build_note(build: &str) -> String {
    match short_build(build) {
        "" => String::new(),
        id => format!(" (build {id})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEW: &str = "0.1.6+1795665988.e13e14faa8be46ae69e192c8c0a175959185aeab";

    #[test]
    fn a_person_reads_which_version_and_build_the_upgrade_selected() {
        let arrow = marks().1;
        assert_eq!(
            updated(None, NEW),
            "Installed Facade Framework 0.1.6 (build e13e14f)."
        );
        assert_eq!(
            updated(Some("0.1.5+1795000000.aaaaaaa1111"), NEW),
            format!("Updated Facade Framework 0.1.5 {arrow} 0.1.6 (build e13e14f).")
        );
        assert_eq!(
            updated(
                Some("0.1.6+1795524945.af9bb4b8c35ab61974e71bd9a2b515a4dc5c25bd"),
                NEW
            ),
            format!("Updated Facade Framework 0.1.6 (build af9bb4b {arrow} e13e14f).")
        );
        assert_eq!(build_note("0.1.6"), "");
        let bin = "/home/a/.facade/framework/bin";
        for product in ["Facade Code Framework", "Facade"] {
            assert_eq!(
                receipt_parts(&format!("Installed {product} {NEW} in {bin}.")),
                Some((true, NEW, bin))
            );
            assert_eq!(
                receipt_parts(&format!("{product} {NEW} is already up to date in {bin}.")),
                Some((false, NEW, bin))
            );
        }
    }
}
