//! Isolated simulation worker. It runs ngspice as a child process and never fabricates results.
use simulation_protocol::{WorkerRequest, WorkerResponse};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufRead, Write},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
const MAX_REQUEST_BYTES: usize = 16 * 1024 * 1024;
const MAX_TIMEOUT_MS: u64 = 300_000;
const MAX_LOG_BYTES: u64 = 4 * 1024 * 1024;

fn emit(out: &mut impl Write, msg: &WorkerResponse) -> io::Result<()> {
    serde_json::to_writer(&mut *out, msg).map_err(io::Error::other)?;
    out.write_all(b"\n")?;
    out.flush()
}

fn ngspice_available() -> bool {
    Command::new("ngspice")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok()
}

fn run_ngspice(netlist: &str, timeout_ms: u64) -> Result<(String, BTreeMap<String, f64>), (String, String)> {
    if !ngspice_available() {
        return Err((
            "NGSPICE_UNAVAILABLE".into(),
            "ngspice was not found on PATH. Install a supported ngspice build; no simulation results were generated.".into(),
        ));
    }
    if timeout_ms == 0 || timeout_ms > MAX_TIMEOUT_MS {
        return Err((
            "INVALID_TIMEOUT".into(),
            format!("Simulation timeout must be from 1 to {MAX_TIMEOUT_MS} ms."),
        ));
    }
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let stem = format!("circuitviz-{}-{sequence}", std::process::id());
    let temp = std::env::temp_dir();
    let deck_path = temp.join(format!("{stem}.cir"));
    let log_path = temp.join(format!("{stem}.log"));
    if let Err(error) = fs::write(&deck_path, netlist) {
        return Err(("TEMP_FILE_ERROR".into(), error.to_string()));
    }

    let spawn_result = Command::new("ngspice")
        .arg("-b")
        .arg("-o")
        .arg(&log_path)
        .arg(&deck_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match spawn_result {
        Ok(child) => child,
        Err(error) => {
            let _ = fs::remove_file(&deck_path);
            return Err(("NGSPICE_START_FAILED".into(), error.to_string()));
        }
    };

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = fs::remove_file(&deck_path);
                let _ = fs::remove_file(&log_path);
                return Err((
                    "SIMULATION_TIMEOUT".into(),
                    format!("ngspice exceeded the {timeout_ms} ms simulation timeout."),
                ));
            }
            Err(error) => break Err(error),
        }
    };
    let log_size = fs::metadata(&log_path).map(|metadata| metadata.len());
    if matches!(log_size, Ok(size) if size > MAX_LOG_BYTES) {
        let _ = fs::remove_file(&deck_path);
        let _ = fs::remove_file(&log_path);
        return Err(("NGSPICE_LOG_TOO_LARGE".into(), "ngspice log exceeded the 4 MiB worker limit.".into()));
    }
    let log_result = fs::read_to_string(&log_path);
    let _ = fs::remove_file(&deck_path);
    let _ = fs::remove_file(&log_path);
    let log = match log_result {
        Ok(log) => log,
        Err(error) => return Err(("NGSPICE_LOG_ERROR".into(), error.to_string())),
    };
    match status {
        Ok(status) if status.success() => {
            let measurements = parse_measurements(&log);
            if measurements.is_empty() {
                Err(("NO_MEASUREMENTS".into(), format!("ngspice exited successfully but produced no parseable operating-point values. Output:\n{log}")))
            } else {
                Ok((log, measurements))
            }
        },
        Ok(status) => Err((
            "NGSPICE_FAILED".into(),
            format!("ngspice exited with {status}. Output:\n{log}"),
        )),
        Err(error) => Err(("NGSPICE_PROCESS_ERROR".into(), error.to_string())),
    }
}

fn parse_measurements(log: &str) -> BTreeMap<String, f64> {
    let mut measurements = BTreeMap::new();
    for line in log.lines() {
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.split_whitespace().next().unwrap_or("");
        if let Ok(value) = value.parse::<f64>() {
            if value.is_finite() && !name.is_empty() {
                measurements.insert(name, value);
            }
        }
    }
    measurements
}

fn main() -> io::Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.len() > MAX_REQUEST_BYTES {
            emit(
                &mut stdout,
                &WorkerResponse::Failed {
                    request_id: None,
                    code: "REQUEST_TOO_LARGE".into(),
                    message: "Worker requests are limited to 16 MiB.".into(),
                },
            )?;
            continue;
        }
        let request = match serde_json::from_str::<WorkerRequest>(&line) {
            Ok(request) => request,
            Err(error) => {
                emit(
                    &mut stdout,
                    &WorkerResponse::Failed {
                        request_id: None,
                        code: "INVALID_REQUEST".into(),
                        message: error.to_string(),
                    },
                )?;
                continue;
            }
        };
        match request {
            WorkerRequest::Ping => emit(
                &mut stdout,
                &WorkerResponse::Ready {
                    version: env!("CARGO_PKG_VERSION").into(),
                    backend_available: ngspice_available(),
                },
            )?,
            WorkerRequest::Cancel { request_id } => emit(
                &mut stdout,
                &WorkerResponse::Cancelled { request_id },
            )?,
            WorkerRequest::Run {
                request_id,
                netlist,
                timeout_ms,
            } => match run_ngspice(&netlist, timeout_ms) {
                Ok((raw_log, measurements)) => emit(
                    &mut stdout,
                    &WorkerResponse::Completed {
                        request_id,
                        raw_log,
                        measurements,
                    },
                )?,
                Err((code, message)) => emit(
                    &mut stdout,
                    &WorkerResponse::Failed {
                        request_id: Some(request_id),
                        code,
                        message,
                    },
                )?,
            },
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_only_finite_named_measurements() {
        let values = parse_measurements("VNODE_OUT = 3.3\nnot_a_number = NaN\n");
        assert_eq!(values.get("vnode_out"), Some(&3.3));
        assert!(!values.contains_key("not_a_number"));
    }
}
