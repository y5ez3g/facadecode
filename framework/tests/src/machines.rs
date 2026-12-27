//! The direct transport for a scenario whose machines are isolated Facade homes.

use std::fmt::Write as _;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use facade_base::ssh::{
    REMOTE_COLD_UNIX_LOGIN_COMMAND, REMOTE_UNIX_LOGIN_COMMAND, RemoteSystem, remote_platform_probe,
};
use serde_json::{Value, json};

use crate::*;

/// Installs the SSH substitute for these homes before their daemons start.
/// A destination must name one of the test homes. The fixture runs the tested bootstrap and
/// installed Facade Framework on the original standard streams. It can also serve the actual v2 fixture.
pub fn install_machine_ssh(machines: &[(&str, &TestHome)], facade: &Path) {
    let programs: Vec<_> = machines
        .iter()
        .map(|&(destination, home)| (destination, home, facade))
        .collect();
    install_machine_ssh_with_programs(&programs);
}

/// As [`install_machine_ssh`], selecting the installed program independently for each machine.
pub fn install_machine_ssh_with_programs(machines: &[(&str, &TestHome, &Path)]) {
    // The remote login shell runs the bootstrap. On Windows it is Git's own MSYS shell: Git's
    // bin\sh.exe is a Windows program, and the script would reach it through a command line that
    // MSYS reads without the script's inner quotes.
    #[cfg(unix)]
    let shell = crate::shell();
    #[cfg(windows)]
    let shell = crate::git_install().join("usr/bin/sh.exe");
    let utilities = shell_path_entry(shell.parent().unwrap());
    let shell = shell_path(&shell);
    #[cfg(unix)]
    let pause = Path::new("/bin/sleep").to_path_buf();
    #[cfg(windows)]
    let pause = crate::git_install().join("usr/bin/sleep.exe");
    let pause = shell_path(&pause);
    #[cfg(unix)]
    let keygen = Path::new("/usr/bin/ssh-keygen").to_path_buf();
    #[cfg(windows)]
    let keygen = crate::git_install().join("usr/bin/ssh-keygen.exe");
    let keygen = shell_path(&keygen);
    let login_command = shell_literal(REMOTE_UNIX_LOGIN_COMMAND);
    // Framework 0.0.1 used the same Unix reader before it discarded the client's LC_ALL.
    let first_release_login_command = shell_literal(
        &REMOTE_UNIX_LOGIN_COMMAND
            .replace(r#"if [ "${LC_ALL-}" = C ]; then unset LC_ALL; fi; "#, ""),
    );
    let cold_login_prefix = shell_literal(REMOTE_COLD_UNIX_LOGIN_COMMAND);
    // The 0.0.3 caller sends the bootstrap itself in stdin before the v1 frames.
    let release_cold_login = shell_literal(concat!(
        "exec /bin/sh -c '",
        r#"if [ "${LC_ALL-}" = C ]; then unset LC_ALL; fi; "#,
        r#"IFS= read -r bootstrap || exit 1; "#,
        r#"case "${SHELL##*/}" in csh|tcsh) "#,
        r#"IFS= read -r ignored && IFS= read -r ignored || exit 1; "#,
        r#"printf "\n%s\n" facade-csh-login; exec "$SHELL" -l ;; esac; "#,
        r#"command=$(printf "%b" "$bootstrap") || exit 1; exec "$SHELL" -l -c "$command"'"#,
    ));
    let unix_probe = shell_literal(
        std::str::from_utf8(remote_platform_probe(RemoteSystem::Unix))
            .unwrap()
            .trim_end(),
    );
    let mut targets = String::new();
    let mut sources = String::new();
    for (index, &(destination, home, facade)) in machines.iter().enumerate() {
        assert!(
            facade.is_absolute() && facade.is_file(),
            "the SSH fixture needs the tested program: {}",
            facade.display()
        );
        let program = shell_path(facade);
        let path = home.path.to_str().expect("the test home must be UTF-8");
        #[cfg(unix)]
        let unix_home = path.to_owned();
        #[cfg(windows)]
        let unix_home = format!(
            "/{}{}",
            path[..1].to_ascii_lowercase(),
            path[2..].replace('\\', "/")
        );
        let encoded_home: String = path
            .as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let target = shell_literal(destination);
        let ip = shell_literal(&format!("192.0.2.{}", index + 1));
        let source = shell_literal(path);
        let known_hosts = shell_path(&home.user_home().join(".ssh/known_hosts"));
        writeln!(
            sources,
            "  {source}) source_ip={ip}; source_known_hosts={known_hosts} ;;"
        )
        .unwrap();
        let offline = shell_path(&home.folder().join("ssh-offline"));
        let stderr_fixture = shell_path(&home.folder().join("ssh-offline-stderr"));
        let login = shell_path(&home.folder().join("ssh-needs-login"));
        let password_only = shell_path(&home.folder().join("ssh-password-only"));
        let hold = shell_path(&home.folder().join("ssh-hold"));
        let attempts = shell_path(&home.folder().join("ssh-attempts"));
        let discovery = shell_path(&home.folder().join("ssh-discovery"));
        let legacy_login = shell_path(&home.folder().join("ssh-legacy-login-only"));
        let serves = shell_path(&home.folder().join("ssh-serves"));
        let wrong_key = shell_path(&home.folder().join("ssh-proof-other-key"));
        let existing_key = shell_path(&home.folder().join("existing-login-key.pub"));
        let account_keys = shell_path(&home.user_home().join(".ssh/authorized_keys"));
        let administrator_keys = shell_path(
            &home
                .user_home()
                .join("ProgramData/ssh/administrators_authorized_keys"),
        );
        let host_keys = shell_path(&home.folder().join("ssh-host-keys"));
        let return_host_key =
            shell_path(&home.folder().join("ssh-host-keys/ssh_host_ed25519_key.pub"));
        let disconnected = shell_literal(&format!(
            "ssh: connect to host {destination}: Connection refused"
        ));
        let shim = format!("#!/bin/sh\nexport FACADE_HOME={source}\nexec {program} \"$@\"\n");
        for installed in [
            home.user_home().join(".local/bin/facade"),
            home.path.join("framework/bin/facade"),
        ] {
            if installed.exists() {
                continue;
            }
            #[cfg(unix)]
            install_script(installed.parent().unwrap(), "facade", &shim);
            #[cfg(windows)]
            {
                std::fs::create_dir_all(installed.parent().unwrap()).unwrap();
                std::fs::write(&installed, &shim).unwrap();
            }
        }
        install_script(
            &home.fixture_bin(),
            "curl",
            "#!/bin/sh\necho 'The SSH fixture has no download' >&2\nexit 64\n",
        );
        let unix_home = shell_literal(&unix_home);
        let fixture_bin = shell_path_entry(&home.fixture_bin());
        writeln!(
            targets,
            "  {target}|*@{target}|{ip}|*@{ip})
    if [ \"$effective_config\" = yes ]; then
      printf '%s\\n' config >> {discovery}
      if [ \"$port\" = default ]; then port=22; fi
      test -n \"$source_known_hosts\"
      printf 'hostname %s\\nport %s\\nuserknownhostsfile %s\\nhashknownhosts false\\n' \"${{1#*@}}\" \"$port\" \"$source_known_hosts\"
      exit 0
    fi
    if [ \"$identify\" = yes ]; then
      printf '%s\\n' identify >> {discovery}
      printf '%s\\n' 'debug1: Remote protocol version 2.0, remote software version OpenSSH_9.6' > \"$proof\"
      exit 255
    fi
    printf '%s %s %s\\n' \"$mode\" \"$port\" \"$entrypoint\" >> {attempts}
    while [ -e {hold} ]; do {pause} 0.05; done
    [ ! -e {login} ] || denied
    case \"$1\" in
      {ip}|*@{ip}) if [ -f {return_host_key} ]; then
        check_native_trust {ip} {return_host_key}
      fi ;;
    esac
    if [ -n \"$identity\" ]; then
      proof_key=\"$identity.pub\"
      if [ -e {wrong_key} ]; then proof_key={existing_key}; fi
      check_key \"$1\" {account_keys} {administrator_keys}
    elif [ -e {password_only} ] && [ \"$mode\" = batch ]; then
      denied
    fi
    if [ -e {offline} ]; then
      if [ -f {stderr_fixture} ]; then
        while IFS= read -r line; do printf '%s\\n' \"$line\" >&2; done < {stderr_fixture}
      fi
      printf '%s\\n' {disconnected} >&2
      exit 255
    fi
    if [ \"$entrypoint\" = cold ] && [ -e {legacy_login} ]; then
      if [ -s {legacy_login} ]; then
        cat {legacy_login} >&2
      else
        printf '%s\\n' 'The login changed its shell.' >&2
      fi
      exit 255
    fi
    encoded_home={encoded_home}
    native_home={source}
    unix_home={unix_home}
    fixture_bin={fixture_bin}
    program={program}
    serves={serves}
    target_ip={ip}
    export FACADE_TEST_SSH_HOST_KEYS={host_keys}"
        )
        .unwrap();
        for (name, value) in home.isolating_env() {
            if name != "PATH" {
                writeln!(
                    targets,
                    "    export {name}={}",
                    shell_path(Path::new(&value))
                )
                .unwrap();
            }
        }
        writeln!(
            targets,
            "    export FACADE_HOME={}\n    export FAKECLI_LOG={} ;;",
            shell_path(&home.path),
            shell_path(&home.fake_log)
        )
        .unwrap();
    }
    let script = format!(
        r#"#!/bin/sh
set -eu
source_ip=
source_known_hosts=
source_home=$FACADE_HOME
case "$source_home" in
{sources}esac
mode=interactive
port=default
effective_config=no
identify=no
identity=
proof=
control=
identities_only=no
identity_agent=default
strict_host=no
fresh=no
denied() {{
  printf '%s\n' 'Permission denied (publickey).' >&2
  exit 255
}}
check_native_trust() {{
  host=$1
  IFS=' ' read -r key_type key_blob rest < "$2"
  if [ -f "$source_known_hosts" ]; then
    while IFS=' ' read -r candidate_host candidate_type candidate_blob rest; do
      if [ "$candidate_host" = "$host" ] && [ "$candidate_type" = "$key_type" ] && [ "$candidate_blob" = "$key_blob" ]; then
        return 0
      fi
    done < "$source_known_hosts"
  fi
  printf '%s\n' "No ED25519 host key is known for $host and you have requested strict checking." 'Host key verification failed.' >&2
  exit 255
}}
check_key() {{
  destination=$1
  shift
  [ "$mode" = batch ] && [ "$identities_only" = yes ] && [ "$identity_agent" = none ] && [ "$strict_host" = yes ] || exit 64
  case "$identity" in
    "$source_home"/*|"$source_home"\\*) ;;
    *) printf '%s\n' 'test SSH identity must stay inside the initiating Facade home' >&2; exit 64 ;;
  esac
  IFS=' ' read -r key_type key_blob rest < "$identity.pub" || denied
  accepted=no
  for keys do
    [ -f "$keys" ] || continue
    while IFS=' ' read -r candidate_type candidate_blob rest; do
      if [ "$candidate_type" = "$key_type" ] && [ "$candidate_blob" = "$key_blob" ]; then
        accepted=yes
      fi
    done < "$keys"
  done
  [ "$accepted" = yes ] || denied
  if [ -n "$proof" ]; then
    [ "$fresh" = yes ] || exit 64
    case "$proof" in
      "$source_home"/*|"$source_home"\\*) ;;
      *) printf '%s\n' 'test SSH proof must stay inside the initiating Facade home' >&2; exit 64 ;;
    esac
    fingerprint=$({keygen} -l -E sha256 -f "$proof_key")
    fingerprint=${{fingerprint#* }}
    fingerprint=${{fingerprint%% *}}
    printf '%s\n' "debug3: sign_and_send_pubkey: signing using ssh-ed25519 $fingerprint" \
      'debug3: send packet: type 50' 'debug3: receive packet: type 52' \
      "Authenticated to $destination using \"publickey\"." > "$proof"
  fi
}}
while [ "$#" -gt 0 ]; do
  case "$1" in
    -T|-v|-vv|-vvv) shift ;;
    -N) identify=yes; shift ;;
    -G) effective_config=yes; shift ;;
    -o) [ "$#" -ge 2 ] || exit 64
        case "$2" in
          BatchMode=yes) mode=batch ;;
          IdentitiesOnly=yes) identities_only=yes ;;
          IdentityAgent=none) identity_agent=none ;;
          StrictHostKeyChecking=yes) strict_host=yes ;;
          ControlPath=none) fresh=yes ;;
          ControlPath=*) control=${{2#ControlPath=}}; control=${{control%/*}} ;;
        esac
        shift 2 ;;
    -o*=*) shift ;;
    -p) [ "$#" -ge 2 ] || exit 64; port=$2; shift 2 ;;
    -i) [ "$#" -ge 2 ] || exit 64; identity=$2; shift 2 ;;
    -E) [ "$#" -ge 2 ] || exit 64; proof=$2; shift 2 ;;
    -S) [ "$#" -ge 2 ] || exit 64; [ "$2" != none ] || fresh=yes; shift 2 ;;
    -b|-F) [ "$#" -ge 2 ] || exit 64; shift 2 ;;
    --) shift; break ;;
    -*) printf '%s\n' 'unexpected test SSH option' >&2; exit 64 ;;
    *) break ;;
  esac
done
[ "$#" -ge 1 ] || exit 64
cold_login_prefix={cold_login_prefix}
release_cold_login={release_cold_login}
entrypoint=command
if [ "$#" -eq 1 ]; then
  entrypoint=login
elif [ "$#" -eq 2 ]; then
  case "$2" in
    {login_command}|{first_release_login_command}) entrypoint=login ;;
    "$cold_login_prefix"*|"$release_cold_login") entrypoint=cold ;;
  esac
fi
case "$1" in
{targets}  *) printf '%s\n' 'SSH destination does not name a test machine' >&2; exit 64 ;;
esac
# As OpenSSH does once it has logged in (NET-58).
if [ -n "$control" ] && [ ! -d "$control" ]; then
  printf 'unix_listener: cannot bind to path %s: No such file or directory\n' "$control" >&2
  exit 255
fi
if [ -n "$source_ip" ]; then export SSH_CONNECTION="$source_ip 22222 $target_ip 22"; fi
shift
if [ "$#" -eq 5 ] && [ "$1 $2 $3 $4 $5" = "facade machine serve --home-hex $encoded_home" ]; then
  printf '%s\n' wake >> "$serves"
  exec "$program" machine serve --home-hex "$encoded_home"
fi
# The cold reader decodes the bootstrap and leaves stdin positioned at the prefetched input.
if [ "$entrypoint" = cold ]; then
  case "$1" in
    "$release_cold_login") IFS= read -r bootstrap || exit 64 ;;
    "$cold_login_prefix"\'*\')
      bootstrap=${{1#"$cold_login_prefix"}}
      bootstrap=${{bootstrap#\'}}
      bootstrap=${{bootstrap%\'}}
      ;;
    *) exit 64 ;;
  esac
  command=$(printf '%b' "$bootstrap") || exit 64
  case "$command" in
    'exec sh -c '*'facade-bootstrap-begin'*) set -- "${{command#exec }}" ;;
    *) printf '%s\n' 'expected the cold Unix bootstrap' >&2; exit 64 ;;
  esac
fi
# After the login command the first input line is the platform probe. The next command may span lines
# in its quoted script. Consume exactly through its verified machine-serve line so the
# bootstrap can read its own decision on this same stdin.
if [ "$entrypoint" = login ]; then
  IFS= read -r probe || exit 64
  case "$probe" in
    {unix_probe}|'echo "facade-platform-%OS%-$PSHOME"') ;;
    *) exit 64 ;;
  esac
  printf 'QA login\r\nfacade-platform-%%OS%%-\r\n'
  IFS= read -r line || exit 64
  case "$line" in
    'exec sh -c '*) command="$line" ;;
    *) printf '%s\n' 'expected the Unix login bootstrap' >&2; exit 64 ;;
  esac
  while :; do
    case "$line" in
      *'exec "$program" machine serve'*|*'exec "$program" machine ssh-admin'*) break ;;
      *' machine serve '*"--home-hex $encoded_home"\'*|*' machine ssh-admin '*"--home-hex $encoded_home"\'*) break ;;
      *' machine serve '*|*' machine ssh-admin --home-hex '*) printf '%s\n' 'SSH command did not select the isolated Facade home' >&2; exit 64 ;;
    esac
    IFS= read -r line || exit 64
    command="$command
$line"
  done
  case "$command" in
    *facade-bootstrap-begin*) set -- "${{command#exec }}" ;;
    *) printf '%s\n' 'expected the login bootstrap marker' >&2; exit 64 ;;
  esac
fi
[ "$#" -eq 1 ] || exit 64
case "$1" in
  'sh -c '*"--home-hex $encoded_home"*|'sh -c '*'program="$FACADE_HOME/framework/bin/facade"'*) ;;
  *) printf '%s\n' 'SSH command did not select the isolated Facade home' >&2; exit 64 ;;
esac
case "$1" in
  *' machine serve --no-start'*) printf '%s\n' no-start >> "$serves" ;;
  *' machine serve'*) printf '%s\n' wake >> "$serves" ;;
  *' machine ssh-admin'*) printf '%s\n' admin >> "$serves" ;;
esac
# Keep the bootstrap's utilities available and put the fixture's curl refusal first.
export PATH="$fixture_bin":{utilities}:"$PATH"
case "$1" in
  *'program="$FACADE_HOME/framework/bin/facade"'*)
    # Unpack the generated sh -c words. The fixture simulates a Unix login on Windows too.
    eval "set -- $1"
    script=$3
    shift 3
    [ "$1" = facade-install ] || exit 64
    case "$2" in
      ''|"$native_home"|"$unix_home") ;;
      *) printf '%s\n' 'SSH command did not select the isolated Facade home' >&2; exit 64 ;;
    esac
    shift 2
    export FACADE_HOME="$unix_home"
    exec {shell} -c "$script" facade-install "$unix_home" "$@"
    ;;
  *) exec {shell} -c "exec {shell} ${{1#sh }}" ;;
esac
"#
    );
    for (_, home, _) in machines {
        install_script(&home.fixture_bin(), "ssh", &script);
    }
}

fn shell_path(path: &Path) -> String {
    let path = path.to_str().expect("the test SSH path must be UTF-8");
    #[cfg(windows)]
    let path = &path.replace('\\', "/");
    shell_literal(path)
}

/// MSYS path lists use a colon as a separator and need `/c` drive roots.
fn shell_path_entry(path: &Path) -> String {
    #[cfg(unix)]
    {
        shell_path(path)
    }
    #[cfg(windows)]
    {
        let path = path
            .to_str()
            .expect("the test SSH path must be UTF-8")
            .replace('\\', "/");
        let path = match path.split_once(':') {
            Some((drive, rest)) => format!("/{}{rest}", drive.to_ascii_lowercase()),
            None => path,
        };
        shell_literal(&path)
    }
}

fn shell_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub fn machines_json(home: &TestHome) -> Value {
    connect(home).call_ok("machine.list", json!({}))
}

pub fn machine_in(listed: &Value, id: &str) -> Option<Value> {
    listed["machines"]
        .as_array()?
        .iter()
        .find(|row| row["machine_id"] == id)
        .cloned()
}

pub fn machine_json(home: &TestHome, id: &str) -> Option<Value> {
    machine_in(&machines_json(home), id)
}

pub fn wait_for_machine_state(home: &TestHome, id: &str, state: &str) -> Value {
    let mut found = None;
    assert!(
        wait_until(secs(15), || {
            found = machine_json(home, id).filter(|row| row["state"] == state);
            found.is_some()
        }),
        "could not observe {id} in state {state}: {}; {}",
        machines_json(home),
        home.daemon_log()
    );
    found.unwrap()
}

pub fn saved_ssh(machine: &Value, initiator: &str, peer: &str) -> Value {
    machine["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|link| {
            link["kind"] == "saved"
                && link["initiator_machine_id"] == initiator
                && link["machine_id"] == peer
        })
        .cloned()
        .unwrap_or_else(|| panic!("no saved SSH link from {initiator} to {peer}: {machine}"))
}

pub fn name_machine(home: &TestHome, name: &str) -> String {
    let _connection = connect(home);
    let hello = home.hello_result().expect("the local daemon");
    let id = hello["machine_id"]
        .as_str()
        .expect("the local machine")
        .to_string();
    let selector = id.replace('-', "");
    home.run_facade_ok(&["machine", "rename", &selector, name]);
    id
}

pub fn add_saved(home: &TestHome, destination: &str, other: &TestHome) -> String {
    home.run_facade_ok(&[
        "machine",
        "add",
        "--home",
        other.path.to_str().unwrap(),
        destination,
    ])
}

pub struct MachineLink(pub Child);

impl MachineLink {
    pub fn open(home: &TestHome, destination: &str, other: &TestHome) -> Self {
        Self::using(&test_binaries().facade, home, destination, other)
    }

    pub fn using(program: &Path, home: &TestHome, destination: &str, other: &TestHome) -> Self {
        let log = File::create(home.folder().join(format!("connect-{destination}.log"))).unwrap();
        Self(
            home.command(program)
                .args(["machine", "connect", "--home"])
                .arg(&other.path)
                .arg(destination)
                .stdin(Stdio::null())
                .stdout(log.try_clone().unwrap())
                .stderr(log)
                .spawn()
                .unwrap(),
        )
    }
}

impl Drop for MachineLink {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Relays the real handoff between two daemons and records each side of the machine protocol.
pub struct ObservedMachineLink {
    pub front_socket: facade_base::sockets::ClientSocket,
    pub peer_socket: facade_base::sockets::ClientSocket,
    pub pumps: Option<[std::thread::JoinHandle<()>; 2]>,
    pub from_front: std::sync::mpsc::Receiver<ObservedFrame>,
    pub from_peer: std::sync::mpsc::Receiver<ObservedFrame>,
}

pub struct ObservedFrame {
    pub at: Instant,
    pub body: Value,
}

pub const LIVE_ADVERTISE_PROBE: u64 = 10_000;

pub struct AdvertiseProbe {
    pub allow_live_tables: AtomicBool,
    pub destination: String,
}

pub fn advertises_route(frame: &Value, destination: &str) -> bool {
    frame["method"] == "advertise"
        && frame["params"]["machines"].as_array().is_some_and(|rows| {
            rows.iter()
                .any(|row| row["machine_id"] == destination && row["route"] == json!([destination]))
        })
}

pub fn forwards_call(frame: &Value, operation: &str) -> bool {
    frame["method"] == "forward" && frame["params"]["params"]["op"] == operation
}

impl ObservedMachineLink {
    pub fn open(front: &TestHome, peer: &TestHome) -> Self {
        Self::bridge(front, peer, None, None)
    }

    pub fn bridge(
        front: &TestHome,
        peer: &TestHome,
        probe: Option<Arc<AdvertiseProbe>>,
        unanswered_call: Option<&'static str>,
    ) -> Self {
        Self::handoff(
            front,
            peer,
            json!({ "kind": "temporary", "transport": { "kind": "bridge" } }),
            probe,
            None,
            unanswered_call,
        )
    }

    pub fn handoff(
        front: &TestHome,
        peer: &TestHome,
        arguments: Value,
        probe: Option<Arc<AdvertiseProbe>>,
        legacy_route_error: Option<Value>,
        unanswered_call: Option<&'static str>,
    ) -> Self {
        let mut outgoing = ManualReadClient::open(front);
        let transport = arguments["transport"]["kind"].clone();
        outgoing.send(
            1,
            "call",
            json!({ "op": "machine.connect", "args": arguments }),
        );
        let authorization = outgoing
            .read_frame()
            .unwrap()
            .expect("authorize the handoff");
        assert_eq!(authorization["id"], 1, "{authorization}");
        assert_eq!(
            authorization["result"]["transport"]["kind"], transport,
            "{authorization}"
        );
        let incoming = ManualReadClient::before_hello(peer);
        let front_socket = outgoing.writer.try_clone().unwrap();
        let peer_socket = incoming.writer.try_clone().unwrap();
        let legacy_route_error = legacy_route_error.map(|error| {
            Arc::new((
                std::sync::Mutex::new(std::collections::BTreeSet::new()),
                error,
            ))
        });
        let relay = |mut source: ManualReadClient,
                     mut target: facade_base::sockets::ClientSocket,
                     front: bool| {
            let (observed, frames) = std::sync::mpsc::channel();
            let probe = probe.clone();
            let legacy_route_error = legacy_route_error.clone();
            let pump = std::thread::spawn(move || {
                let mut probed = false;
                while let Ok(Some(mut frame)) = source.read_frame() {
                    if let Some((pending, error)) = legacy_route_error.as_deref()
                        && let Some(id) = frame["id"].as_u64()
                    {
                        if front && forwards_call(&frame, "internal.ensure_route") {
                            pending.lock().unwrap().insert(id);
                        } else if !front
                            && frame.get("method").is_none()
                            && pending.lock().unwrap().remove(&id)
                        {
                            frame = json!({ "jsonrpc": "2.0", "id": id, "error": error });
                        }
                    }
                    // The foreground Shell consumes this local handoff result before forwarding.
                    let endpoint_notice = front
                        && matches!(
                            frame["method"].as_str(),
                            Some("connected" | "connect_failed")
                        );
                    let _ = observed.send(ObservedFrame {
                        at: Instant::now(),
                        body: frame.clone(),
                    });
                    let live_table = frame["method"] == "advertise" && frame.get("id").is_none();
                    let control_reply = probe.is_some()
                        && front
                        && frame["id"] == LIVE_ADVERTISE_PROBE
                        && frame.get("method").is_none();
                    let held_table = !front
                        && live_table
                        && probe
                            .as_ref()
                            .is_some_and(|probe| !probe.allow_live_tables.load(Ordering::SeqCst));
                    let dropped_call =
                        front && unanswered_call.is_some_and(|op| forwards_call(&frame, op));
                    if endpoint_notice || control_reply || held_table || dropped_call {
                        continue;
                    }
                    if writeln!(target, "{frame}").is_err() {
                        break;
                    }
                    if !front
                        && live_table
                        && !probed
                        && probe
                            .as_ref()
                            .is_some_and(|probe| advertises_route(&frame, &probe.destination))
                    {
                        // An ID-bearing copy immediately after the live notification is an ordered
                        // barrier. Its error is observed here and never sent to the other Daemon.
                        let mut control = frame;
                        control["id"] = json!(LIVE_ADVERTISE_PROBE);
                        if writeln!(target, "{control}").is_err() {
                            break;
                        }
                        probed = true;
                    }
                }
            });
            (pump, frames)
        };
        let (forward, from_front) = relay(outgoing, peer_socket.try_clone().unwrap(), true);
        let (returning, from_peer) = relay(incoming, front_socket.try_clone().unwrap(), false);
        Self {
            front_socket,
            peer_socket,
            pumps: Some([forward, returning]),
            from_front,
            from_peer,
        }
    }
}

impl Drop for ObservedMachineLink {
    fn drop(&mut self) {
        let _ = self.front_socket.shutdown(std::net::Shutdown::Both);
        let _ = self.peer_socket.shutdown(std::net::Shutdown::Both);
        for pump in self.pumps.take().unwrap() {
            let _ = pump.join();
        }
    }
}

pub fn observed_frame(
    frames: &std::sync::mpsc::Receiver<ObservedFrame>,
    expected: &str,
    matches: impl FnMut(&Value) -> bool,
) -> Value {
    timed_observed_frame(frames, expected, matches).body
}

pub fn timed_observed_frame(
    frames: &std::sync::mpsc::Receiver<ObservedFrame>,
    expected: &str,
    mut matches: impl FnMut(&Value) -> bool,
) -> ObservedFrame {
    let deadline = Instant::now() + LOADED_TIMEOUT;
    loop {
        let frame = frames
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|error| panic!("expected {expected}: {error}"));
        if matches(&frame.body) {
            return frame;
        }
    }
}

pub fn editor_agent_watch(home: &TestHome) -> (DaemonTestClient, Value) {
    let mut viewer = DaemonTestClient::open(home);
    let hello = viewer.hello("ide", DAEMON_API_VERSIONS, json!({}));
    assert_eq!(hello["result"]["api_version"], 1, "{hello}");
    let watch = viewer.request("watch", json!({ "topic": "agents", "args": {} }));
    assert!(watch["result"]["watch"].is_u64(), "{watch}");
    (viewer, watch["result"].clone())
}

pub fn synced_agent_records(viewer: &DaemonTestClient, watch: &Value, holder_id: &str) -> Value {
    let initial = watch["snapshot"]["machines"].as_array().unwrap();
    let watch = watch["watch"].as_u64().unwrap();
    let mut records = None;
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            let changes = viewer.changes(watch);
            records = initial
                .iter()
                .chain(changes.iter().map(|message| &message["change"]["machine"]))
                .find(|machine| machine["machine_id"] == holder_id && machine["state"] == "synced")
                .map(|machine| machine["agents"].clone());
            records.is_some()
        }),
        "the agents view never synchronized {holder_id}"
    );
    records.unwrap()
}

pub fn wait_for_route(home: &TestHome, target: &str, hops: &[&str]) {
    assert!(
        wait_until(secs(15), || {
            machine_json(home, target).is_some_and(|row| row["route"] == json!(hops))
        }),
        "expected {target} via {hops:?}, found {:?}; {}",
        machines_json(home),
        home.daemon_log()
    );
}

pub fn ssh_attempts(home: &TestHome) -> String {
    std::fs::read_to_string(home.folder().join("ssh-attempts")).unwrap_or_default()
}

pub fn ssh_serves(home: &TestHome) -> String {
    std::fs::read_to_string(home.folder().join("ssh-serves")).unwrap_or_default()
}

pub fn run_using(home: &TestHome, program: &Path, args: &[&str]) -> std::process::Output {
    home.command(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("could not run Facade Framework")
}

pub fn run_using_ok(home: &TestHome, program: &Path, args: &[&str]) -> String {
    let output = run_using(home, program, args);
    assert!(
        output.status.success(),
        "{} {args:?}: {}",
        program.display(),
        stderr(&output)
    );
    stdout(&output)
}

pub fn remembered_paths(home: &TestHome) -> std::collections::BTreeMap<String, Vec<String>> {
    use rusqlite::{Connection, OpenFlags};
    let db = home.path.join("framework/facade.db");
    Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap()
        .prepare("SELECT machine_id, route FROM remembered_routes")
        .unwrap()
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .unwrap()
        .map(|row| {
            let (id, path) = row.unwrap();
            (id, serde_json::from_str::<Vec<String>>(&path).unwrap())
        })
        .collect()
}
