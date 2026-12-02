//! Samples the local test processes and streams inbox increments with their original clocks.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Result;
use facade_scenarios::perf::{ProcessSampler, Sample};
use facade_scenarios::serde_json::Value;
use serde::{Deserialize, Serialize};

use super::host::service_pid;
use super::ledger::{AgentProcess, Batch, Reader};

#[derive(Serialize, Deserialize)]
pub(super) struct Capture {
    pub batch: Batch,
    pub resource: Option<Value>,
    pub ended: Option<String>,
}

pub(super) struct Observer {
    pub home: PathBuf,
    pub reader: Reader,
    role: String,
    level: usize,
    tag: String,
    sampler: ProcessSampler,
    processes: Vec<AgentProcess>,
    roots: Vec<(String, i32)>,
    daemon: Option<i32>,
    keeper: Option<i32>,
    next_resource: Instant,
    index: u32,
}

impl Observer {
    pub fn open(home: &Path, role: &str, level: usize, tag: &str, run: &str) -> Result<Self> {
        let reader = Reader::open(home)?;
        let processes = reader.processes(run)?;
        let roots = processes
            .iter()
            .map(|agent| (agent.profile.clone(), agent.pid))
            .collect();
        Ok(Self {
            home: home.to_path_buf(),
            reader,
            role: role.to_owned(),
            level,
            tag: tag.to_owned(),
            sampler: ProcessSampler::default(),
            processes,
            roots,
            daemon: service_pid(home, "daemon"),
            keeper: service_pid(home, "keeper"),
            next_resource: Instant::now(),
            index: 0,
        })
    }

    pub fn poll(&mut self, phase: &str) -> Result<Capture> {
        let batch = self.reader.poll(&self.tag)?;
        let now = Instant::now();
        let (resource, ended) = if now >= self.next_resource {
            self.next_resource = now + Duration::from_secs(1);
            let ended = self.reader.first_exit(&self.processes)?;
            (Some(self.resource(phase).to_json()), ended)
        } else {
            (None, None)
        };
        Ok(Capture {
            batch,
            resource,
            ended,
        })
    }

    fn resource(&mut self, phase: &str) -> Sample {
        let mut sample = Sample::new(
            "relay",
            &format!("relay.L{}.resources.{}.{}", self.level, self.role, phase),
            1,
            self.index,
        );
        self.index += 1;
        match self.sampler.sample(self.daemon, self.keeper, &self.roots) {
            Ok((at_ns, parts)) => {
                sample.at_ns = at_ns;
                sample.parts = parts;
            }
            Err(error) => sample = sample.failed(format!("process sample: {error}")),
        }
        sample
    }
}
