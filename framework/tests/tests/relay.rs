//! H2 through three independent daemons and the scenario SSH fixture (MCP-11, MSG-44).

#![cfg(all(unix, debug_assertions))]

use std::fs;
use std::path::Path;
use std::process::{Child, Stdio};

use facade_scenarios::serde_json::{self, Value, json};
use facade_scenarios::{TestHome, install_machine_ssh, secs, stderr, test_binaries, wait_until};

#[derive(Default)]
struct HeldLinks(Vec<Child>);

impl Drop for HeldLinks {
    fn drop(&mut self) {
        for link in &mut self.0 {
            let _ = link.kill();
            let _ = link.wait();
        }
    }
}

#[test]
fn relay_collects_confirmed_hops_in_all_six_zigzag_directions() {
    let roles = ["first", "second", "third"];
    let homes = roles.map(TestHome::new);
    let bins = test_binaries();
    let cluster: Vec<_> = roles.into_iter().zip(homes.iter()).collect();
    install_machine_ssh(&cluster, &bins.facade);
    let tool = Path::new(env!("CARGO_BIN_EXE_facade-stress"));
    let bin_dir = bins.facade.parent().unwrap();
    let mut site_files = Vec::new();
    let mut rtts = Vec::new();
    for (index, (role, home)) in cluster.iter().copied().enumerate() {
        let clis = ["relay-claude", "relay-codex", "relay-opencode", "relay-pi"]
            .map(|name| (name.into(), json!({
                "type": "fake", "program": bins.fakecli,
                "env": {"FAKECLI_RELAY": "1", "FAKECLI_STATUS": "1", "FAKECLI_TURN_MS": "125"},
            })))
            .into_iter()
            .collect::<serde_json::Map<String, Value>>();
        let settings = json!({"yolo": true, "clis": clis});
        fs::write(home.path.join("facade.json"), settings.to_string()).unwrap();
        home.run_facade_ok(&["daemon", "--detach"]);
        assert!(wait_until(secs(30), || home.hello_result().is_some()));
        let hello = home.hello_result().unwrap();
        let id = hello["machine_id"].as_str().unwrap().replace('-', "");
        home.run_facade_ok(&["machine", "rename", &id, role]);

        let routes = roles
            .into_iter()
            .skip(index + 1)
            .map(|peer| (peer.to_owned(), json!([tool, "--relay-ssh-echo"])))
            .collect::<serde_json::Map<String, Value>>();
        let site = json!({
            "role": role, "home": home.path, "workdir": home.project,
            "bin_dir": bin_dir, "ssh_rtt": routes,
        });
        let path = home.folder().join("station.json");
        fs::write(&path, site.to_string()).unwrap();
        site_files.push(path);
        rtts.push(routes);
    }
    let mut held = HeldLinks::default();
    for (from, to) in [(0, 1), (0, 2), (1, 2)] {
        homes[from].run_facade_ok(&[
            "machine",
            "add",
            "--home",
            homes[to].path.to_str().unwrap(),
            roles[to],
        ]);
        held.0.push(
            homes[from]
                .command(&bins.facade)
                .args(["machine", "connect", "--home"])
                .arg(&homes[to].path)
                .arg(roles[to])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
    }
    let sites: Vec<_> = (1..3)
        .map(|i| {
            json!({
                "role": roles[i], "machine": roles[i], "workdir": homes[i].project,
                "worker": [tool, "--relay-station", site_files[i]],
            })
        })
        .collect();
    let policy = json!({"sites": sites, "ssh_rtt": rtts[0]});
    let plan = homes[0].folder().join("zigzag.json");
    fs::write(&plan, policy.to_string()).unwrap();
    let out = homes[0].folder().join("result");
    let result = homes[0]
        .command(tool)
        .args([
            "--suite",
            "relay",
            "--role",
            roles[0],
            "--levels",
            "2",
            "--relay-seconds",
            "8",
            "--relay-idle-seconds",
            "2",
            "--ready-timeout",
            "30",
            "--home",
        ])
        .arg(&homes[0].path)
        .arg("--workdir")
        .arg(&homes[0].project)
        .arg("--bin-dir")
        .arg(bin_dir)
        .arg("--out")
        .arg(&out)
        .arg("--relay-zigzag")
        .arg(plan)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "zigzag failed: {}",
        stderr(&result)
    );
    let read = |name: &str| -> Value {
        serde_json::from_slice(&fs::read(out.join(name)).unwrap()).unwrap()
    };
    let report = read("relay-L2.json");
    assert_eq!(report["steps"].as_array().unwrap().len(), 6);
    assert_eq!(report["failed_or_withdrawn"], 0);
    assert_eq!(report["unsettled"], 0);
    let network = read("relay-network.json");
    assert_eq!(network.as_object().unwrap().len(), 6);
    assert_eq!(
        network["second-first"]["ssh_links"],
        network["first-second"]["ssh_links"]
    );
    assert_eq!(network["third-second"]["ssh_links"][0]["source"], "second");
    let summary = read("summary.json");
    let cells = summary["cells"].as_array().unwrap();
    for from in roles {
        for to in roles.into_iter().filter(|to| *to != from) {
            let metric = format!("relay.L2.delivery.{from}-{to}");
            assert!(
                cells.iter().any(|cell| cell["cell"] == metric
                    && cell["t_ms"]["n"].as_u64().is_some_and(|n| n > 0)),
                "missing {metric}"
            );
        }
    }
    for home in &homes {
        let db = rusqlite::Connection::open_with_flags(
            home.path.join("framework/facade.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let left: i64 = db
            .query_row(
                "SELECT count(*) FROM agents WHERE exit_at IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
    }
}
