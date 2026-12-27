//! Installation and upgrades, including how Facade Framework selects a release and which programs
//! and launchers it replaces.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use facade_scenarios::builds::*;
use facade_scenarios::serde_json::json;
use facade_scenarios::*;

#[cfg(debug_assertions)]
mod release_sources {
    use super::*;

    const GITHUB: &str = "https://github.com/y5ez3g/facadecode/releases";
    const MIRROR: &str = "https://facadecode.com";
    const GITHUB_LATEST: &str = "https://github.com/y5ez3g/facadecode/releases/latest";
    const GITHUB_METADATA: &str = "https://github.com/y5ez3g/facadecode/releases/latest/download/facade-framework-version.txt";
    const MIRROR_METADATA: &str = "https://facadecode.com/facade-framework-version.txt";

    struct Releases {
        folder: PathBuf,
        curl: PathBuf,
        // If the client misses the test curl override, a normal HTTPS fetch can only reach this
        // isolated, closed-to-clients proxy socket.
        proxy: std::net::TcpListener,
    }

    impl Releases {
        fn new(home: &TestHome) -> Self {
            let folder = home.folder().join("release-fixture");
            let script = format!(
                "#!/bin/sh\nfixture='{}'\n{}",
                sh_path(&folder).replace('\'', "'\\''"),
                CURL
            );
            let curl = install_script(&folder, "qa-curl", &script);
            let proxy = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
            Self {
                folder,
                curl,
                proxy,
            }
        }

        fn response(&self, route: &str, code: u16, body: &str) {
            std::fs::write(
                self.folder.join(format!("{route}.status")),
                format!("{code}\n"),
            )
            .unwrap();
            std::fs::write(self.folder.join(format!("{route}.body")), body).unwrap();
        }

        fn redirect(&self, location: &str) {
            self.response("redirect", 302, "");
            std::fs::write(self.folder.join("redirect.location"), location).unwrap();
        }

        fn upgrade(&self, home: &TestHome, arguments: &[&str]) -> std::process::Output {
            self.upgrade_command(home, arguments)
                .output()
                .expect("could not run facade upgrade")
        }

        fn upgrade_command(&self, home: &TestHome, arguments: &[&str]) -> std::process::Command {
            let proxy = format!("http://{}", self.proxy.local_addr().unwrap());
            let mut command = home.command(&test_binaries().facade);
            command
                .env("FACADE_TEST_RELEASE_CURL", &self.curl)
                .env("HTTPS_PROXY", &proxy)
                .env("ALL_PROXY", &proxy)
                .env("NO_PROXY", "")
                .arg("upgrade")
                .args(arguments)
                .stdin(Stdio::null());
            command
        }

        fn requests(&self) -> Vec<String> {
            std::fs::read_to_string(self.folder.join("requests"))
                .expect("curl fixture received the HTTP requests")
                .lines()
                .map(str::to_string)
                .collect()
        }
    }

    const CURL: &str = r#"
set -eu
url=
output=
format=
head=no
fail=no
while [ "$#" -gt 0 ]; do
    case "$1" in
        --output|-o) output=$2; shift 2 ;;
        --write-out|-w) format=$2; shift 2 ;;
        --url) url=$2; shift 2 ;;
        --proto|--proto-redir|--connect-timeout|--max-time|--max-redirs) shift 2 ;;
        -q|--disable|--silent|--show-error|-sS|-s|-L|--location) shift ;;
        -I|--head|-sSI|-IsS) head=yes; shift ;;
        -f|-fsL|-fsS|-fsSL|--fail|--fail-with-body) fail=yes; shift ;;
        https://*) url=$1; shift ;;
        *) printf '%s\n' "Unexpected curl argument: $1" >&2; exit 64 ;;
    esac
done
printf '%s\n' "$url" >> "$fixture/requests"
case "$url" in
    https://facadecode.com/facade-framework-version.txt) route=mirror ;;
    https://github.com/y5ez3g/facadecode/releases/latest/download/facade-framework-version.txt) route=github ;;
    https://github.com/y5ez3g/facadecode/releases/latest) route=redirect ;;
    https://github.com/y5ez3g/facadecode/releases/download/framework%2F*/facade-framework-version.txt) route=github-fixed ;;
    https://facadecode.com/releases/framework/*/facade-framework-version.txt) route=mirror-fixed ;;
    https://github.com/y5ez3g/facadecode/releases/download/extension%2F*/facade-framework-version.txt) route=github-legacy-fixed ;;
    https://facadecode.com/releases/*/facade-framework-version.txt) route=mirror-legacy-fixed ;;
    https://github.com/y5ez3g/facadecode/releases/download/framework%2F*/install.*|https://github.com/y5ez3g/facadecode/releases/download/extension%2F*/install.*) route=installer ;;
    https://facadecode.com/releases/*/install.*) route=installer ;;
    https://github.com/y5ez3g/facadecode/releases/download/extension%2F*/facade-framework-*|https://facadecode.com/releases/*/facade-framework-*) route=archive ;;
    https://github.com/y5ez3g/facadecode/releases/download/extension%2F*/SHA256SUMS|https://facadecode.com/releases/*/SHA256SUMS) route=checksums ;;
    *) printf '%s\n' "Unexpected release URL: $url" >&2; exit 64 ;;
esac
if [ "$route" = installer ] && [ -n "$output" ] && [ "${QA_REQUIRE_IN_MEMORY_INSTALLER:-}" = yes ]; then
    printf '%s\n' 'The installer download used an output file' >&2
    exit 64
fi
case "$route:$head" in
    mirror:no|github:no|mirror-fixed:no|github-fixed:no|mirror-legacy-fixed:no|github-legacy-fixed:no|archive:yes|checksums:yes) expected=$(printf '\t%%{http_code}') ;;
    redirect:yes) expected=$(printf '%%{redirect_url}\t%%{http_code}') ;;
    installer:no) expected='%{http_code}' ;;
    *) printf '%s\n' "Unexpected release request: $route:$head" >&2; exit 64 ;;
esac
if [ "$format" != "$expected" ]; then
    printf '%s\n' "Unexpected curl write-out for $route: [$format]" >&2
    exit 64
fi
IFS= read -r code < "$fixture/$route.status"
# Keep a possible final unterminated line, including any CR bytes.
write_file() {
    line=
    while IFS= read -r line; do
        printf '%s\n' "$line"
    done < "$1"
    printf '%s' "$line"
}
body() {
    if [ "$head" = yes ]; then
        printf 'HTTP/1.1 %s\r\n\r\n' "$code"
    elif [ "$fail" = no ] || [ "$code" -lt 400 ]; then
        write_file "$fixture/$route.body"
    fi
}
case "$output" in
    NUL|/dev/null) ;;
    "") body ;;
    *) body > "$output" ;;
esac
while [ -n "$format" ]; do
    case "$format" in
        '%{http_code}'*) printf '%s' "$code"; format=${format#'%{http_code}'} ;;
        '%{response_code}'*) printf '%s' "$code"; format=${format#'%{response_code}'} ;;
        '%{redirect_url}'*) write_file "$fixture/$route.location"; format=${format#'%{redirect_url}'} ;;
        '%{url_effective}'*) printf '%s' "$url"; format=${format#'%{url_effective}'} ;;
        '\n'*) printf '\n'; format=${format#??} ;;
        *) printf '%s' "${format%"${format#?}"}"; format=${format#?} ;;
    esac
done
if [ "$fail" = yes ] && [ "$code" -ge 400 ]; then exit 22; fi
"#;

    fn tagged_asset(origin: &str, version: &str, asset: &str, framework: bool) -> String {
        let release = match (origin == GITHUB, framework) {
            (true, true) => format!("{origin}/download/framework%2F{version}"),
            (true, false) => format!("{origin}/download/extension%2F{version}"),
            (false, true) => format!("{origin}/releases/framework/{version}"),
            (false, false) => format!("{origin}/releases/{version}"),
        };
        format!("{release}/{asset}")
    }

    fn installer_url(origin: &str, version: &str) -> String {
        tagged_asset(origin, version, installer_asset(), true)
    }

    fn installer_asset() -> &'static str {
        if cfg!(windows) {
            "install.ps1"
        } else {
            "install.sh"
        }
    }

    fn fixed_marker_requests(version: &str) -> Vec<String> {
        [GITHUB, MIRROR]
            .map(|origin| tagged_asset(origin, version, "facade-framework-version.txt", true))
            .to_vec()
    }

    fn legacy_marker_requests(version: &str) -> [String; 2] {
        [GITHUB, MIRROR]
            .map(|origin| tagged_asset(origin, version, "facade-framework-version.txt", false))
    }

    fn dated_build(version: &str) -> String {
        format!("{version}+framework.1700000000.{}", "c".repeat(40))
    }

    fn fixed_marker(sources: &Releases, version: &str) -> String {
        let build = dated_build(version);
        sources.response("github-fixed", 200, &format!("{build}\n"));
        sources.response("mirror-fixed", 200, &format!("{build}\n"));
        build
    }

    fn installer_receipt() -> &'static str {
        if cfg!(windows) {
            "param([string] $Version, [string] $ExpectedBuild, [string] $InstallRoot, [switch] $NoPath)\n\
             if (!$ExpectedBuild -or !$NoPath -or $InstallRoot -ne $env:FACADE_HOME) { exit 64 }\n\
             [Console]::WriteLine(\"Installed Facade $ExpectedBuild in qa-bin.\")\n"
        } else {
            r#"version= expected= root= no_path=no
while [ "$#" -gt 0 ]; do
    case "$1" in
        --version) version=$2; shift 2 ;;
        --expected-build) expected=$2; shift 2 ;;
        --install-root) root=$2; shift 2 ;;
        --no-path) no_path=yes; shift ;;
        *) exit 64 ;;
    esac
done
test -n "$version" && test -n "$expected" && test "$no_path" = yes && test "$root" = "$FACADE_HOME" || exit 64
printf 'Installed Facade %s in qa-bin.\n' "$expected"
"#
        }
    }

    #[test]
    fn default_upgrade_keeps_the_numeric_route_and_pins_the_newer_same_version_build() {
        let home = TestHome::new("upgrade-same-version-pin");
        home.start_fake("existing");
        let build = format!("{CURRENT}+framework.9999999999.{}", "d".repeat(40));
        let sources = Releases::new(&home);
        sources.response("mirror", 200, &build);
        sources.response("github", 200, CURRENT);
        sources.response("installer", 200, installer_receipt());
        let output = sources.upgrade(&home, &[]);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert_eq!(
            stdout(&output),
            format!("Installed Facade {build} in qa-bin.\n")
        );
        assert_eq!(
            sources.requests().last(),
            Some(&installer_url(GITHUB, CURRENT))
        );
    }

    #[test]
    fn upgrade_selects_the_highest_valid_stable_version() {
        let build_8 = dated_build("0.1.8");
        let build_9 = dated_build("0.1.9");
        let build_10 = dated_build("0.1.10");
        let lf = format!("{build_9}\n");
        let crlf = format!("{build_10}\r\n");
        for (name, mirror, github, wanted) in [
            ("both", (200, lf.as_str()), (200, crlf.as_str()), "0.1.10"),
            ("mirror", (200, build_8.as_str()), (404, ""), "0.1.8"),
            (
                "github",
                (200, "0.1.99-rc.1"),
                (200, build_9.as_str()),
                "0.1.9",
            ),
            (
                "body-lf",
                (200, "0.1.\n99"),
                (200, build_9.as_str()),
                "0.1.9",
            ),
            (
                "body-crlf",
                (200, "0.1.\r\n99"),
                (200, build_9.as_str()),
                "0.1.9",
            ),
            (
                "body-extra-line",
                (200, "0.1.99\r\n\r\n"),
                (200, build_9.as_str()),
                "0.1.9",
            ),
        ] {
            let home = TestHome::new(name);
            let sources = Releases::new(&home);
            sources.response("mirror", mirror.0, mirror.1);
            sources.response("github", github.0, github.1);
            sources.response("installer", 200, installer_receipt());
            let output = sources.upgrade(&home, &[]);
            assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
            assert_eq!(
                stdout(&output),
                format!("Installed Facade {} in qa-bin.\n", dated_build(wanted))
            );
            assert!(output.stderr.is_empty(), "{}", stderr(&output));
            let requests = sources.requests();
            assert_eq!(requests.len(), 3, "{requests:?}");
            assert!(
                requests[..2].iter().any(|url| url == GITHUB_METADATA),
                "{requests:?}"
            );
            assert!(
                requests[..2].iter().any(|url| url == MIRROR_METADATA),
                "{requests:?}"
            );
            assert_eq!(requests[2], installer_url(GITHUB, wanted));
        }
    }

    #[test]
    fn net_36_upgrade_skips_download_when_neither_product_tag_is_newer() {
        for redirect in [
            None,
            Some(format!("{GITHUB}/tag/extension%2F0.1.6")),
            Some(format!("{GITHUB}/tag/extension/0.1.6")),
            Some(format!("{GITHUB}/tag/framework%2F{CURRENT}")),
            Some(format!("{GITHUB}/tag/framework/{CURRENT}")),
        ] {
            let home = TestHome::new("upgrade-current");
            let agent = home.start_fake("existing");
            let daemon = home.daemon_pid();
            let keeper = keeper(&home);
            let sources = Releases::new(&home);
            if let Some(location) = &redirect {
                sources.response("mirror", 404, "");
                sources.response("github", 404, "");
                sources.redirect(location);
            } else {
                sources.response("mirror", 200, CURRENT);
                sources.response("github", 200, CURRENT);
            }
            let output = sources.upgrade(&home, &[]);
            assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
            assert_eq!(
                stdout(&output),
                format!(
                    "Facade Framework {CURRENT_BUILD} is already up to date in {}.\n",
                    home.path.join("framework").join("bin").display()
                )
            );
            assert!(output.stderr.is_empty(), "{}", stderr(&output));
            let mut requests = sources.requests();
            if redirect.is_some() {
                assert_eq!(requests.pop().as_deref(), Some(GITHUB_LATEST));
            }
            requests.sort();
            assert_eq!(requests, [MIRROR_METADATA, GITHUB_METADATA]);
            assert_eq!(home.daemon_pid(), daemon);
            assert!(alive(&keeper) && alive(&agent.process));
        }
    }

    #[test]
    fn a_release_redirect_requires_an_exact_stable_tag() {
        let previous = older();
        let next = newer_version();
        let location = format!("{GITHUB}/tag/extension/{previous}");
        let invalid = "did not redirect to a stable Facade release tag";
        for (redirect, detail) in [
            (format!("{location}\n"), invalid.to_owned()),
            (format!("{location}\r\n"), invalid.to_owned()),
            (format!("{location}-rc.1"), invalid.to_owned()),
            (
                format!("{MIRROR}/tag/extension/{previous}"),
                invalid.to_owned(),
            ),
            (
                format!("{GITHUB}/tag/framework/{next}"),
                format!(
                    "release {next} is newer than this build, but facade-framework-version.txt returned HTTP 404 from both origins"
                ),
            ),
        ] {
            let home = TestHome::new("upgrade-tag");
            let sources = Releases::new(&home);
            sources.response("mirror", 404, "");
            sources.response("github", 404, "");
            sources.redirect(&redirect);
            let output = sources.upgrade(&home, &[]);
            assert_eq!(output.status.code(), Some(1), "{redirect:?}");
            assert!(output.stdout.is_empty(), "{}", stdout(&output));
            assert_eq!(
                stderr(&output),
                format!(
                    "Error: Could not check for updates from GitHub or facadecode.com: {GITHUB}/latest: {detail}\n"
                )
            );
            let mut requests = sources.requests();
            assert_eq!(requests.pop().as_deref(), Some(GITHUB_LATEST));
            requests.sort();
            assert_eq!(requests, [MIRROR_METADATA, GITHUB_METADATA]);
        }
    }

    #[test]
    fn net_41_a_fixed_upgrade_resolves_the_tagged_build_and_pins_it() {
        let home = TestHome::new("upgrade-pin");
        let version = "0.1.6";
        let sources = Releases::new(&home);
        let build = fixed_marker(&sources, version);
        sources.response("github-legacy-fixed", 200, "0.1.6+1700000001.legacy\n");
        sources.response("mirror-legacy-fixed", 200, "0.1.6+1700000001.legacy\n");
        sources.response("installer", 200, installer_receipt());
        let output = sources.upgrade(&home, &["--version", version]);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert_eq!(
            stdout(&output),
            format!("Installed Facade {build} in qa-bin.\n")
        );
        assert!(output.stderr.is_empty(), "{}", stderr(&output));
        let mut expected = fixed_marker_requests(version);
        expected.push(installer_url(GITHUB, version));
        assert_eq!(sources.requests(), expected);
    }

    #[test]
    fn a_fixed_upgrade_uses_the_legacy_tag_if_the_framework_tag_is_missing() {
        let home = TestHome::new("upgrade-legacy-pin");
        let version = "0.1.6";
        let build = format!("{version}+1700000000.{}", "c".repeat(40));
        let sources = Releases::new(&home);
        sources.response("github-fixed", 404, "");
        sources.response("mirror-fixed", 404, "");
        sources.response("github-legacy-fixed", 200, &format!("{build}\n"));
        sources.response("mirror-legacy-fixed", 404, "");
        sources.response("installer", 200, installer_receipt());
        let output = sources.upgrade(&home, &["--version", version]);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert_eq!(
            stdout(&output),
            format!("Installed Facade {build} in qa-bin.\n")
        );
        assert!(output.stderr.is_empty(), "{}", stderr(&output));
        let mut expected = fixed_marker_requests(version);
        expected.extend(legacy_marker_requests(version));
        expected.push(tagged_asset(GITHUB, version, installer_asset(), false));
        assert_eq!(sources.requests(), expected);
    }

    #[test]
    fn a_fixed_upgrade_refuses_without_a_dated_marker_for_its_tag() {
        let other = format!(
            "{}+framework.1700000000.{}",
            newer_version(),
            "c".repeat(40)
        );
        for (status, body) in [(200, other.as_str()), (200, CURRENT_BUILD)] {
            let home = TestHome::new("upgrade-unverified");
            let sources = Releases::new(&home);
            sources.response("github-fixed", status, body);
            sources.response("mirror-fixed", status, body);
            sources.response("github-legacy-fixed", 404, "");
            sources.response("mirror-legacy-fixed", 404, "");
            sources.response("installer", 200, installer_receipt());
            let output = sources.upgrade(&home, &["--version", CURRENT]);
            assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
            assert!(stdout(&output).is_empty(), "{}", stdout(&output));
            let error = stderr(&output);
            assert!(error.contains("facade-framework-version.txt"), "{error}");
            assert!(error.contains("matching release archive"), "{error}");
            assert!(!error.contains(".:"), "one message: {error}");
            let mut expected = fixed_marker_requests(CURRENT);
            expected.extend(legacy_marker_requests(CURRENT));
            assert_eq!(sources.requests(), expected);
            assert!(!home.path.join("framework").exists());
        }
    }

    /// A version neither origin has under either tag is reported once, with what to do.
    #[test]
    fn shell_21_a_fixed_upgrade_to_a_missing_version_says_so_once() {
        let home = TestHome::new("upgrade-missing-version");
        let sources = Releases::new(&home);
        for route in [
            "github-fixed",
            "mirror-fixed",
            "github-legacy-fixed",
            "mirror-legacy-fixed",
        ] {
            sources.response(route, 404, "");
        }
        let version = newer_version();
        let output = sources.upgrade(&home, &["--version", &version]);
        assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
        assert!(output.stdout.is_empty(), "{}", stdout(&output));
        assert_eq!(
            stderr(&output),
            format!(
                "Error: Could not update Facade Framework to {version}. The release was not found on GitHub or facadecode.com (HTTP 404).\n  Tip: Check the version, or run 'facade upgrade' to install the latest release.\n"
            )
        );
        let mut expected = fixed_marker_requests(&version);
        expected.extend(legacy_marker_requests(&version));
        assert_eq!(sources.requests(), expected);
        assert!(!home.path.join("framework").exists());
    }

    #[test]
    fn net_41_a_fixed_upgrade_keeps_a_newer_build_selected_in_the_home() {
        let home = TestHome::new("upgrade-selected-build");
        let build = format!("{CURRENT}+framework.1800000000.{}", "d".repeat(40));
        let program = build_doing_as(&home, &build, "", "");
        let installed = home
            .command(&program)
            .args(["daemon", "--install-only"])
            .output()
            .unwrap();
        assert!(installed.status.success(), "{}", stderr(&installed));
        let sources = Releases::new(&home);
        fixed_marker(&sources, CURRENT);
        sources.response("installer", 200, installer_receipt());
        let output = sources.upgrade(&home, &["--version", CURRENT]);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert_eq!(
            stdout(&output),
            format!(
                "Facade Framework {build} is already up to date in {}.\n",
                home.path.join("framework").join("bin").display()
            )
        );
        assert_eq!(sources.requests(), fixed_marker_requests(CURRENT));
        assert!(!socket_exists(&home.daemon_socket()));
        assert!(!socket_exists(&home.keeper_socket()));
    }

    #[test]
    fn a_fixed_upgrade_does_not_run_an_installer_without_a_build_pin() {
        let home = TestHome::new("upgrade-unpinned-installer");
        let sources = Releases::new(&home);
        let build = fixed_marker(&sources, CURRENT);
        let installer = if cfg!(windows) {
            "param([string] $Version)\n[Console]::Error.WriteLine('Unpinned installer ran')\n"
        } else {
            "printf '%s\\n' 'Unpinned installer ran' >&2\n"
        };
        sources.response("installer", 200, installer);
        let output = sources.upgrade(&home, &["--version", CURRENT]);
        let error = stderr(&output);
        assert_eq!(output.status.code(), Some(1), "{error}");
        assert!(stdout(&output).is_empty(), "{}", stdout(&output));
        assert!(!error.contains("Unpinned installer ran"), "{error}");
        assert!(
            error.contains(&build) && error.contains("matching release archive"),
            "{error}"
        );
        let mut expected = fixed_marker_requests(CURRENT);
        expected.push(installer_url(GITHUB, CURRENT));
        assert_eq!(sources.requests(), expected);
        assert!(!home.path.join("framework").exists());
    }

    #[cfg(windows)]
    #[test]
    fn the_powershell_installer_download_stays_in_memory() {
        let home = TestHome::new("upgrade-memory-download");
        let temp = home.folder().join("outside-download-temp");
        std::fs::create_dir_all(&temp).unwrap();
        let sources = Releases::new(&home);
        let build = fixed_marker(&sources, CURRENT);
        sources.response("installer", 200, installer_receipt());
        let output = sources
            .upgrade_command(&home, &["--version", CURRENT])
            .env("TMP", &temp)
            .env("TEMP", &temp)
            .env("QA_REQUIRE_IN_MEMORY_INSTALLER", "yes")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert_eq!(
            stdout(&output),
            format!("Installed Facade {build} in qa-bin.\n")
        );
        assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn net_43_a_windows_upgrade_refuses_temp_inside_the_selected_home() {
        let home = TestHome::new("upgrade-home-temp");
        let temp = home.path.join("inside-download-temp");
        std::fs::create_dir_all(&temp).unwrap();
        let sources = Releases::new(&home);
        fixed_marker(&sources, CURRENT);
        sources.response("installer", 200, installer_receipt());
        let output = sources
            .upgrade_command(&home, &["--version", CURRENT])
            .env("TMP", &temp)
            .env("TEMP", &temp)
            .output()
            .unwrap();
        let error = stderr(&output);
        assert_eq!(output.status.code(), Some(1), "{error}");
        assert!(stdout(&output).is_empty(), "{}", stdout(&output));
        assert!(
            error.contains("The installer temporary folder")
                && error.contains("is inside the Facade Framework data folder")
                && error.contains("outside the data folder, then try again"),
            "{error}"
        );
        assert!(
            sources
                .requests()
                .iter()
                .all(|url| !url.ends_with("/install.ps1"))
        );
        assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 0);
        assert!(!home.path.join("framework").exists());
    }

    #[test]
    fn missing_fixed_version_installer_names_the_asset_and_status() {
        let home = TestHome::new("upgrade-missing");
        let sources = Releases::new(&home);
        let version = newer_version();
        fixed_marker(&sources, &version);
        sources.response("installer", 404, "");
        let output = sources.upgrade(&home, &["--version", &version]);
        assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
        assert!(output.stdout.is_empty(), "{}", stdout(&output));
        let github = installer_url(GITHUB, &version);
        let asset = github.rsplit_once('/').unwrap().1;
        assert_eq!(
            stderr(&output),
            format!(
                "Error: Could not update Facade Framework to {version}. The download of {asset} returned HTTP 404.\n"
            )
        );
        assert_eq!(
            sources.requests(),
            [
                fixed_marker_requests(&version),
                vec![github, installer_url(MIRROR, &version)]
            ]
            .concat()
        );
    }

    fn target_asset() -> String {
        let os = match std::env::consts::OS {
            "windows" => "win32",
            "macos" => "darwin",
            os => os,
        };
        let arch = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x64"
        };
        let archive = if cfg!(windows) { "zip" } else { "tar.gz" };
        format!("facade-framework-{os}-{arch}.{archive}")
    }

    fn package_download_error(version: &str, asset: &str, product: &str) -> String {
        let prefix = if cfg!(windows) {
            ""
        } else {
            "facade install: "
        };
        format!(
            "{prefix}Could not download {asset} and its checksums for {product} {version} from GitHub or facadecode.com."
        )
    }

    #[test]
    fn an_older_installers_missing_asset_is_reported_with_confirmed_http_status() {
        let version = newer_version();
        let asset = target_asset();
        let detail = package_download_error(&version, &asset, "Facade");
        let installer = if cfg!(windows) {
            format!(
                "param([string] $Version, [string] $ExpectedBuild)\nif (!$ExpectedBuild) {{ exit 64 }}\n[Console]::Error.WriteLine('{detail}')\nexit 1\n"
            )
        } else {
            format!(
                "case \" $* \" in *' --expected-build '*) ;; *) exit 64 ;; esac\nprintf '%s\\n' '{detail}' >&2\nexit 1\n"
            )
        };
        for archive_status in [404, 200] {
            let home = TestHome::new("upgrade-package");
            let sources = Releases::new(&home);
            fixed_marker(&sources, &version);
            sources.response("installer", 200, &installer);
            sources.response("archive", archive_status, "");
            sources.response("checksums", 404, "");
            let missing = if archive_status == 404 {
                asset.as_str()
            } else {
                "SHA256SUMS"
            };
            let output = sources.upgrade(&home, &["--version", &version]);
            assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
            assert!(output.stdout.is_empty(), "{}", stdout(&output));
            assert_eq!(
                stderr(&output),
                format!(
                    "Error: Could not update Facade Framework to {version}. The download of {missing} returned HTTP 404.\n"
                )
            );
            let mut expected = fixed_marker_requests(&version);
            expected.push(installer_url(GITHUB, &version));
            for origin in [
                format!("{GITHUB}/download/extension%2F{version}"),
                format!("{MIRROR}/releases/{version}"),
            ] {
                expected.push(format!("{origin}/{asset}"));
                if archive_status == 200 {
                    expected.push(format!("{origin}/SHA256SUMS"));
                }
            }
            assert_eq!(sources.requests(), expected);
        }
    }

    #[test]
    fn the_shell_uses_the_asset_receipt_it_requested_from_the_installer() {
        let version = newer_version();
        let archive = target_asset();
        let detail = package_download_error(&version, &archive, "Facade Framework");
        for (status, transport) in [
            ("404", "curl: (22) The requested URL returned error: 404"),
            ("-", "curl: (7) Failed to connect to the release host"),
        ] {
            let home = TestHome::new("upgrade-asset-report");
            let sources = Releases::new(&home);
            fixed_marker(&sources, &version);
            let receipt = format!("facade-upgrade-asset-error SHA256SUMS {status}");
            let installer = if cfg!(windows) {
                format!(
                    "param([string] $Version, [string] $ExpectedBuild)\nif (!$ExpectedBuild -or $env:FACADE_UPGRADE_REPORT -ne '1' -or $env:FACADE_UPGRADE_ASSET_REPORT -ne '1') {{ exit 64 }}\n[Console]::Error.WriteLine('{transport}')\n[Console]::WriteLine('{receipt}')\n[Console]::Error.WriteLine('{detail}')\nexit 1\n"
                )
            } else {
                format!(
                    "case \" $* \" in *' --expected-build '*) ;; *) exit 64 ;; esac\ntest \"$FACADE_UPGRADE_REPORT\" = 1 && test \"$FACADE_UPGRADE_ASSET_REPORT\" = 1 || exit 64\nprintf '%s\\n' '{transport}' >&2\nprintf '%s\\n' '{receipt}'\nprintf '%s\\n' '{detail}' >&2\nexit 1\n"
                )
            };
            sources.response("installer", 200, &installer);
            let output = sources.upgrade(&home, &["--version", &version]);
            assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
            assert!(output.stdout.is_empty(), "{}", stdout(&output));
            let error = stderr(&output);
            if status == "404" {
                assert_eq!(
                    error,
                    format!(
                        "Error: Could not update Facade Framework to {version}. The download of SHA256SUMS returned HTTP 404.\n"
                    )
                );
            } else {
                assert!(error.contains(&format!("Could not update Facade Framework to {version}")));
                assert!(error.contains("SHA256SUMS"), "{error}");
                assert_eq!(error.lines().filter(|line| *line == transport).count(), 1);
                assert_eq!(error.lines().filter(|line| *line == detail).count(), 1);
            }
            let mut expected = fixed_marker_requests(&version);
            expected.push(installer_url(GITHUB, &version));
            assert_eq!(sources.requests(), expected);
        }
    }

    #[test]
    fn a_release_check_failure_cannot_choose_an_installer() {
        let home = TestHome::new("upgrade-no-version");
        let sources = Releases::new(&home);
        sources.response("mirror", 500, "");
        sources.response("github", 404, "");
        let output = sources.upgrade(&home, &[]);
        assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
        assert!(output.stdout.is_empty(), "{}", stdout(&output));
        assert!(
            stderr(&output)
                .starts_with("Error: Could not check for updates from GitHub or facadecode.com: "),
            "{}",
            stderr(&output)
        );
        let mut requests = sources.requests();
        requests.sort();
        assert_eq!(requests, [MIRROR_METADATA, GITHUB_METADATA]);
    }
}

/// A pre-release of this Facade Framework's version.
fn pre_release() -> String {
    format!("{CURRENT}-rc1")
}

/// An equal candidate leaves the selected binaries in use after the services sleep.
#[cfg(any(windows, target_os = "linux"))]
#[test]
fn an_equal_build_with_different_bytes_leaves_the_selected_services() {
    keep_equal_build_bytes(false);
}

/// An existing build folder may hold a hard link to the earlier program.
#[cfg(target_os = "linux")]
#[test]
fn an_equal_build_with_different_bytes_leaves_the_selected_hard_link() {
    keep_equal_build_bytes(true);
}

#[cfg(any(windows, target_os = "linux"))]
fn keep_equal_build_bytes(hard_link: bool) {
    let home = TestHome::new(if hard_link {
        "samebuildlink"
    } else {
        "samebuildcopy"
    });
    let binaries = test_binaries();
    let copy = |name: &str, marker: &[u8]| {
        let folder = home.folder().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join(program_name("facade"));
        copy_executable_with_suffix(&binaries.facade, &program, marker);
        copy_executable(&binaries.mcp, &folder.join(program_name("facade-mcp")));
        #[cfg(windows)]
        {
            let conpty = folder.join("conpty");
            std::fs::create_dir_all(&conpty).unwrap();
            for file in std::fs::read_dir(binaries.facade.parent().unwrap().join("conpty")).unwrap()
            {
                let file = file.unwrap();
                std::fs::copy(file.path(), conpty.join(file.file_name())).unwrap();
            }
        }
        program
    };
    let before = copy("before", b"\nfacade same build: old\n");
    let after = copy("after", b"\nfacade same build: new\n");
    let old_bytes = std::fs::read(&before).unwrap();
    let new_bytes = std::fs::read(&after).unwrap();
    assert!(old_bytes != new_bytes);
    // Use the normal install path: the harness otherwise asks debug builds for test-only links.
    let start = |program: &Path, name: &str| {
        let output = home
            .command(program)
            .env_remove("FACADE_TEST_LINK_PROGRAMS")
            .args(["start", "-d", "--name", name, "fake"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}\n{}",
            stderr(&output),
            home.keeper_log(),
            home.daemon_log()
        );
        home.started_agent(&stdout(&output))
    };
    let first = start(&before, "before");
    let hello = home.hello_result().unwrap();
    let build = hello["build"].as_str().unwrap().to_string();
    let previous_keeper = process_identity(home.keeper_pid().unwrap());
    let previous_daemon = process_identity(home.daemon_pid().unwrap());
    assert!(service_images_match(
        &home, "before", &old_bytes, &new_bytes
    ));
    {
        let mut wire = connect(&home);
        let removed = wire.call("agent.remove", json!({ "target": first.id }));
        assert!(removed.get("error").is_none(), "{removed}");
    }
    assert!(
        wait_until(LOADED_TIMEOUT, || !alive(&previous_keeper)
            && !alive(&previous_daemon)),
        "the earlier services have not ended\n{}\n{}",
        home.keeper_log(),
        home.daemon_log()
    );
    assert!(!alive(&first.process), "the earlier fake CLI has ended");
    let installed = home
        .path
        .join("framework/bin")
        .join(&build)
        .join(program_name("facade"));
    assert!(std::fs::read(&installed).unwrap() == old_bytes);
    #[cfg(target_os = "linux")]
    if hard_link {
        std::fs::remove_file(&installed).unwrap();
        std::fs::hard_link(&before, &installed).unwrap();
        use std::os::unix::fs::MetadataExt;
        assert_eq!(
            std::fs::metadata(&before).unwrap().ino(),
            std::fs::metadata(&installed).unwrap().ino()
        );
    }
    eprintln!(
        "existing home build={build}, hard_link={hard_link}, previous keeper={} and daemon={} ended",
        previous_keeper.pid, previous_daemon.pid
    );
    let second = start(&after, "after");
    assert_eq!(
        home.hello_result().unwrap()["build"],
        build,
        "the build ID stays the same"
    );
    assert!(alive(&second.process), "the new fake CLI runs");
    assert!(
        service_images_match(&home, "after", &old_bytes, &new_bytes),
        "both services start from the selected installation"
    );
    assert!(std::fs::read(&installed).unwrap() == old_bytes);
    #[cfg(target_os = "linux")]
    if hard_link {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(
            std::fs::metadata(&before).unwrap().ino(),
            std::fs::metadata(&installed).unwrap().ino()
        );
    }
}

/// Reads the service's actual program: /proc keeps the running inode on Linux, even if its path
/// was replaced; Windows reports the image path and holds that file while the service runs.
#[cfg(any(windows, target_os = "linux"))]
fn service_images_match(home: &TestHome, when: &str, old: &[u8], new: &[u8]) -> bool {
    let services = [
        ("keeper", home.keeper_pid().unwrap()),
        ("daemon", home.daemon_pid().unwrap()),
    ];
    let mut matched = true;
    for (role, pid) in services {
        #[cfg(target_os = "linux")]
        let (path, bytes) = {
            let image = PathBuf::from(format!("/proc/{pid}/exe"));
            (
                std::fs::read_link(&image).unwrap(),
                std::fs::read(image).unwrap(),
            )
        };
        #[cfg(windows)]
        let (path, bytes) = {
            let image = program_of(pid).expect("the service's image path");
            let bytes = std::fs::read(&image).unwrap();
            (image, bytes)
        };
        let (is_old, is_new) = (bytes == old, bytes == new);
        let marker = String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(24)..]);
        eprintln!(
            "{when} {role} pid={pid} image={} bytes={} old={is_old} new={is_new} tail={marker:?}",
            path.display(),
            bytes.len()
        );
        matched &= is_old;
    }
    matched
}

/// A prerelease build cannot become a home's selected installation.
#[test]
fn a_pre_release_is_refused_before_a_fresh_home_is_changed() {
    let home = TestHome::new("prerelease");
    let build = pre_release();
    let candidate = program_of_build(&home, &build);
    let detached = home
        .command(&candidate)
        .args(["daemon", "--detach"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        detached.status.code(),
        Some(1),
        "{}{}",
        stdout(&detached),
        stderr(&detached)
    );
    assert!(stderr(&detached).contains(&build), "{}", stderr(&detached));
    assert!(!home.path.join("framework/bin").exists());
    for role in ["daemon", "keeper"] {
        assert!(!home.path.join(format!("framework/{role}.lock")).exists());
    }
}

/// The machine table shows the version and the API keeps the build suffix.
#[test]
fn machine_list_shows_the_version_and_the_api_keeps_the_build() {
    let home = TestHome::new("machineversion");
    let build = format!("{CURRENT}+framework.1700000000.{}", "a".repeat(40));
    let program = program_of_build(&home, &build);
    let output = home
        .command(&program)
        .args(["machine", "list"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let table = stdout(&output);
    assert_eq!(Table::parse(&table).column("Version"), [CURRENT], "{table}");

    let listed = connect(&home).call_ok("machine.list", json!({}));
    assert_eq!(listed["machines"][0]["build"], build);
}

#[test]
#[cfg(unix)]
fn install_only_refuses_linked_program_directories() {
    let selected = facade_base::build::id();
    for link in ["bin".into(), format!("bin/{selected}")] {
        let home = TestHome::new("linked-program-directory");
        let isolated = home.folder().join("unselected-program-directory");
        std::fs::create_dir(&isolated).unwrap();
        let sentinel = isolated.join("keep");
        std::fs::write(&sentinel, b"unchanged").unwrap();
        let managed = home.path.join("framework").join(&link);
        std::fs::create_dir_all(managed.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&isolated, &managed).unwrap();

        let offered = home.run_facade(&["daemon", "--install-only"]);
        assert_eq!(offered.status.code(), Some(1), "{}", stderr(&offered));
        assert_eq!(std::fs::read_link(&managed).unwrap(), isolated);
        assert_eq!(std::fs::read_dir(&isolated).unwrap().count(), 1);
        assert_eq!(std::fs::read(&sentinel).unwrap(), b"unchanged");
        assert!(!socket_exists(&home.daemon_socket()));
        assert!(!socket_exists(&home.keeper_socket()));
    }
}

#[test]
#[cfg(unix)]
fn install_keeps_core_custody_and_repairs_legacy_launchers() {
    let home = TestHome::new("previous-launchers");
    let core = home.path.join("core");
    let bin = core.join("bin");
    let old = bin.join("0.1.6");
    std::fs::create_dir_all(&old).unwrap();
    for name in ["facade", "facade-mcp"] {
        std::fs::write(old.join(name), b"previous build").unwrap();
        std::os::unix::fs::symlink(Path::new("0.1.6").join(name), bin.join(name)).unwrap();
    }
    let database = core.join("facade.db");
    std::fs::write(&database, b"saved records").unwrap();
    let stale = facade_base::process::own_identity().unwrap();
    let stale = json!({ "pid": stale.pid, "birth": stale.birth }).to_string();
    let record = core.join("daemon.lock");
    std::fs::write(&record, &stale).unwrap();

    let held = facade_base::test_support::lock_keeper_if_unowned(&core)
        .unwrap()
        .unwrap();
    let deferred = home.run_facade(&["daemon", "--install-only"]);
    assert!(deferred.status.success(), "{}", stderr(&deferred));
    let notice = stderr(&deferred);
    assert!(
        notice.starts_with(
            "Could not check the previous version of Facade Framework for running agents"
        ) && notice.trim_end().ends_with(&format!(
            "The launchers in {} still start that version.\n  Tip: Let its agents finish or \
                 stop them, then run the installer again.",
            bin.display()
        )),
        "{notice}"
    );
    for name in ["facade", "facade-mcp"] {
        assert_eq!(
            bin.join(name).canonicalize().unwrap(),
            old.join(name).canonicalize().unwrap()
        );
        assert_eq!(std::fs::read(old.join(name)).unwrap(), b"previous build");
    }
    drop(held);

    let launcher = bin.join("facade");
    std::fs::remove_file(&launcher).unwrap();
    std::fs::write(&launcher, b"previous build").unwrap();
    let failed = home.run_facade(&["daemon", "--install-only"]);
    let diagnostic = stderr(&failed);
    assert_eq!(failed.status.code(), Some(1), "{diagnostic}");
    assert!(
        diagnostic.contains(launcher.to_str().unwrap()),
        "{diagnostic}"
    );
    assert!(
        diagnostic.contains("then run the installer again"),
        "{diagnostic}"
    );
    let cause = std::io::Error::from_raw_os_error(libc::EINVAL).to_string();
    assert!(diagnostic.contains(cause.as_str()), "{diagnostic}");
    assert_eq!(std::fs::read(&launcher).unwrap(), b"previous build");
    assert_eq!(
        bin.join("facade-mcp").canonicalize().unwrap(),
        home.path
            .join("framework/bin/facade-mcp")
            .canonicalize()
            .unwrap()
    );
    std::fs::remove_file(&launcher).unwrap();
    std::os::unix::fs::symlink("0.1.6/facade", launcher).unwrap();

    for _ in 0..2 {
        let migrated = home.run_facade(&["daemon", "--install-only"]);
        assert!(migrated.status.success(), "{}", stderr(&migrated));
        assert_eq!(stderr(&migrated), "");
        for name in ["facade", "facade-mcp"] {
            let link = std::fs::read_link(bin.join(name)).unwrap();
            let build = link.iter().next().unwrap().to_str().unwrap();
            assert!(facade_base::build::compare(build, build).is_some());
            let launcher = bin.join(name).canonicalize().unwrap();
            let selected = home.path.join("framework/bin").join(name);
            assert_eq!(launcher, selected.canonicalize().unwrap());
            assert_eq!(std::fs::read(old.join(name)).unwrap(), b"previous build");
        }
        assert_eq!(std::fs::read(&database).unwrap(), b"saved records");
        assert_eq!(std::fs::read_to_string(&record).unwrap(), stale);
    }

    let mut mcp = McpTestClient::spawn(&home, home.command(bin.join("facade-mcp")));
    assert_eq!(mcp.call("list_agents", json!({}))["status"], "success");
}

#[test]
fn a_same_version_newer_build_changes_only_its_selected_home() {
    let first = TestHome::new("home-build-first");
    let second = TestHome::new("home-build-second");
    let older = format!("{CURRENT}+framework.1700000000.{}", "a".repeat(40));
    let newer = format!("{CURRENT}+framework.1700000001.{}", "b".repeat(40));
    let older_program = program_of_build(&first, &older);
    let newer_program = program_of_build(&first, &newer);
    let run = |home: &TestHome, program: &Path, args: &[&str]| {
        let output = home
            .command(program)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}{}",
            stdout(&output),
            stderr(&output)
        );
        stdout(&output)
    };
    let launcher = |home: &TestHome| home.path.join("framework/bin").join(program_name("facade"));
    let selected = |home: &TestHome| {
        let build = launcher_build(&home.path).expect("the home has a selected program set");
        assert_eq!(
            run(home, &launcher(home), &["--version"]),
            format!("facade {build}\n")
        );
        build
    };

    for home in [&first, &second] {
        run(home, &older_program, &["daemon", "--install-only"]);
        assert_eq!(selected(home), older);
        assert!(home.hello_result().is_none());
    }
    run(&first, &newer_program, &["daemon", "--takeover"]);
    run(&first, &older_program, &["daemon", "--install-only"]);
    assert_eq!(selected(&first), newer);
    assert_eq!(selected(&second), older);
    assert!(first.hello_result().is_none());
    assert!(second.hello_result().is_none());

    let reported = run(&second, &launcher(&first), &["--version"]);
    assert_eq!(reported, format!("facade {newer}\n"));
    assert!(second.hello_result().is_none());
    let started = run(
        &second,
        &launcher(&first),
        &["start", "-d", "--name", "other-home", "fake"],
    );
    let agent = second.started_agent(&started);
    assert!(alive(&agent.process));
    assert_eq!(second.hello_result().unwrap()["build"], older);
    assert!(first.hello_result().is_none());

    let refused = second
        .command(&newer_program)
        .args(["daemon", "--install-only"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        refused.status.code(),
        Some(1),
        "{}{}",
        stdout(&refused),
        stderr(&refused)
    );
    assert_eq!(selected(&second), older);
    assert!(alive(&agent.process));
}
