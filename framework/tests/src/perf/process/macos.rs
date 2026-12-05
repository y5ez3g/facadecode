use std::collections::HashMap;
use std::ffi::c_char;
use std::io;
use std::mem::{offset_of, size_of};
use std::sync::OnceLock;

use super::{Machine, Map, Process, Processes, Role, Value, json};

const MIB: f64 = 1024.0 * 1024.0;

fn process_ids() -> io::Result<Vec<i32>> {
    // SAFETY: with no buffer, the call estimates the required PID count.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if count <= 0 {
        return Err(io::Error::last_os_error());
    }
    let mut pids = vec![0; count as usize + 32];
    loop {
        let bytes = i32::try_from(std::mem::size_of_val(pids.as_slice()))
            .map_err(|_| io::Error::other("process table is too large"))?;
        // SAFETY: the buffer can hold `bytes` bytes and the call returns its current PID count.
        let got = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
        if got <= 0 {
            return Err(io::Error::last_os_error());
        }
        if (got as usize) < pids.len() {
            pids.truncate(got as usize);
            pids.retain(|&pid| pid > 0);
            return Ok(pids);
        }
        pids.resize(pids.len() * 2, 0);
    }
}

fn bsd_info(pid: i32) -> Option<libc::proc_bsdinfo> {
    // SAFETY: plain data and a buffer sized for PROC_PIDTBSDINFO.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of_val(&info) as i32;
    // SAFETY: `info` has the size of the requested flavor.
    let got =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (got == size).then_some(info)
}

fn started(info: &libc::proc_bsdinfo) -> u64 {
    info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec
}

pub(in crate::perf) fn resources(pid: i32) -> Option<libc::rusage_info_v2> {
    // SAFETY: plain data sized for RUSAGE_INFO_V2.
    let mut usage: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    // SAFETY: the buffer holds the complete structure requested by the flavor.
    let ok = unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, (&raw mut usage).cast()) };
    (ok == 0).then_some(usage)
}

pub(in crate::perf) fn footprint_mb(usage: &libc::rusage_info_v2) -> f64 {
    usage.ri_phys_footprint as f64 / MIB
}

#[allow(deprecated)] // Use the same libc Mach bindings as the host sampler.
pub(in crate::perf) fn cpu_seconds(usage: &libc::rusage_info_v2) -> Option<f64> {
    static SECONDS_PER_TICK: OnceLock<Option<f64>> = OnceLock::new();
    let seconds_per_tick = (*SECONDS_PER_TICK.get_or_init(|| {
        let mut timebase = libc::mach_timebase_info { numer: 0, denom: 0 };
        // SAFETY: mach_timebase_info fills the two fields of this local record.
        let result = unsafe { libc::mach_timebase_info(&mut timebase) };
        (result == 0 && timebase.numer > 0 && timebase.denom > 0)
            .then(|| f64::from(timebase.numer) / f64::from(timebase.denom) / 1e9)
    }))?;
    // libproc's user and system times are Mach ticks. The timebase is fixed for this process.
    Some((usage.ri_user_time as f64 + usage.ri_system_time as f64) * seconds_per_tick)
}

fn role(info: &libc::proc_bsdinfo) -> Role {
    let name: &[c_char] = if info.pbi_name[0] != 0 {
        &info.pbi_name
    } else {
        &info.pbi_comm
    };
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    // SAFETY: a C char is a single byte, and the slice stays inside the selected name buffer.
    let bytes = unsafe { std::slice::from_raw_parts(name.as_ptr().cast::<u8>(), end) };
    Role::from_name(bytes)
}

pub(super) fn snapshot() -> io::Result<Processes> {
    let pids = process_ids()?;
    let mut table = Processes::with_capacity(pids.len());
    for pid in pids {
        let process = bsd_info(pid).map_or_else(Process::default, |info| {
            let birth = started(&info);
            // Metadata and rusage are separate calls. Check that they belong to the same process.
            let usage = resources(pid)
                .filter(|_| bsd_info(pid).is_some_and(|after| started(&after) == birth));
            Process {
                parent: info.pbi_ppid as i32,
                started: Some(birth),
                role: role(&info),
                memory_mb: usage.as_ref().map(footprint_mb),
                cpu_seconds: usage.as_ref().and_then(cpu_seconds),
                commit_mb: None,
                threads: None,
            }
        });
        table.insert(pid, process);
    }
    Ok(table)
}

pub(in crate::perf) fn process_parents() -> io::Result<HashMap<i32, i32>> {
    Ok(process_ids()?
        .into_iter()
        .filter_map(|pid| Some((pid, bsd_info(pid)?.pbi_ppid as i32)))
        .collect())
}

fn host_port() -> libc::mach_port_t {
    static HOST: OnceLock<libc::mach_port_t> = OnceLock::new();
    // SAFETY: the host port's send right is kept for this process's lifetime.
    #[allow(deprecated)]
    *HOST.get_or_init(|| unsafe { libc::mach_host_self() })
}

pub(in crate::perf) fn vm_stats() -> Option<libc::vm_statistics64> {
    // SAFETY: plain data, sized for the counter block requested below.
    let mut stats: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
    let mut count = libc::HOST_VM_INFO64_COUNT;
    // SAFETY: the buffer is a vm_statistics64 and `count` gives its expected size.
    #[allow(deprecated)]
    let result = unsafe {
        libc::host_statistics64(
            host_port(),
            libc::HOST_VM_INFO64,
            (&raw mut stats).cast(),
            &mut count,
        )
    };
    vm_reply_covers_sample(result, count).then_some(stats)
}

fn vm_reply_covers_sample(
    result: libc::kern_return_t,
    count: libc::mach_msg_type_number_t,
) -> bool {
    // Mach counts integer words. Older kernels return a shorter revision of this structure.
    // The compressor count is the last field used by the memory and paging samples.
    const MIN_COUNT: libc::mach_msg_type_number_t =
        (offset_of!(libc::vm_statistics64, compressor_page_count) + size_of::<libc::natural_t>())
            .div_ceil(size_of::<libc::integer_t>()) as libc::mach_msg_type_number_t;
    result == libc::KERN_SUCCESS && (MIN_COUNT..=libc::HOST_VM_INFO64_COUNT).contains(&count)
}

pub(in crate::perf) fn physical_bytes() -> Option<u64> {
    let mut bytes = 0u64;
    let mut size = std::mem::size_of_val(&bytes);
    // SAFETY: the key is NUL-terminated, the output has the given size, and no input is set.
    let ok = unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&raw mut bytes).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (ok == 0 && size == std::mem::size_of_val(&bytes)).then_some(bytes)
}

/// The kernel's memory pressure level, as dispatch reports it: 1 normal, 2 warning, 4 critical.
pub(in crate::perf) fn pressure_level() -> Option<i32> {
    let mut level = 0i32;
    let mut size = std::mem::size_of_val(&level);
    // SAFETY: the key is NUL-terminated, the output has the given size, and no input is set.
    let ok = unsafe {
        libc::sysctlbyname(
            c"kern.memorystatus_vm_pressure_level".as_ptr(),
            (&raw mut level).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (ok == 0 && size == std::mem::size_of_val(&level)).then_some(level)
}

pub(in crate::perf) fn machine(vm: Option<&libc::vm_statistics64>) -> Machine {
    // SAFETY: plain data with the count expected by HOST_CPU_LOAD_INFO.
    let mut load: libc::host_cpu_load_info = unsafe { std::mem::zeroed() };
    let mut count = libc::HOST_CPU_LOAD_INFO_COUNT;
    // SAFETY: `load` holds the requested counter block.
    #[allow(deprecated)]
    let ok = unsafe {
        libc::host_statistics(
            host_port(),
            libc::HOST_CPU_LOAD_INFO,
            (&raw mut load).cast(),
            &mut count,
        )
    } == 0;
    let total: f64 = load.cpu_ticks.into_iter().map(f64::from).sum::<f64>() / 100.0;
    let idle = f64::from(load.cpu_ticks[libc::CPU_STATE_IDLE as usize]) / 100.0;
    let mem_used_mb = vm.map_or(f64::NAN, |vm| {
        let pages = f64::from(vm.active_count)
            + f64::from(vm.wire_count)
            + f64::from(vm.compressor_page_count);
        // SAFETY: sysconf reads the operating system's page size.
        let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if size > 0 {
            pages * size as f64 / MIB
        } else {
            f64::NAN
        }
    });
    Machine {
        cpu_busy_s: if ok { total - idle } else { f64::NAN },
        cpu_total_s: if ok { total } else { f64::NAN },
        mem_used_mb,
        mem_total_mb: physical_bytes().map_or(f64::NAN, |bytes| bytes as f64 / MIB),
        #[cfg(test)]
        proc_stat_cpu: None,
    }
}

pub(in crate::perf) fn paging(vm: Option<&libc::vm_statistics64>) -> Map<String, Value> {
    vm.map_or_else(Map::new, |vm| {
        [
            ("pageins".into(), json!(vm.pageins)),
            ("pageouts".into(), json!(vm.pageouts)),
            ("swapouts".into(), json!(vm.swapouts)),
        ]
        .into_iter()
        .collect()
    })
}

pub(super) fn host() -> (Machine, Map<String, Value>) {
    let vm = vm_stats();
    (machine(vm.as_ref()), paging(vm.as_ref()))
}

#[cfg(test)]
mod tests {
    use super::vm_reply_covers_sample;

    #[test]
    fn vm_reply_length_must_cover_the_sampled_fields_and_fit_the_buffer() {
        for count in [33, 36, 38, libc::HOST_VM_INFO64_COUNT] {
            assert!(vm_reply_covers_sample(libc::KERN_SUCCESS, count), "{count}");
        }
        for count in [0, 32, libc::HOST_VM_INFO64_COUNT + 1] {
            assert!(
                !vm_reply_covers_sample(libc::KERN_SUCCESS, count),
                "{count}"
            );
        }
        assert!(!vm_reply_covers_sample(libc::KERN_FAILURE, 38));
    }
}
