//! Looks up published builds of Facade Framework.

use std::{cmp::Ordering, path::PathBuf};

use anyhow::{Context, Result, bail, ensure};

use super::{RELEASES, WEBSITE};

const VERSION_FILE: &str = "facade-framework-version.txt";

/// Selects the full ID of a newer stable build advertised by the release origins.
pub fn latest_stable(current: &str) -> Result<Option<String>> {
    ensure!(
        crate::platform::build::compare(current, current).is_some(),
        "invalid local build {current}"
    );
    let [website, github] = [
        format!("{WEBSITE}/{VERSION_FILE}"),
        format!("{RELEASES}/latest/download/{VERSION_FILE}"),
    ]
    .map(|url| request(&url).and_then(Response::version));
    let selected = newest_marker(website, github)?;
    Ok(crate::platform::build::takes_over(&selected, current).then_some(selected))
}

/// Returns the build ID for release `version`, or `None` if both download sites return HTTP 404.
pub fn release_build(version: &str) -> Result<Option<String>> {
    ensure!(
        version.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            && crate::platform::build::version_numbers(version).is_some(),
        "invalid release version {version}"
    );
    let responses = super::tagged_asset_urls(version, VERSION_FILE)
        .map(|url| request(&url).map(|response| (url, response)));
    let missing = |result: &Result<(String, Response)>| {
        result
            .as_ref()
            .is_ok_and(|(_, response)| response.http == Some(404))
    };
    if responses.iter().all(missing) {
        return Ok(None);
    }
    let [github, website] = responses.map(|result| {
        let (url, response) = result?;
        let build = response.version()?;
        ensure!(
            crate::platform::build::version_text(&build) == version
                && crate::platform::build::commit_time(&build).is_some()
                && crate::platform::build::is_framework(&build),
            "{url}: expected a dated BUILD for release {version}, found {build}"
        );
        Ok(build)
    });
    newest_marker(website, github).map(Some)
}

fn newest_marker(website: Result<String>, github: Result<String>) -> Result<String> {
    let selected = match (website, github) {
        (Ok(one), Ok(two)) if crate::platform::build::takes_over(&two, &one) => two,
        (Ok(version), _) | (_, Ok(version)) => version,
        (Err(website), Err(github)) => bail!("facadecode.com: {website:#}. GitHub: {github:#}"),
    };
    Ok(selected)
}

struct Response {
    text: String,
    http: Option<u16>,
    exit: std::process::ExitStatus,
    stderr: String,
}

impl Response {
    fn version(self) -> Result<String> {
        ensure!(
            self.exit.success() && matches!(self.http, Some(200..=299)),
            "{VERSION_FILE}: {}",
            self.detail()
        );
        let version = self
            .text
            .strip_suffix("\r\n")
            .or_else(|| self.text.strip_suffix('\n'))
            .unwrap_or(&self.text);
        ensure!(
            crate::platform::build::compare(version, version) == Some(Ordering::Equal),
            "invalid stable build in {VERSION_FILE}"
        );
        Ok(version.to_owned())
    }

    fn detail(&self) -> String {
        if let Some(http) = self.http.filter(|http| self.exit.success() || *http >= 400) {
            return format!("received HTTP {http}");
        }
        if let Some(detail) = self
            .stderr
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
        {
            return detail.to_owned();
        }
        format!("curl returned {}", self.exit)
    }
}

fn request(url: &str) -> Result<Response> {
    let program = curl_program()?;
    let output = crate::platform::programs::command(&program)
        .args([
            "-q",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "-fsS",
            "--connect-timeout",
            "10",
            "--max-time",
            "30",
            "--location",
            // A tab before the HTTP status survives Windows newline conversion.
            "--write-out",
            "\t%{http_code}",
            url,
        ])
        .output()
        .with_context(|| format!("could not run {} for {url}", program.display()))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let (body, status) = stdout.rsplit_once('\t').unwrap_or((&stdout, ""));
    let http = match status.as_bytes() {
        [b'1'..=b'5', b'0'..=b'9', b'0'..=b'9'] => status.parse().ok(),
        _ => None,
    };
    Ok(Response {
        text: body.to_owned(),
        http,
        exit: output.status,
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

pub(super) fn test_curl_program() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    return std::env::var_os("FACADE_TEST_RELEASE_CURL")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    #[cfg(not(debug_assertions))]
    None
}

fn curl_program() -> Result<PathBuf> {
    if let Some(program) = test_curl_program() {
        return Ok(program);
    }
    #[cfg(unix)]
    return Ok(PathBuf::from("curl"));
    #[cfg(windows)]
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .context("could not locate system curl: SystemRoot must be an absolute path")
        .map(|root| root.join(r"System32\curl.exe"))
}
