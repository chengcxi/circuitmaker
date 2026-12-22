//! Isolated simulation worker. Runs ngspice as a child process and never fabricates results.
use simulation_protocol::{SimulationSample, WorkerRequest, WorkerResponse};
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
const MAX_RESULT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_RESULT_ROWS: usize = 200_000;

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

fn run_ngspice(
    netlist: &str,
    timeout_ms: u64,
) -> Result<(String, BTreeMap<String, f64>, Vec<SimulationSample>), (String, String)> {
    if !ngspice_available() {
        return Err(("NGSPICE_UNAVAILABLE".into(), "ngspice was not found on PATH. Install a supported ngspice build; no simulation results were generated.".into()));
    }
    if timeout_ms == 0 || timeout_ms > MAX_TIMEOUT_MS {
        return Err(("INVALID_TIMEOUT".into(), format!("Simulation timeout must be from 1 to {MAX_TIMEOUT_MS} ms.")));
    }
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let stem = format!("circuitviz-{}-{sequence}", std::process::id());
    let temp = std::env::temp_dir();
    let deck_path = temp.join(format!("{stem}.cir"));
    let log_path = temp.join(format!("{stem}.log"));
    let result_name = format!("{stem}.dat");
    let result_path = temp.join(&result_name);
    if let Err(message) = validate_deck(netlist) {
        return Err(("INVALID_NETLIST".into(), message));
    }
    let deck = netlist.replace("__CIRCUITVIZ_RESULTS_FILE__", &result_name);
    if let Err(error) = fs::write(&deck_path, deck) {
        return Err(("TEMP_FILE_ERROR".into(), error.to_string()));
    }

    let spawn_result = Command::new("ngspice")
        .arg("-b")
        .arg("-o")
        .arg(&log_path)
        .arg(&deck_path)
        .current_dir(&temp)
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
                cleanup(&[&deck_path, &log_path, &result_path]);
                return Err(("SIMULATION_TIMEOUT".into(), format!("ngspice exceeded the {timeout_ms} ms simulation timeout.")));
            }
            Err(error) => { let _ = child.kill(); let _ = child.wait(); break Err(error); }
        }
    };
    let log_size = fs::metadata(&log_path).map(|metadata| metadata.len());
    if matches!(log_size, Ok(size) if size > MAX_LOG_BYTES) {
        cleanup(&[&deck_path, &log_path, &result_path]);
        return Err(("NGSPICE_LOG_TOO_LARGE".into(), "ngspice log exceeded the 4 MiB worker limit.".into()));
    }
    let log_result = fs::read_to_string(&log_path);
    let samples = match fs::metadata(&result_path) {
        Ok(metadata) if metadata.len() > MAX_RESULT_BYTES => {
            cleanup(&[&deck_path, &log_path, &result_path]);
            return Err(("NGSPICE_RESULTS_TOO_LARGE".into(), "ngspice waveform data exceeded the 32 MiB worker limit.".into()));
        }
        Ok(_) => fs::read_to_string(&result_path).ok(),
        Err(_) => None,
    };
    cleanup(&[&deck_path, &log_path, &result_path]);
    let log = match log_result {
        Ok(log) => log,
        Err(error) => return Err(("NGSPICE_LOG_ERROR".into(), error.to_string())),
    };
    match status {
        Ok(status) if status.success() => {
            let measurements = parse_measurements(&log);
            let expected_series = netlist.lines().find(|line| line.trim_start().to_ascii_lowercase().starts_with("wrdata ")).map(|line| line.split_whitespace().skip(2).map(str::to_ascii_lowercase).collect::<Vec<_>>()).unwrap_or_default();
            let samples = match samples {
                Some(data) if data.lines().count() > MAX_RESULT_ROWS + 2 => return Err(("NGSPICE_TOO_MANY_SAMPLES".into(), format!("Waveform data exceeded the {MAX_RESULT_ROWS} sample limit."))),
                Some(data) => parse_samples(&data, &expected_series),
                None => Vec::new(),
            };
            if measurements.is_empty() && samples.is_empty() {
                Err(("NO_MEASUREMENTS".into(), format!("ngspice exited successfully but produced no parseable results. Output:\n{log}")))
            } else {
                Ok((log, measurements, samples))
            }
        }
        Ok(status) => Err(("NGSPICE_FAILED".into(), format!("ngspice exited with {status}. Output:\n{log}"))),
        Err(error) => Err(("NGSPICE_PROCESS_ERROR".into(), error.to_string())),
    }
}
fn validate_deck(netlist: &str) -> Result<(), String> {
    if netlist.len() > MAX_REQUEST_BYTES { return Err("Generated netlist exceeds the 16 MiB limit.".into()); }
    if !netlist.starts_with("* Circuit Visualizer simulation workbench\n") { return Err("Only Circuit Visualizer-generated netlists may be executed by this worker.".into()); }
    for (line_number, line) in netlist.lines().enumerate().skip(1) {
        let line=line.trim();
        if line.is_empty() || line.starts_with('*') { continue; }
        let allowed_chars = line.chars().all(|c| c.is_ascii_alphanumeric() || "_.$=+-*/{}(),[]@ ".contains(c));
        if !allowed_chars { return Err(format!("Netlist line {} contains unsupported characters.", line_number+1)); }
        let first=line.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        let allowed = matches!(first.as_str(), ".control"|".endc"|".end")
            || first == ".model"
            || matches!(first.as_str(), "op"|"tran"|"dc"|"ac"|"let"|"print"|"set"|"save"|"wrdata")
            || first.starts_with('r') || first.starts_with('c') || first.starts_with('l')
            || first.starts_with('v') || first.starts_with('i') || first.starts_with('d');
        if !allowed { return Err(format!("Netlist line {} uses unsupported SPICE command/device '{first}'.", line_number+1)); }
        if first == "wrdata" && !line.contains("__CIRCUITVIZ_RESULTS_FILE__") { return Err("Waveform export must use the worker-managed result path.".into()); }
        if first == "set" && !["set wr_singlescale", "set wr_vecnames"].contains(&line) { return Err("Only worker-safe waveform export settings are allowed.".into()); }
        if first == "save" && line != "save all" { return Err("Only saving the generated circuit state is allowed.".into()); }
    }
    Ok(())
}
fn cleanup(paths: &[&std::path::Path]) {
    for path in paths { let _ = fs::remove_file(path); }
}
fn parse_measurements(log: &str) -> BTreeMap<String, f64> {
    let mut measurements = BTreeMap::new();
    for line in log.lines() {
        let Some((name, value)) = line.split_once('=') else { continue; };
        let name = name.trim().to_ascii_lowercase();
        let value = value.split_whitespace().next().unwrap_or("");
        if let Ok(value) = value.parse::<f64>() {
            if value.is_finite() && !name.is_empty() { measurements.insert(name, value); }
        }
    }
    measurements
}
fn parse_samples(data: &str, expected_series: &[String]) -> Vec<SimulationSample> {
    let mut headers = Vec::new();
    let mut samples = Vec::new();
    for line in data.lines().take(MAX_RESULT_ROWS + 2) {
        let fields: Vec<_> = line.split_whitespace().collect();
        if fields.len() < 2 { continue; }
        let parsed: Option<Vec<f64>> = fields.iter().map(|field| field.parse::<f64>().ok().filter(|v| v.is_finite())).collect();
        if let Some(values) = parsed {
            if values.len() < 2 { continue; }
            let x = values[0];
            let series = values.iter().skip(1).enumerate().map(|(index, value)| {
                let name = expected_series.get(index).cloned().or_else(|| headers.get(index + 1).cloned()).unwrap_or_else(|| format!("series_{}", index + 1));
                (name, *value)
            }).collect();
            samples.push(SimulationSample { x, series });
        } else if headers.is_empty() {
            headers = fields.iter().map(|field| field.trim_matches(|c: char| c == '(' || c == ')' || c == ',' ).to_ascii_lowercase()).collect();
        }
    }
    samples
}

fn main() -> io::Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.len() > MAX_REQUEST_BYTES {
            emit(&mut stdout, &WorkerResponse::Failed { request_id: None, code: "REQUEST_TOO_LARGE".into(), message: "Worker requests are limited to 16 MiB.".into() })?;
            continue;
        }
        let request = match serde_json::from_str::<WorkerRequest>(&line) {
            Ok(request) => request,
            Err(error) => {
                emit(&mut stdout, &WorkerResponse::Failed { request_id: None, code: "INVALID_REQUEST".into(), message: error.to_string() })?;
                continue;
            }
        };
        match request {
            WorkerRequest::Ping => emit(&mut stdout, &WorkerResponse::Ready { version: env!("CARGO_PKG_VERSION").into(), backend_available: ngspice_available() })?,
            WorkerRequest::Cancel { request_id } => emit(&mut stdout, &WorkerResponse::Cancelled { request_id })?,
            WorkerRequest::Run { request_id, netlist, timeout_ms } => match run_ngspice(&netlist, timeout_ms) {
                Ok((raw_log, measurements, samples)) => emit(&mut stdout, &WorkerResponse::Completed { request_id, raw_log, measurements, samples })?,
                Err((code, message)) => emit(&mut stdout, &WorkerResponse::Failed { request_id: Some(request_id), code, message })?,
            },
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_generated_circuit_visualizer_decks() {
        let deck = spice_netlist::generate_simulation(&Default::default(), &[spice_netlist::SpiceSupply {
            id: "s1".into(), positive_node: "vcc".into(), negative_node: "0".into(), voltage: 5.0,
            output_resistance_ohm: 0.0, current_limit_a: None, ac_magnitude: None, startup_delay_s: 0.0, ramp_s: 0.0,
        }]).unwrap();
        assert!(validate_deck(&deck).is_ok());
    }
    #[test]
    fn netlist_validator_rejects_shell_commands_and_external_files() {
        let deck="* Circuit Visualizer simulation workbench\n.control\nshell echo unsafe\n.endc\n.end\n";
        assert!(validate_deck(deck).is_err());
        let include="* Circuit Visualizer simulation workbench\n.include /tmp/model.lib\n.end\n";
        assert!(validate_deck(include).is_err());
    }
    #[test]
    fn parses_only_finite_named_measurements() {
        let values = parse_measurements("VNODE_OUT = 3.3\nnot_a_number = NaN\n");
        assert_eq!(values.get("vnode_out"), Some(&3.3));
        assert!(!values.contains_key("not_a_number"));
    }
    #[test]
    fn parses_numeric_waveform_rows_and_skips_header() {
        let samples = parse_samples("time vn_out\n0.0 0.0\n1e-3 3.3\n", &["vn_out".into()]);
        assert_eq!(samples.len(), 2);
        assert_eq!(samples[1].series.get("vn_out"), Some(&3.3));
    }
}
