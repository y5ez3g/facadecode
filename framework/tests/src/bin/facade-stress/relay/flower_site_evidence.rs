//! FW-253: join the two receiving inboxes without treating their clocks or IDs as global.

use super::super::ledger::SendRoute;
use super::*;
use anyhow::ensure;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub(in crate::suites::relay) struct Member {
    pub key: String,
    pub cli: String,
    pub agent: AgentId,
}

#[derive(Serialize, Deserialize)]
pub(in crate::suites::relay) struct Snapshot {
    pub role: String,
    pub machine: String,
    pub window: Window,
    pub members: Vec<Member>,
    receipts: BTreeMap<i64, Receipt>,
    admissions: BTreeMap<i64, Vec<Admission>>,
    native: BTreeMap<String, Native>,
    routes: Vec<SendRoute>,
    files: BTreeMap<String, String>,
}

/// Copies sealed evidence before opening SQLite or native sessions. No Facade command runs here.
pub(in crate::suites::relay) fn collect(
    role: &str,
    home: &Path,
    seats: &[Seat],
    window: Window,
    copy: &Path,
) -> Result<Snapshot> {
    ensure!(!copy.exists(), "the evidence copy must be new");
    let mut files = BTreeMap::new();
    fs::create_dir_all(copy.join("home/framework"))?;
    for name in ["facade.db", "facade.db-wal", "facade.db-shm"] {
        let source = home.join("framework").join(name);
        copy_tree(
            &source,
            &copy.join("home/framework").join(name),
            copy,
            &mut files,
        )?;
    }
    copy_tree(
        &home.join("framework/logs"),
        &copy.join("home/framework/logs"),
        copy,
        &mut files,
    )?;
    copy_tree(
        &home.join("framework/screens"),
        &copy.join("home/framework/screens"),
        copy,
        &mut files,
    )?;
    let mut copied = Vec::new();
    for seat in seats {
        let stage = copy.join("seats").join(&seat.key);
        for folder in [
            "claude/projects",
            "codex/sessions",
            "pi/sessions",
            "opencode/data/opencode",
        ] {
            copy_tree(
                &seat.stage.join(folder),
                &stage.join(folder),
                copy,
                &mut files,
            )?;
        }
        let mut item = Seat::new(seat.key.clone(), seat.cli, stage);
        item.id = seat.id.clone();
        item.machine = seat.machine.clone();
        copied.push(item);
    }
    perf::write_json(&copy.join("files.json"), &json!(files))?;
    let reader = Reader::open(&copy.join("home"))?;
    let receipts = read_receipts(&reader, &window.run, window.flowers)?;
    let native = audit_native(&reader, &copied, &receipts, &window.since);
    let mut admissions = BTreeMap::<i64, Vec<Admission>>::new();
    for line in BufReader::new(File::open(copy.join("home/framework/logs/daemon.log"))?).lines() {
        if let Some(admission) = Admission::parse(&line?) {
            admissions
                .entry(admission.number)
                .or_default()
                .push(admission);
        }
    }
    let mut statement = reader.connection().prepare(
        "SELECT sender, request_id, machine_id, agent_id, at FROM send_routes ORDER BY rowid",
    )?;
    let routes = statement
        .query_map([], |row| {
            Ok(SendRoute {
                sender: AgentId {
                    machine: reader.machine.clone(),
                    agent: row.get(0)?,
                },
                request: row.get(1)?,
                recipient: AgentId {
                    machine: row.get(2)?,
                    agent: row.get(3)?,
                },
                at: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Snapshot {
        role: role.into(),
        machine: reader.machine.clone(),
        window,
        receipts,
        admissions,
        native,
        members: seats
            .iter()
            .map(|seat| Member {
                key: seat.key.clone(),
                cli: seat.cli.into(),
                agent: seat.agent(),
            })
            .collect(),
        routes,
        files,
    })
}

fn copy_tree(
    source: &Path,
    target: &Path,
    root: &Path,
    files: &mut BTreeMap<String, String>,
) -> Result<()> {
    if !source.exists() {
        return Ok(());
    }
    let metadata = fs::symlink_metadata(source)?;
    ensure!(
        !metadata.file_type().is_symlink(),
        "evidence path is a symlink: {}",
        source.display()
    );
    if metadata.is_dir() {
        fs::create_dir_all(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_tree(&entry.path(), &target.join(entry.file_name()), root, files)?;
        }
    } else if metadata.is_file() {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(source, target)?;
        let hash = perf::file_sha256(source)?;
        ensure!(
            hash == perf::file_sha256(target)?,
            "evidence copy differs: {}",
            target.display()
        );
        files.insert(
            target.strip_prefix(root)?.to_string_lossy().into_owned(),
            hash,
        );
    }
    Ok(())
}

fn sender(site: &Snapshot, row: &Receipt) -> AgentId {
    AgentId {
        machine: row
            .from_machine_id
            .clone()
            .unwrap_or_else(|| site.machine.clone()),
        agent: row.from.clone(),
    }
}

fn recipient(site: &Snapshot, row: &Receipt) -> AgentId {
    AgentId {
        machine: site.machine.clone(),
        agent: row.to.clone(),
    }
}

fn route_matches(route: &SendRoute, site: &Snapshot, row: &Receipt) -> bool {
    route.sender == sender(site, row)
        && route.recipient == recipient(site, row)
        && row.request_id.as_deref() == Some(route.request.as_str())
}

fn in_load(site: &Snapshot, at: &str) -> bool {
    at >= site.window.since.as_str() && at < site.window.until.as_str()
}

fn distribution(mut values: Vec<f64>) -> Value {
    values.sort_by(f64::total_cmp);
    json!({"count": values.len(), "p50": perf::nearest_rank(&values, 0.5),
        "p95": perf::nearest_rank(&values, 0.95), "max": values.last()})
}

/// Receiver-clock timings; a send route is evidence of a target binding, not of admission.
pub(in crate::suites::relay) fn summarize(
    sites: &[Snapshot],
    events: &Events,
    level: usize,
) -> Result<Value> {
    ensure!(
        sites.len() == 2 && sites[0].machine != sites[1].machine,
        "two distinct inboxes required"
    );
    ensure!(
        sites
            .iter()
            .all(|site| site.window.run == sites[0].window.run
                && site.window.flowers == sites[0].window.flowers
                && site.window.flowers > 0
                && site.window.seconds > 0.0
                && site.window.since < site.window.until),
        "invalid local load windows"
    );
    let members: HashSet<AgentId> = sites
        .iter()
        .flat_map(|s| s.members.iter().map(|m| m.agent.clone()))
        .collect();
    ensure!(
        members.len() == level
            && sites.iter().all(|site| site
                .members
                .iter()
                .all(|member| member.agent.machine == site.machine)),
        "invalid assigned members"
    );
    let routes: Vec<_> = sites.iter().flat_map(|s| s.routes.iter()).collect();
    let mut totals = DeliveryTotals::default();
    let mut drain_totals = DeliveryTotals::default();
    let mut timing = Vec::new();
    let mut directions = BTreeMap::<String, Vec<f64>>::new();
    let mut counts = BTreeMap::<String, [usize; 2]>::new();
    let mut seeds = 0;
    let mut seeds_confirmed = 0;
    let mut made_up = 0;
    let mut self_sends = 0;
    let mut non_flower = 0;
    let mut missing_routes = Vec::new();
    let role = |machine: &str| {
        sites
            .iter()
            .find(|s| s.machine == machine)
            .map(|s| s.role.as_str())
            .unwrap_or("unknown")
    };
    for site in sites {
        let numbers: BTreeSet<_> = site
            .receipts
            .keys()
            .chain(site.admissions.keys())
            .copied()
            .collect();
        for number in numbers {
            let logs = site.admissions.get(&number).map_or(&[][..], Vec::as_slice);
            let Some(row) = site.receipts.get(&number) else {
                if logs.iter().any(|log| in_load(site, &log.at)) {
                    totals.missing_store_receipt += 1;
                } else if logs.iter().any(|log| log.at >= site.window.until) {
                    drain_totals.missing_store_receipt += 1;
                }
                continue;
            };
            let from = sender(site, row);
            let to = recipient(site, row);
            let seed =
                matches!(row.from.as_str(), "human" | "command_line") && row.flower.is_some();
            if !members.contains(&to)
                || (!members.contains(&from) && !seed)
                || row.at < site.window.since
            {
                continue;
            }
            let terminal = row.terminal();
            let native = site.native.get(&row.to).and_then(|n| n.receipts.as_ref());
            let appearances = native.map(|n| n.inputs.get(&number).copied().unwrap_or(0));
            let outside = native.is_some_and(|n| n.outside_inputs.contains(&number));
            let same = logs.iter().all(|log| source_matches(log, row));
            let ms = (terminal && same && !logs.is_empty())
                .then(|| handoff_ms(row))
                .flatten();
            let loaded = in_load(site, &row.at);
            events.write(
                "delivery",
                level,
                json!({"machine_id": site.machine,
                "number": number, "sender": from, "recipient": to, "receipt": row,
                "admissions": logs, "native_appearances": appearances, "outside_inputs": outside,
                "native_pending_inbox": native.and_then(|n| n.pending_inputs.get(&number)),
                "handoff_ms": ms, "phase": if loaded {"load"} else {"drain"}}),
            )?;
            let phase_totals = if loaded {
                &mut totals
            } else {
                &mut drain_totals
            };
            phase_totals.native_pending_inbox += usize::from(
                terminal && native.is_some_and(|n| n.pending_inputs.contains_key(&number)),
            );
            phase_totals.admitted += usize::from(!logs.is_empty());
            phase_totals.missing_admission_log += usize::from(logs.is_empty());
            phase_totals.mismatched_admission += usize::from(!same);
            phase_totals.duplicate_admissions += logs.len().saturating_sub(1);
            if same && !logs.is_empty() {
                phase_totals.confirmed += usize::from(terminal);
                phase_totals.lost += usize::from(row.lost());
                phase_totals.unconfirmed += usize::from(!terminal && !row.lost());
                phase_totals.invalid_latency += usize::from(terminal && ms.is_none());
            }
            if terminal {
                phase_totals.native_expected += 1;
                if let Some(n) = appearances {
                    phase_totals.native_checked += 1;
                    phase_totals.native_not_seen += usize::from(n == 0);
                    phase_totals.native_outside_inputs += usize::from(outside);
                    phase_totals.duplicate_native_deliveries += n.saturating_sub(1);
                } else {
                    phase_totals.native_unknown += 1;
                }
            }
            if !loaded {
                continue;
            }
            if seed {
                seeds += 1;
                seeds_confirmed += usize::from(terminal);
            }
            if members.contains(&from) {
                let direction = format!("{}->{}", role(&from.machine), site.role);
                let count = counts.entry(direction.clone()).or_default();
                count[0] += usize::from(row.flower.is_some() && !logs.is_empty());
                count[1] +=
                    usize::from(row.flower.is_some() && terminal && same && !logs.is_empty());
                if row.flower.is_some()
                    && let Some(ms) = ms
                {
                    timing.push(ms);
                    directions.entry(direction).or_default().push(ms);
                }
                self_sends += usize::from(from == to);
                non_flower += usize::from(row.flower.is_none() && !row.withdrawn);
                let matching: Vec<_> = routes
                    .iter()
                    .filter(|route| route_matches(route, site, row))
                    .collect();
                if matching.len() != 1 {
                    missing_routes.push(json!({"machine": site.machine, "number": number, "matches": matching.len()}));
                } else if let Some(flower) = row.flower {
                    let route = matching[0];
                    let source = sites
                        .iter()
                        .find(|s| s.machine == from.machine)
                        .context("source site")?;
                    // Both times belong to the sender's machine. Failed incoming deliveries still
                    // count as brought, so a delivery failure is never assigned to the model.
                    let brought = source.receipts.values().any(|incoming| {
                        incoming.to == from.agent
                            && incoming.flower == Some(flower)
                            && incoming.at <= route.at
                    });
                    made_up += usize::from(!brought);
                }
            }
        }
        for (agent, audit) in &site.native {
            for number in audit.receipts.iter().flat_map(|n| n.inputs.keys()) {
                if let Some(row) = site.receipts.get(number)
                    && row.to != *agent
                    && row.at >= site.window.since
                {
                    if in_load(site, &row.at) {
                        totals.misdelivered += 1;
                    } else {
                        drain_totals.misdelivered += 1;
                    }
                }
            }
        }
    }
    let unresolved: Vec<_> = sites.iter().flat_map(|site| site.routes.iter().filter(|route|
        in_load(site, &route.at) && members.contains(&route.sender) && members.contains(&route.recipient)
            && !sites.iter().any(|dest| dest.receipts.values().any(|row| route_matches(route, dest, row)))
    )).map(|route| json!({"route": route, "classification": "unknown",
        "reason": "source route without destination receipt; inspect the copied source native tool result"})).collect();
    let (moving, stopped) = moving_share(sites, &members);
    let direction_rows: BTreeMap<_, _> = counts
        .iter()
        .map(|(key, count)| {
            (
                key.clone(),
                json!({
                    "admitted": count[0], "confirmed": count[1],
                    "handoff_ms": distribution(directions.remove(key).unwrap_or_default()),
                }),
            )
        })
        .collect();
    let bidirectional = [(0, 1), (1, 0)].iter().all(|&(a, b)| {
        counts
            .get(&format!("{}->{}", sites[a].role, sites[b].role))
            .is_some_and(|c| c[1] > 0)
    });
    let clean = totals.lost
        + totals.unconfirmed
        + totals.missing_store_receipt
        + totals.missing_admission_log
        + totals.mismatched_admission
        + totals.duplicate_admissions
        + totals.duplicate_native_deliveries
        + totals.misdelivered
        + totals.invalid_latency
        == 0;
    let exact = clean
        && totals.native_unknown == 0
        && totals.native_not_seen == 0
        && missing_routes.is_empty()
        && unresolved.is_empty();
    let passes = timing.len();
    Ok(
        json!({"facade": totals, "drain_facade": drain_totals, "directions": direction_rows, "bidirectional": bidirectional,
        "transport_clean": clean, "exactly_once": exact, "route_mismatches": missing_routes,
        "unresolved_routes": unresolved, "seeds": seeds, "seeds_confirmed": seeds_confirmed,
        "windows": sites.iter().map(|site| json!({"role": site.role, "machine": site.machine, "window": site.window})).collect::<Vec<_>>(),
        "native_by_site": sites.iter().map(|site| json!({"role": site.role, "native": site.native})).collect::<Vec<_>>(),
        "handoff_ms": distribution(timing), "moving_share": moving, "stopped": stopped,
        "passes": passes, "passes_per_minute": passes as f64 * 60.0 / sites[0].window.seconds,
        "model": {"made_up_sends": made_up, "self_sends": self_sends, "non_flower_sends": non_flower}}),
    )
}

/// A unique terminal holder is required. Its tail uses only that holder's local clock.
fn moving_share(sites: &[Snapshot], members: &HashSet<AgentId>) -> (Option<f64>, Vec<Value>) {
    let mut moving = 0.0;
    let mut stopped = Vec::new();
    for flower in 1..=sites[0].window.flowers {
        let mut holders = Vec::new();
        for site in sites {
            for member in &site.members {
                // A normal flower has one copy. Read each holder's arrivals and sends on
                // that holder's clock; a fork, invented send or overlapping copy is unknown.
                let mut history = Vec::new();
                for row in site.receipts.values().filter(|row| {
                    row.flower == Some(flower)
                        && row.terminal()
                        && row.at >= site.window.since
                        && row.to == member.agent.agent
                }) {
                    if let Some(at) = row.delivered_at.as_deref() {
                        history.push((at, 0u8, Some(row)));
                    }
                }
                for route in site
                    .routes
                    .iter()
                    .filter(|route| route.sender == member.agent && route.at >= site.window.since)
                {
                    if sites.iter().any(|dest| {
                        dest.receipts.values().any(|out| {
                            out.flower == Some(flower)
                                && members.contains(&recipient(dest, out))
                                && route_matches(route, dest, out)
                        })
                    }) {
                        history.push((route.at.as_str(), 1u8, None));
                    }
                }
                history.sort_by_key(|(at, kind, _)| (*at, *kind));
                let mut holding = None;
                for (_, kind, row) in history {
                    if kind == 0 {
                        if holding.is_some() {
                            return (None, stopped);
                        }
                        holding = row;
                    } else if holding.take().is_none() {
                        return (None, stopped);
                    }
                }
                if let Some(row) = holding {
                    holders.push((site, row));
                }
            }
        }
        let [(site, row)] = holders.as_slice() else {
            return (None, stopped);
        };
        let Some(end) = stamp_seconds(&site.window.until) else {
            return (None, stopped);
        };
        let Some(delivered) = row.delivered_at.as_deref().and_then(stamp_seconds) else {
            return (None, stopped);
        };
        let tail = end - delivered;
        if tail <= IN_TRANSIT.as_secs_f64() {
            moving += 1.0;
        } else {
            moving += (1.0 - tail / site.window.seconds).clamp(0.0, 1.0);
            stopped.push(
                json!({"flower": flower, "machine": site.machine, "number": row.number,
                "to": row.to, "delivered_at": row.delivered_at, "tail_seconds": tail}),
            );
        }
    }
    (Some(moving / sites[0].window.flowers as f64), stopped)
}

fn stamp_seconds(text: &str) -> Option<f64> {
    parse_iso_time(text)?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs_f64())
}

pub(super) fn rows(level: &Value) -> Vec<(&'static str, String)> {
    let deliveries = &level["deliveries"];
    let mut rows = vec![
        ("Outcome", text(&level["outcome"])),
        (
            "Both cross-machine directions observed",
            text(&deliveries["bidirectional"]),
        ),
        (
            "Transport evidence clean",
            text(&deliveries["transport_clean"]),
        ),
        (
            "Exactly-once evidence complete",
            text(&deliveries["exactly_once"]),
        ),
        (
            "Messages in the recipients' sessions",
            in_sessions(&deliveries["facade"]),
        ),
        ("Drain admissions / confirmed / lost / unconfirmed", {
            let drain = &deliveries["drain_facade"];
            format!(
                "{} / {} / {} / {}",
                count(&drain["admitted"]),
                count(&drain["confirmed"]),
                count(&drain["lost"]),
                count(&drain["unconfirmed"])
            )
        }),
        (
            "Drain native session audit",
            in_sessions(&deliveries["drain_facade"]),
        ),
        ("Model side: flowers kept moving", moving(deliveries)),
        (
            "Source routes with unknown destination outcome",
            length(&deliveries["unresolved_routes"]),
        ),
        (
            "Routes disagreeing with destination receipts",
            length(&deliveries["route_mismatches"]),
        ),
        (
            "Controller load duration",
            seconds(&level["controller_load_seconds"]),
        ),
        (
            "Model calls through the single gateway",
            calls(&level["gateway"]),
        ),
    ];
    for (direction, value) in deliveries["directions"].as_object().into_iter().flatten() {
        let handoff = &value["handoff_ms"];
        rows.push((
            "Flower passes by direction",
            format!(
                "{direction}: {} admitted, {} confirmed; receiver-clock p50 {}, p95 {}, max {}",
                count(&value["admitted"]),
                count(&value["confirmed"]),
                milliseconds(&handoff["p50"]),
                milliseconds(&handoff["p95"]),
                milliseconds(&handoff["max"])
            ),
        ));
    }
    for (index, site) in level["sites"].as_array().into_iter().flatten().enumerate() {
        let role = text(&site["role"]);
        let start = &level["starts_by_site"][index]["start"];
        let stop = &site["stop"];
        let metrics = &site["resources"]["metrics"];
        rows.extend([
            ("Local seats ready", format!("{role}: {}; all in {}", count(&start["ready"]), seconds(&start["all_ready_seconds"]))),
            ("Local Facade CPU and memory peaks", format!("{role}: {}, {}",
                percent(&metrics["facade_cpu_percent"]["peak"]), mib(&metrics["facade_mb"]["peak"]))),
            ("Local lowest available memory", format!("{role}: {}", mib(&metrics["host_mem_available_mb"]["min"]))),
            ("Local stop and process cleanup", format!("{role}: accepted {}; last seat {}; {} forced, {} still running, {} replacements, {} errors",
                seconds(&stop["accepted_seconds"]), seconds(&stop["last_seat_process_seconds"]),
                count(&stop["forced"]), count(&stop["still_running"]), length(&stop["replacements"]), length(&stop["errors"]))),
        ]);
    }
    rows
}

pub(super) fn result(level: &Value) -> String {
    let delivery = &level["deliveries"];
    format!(
        "{} agents on two sites: {}; both cross directions {}; exactly-once evidence {}; moving share {}. Per-site resource and cleanup evidence is in table.md and summary.json",
        text(&level["agents"]),
        text(&level["outcome"]),
        text(&delivery["bidirectional"]),
        text(&delivery["exactly_once"]),
        moving(delivery)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(machine: &str) -> AgentId {
        AgentId {
            machine: machine.into(),
            agent: "a1".into(),
        }
    }

    fn site(machine: &str, hour: u8) -> Snapshot {
        Snapshot {
            role: machine.into(),
            machine: machine.into(),
            window: Window {
                run: "test".into(),
                flowers: 1,
                since: format!("2026-01-01T{hour:02}:00:00.000Z"),
                until: format!("2026-01-01T{hour:02}:01:00.000Z"),
                seconds: 60.0,
            },
            members: vec![Member {
                key: machine.into(),
                cli: "claude".into(),
                agent: agent(machine),
            }],
            receipts: BTreeMap::new(),
            admissions: BTreeMap::new(),
            native: BTreeMap::from([(
                "a1".into(),
                Native {
                    receipts: Some(Receipts::default()),
                    error: None,
                },
            )]),
            routes: Vec::new(),
            files: BTreeMap::new(),
        }
    }

    fn receive(site: &mut Snapshot, number: i64, from: Option<&str>, second: u8, request: &str) {
        let prefix = &site.window.since[..17];
        let at = format!("{prefix}{second:02}.000Z");
        let from_id = if from.is_some() { "a1" } else { "command_line" };
        site.admissions.insert(
            number,
            vec![Admission {
                number,
                from: from_id.into(),
                to: "a1".into(),
                request_id: Some(request.into()),
                at: at.clone(),
                daemon_pid: 1,
            }],
        );
        site.receipts.insert(
            number,
            Receipt {
                number,
                from: from_id.into(),
                from_machine_id: from.map(str::to_owned),
                to: "a1".into(),
                request_id: Some(request.into()),
                at,
                delivered_at: Some(format!("{prefix}{second:02}.250Z")),
                status: "success".into(),
                delivered_via: Some("terminal".into()),
                withdrawn: false,
                reason: None,
                text_written: "complete".into(),
                enter_written: Some(true),
                flower: Some(1),
            },
        );
        site.native
            .get_mut("a1")
            .unwrap()
            .receipts
            .as_mut()
            .unwrap()
            .inputs
            .insert(number, 1);
    }

    fn fixture() -> [Snapshot; 2] {
        // Both inboxes start at m1 and both seats are a1. The EU clock is twelve hours ahead.
        let mut us = site("us", 0);
        let mut eu = site("eu", 12);
        receive(&mut us, 1, None, 1, "seed");
        us.routes.push(SendRoute {
            sender: agent("us"),
            recipient: agent("eu"),
            request: "out".into(),
            at: "2026-01-01T00:00:02.000Z".into(),
        });
        receive(&mut eu, 1, Some("us"), 20, "out");
        eu.routes.push(SendRoute {
            sender: agent("eu"),
            recipient: agent("us"),
            request: "back".into(),
            at: "2026-01-01T12:00:21.000Z".into(),
        });
        receive(&mut us, 2, Some("eu"), 50, "back");
        [us, eu]
    }

    fn report(sites: &[Snapshot]) -> Value {
        let home = facade_scenarios::TestHome::new("flower-site-accounting");
        let events = Events::create(&home.folder().join("events.jsonl")).unwrap();
        summarize(sites, &events, 2).unwrap()
    }

    #[test]
    fn machine_qualified_receipts_and_routes_keep_independent_clocks() {
        let result = report(&fixture());
        assert_eq!(result["facade"]["confirmed"], 3);
        assert_eq!(result["facade"]["native_checked"], 3);
        assert_eq!(result["facade"]["misdelivered"], 0);
        assert_eq!(result["bidirectional"], true);
        assert_eq!(result["exactly_once"], true, "{result:#}");
        assert_eq!(result["handoff_ms"]["p50"], 250.0);
        assert_eq!(result["model"]["self_sends"], 0);
        assert_eq!(result["model"]["made_up_sends"], 0);
        assert_eq!(result["moving_share"], 1.0);
    }

    #[test]
    fn a_source_route_without_a_destination_receipt_is_unknown_not_lost() {
        let mut sites = fixture();
        sites[0].routes.push(SendRoute {
            sender: agent("us"),
            recipient: agent("eu"),
            request: "no-receipt".into(),
            at: "2026-01-01T00:00:55.000Z".into(),
        });
        let result = report(&sites);
        assert_eq!(result["facade"]["lost"], 0);
        assert_eq!(result["exactly_once"], false);
        assert_eq!(result["unresolved_routes"][0]["classification"], "unknown");
    }

    #[test]
    fn the_route_must_match_both_machines_and_the_request() {
        let mut sites = fixture();
        sites[0].routes[0].recipient.machine = "us".into();
        let result = report(&sites);
        assert_eq!(result["exactly_once"], false);
        assert_eq!(result["route_mismatches"][0]["matches"], 0);
        assert!(result["moving_share"].is_null(), "{result:#}");
    }

    #[test]
    fn the_terminal_holder_uses_its_own_end_and_ambiguous_holders_are_unknown() {
        let mut sites = fixture();
        sites[0].window.until = "2026-01-01T00:02:00.000Z".into();
        sites[0].window.seconds = 120.0;
        let result = report(&sites);
        let expected = 1.0 - 69.75 / 120.0;
        assert!((result["moving_share"].as_f64().unwrap() - expected).abs() < 0.00001);
        receive(&mut sites[1], 2, None, 55, "extra-seed");
        assert!(report(&sites)["moving_share"].is_null());
    }

    #[test]
    fn native_duplicates_queue_only_and_unknown_evidence_cannot_pass() {
        let mut sites = fixture();
        let receipts = sites[1]
            .native
            .get_mut("a1")
            .unwrap()
            .receipts
            .as_mut()
            .unwrap();
        receipts.inputs.insert(1, 2);
        assert_eq!(report(&sites)["facade"]["duplicate_native_deliveries"], 1);
        assert_eq!(report(&sites)["exactly_once"], false);
        let receipts = sites[1]
            .native
            .get_mut("a1")
            .unwrap()
            .receipts
            .as_mut()
            .unwrap();
        receipts.inputs.clear();
        receipts.outside_inputs.insert(1);
        let result = report(&sites);
        assert_eq!(result["facade"]["native_not_seen"], 1);
        assert_eq!(result["facade"]["native_outside_inputs"], 1);
        assert_eq!(result["exactly_once"], false);
        sites[1].native.get_mut("a1").unwrap().receipts = None;
        assert_eq!(report(&sites)["facade"]["native_unknown"], 1);
    }

    #[test]
    fn pending_inbox_survives_station_transfer_and_load_drain_accounting() {
        let mut sites = fixture();
        sites[0].window.until = "2026-01-01T00:00:40.000Z".into();
        sites[0].window.seconds = 40.0;
        for (site, number) in [(0, 2), (1, 1)] {
            let receipts = sites[site]
                .native
                .get_mut("a1")
                .unwrap()
                .receipts
                .as_mut()
                .unwrap();
            receipts.inputs.remove(&number);
            receipts.outside_inputs.insert(number);
            receipts
                .pending_inputs
                .insert(number, vec![json!({"id": "queued", "delivery": "steer"})]);
        }
        let transferred: Vec<Snapshot> =
            serde_json::from_value(serde_json::to_value(&sites).unwrap()).unwrap();
        let result = report(&transferred);
        assert_eq!(result["facade"]["confirmed"], 2);
        assert_eq!(result["drain_facade"]["confirmed"], 1);
        for phase in ["facade", "drain_facade"] {
            assert_eq!(result[phase]["native_pending_inbox"], 1);
            assert_eq!(result[phase]["native_not_seen"], 1);
            assert_eq!(result[phase]["native_outside_inputs"], 1);
        }
        assert_eq!(
            result["native_by_site"][0]["native"]["a1"]["receipts"]["pending_inputs"]["2"][0]["delivery"],
            "steer"
        );
        assert_eq!(result["exactly_once"], false);
    }
}
