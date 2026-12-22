//! Newline-delimited JSON IPC shared by the UI and isolated simulation worker.
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkerRequest {
    Run {
        request_id: String,
        netlist: String,
        timeout_ms: u64,
    },
    Cancel {
        request_id: String,
    },
    Ping,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SimulationSample {
    pub x: f64,
    pub series: std::collections::BTreeMap<String, f64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkerResponse {
    Ready {
        version: String,
        backend_available: bool,
    },
    Progress {
        request_id: String,
        message: String,
    },
    Completed {
        request_id: String,
        raw_log: String,
        #[serde(default)]
        measurements: std::collections::BTreeMap<String, f64>,
        #[serde(default)]
        samples: Vec<SimulationSample>,
    },
    Failed {
        request_id: Option<String>,
        code: String,
        message: String,
    },
    Cancelled {
        request_id: String,
    },
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ipc_is_tagged_and_round_trips() {
        let msg = WorkerRequest::Run {
            request_id: "r1".into(),
            netlist: ".op".into(),
            timeout_ms: 5000,
        };
        let s = serde_json::to_string(&msg).unwrap();
        assert!(s.contains("run"));
        let _: WorkerRequest = serde_json::from_str(&s).unwrap();
    }
}
