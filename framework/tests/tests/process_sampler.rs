//! Native CPU and memory units measured against the test worker's own operating system counters.

use std::hint::black_box;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::time::Instant;

use facade_scenarios::{LOADED_TIMEOUT, perf};

const WORKER: &str = "FACADE_SAMPLER_TEST_WORKER";
const CASE: &str = "native_sampler_matches_the_workers_cpu_clock_and_memory_allocation";
const CPU_SECONDS: f64 = 1.05;
const MIB: usize = 1024 * 1024;
const TOUCHED_MIB: usize = 32;

#[derive(Clone, Copy)]
struct Reference {
    cpu_seconds: f64,
    resident_mib: f64,
    commit_mib: Option<f64>,
}

#[test]
fn native_sampler_matches_the_workers_cpu_clock_and_memory_allocation() {
    if std::env::var_os(WORKER).is_some() {
        run_worker();
        return;
    }

    let mut worker = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", CASE, "--nocapture"])
        .env(WORKER, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = worker.stdin.take().unwrap();
    let mut output = BufReader::new(worker.stdout.take().unwrap());
    let pid = worker.id() as i32;
    let mut roots = perf::ProcessRoots::default();
    roots.agent("worker", Ok(pid));
    let mut sampler = perf::ProcessSampler::default();

    let first = read_reference(&mut output, "sampler-ready ");
    let absolute_before = perf::cpu_seconds(pid);
    let (before_ns, before) = sampler.sample_registered(&roots).unwrap();
    input.write_all(b"+").unwrap();
    let second = read_reference(&mut output, "sampler-done ");
    let (after_ns, after) = sampler.sample_registered(&roots).unwrap();
    let absolute_after = perf::cpu_seconds(pid);
    // Closing the input releases the worker and its allocation, including after a test failure.
    drop(input);
    assert!(worker.wait().unwrap().success());

    let reference_cpu = second.cpu_seconds - first.cpu_seconds;
    let elapsed = (after_ns - before_ns) as f64 / 1e9;
    let sampled_cpu = after["cli_worker_cpu_percent"].as_f64().unwrap() / 100.0 * elapsed;
    let absolute_cpu = absolute_after - absolute_before;
    println!(
        "CPU seconds: system {reference_cpu:.6}, sampled {sampled_cpu:.6}, direct {absolute_cpu:.6}"
    );
    assert!(reference_cpu >= CPU_SECONDS);
    for measured in [sampled_cpu, absolute_cpu] {
        let difference = (measured / reference_cpu - 1.0).abs();
        assert!(
            difference < 0.1,
            "sampled {measured:.6} s, system {reference_cpu:.6} s"
        );
    }

    let expected = TOUCHED_MIB as f64;
    let measured = |part: &str| after[part].as_f64().unwrap() - before[part].as_f64().unwrap();
    let sampled_mib = measured("cli_worker_mb");
    let resident_mib = second.resident_mib - first.resident_mib;
    println!(
        "Memory increase: touched {expected:.3} MiB, sampled {sampled_mib:.3} MiB, resident {resident_mib:.3} MiB"
    );
    check_touched_memory(sampled_mib);
    check_touched_memory(resident_mib);
    if let (Some(before), Some(after)) = (first.commit_mib, second.commit_mib) {
        let sampled_commit = measured("cli_worker_commit_mb");
        let system_commit = after - before;
        println!("Commit increase: sampled {sampled_commit:.3} MiB, system {system_commit:.3} MiB");
        check_touched_memory(sampled_commit);
        check_touched_memory(system_commit);
    }
}

fn check_touched_memory(mib: f64) {
    // Resident memory can include the worker's page tables and unrelated runtime allocations.
    assert!(
        (mib - TOUCHED_MIB as f64).abs() < 8.0,
        "touched {TOUCHED_MIB} MiB, measured {mib:.3} MiB"
    );
}

fn run_worker() {
    let before = reference();
    report("sampler-ready", before);
    let mut signal = [0];
    io::stdin().read_exact(&mut signal).unwrap();
    let mut memory = vec![0u8; TOUCHED_MIB * MIB];
    for page in memory.chunks_mut(4096) {
        page[0] = 1;
    }
    black_box(&memory);

    let until = Instant::now() + LOADED_TIMEOUT;
    let mut state = 1u64;
    while cpu_clock() - before.cpu_seconds < CPU_SECONDS {
        assert!(
            Instant::now() < until,
            "the worker did not accumulate its CPU time"
        );
        for _ in 0..10_000 {
            state = black_box(state.wrapping_mul(33).wrapping_add(1));
        }
    }
    report("sampler-done", reference());
    // The parent takes its second snapshot while the memory remains resident.
    assert_eq!(io::stdin().read(&mut signal).unwrap(), 0);
    black_box(&memory);
}

fn report(marker: &str, sample: Reference) {
    println!(
        "{marker} {:.9} {:.9} {:.9}",
        sample.cpu_seconds,
        sample.resident_mib,
        sample.commit_mib.unwrap_or(f64::NAN)
    );
    io::stdout().flush().unwrap();
}

fn read_reference(output: &mut impl BufRead, marker: &str) -> Reference {
    for line in output.lines() {
        let line = line.unwrap();
        if let Some((_, counters)) = line.split_once(marker) {
            let mut values = counters
                .split_whitespace()
                .map(|value| value.parse::<f64>().unwrap());
            let cpu_seconds = values.next().unwrap();
            let resident_mib = values.next().unwrap();
            let commit = values.next().unwrap();
            return Reference {
                cpu_seconds,
                resident_mib,
                commit_mib: commit.is_finite().then_some(commit),
            };
        }
    }
    panic!("the worker did not report {marker}");
}

#[cfg(unix)]
fn usage() -> libc::rusage {
    // SAFETY: the record is plain data, and getrusage writes a record of this size.
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: RUSAGE_SELF reads the current process into the given record.
    assert_eq!(unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) }, 0);
    usage
}

#[cfg(unix)]
fn total_cpu(usage: &libc::rusage) -> f64 {
    let seconds = |part: libc::timeval| part.tv_sec as f64 + part.tv_usec as f64 / 1e6;
    seconds(usage.ru_utime) + seconds(usage.ru_stime)
}

#[cfg(unix)]
fn cpu_clock() -> f64 {
    total_cpu(&usage())
}

#[cfg(unix)]
fn reference() -> Reference {
    let usage = usage();
    // getrusage reports peak RSS in bytes on macOS and kibibytes on Linux.
    let rss_bytes = usage.ru_maxrss as f64
        * if cfg!(target_os = "macos") {
            1.0
        } else {
            1024.0
        };
    Reference {
        cpu_seconds: total_cpu(&usage),
        resident_mib: rss_bytes / MIB as f64,
        commit_mib: None,
    }
}

#[cfg(windows)]
fn cpu_clock() -> f64 {
    let cpu = perf::thread_cpu_seconds();
    assert!(cpu.is_finite());
    cpu
}

#[cfg(windows)]
fn reference() -> Reference {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    // SAFETY: the record is plain data and receives a current-process memory reading.
    let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of_val(&counters) as u32;
    counters.cb = size;
    // SAFETY: the pseudo handle and the sized record describe this process.
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
    assert_ne!(ok, 0);
    Reference {
        cpu_seconds: cpu_clock(),
        resident_mib: counters.WorkingSetSize as f64 / MIB as f64,
        commit_mib: Some(counters.PagefileUsage as f64 / MIB as f64),
    }
}
