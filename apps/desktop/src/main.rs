use eframe::egui;
use schematic_model::{
    Component, LabelKind, Point, Project, Sheet, SimulationElement, SimulationElementKind,
    SimulationWire,
};
use spice_netlist::{generate_simulation_analysis, Analysis, SpiceSupply};
use std::{
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn blank_project() -> Project {
    let mut project = Project::empty("Untitled simulation");
    project.sheets.push(Sheet {
        id: "simulation-canvas".into(), name: "Simulation workbench".into(), file: String::new(), parent: None,
        components: vec![], wires: vec![], buses: vec![], junctions: vec![], labels: vec![], no_connects: vec![], texts: vec![],
        provenance: schematic_model::Provenance::new(schematic_model::SourceFormat::Native, "", "simulation-canvas", &[]),
    });
    project
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum AppMode {
    ReadOnly,
    Simulation,
}
struct CircuitApp {
    project: Project,
    selected_sheet: usize,
    selected_component: Option<String>,
    selected_label: Option<String>,
    selected_element: Option<String>,
    zoom: f32,
    pan: egui::Vec2,
    source: Option<PathBuf>,
    simulation_config_path: Option<PathBuf>,
    config: project_storage::ProjectConfig,
    diagnostics: Vec<diagnostics::Diagnostic>,
    status: String,
    error: Option<String>,
    show_diagnostics: bool,
    show_project_panel: bool,
    show_inspector_panel: bool,
    show_symbol_search: bool,
    symbol_search: String,
    focus_position: Option<Point>,
    mode: AppMode,
    run_requested: bool,
    results: std::collections::BTreeMap<String, f64>,
    simulation_samples: Vec<simulation_protocol::SimulationSample>,
    raw_log: String,
    simulation_omissions: Vec<String>,
    simulation_cancel_tx: Option<std::sync::mpsc::Sender<()>>,
    simulation_rx: Option<std::sync::mpsc::Receiver<Result<simulation_protocol::WorkerResponse, String>>>,
}
impl Default for CircuitApp {
    fn default() -> Self {
        Self {
            project: blank_project(),
            selected_sheet: 0,
            selected_component: None,
            selected_label: None,
            selected_element: None,
            zoom: 3.0,
            pan: egui::Vec2::ZERO,
            source: None,
            simulation_config_path: None,
            config: Default::default(),
            diagnostics: vec![],
            status: "Open a KiCad/Altium schematic, or create a standalone simulation workbench.".into(),
            error: None,
            show_diagnostics: true,
            show_project_panel: true,
            show_inspector_panel: true,
            show_symbol_search: false,
            symbol_search: String::new(),
            focus_position: None,
            mode: AppMode::ReadOnly,
            run_requested: false,
            results: Default::default(),
            simulation_samples: Vec::new(),
            raw_log: String::new(),
            simulation_omissions: Vec::new(),
            simulation_cancel_tx: None,
            simulation_rx: None,
        }
    }
}
impl CircuitApp {
    fn open(&mut self, path: PathBuf) {
        self.cancel_current_simulation();
        if path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.ends_with(".circuitviz.json")) {
            match project_storage::load(&path) {
                Ok(config) => {
                    self.project = blank_project(); self.source = None; self.simulation_config_path = Some(path.clone());
                    self.config = config; self.selected_sheet = 0; self.selected_component = None; self.selected_element = None;
                    self.pan = egui::Vec2::ZERO; self.zoom = 3.0;
                    self.mode = AppMode::Simulation; self.diagnostics.clear(); self.results.clear(); self.simulation_samples.clear();
                    self.status = format!("Loaded standalone simulation project {}", path.display()); self.error = None;
                }
                Err(error) => self.error = Some(format!("Could not load simulation project: {error}")),
            }
            return;
        }
        match std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let file = path.to_string_lossy().to_string();
                let project = if ext == "kicad_sch" {
                    import_kicad::import_bytes(&bytes, &file).map_err(|e| e.to_string())?
                } else {
                    import_altium::import_bytes(&bytes, &file).map_err(|e| e.to_string())?
                };
                Ok(project)
            }) {
            Ok(project) => {
                self.project = project;
                self.source = Some(path.clone());
                self.selected_sheet = 0;
                self.selected_component = None;
                self.selected_label = None;
                self.selected_element = None;
                self.focus_position = None;
                self.pan = egui::Vec2::ZERO;
                self.error = None;
                self.results.clear();
                self.simulation_samples.clear();
                self.raw_log.clear();
                self.diagnostics = self
                    .project
                    .sheets
                    .iter()
                    .flat_map(diagnostics::check_sheet)
                    .collect();
                self.diagnostics
                    .extend(diagnostics::check_import(&self.project));
                let sidecar = project_storage::sidecar_path(&path);
                self.simulation_config_path = Some(sidecar.clone());
                self.config = match project_storage::load(&sidecar) {
                    Ok(c) => c,
                    Err(_) => Default::default(),
                };
                self.status = format!(
                    "Imported {} sheet(s), {} component(s), {} wire(s), {} bus segment(s). Simulation edits are stored separately.",
                    self.project.sheets.len(),
                    self.project.sheets.iter().map(|s| s.components.len()).sum::<usize>(),
                    self.project.sheets.iter().map(|s| s.wires.len()).sum::<usize>(),
                    self.project.sheets.iter().map(|s| s.buses.len()).sum::<usize>()
                );
            }
            Err(e) => self.error = Some(e),
        }
    }
    fn active_sheet(&self) -> Option<&Sheet> {
        self.project.sheets.get(self.selected_sheet)
    }
    fn save_config(&mut self) {
        let destination = self.simulation_config_path.clone().or_else(|| self.source.as_ref().map(|path| project_storage::sidecar_path(path))).or_else(|| {
            rfd::FileDialog::new().set_file_name("Untitled.circuitviz.json").save_file()
        });
        let Some(dest) = destination else { return; };
        match project_storage::save(&dest, &self.config) {
            Ok(()) => { self.simulation_config_path = Some(dest.clone()); self.status = format!("Settings saved to {}", dest.display()); self.error = None; }
            Err(e) => self.error = Some(e.to_string()),
        }
    }
    fn cancel_current_simulation(&mut self) {
        if let Some(cancel) = self.simulation_cancel_tx.take() { let _ = cancel.send(()); }
        self.simulation_rx = None;
    }
    fn new_simulation(&mut self) {
        self.cancel_current_simulation();
        self.project = blank_project(); self.source = None; self.simulation_config_path = None;
        self.config = Default::default(); self.selected_sheet = 0; self.selected_component = None; self.selected_element = None;
        self.selected_label = None; self.zoom = 3.0; self.pan = egui::Vec2::ZERO; self.mode = AppMode::Simulation; self.results.clear(); self.simulation_samples.clear();
        self.raw_log.clear(); self.simulation_omissions.clear(); self.error = None;
        self.status = "New isolated simulation workbench. Save a .circuitviz.json project when ready.".into();
    }
    fn selected(&self) -> Option<&Component> {
        let id = self.selected_component.as_ref()?;
        self.active_sheet()?.components.iter().find(|c| &c.id == id)
    }
    fn toggle_label_bookmark(&mut self, sheet_id: &str, label_id: &str, name: &str) {
        if self.config.label_bookmarks.iter().any(|b| b.sheet_id == sheet_id && b.label_id == label_id) {
            self.config.label_bookmarks.retain(|b| b.sheet_id != sheet_id || b.label_id != label_id);
        } else {
            self.config.label_bookmarks.push(project_storage::LabelBookmark { sheet_id: sheet_id.to_owned(), label_id: label_id.to_owned(), name: name.to_owned() });
        }
        self.save_config();
    }
    fn open_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new().add_filter("Schematics and simulation projects", &["kicad_sch", "SchDoc", "json"]).add_filter("All files", &["*"]).pick_file() { self.open(path) }
    }
    fn add_element(&mut self, kind: SimulationElementKind) {
        let (prefix, value) = match kind {
            SimulationElementKind::Resistor => ("R", 1_000.0),
            SimulationElementKind::Capacitor => ("C", 1e-6),
            SimulationElementKind::Inductor => ("L", 1e-3),
            SimulationElementKind::Diode => ("D", 0.0),
            SimulationElementKind::VoltageSource => ("V", 5.0),
            SimulationElementKind::CurrentSource => ("I", 1e-3),
        };
        let count = self.config.simulation_design.elements.len();
        let x = 1.5 + (count % 4) as f64 * 3.0;
        let y = 1.0 + (count / 4) as f64 * 2.0;
        let mut suffix = 1;
        while self.config.simulation_design.elements.iter().any(|e| e.id == format!("sim-{prefix}-{suffix}")) { suffix += 1; }
        let id = format!("sim-{prefix}-{suffix}");
        let mut reference_suffix = 1;
        loop {
            let reference = format!("{prefix}{reference_suffix}");
            let used_by_workbench = self.config.simulation_design.elements.iter().any(|element| element.reference.eq_ignore_ascii_case(&reference));
            let used_by_source = self.active_sheet().is_some_and(|sheet| sheet.components.iter().any(|component| component.reference.eq_ignore_ascii_case(&reference)));
            if !used_by_workbench && !used_by_source { break; }
            reference_suffix += 1;
        }
        self.config.simulation_design.elements.push(SimulationElement {
            id: id.clone(), reference: format!("{prefix}{reference_suffix}"), kind, value, spice_value: None, ac_magnitude: None,
            node_a: "n1".into(), node_b: "0".into(), position: Point::new(x, y), rotation_deg: 0.0,
            diode_is_a: 1e-14, diode_n: 1.0, diode_rs_ohm: 0.0, diode_model_name: None,
        });
        self.selected_element = Some(id);
        self.results.clear();
    }
    fn simulation_design_for_sheet(&self) -> (schematic_model::SimulationDesign, Vec<String>) {
        let mut design = self.config.simulation_design.clone();
        let mut omissions = Vec::new();
        let Some(sheet) = self.active_sheet() else {
            return (design, omissions);
        };
        let connectivity = match connectivity::build(sheet, 0.001) {
            Ok(connectivity) => connectivity,
            Err(error) => {
                omissions.push(format!("Source connectivity failed: {error}"));
                return (design, omissions);
            }
        };
        for component in &sheet.components {
            let component_override = self.config.simulation_component_overrides.iter().find(|entry| entry.component_id == component.id);
            if component_override.is_some_and(|entry| !entry.enabled) {
                omissions.push(format!("{} was explicitly excluded from simulation", component.reference));
                continue;
            }
            let simulation_value = component_override.and_then(|entry| entry.value_override.as_deref()).unwrap_or(&component.value);
            let Some(prefix) = component.reference.chars().next().map(|c| c.to_ascii_uppercase()) else { continue; };
            let kind = match prefix {
                'R' => SimulationElementKind::Resistor,
                'C' => SimulationElementKind::Capacitor,
                'L' => SimulationElementKind::Inductor,
                'D' => SimulationElementKind::Diode,
                'V' => SimulationElementKind::VoltageSource,
                'I' => SimulationElementKind::CurrentSource,
                _ if component.pins.is_empty() => continue,
                _ => { omissions.push(format!("{} ({}) is not yet modeled", component.reference, component.value)); continue; }
            };
            let diode_mapping = (kind == SimulationElementKind::Diode).then(|| self.config.model_mappings.iter().find(|mapping| mapping.component_id == component.id).cloned()).flatten();
            let mut pins: Vec<_> = component.pins.iter().collect();
            pins.sort_by(|a, b| a.number.cmp(&b.number));
            if let Some(mapping) = &diode_mapping {
                if mapping.pin_order.len() == pins.len() {
                    if let Some(ordered) = mapping.pin_order.iter().map(|number| pins.iter().copied().find(|pin| &pin.number == number)).collect::<Option<Vec<_>>>() { pins = ordered; }
                }
            }
            if pins.len() != 2 {
                omissions.push(format!("{} has {} pins; this workbench currently maps two-terminal imported parts only", component.reference, pins.len()));
                continue;
            }
            let node_a = connectivity.terminal_net.get(&(component.id.clone(), pins[0].number.clone()));
            let node_b = connectivity.terminal_net.get(&(component.id.clone(), pins[1].number.clone()));
            let (Some(node_a), Some(node_b)) = (node_a, node_b) else {
                omissions.push(format!("{} has an unconnected/no-connect terminal and is omitted", component.reference));
                continue;
            };
            let parsed_value = if kind == SimulationElementKind::Diode { Some(0.0) } else { spice_netlist::parse_spice_value(simulation_value) };
            if parsed_value.is_none() {
                omissions.push(format!("{} has unsupported simulation value '{}'; use a numeric SPICE literal", component.reference, simulation_value));
                continue;
            }
            let mut diode_is_a = 1e-14;
            let mut diode_n = 1.0;
            let mut diode_rs_ohm = 0.0;
            let mut diode_model_name = None;
            if kind == SimulationElementKind::Diode {
                let Some(mapping) = diode_mapping.as_ref().filter(|mapping| !mapping.model_name.trim().is_empty()) else {
                    omissions.push(format!("{} needs an explicit diode model mapping", component.reference));
                    continue;
                };
                if mapping.library_path.is_some() {
                    omissions.push(format!("{} references an external model file that is not yet loaded; only explicit Is/N/Rs parameters are supported", component.reference));
                    continue;
                }
                let param = |name: &str, default: f64| -> Option<f64> {
                    mapping.parameters.iter().find(|(key, _)| key.eq_ignore_ascii_case(name))
                        .map(|(_, value)| spice_netlist::parse_spice_value(value)).unwrap_or(Some(default))
                };
                let (Some(is), Some(n), Some(rs)) = (param("Is", 1e-14), param("N", 1.0), param("Rs", 0.0)) else {
                    omissions.push(format!("{} has an invalid Is/N/Rs diode model parameter", component.reference));
                    continue;
                };
                if is <= 0.0 || n <= 0.0 || rs < 0.0 {
                    omissions.push(format!("{} has out-of-range Is/N/Rs diode model parameters", component.reference));
                    continue;
                }
                diode_is_a = is;
                diode_n = n;
                diode_rs_ohm = rs;
                diode_model_name = Some(mapping.model_name.clone());
            }
            design.elements.push(SimulationElement {
                id: component.id.clone(), reference: component.reference.clone(), kind,
                value: parsed_value.unwrap_or_default(), spice_value: Some(simulation_value.to_owned()), ac_magnitude: None,
                node_a: node_a.clone(), node_b: node_b.clone(), position: component.position,
                rotation_deg: component.rotation_deg, diode_is_a, diode_n, diode_rs_ohm,
                diode_model_name,
            });
        }
        if self.project.sheets.len() > 1 {
            omissions.push(format!("Only the active sheet '{}' is currently assembled; other sheets and hierarchical label links are excluded", sheet.name));
        }
        (design, omissions)
    }
    fn simulation_node_name(&self, name:&str) -> String {
        if name == "0" { return "0".into(); }
        let Some(sheet)=self.active_sheet() else { return name.to_owned(); };
        connectivity::build(sheet,0.001).ok().and_then(|connectivity| connectivity.nets.into_iter().find(|net| net.id==name))
            .filter(|net| net.labels.iter().any(|label| matches!(label.trim().to_ascii_uppercase().as_str(), "GND"|"GNDREF"|"GROUND"|"0")))
            .map(|_| "0".into()).unwrap_or_else(||name.to_owned())
    }
    fn run_simulation(&mut self) {
        if self.config.component_limits.iter().flat_map(|limit| [limit.max_voltage, limit.max_current, limit.max_power, limit.reverse_voltage]).flatten().any(|value| !value.is_finite() || value <= 0.0) {
            self.error = Some("Source rating limits must be finite positive values (disable unused limits).".into());
            self.results.clear(); self.simulation_samples.clear(); return;
        }
        let (mut design, omissions) = self.simulation_design_for_sheet();
        self.simulation_omissions = omissions;
        for element in &mut design.elements { element.node_a=self.simulation_node_name(&element.node_a); element.node_b=self.simulation_node_name(&element.node_b); }
        for wire in &mut design.wires { wire.node_a=self.simulation_node_name(&wire.node_a); wire.node_b=self.simulation_node_name(&wire.node_b); }
        let supplies: Vec<_> = self.config.supplies.iter().filter(|s| s.enabled).map(|s| SpiceSupply {
            id: s.id.clone(), positive_node: self.simulation_node_name(&s.positive_net), negative_node: self.simulation_node_name(&s.negative_net),
            voltage: if s.polarity_reversed { -s.voltage } else { s.voltage },
            output_resistance_ohm: s.output_resistance, current_limit_a: s.current_limit, ac_magnitude: s.ac_magnitude,
            startup_delay_s: s.startup_delay_s, ramp_s: s.ramp_s,
        }).collect();
        let settings = &self.config.simulation_analysis;
        let analysis = match settings.kind {
            project_storage::SimulationAnalysisKind::OperatingPoint => Analysis::OperatingPoint,
            project_storage::SimulationAnalysisKind::Transient => Analysis::Transient { step_s: settings.transient_step_s, stop_s: settings.transient_stop_s },
            project_storage::SimulationAnalysisKind::DcSweep => Analysis::DcSweep { source: settings.dc_source.clone(), start: settings.dc_start, stop: settings.dc_stop, step: settings.dc_step },
            project_storage::SimulationAnalysisKind::Ac => Analysis::Ac { points: settings.ac_points, kind: settings.ac_kind.clone(), start_hz: settings.ac_start_hz, stop_hz: settings.ac_stop_hz },
        };
        let netlist = match generate_simulation_analysis(&design, &supplies, analysis) {
            Ok(deck) => deck,
            Err(error) => { self.error = Some(error.to_string()); return; }
        };
        let timeout_ms = self.config.simulation_timeout_ms;
        let worker = sim_worker_path();
        let (tx, rx) = std::sync::mpsc::channel();
        let (cancel_tx, cancel_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = (|| -> Result<simulation_protocol::WorkerResponse, String> {
                let mut child = Command::new(&worker)
                    .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
                    .map_err(|e| format!("Could not start isolated sim-worker: {e}. Build/install the sim-worker and ngspice to run simulations."))?;
                let request = serde_json::json!({"type":"run", "request_id":"desktop-run", "netlist":netlist, "timeout_ms":timeout_ms});
                let mut stdin = child.stdin.take().ok_or("sim-worker stdin unavailable")?;
                writeln!(stdin, "{request}").map_err(|e| format!("Could not send simulation request: {e}"))?;
                drop(stdin);
                let stdout = child.stdout.take().ok_or("sim-worker stdout unavailable")?;
                let reader = std::thread::spawn(move || {
                    let mut response = String::new();
                    BufReader::new(stdout).read_line(&mut response).map(|_| response).map_err(|e| e.to_string())
                });
                let worker_deadline = Instant::now() + Duration::from_millis(timeout_ms.saturating_add(15_000));
                let status = loop {
                    if cancel_rx.try_recv().is_ok() {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = reader.join();
                        return Ok(simulation_protocol::WorkerResponse::Cancelled { request_id: "desktop-run".into() });
                    }
                    match child.try_wait() {
                        Ok(Some(status)) => break Some(status),
                        Ok(None) if Instant::now() < worker_deadline => std::thread::sleep(Duration::from_millis(20)),
                        Ok(None) => { let _ = child.kill(); let _ = child.wait(); break None; }
                        Err(error) => { let _ = child.kill(); let _ = child.wait(); return Err(format!("Could not monitor sim-worker: {error}")); }
                    }
                };
                let response = reader.join().map_err(|_| "sim-worker output reader panicked")?
                    .map_err(|e| format!("Could not read worker response: {e}"))?;
                let status = status.ok_or_else(|| "sim-worker exceeded its process timeout and was terminated".to_owned())?;
                if !status.success() { return Err(format!("sim-worker exited with {status}")); }
                serde_json::from_str(&response).map_err(|e| format!("Invalid sim-worker response: {e}"))
            })();
            let _ = tx.send(result);
        });
        self.simulation_rx = Some(rx);
        self.simulation_cancel_tx = Some(cancel_tx);
        self.results.clear();
        self.simulation_samples.clear();
        self.raw_log.clear();
        self.error = None;
        self.status = "Simulation is running in the isolated worker…".into();
    }
    fn check_source_limits(&mut self) {
        self.diagnostics.retain(|diagnostic| diagnostic.category != diagnostics::Category::PostSimulation);
        let limits = self.config.component_limits.clone();
        for limit in limits {
            let Some(component) = self.project.sheets.iter().flat_map(|sheet| &sheet.components).find(|component| component.id == limit.component_id) else { continue; };
            let reference = safe_result_reference(&component.reference);
            let voltage_key = format!("vp_{reference}");
            let current_key = format!("ip_{reference}");
            let scalar_voltage = self.results.get(&voltage_key).copied();
            let scalar_current = self.results.get(&current_key).copied();
            let sampled_voltages: Vec<f64> = self.simulation_samples.iter().filter_map(|sample| sample.series.get(&voltage_key).copied()).collect();
            let sampled_currents: Vec<f64> = self.simulation_samples.iter().filter_map(|sample| sample.series.get(&current_key).copied()).collect();
            let voltage_peak = scalar_voltage.map(f64::abs).into_iter().chain(sampled_voltages.iter().map(|v| v.abs())).reduce(f64::max);
            let voltage_min = scalar_voltage.into_iter().chain(sampled_voltages.iter().copied()).reduce(f64::min);
            let current_peak = scalar_current.map(f64::abs).into_iter().chain(sampled_currents.iter().map(|i| i.abs())).reduce(f64::max);
            let power_peak = if !sampled_voltages.is_empty() && sampled_voltages.len() == sampled_currents.len() {
                sampled_voltages.iter().zip(&sampled_currents).map(|(v,i)|(v*i).abs()).reduce(f64::max)
            } else { scalar_voltage.zip(scalar_current).map(|(v,i)|(v*i).abs()) };
            let mut exceeded = Vec::new();
            if let (Some(value), Some(max)) = (voltage_peak, limit.max_voltage) { if value > max { exceeded.push(format!("peak |V|={value:.4} V exceeds {max:.4} V")); } }
            if let (Some(value), Some(max)) = (voltage_min, limit.reverse_voltage) { if value < -max { exceeded.push(format!("reverse voltage {:.4} V exceeds {:.4} V", -value, max)); } }
            if let (Some(value), Some(max)) = (current_peak, limit.max_current) { if value > max { exceeded.push(format!("peak |I|={value:.4} A exceeds {max:.4} A")); } }
            if let (Some(power), Some(max)) = (power_peak, limit.max_power) { if power > max { exceeded.push(format!("peak |P|={power:.4} W exceeds {max:.4} W")); } }
            if !exceeded.is_empty() {
                self.diagnostics.push(diagnostics::Diagnostic {
                    code: "SIM_COMPONENT_LIMIT_EXCEEDED".into(), category: diagnostics::Category::PostSimulation,
                    severity: diagnostics::Severity::Warning, title: format!("{} rating exceeded", component.reference),
                    description: exceeded.join("; "), source_ids: vec![component.id.clone()],
                    suggested_fixes: vec!["Review the source component rating and operating conditions.".into()], confidence: 1.0,
                });
            }
        }
    }
    fn poll_simulation(&mut self) {
        let Some(receiver) = self.simulation_rx.as_ref() else { return; };
        let outcome = receiver.try_recv();
        match outcome {
            Ok(Ok(simulation_protocol::WorkerResponse::Completed { raw_log, measurements, samples, .. })) => {
                self.results = measurements;
                self.simulation_samples = samples;
                self.check_source_limits();
                self.raw_log = raw_log;
                self.error = None;
                self.status = if self.simulation_omissions.is_empty() {
                    format!("{:?} simulation completed by ngspice: {} scalar value(s), {} plotted sample(s).", self.config.simulation_analysis.kind, self.results.len(), self.simulation_samples.len())
                } else {
                    format!("Partial {:?} simulation completed by ngspice: {} omitted source item(s); review preflight.", self.config.simulation_analysis.kind, self.simulation_omissions.len())
                };
                self.simulation_rx = None;
            }
            Ok(Ok(simulation_protocol::WorkerResponse::Cancelled { .. })) => {
                self.status = "Simulation cancelled; no results were retained.".into();
                self.results.clear();
                self.raw_log.clear();
                self.simulation_rx = None;
            }
            Ok(Ok(simulation_protocol::WorkerResponse::Failed { code, message, .. })) => {
                self.error = Some(format!("{code}: {message}"));
                self.results.clear();
                self.simulation_rx = None;
            }
            Ok(Ok(other)) => {
                self.error = Some(format!("Unexpected worker response: {other:?}"));
                self.simulation_rx = None;
            }
            Ok(Err(error)) => { self.error = Some(error); self.simulation_rx = None; }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.error = Some("Simulation worker ended without a response.".into());
                self.simulation_rx = None;
            }
        }
        if self.simulation_rx.is_none() { self.simulation_cancel_tx = None; }
    }
}
impl eframe::App for CircuitApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()));
        if let Some(p) = dropped { self.open(p); }
        let config_before = self.config.clone();
        let status_before = self.status.clone();
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Circuit Visualizer");
                ui.separator();
                if ui.button("Open schematic/project…").clicked() { self.open_dialog(); }
                if ui.button("New simulation").clicked() { self.new_simulation(); }
                if ui.button("Save settings").clicked() { self.save_config(); }
                ui.separator();
                if ui.selectable_label(self.show_project_panel, "Project panel").clicked() { self.show_project_panel = !self.show_project_panel; }
                if ui.selectable_label(self.show_inspector_panel, "Inspector panel").clicked() { self.show_inspector_panel = !self.show_inspector_panel; }
                ui.separator();
                if ui.selectable_label(self.mode == AppMode::ReadOnly, "Read-only").clicked() { self.mode = AppMode::ReadOnly; }
                if ui.selectable_label(self.mode == AppMode::Simulation, "Simulation mode").clicked() { self.mode = AppMode::Simulation; }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(if self.mode == AppMode::ReadOnly { "Source schematic is read-only" } else { "Edits are separate in .circuitviz.json" });
                });
            });
        });
        if self.mode == AppMode::Simulation {
            self.simulation_omissions = self.simulation_design_for_sheet().1;
        }
        let net_options: Vec<(String, String)> = self.active_sheet().and_then(|sheet| connectivity::build(sheet, 0.001).ok()).map(|connectivity| {
            connectivity.nets.into_iter().map(|net| {
                let label = if net.labels.is_empty() { net.id.clone() } else { format!("{} ({})", net.labels.into_iter().collect::<Vec<_>>().join(", "), net.id) };
                (net.id, label)
            }).collect()
        }).unwrap_or_default();
        let label_bookmarks: Vec<(usize, String, String, String, Point)> = self.config.label_bookmarks.iter().filter_map(|bookmark| {
            self.project.sheets.iter().enumerate().find_map(|(sheet_index, sheet)| {
                if sheet.id != bookmark.sheet_id { return None; }
                sheet.labels.iter().find(|label| label.id == bookmark.label_id).map(|label| (sheet_index, sheet.name.clone(), label.id.clone(), label.name.clone(), label.position))
            })
        }).collect();
        if self.show_project_panel {
            egui::SidePanel::left("project_tree").resizable(true).default_width(220.0).show(ctx, |ui| {
                ui.horizontal(|ui| { ui.heading("Project"); if ui.small_button("×").on_hover_text("Hide project panel").clicked() { self.show_project_panel = false; } });
                ui.label(&self.project.name); ui.separator(); ui.label("Sheets");
                for (i, sheet) in self.project.sheets.iter().enumerate() {
                    if ui.selectable_label(i == self.selected_sheet, &sheet.name).clicked() { self.selected_sheet=i; self.selected_component=None; self.selected_label=None; self.focus_position=None; }
                }
                ui.separator(); ui.heading("Label bookmarks");
                if label_bookmarks.is_empty() { ui.small("Right-click a label to bookmark it."); }
                for (i, sheet, id, name, pos) in &label_bookmarks { if ui.small_button(format!("↗ {name} · {sheet}")).clicked() { self.selected_sheet=*i; self.selected_label=Some(id.clone()); self.selected_component=None; self.focus_position=Some(*pos); } }
                ui.separator();
                if self.mode == AppMode::Simulation {
                    ui.heading("Add component");
                    ui.horizontal_wrapped(|ui| {
                        for (label, kind) in [("R",SimulationElementKind::Resistor),("C",SimulationElementKind::Capacitor),("L",SimulationElementKind::Inductor),("D",SimulationElementKind::Diode),("V",SimulationElementKind::VoltageSource),("I",SimulationElementKind::CurrentSource)] {
                            if ui.button(label).on_hover_text(format!("Add {kind:?}")).clicked() { self.add_element(kind); }
                        }
                    });
                    ui.small("New parts start on n1–0. Edit node names to connect them; wire tool adds explicit node ties.");
                    if ui.button("＋ Add wire").clicked() {
                        let index = self.config.simulation_design.wires.len()+1;
                        let mut suffix=1; while self.config.simulation_design.wires.iter().any(|wire|wire.id==format!("sim-wire-{suffix}")){suffix+=1;}
                        self.config.simulation_design.wires.push(SimulationWire { id:format!("sim-wire-{suffix}"), node_a:"n1".into(), node_b:"n2".into(), start:Point::new(0.5,index as f64*0.6), end:Point::new(2.5,index as f64*0.6), resistance_ohm:0.0 });
                    }
                    let mut remove = None;
                    for (index, wire) in self.config.simulation_design.wires.iter_mut().enumerate() {
                        ui.collapsing(format!("Wire {}",index+1), |ui| {
                            ui.label("Connect net A"); net_picker(ui, &mut wire.node_a, &net_options, format!("wire-a-{index}"));
                            ui.label("Connect net B"); net_picker(ui, &mut wire.node_b, &net_options, format!("wire-b-{index}"));
                            ui.horizontal(|ui| { ui.label("Start"); ui.add(egui::DragValue::new(&mut wire.start.x).speed(0.1)); ui.add(egui::DragValue::new(&mut wire.start.y).speed(0.1)); });
                            ui.horizontal(|ui| { ui.label("End"); ui.add(egui::DragValue::new(&mut wire.end.x).speed(0.1)); ui.add(egui::DragValue::new(&mut wire.end.y).speed(0.1)); });
                            ui.add(egui::DragValue::new(&mut wire.resistance_ohm).speed(0.01).prefix("Ω "));
                            ui.small("Ideal-wire branch current is indeterminate where loops exist.");
                            if ui.small_button("Remove wire").clicked() { remove=Some(index); }
                        });
                    }
                    if let Some(index)=remove { self.config.simulation_design.wires.remove(index); }
                    ui.separator(); ui.heading("Virtual supplies");
                    if ui.button("＋ Add supply").clicked() {
                        let mut suffix=1; while self.config.supplies.iter().any(|supply|supply.id==format!("supply-{suffix}")){suffix+=1;}
                        self.config.supplies.push(project_storage::VirtualSupply {
                            id:format!("supply-{suffix}"), positive_net:net_options.first().map(|option|option.0.clone()).unwrap_or_else(||"n1".into()),
                            negative_net:"0".into(), voltage:5.0, current_limit:None, output_resistance:0.0, ac_magnitude:None,
                            enabled:true, polarity_reversed:false, startup_delay_s:0.0, ramp_s:0.0,
                        });
                    }
                    let mut remove_supply=None;
                    for (i,supply) in self.config.supplies.iter_mut().enumerate() { ui.collapsing(format!("{} · {} V",supply.id,supply.voltage),|ui|{
                        ui.checkbox(&mut supply.enabled,"Enabled");
                        ui.label("Positive node"); net_picker(ui, &mut supply.positive_net, &net_options, format!("supply-positive-{i}"));
                        ui.label("Negative node"); net_picker(ui, &mut supply.negative_net, &net_options, format!("supply-negative-{i}"));
                        ui.add(egui::DragValue::new(&mut supply.voltage).speed(0.1).prefix("V "));
                        optional_limit(ui, "AC magnitude (V)", &mut supply.ac_magnitude);
                        ui.add(egui::DragValue::new(&mut supply.output_resistance).speed(0.01).prefix("Ω output "));
                        ui.checkbox(&mut supply.polarity_reversed,"Reverse polarity");
                        let mut limited = supply.current_limit.is_some();
                        if ui.checkbox(&mut limited,"Enable current limit").changed() { supply.current_limit = limited.then_some(0.5); }
                        if let Some(limit) = &mut supply.current_limit { ui.add(egui::DragValue::new(limit).speed(0.01).prefix("A limit ")); }
                        ui.add(egui::DragValue::new(&mut supply.startup_delay_s).speed(0.01).prefix("s delay "));
                        ui.add(egui::DragValue::new(&mut supply.ramp_s).speed(0.01).prefix("s ramp "));
                        ui.label("Current limit and startup/ramp are validated; unsupported modes stop before simulation.");
                        if ui.small_button("Remove").clicked(){remove_supply=Some(i);}
                    }); }
                    if let Some(i)=remove_supply {self.config.supplies.remove(i);}
                    ui.separator(); ui.heading("Analysis");
                    let analysis = &mut self.config.simulation_analysis;
                    egui::ComboBox::from_id_salt("analysis-kind").selected_text(format!("{:?}", analysis.kind)).show_ui(ui, |ui| {
                        ui.selectable_value(&mut analysis.kind, project_storage::SimulationAnalysisKind::OperatingPoint, "Operating point");
                        ui.selectable_value(&mut analysis.kind, project_storage::SimulationAnalysisKind::Transient, "Transient");
                        ui.selectable_value(&mut analysis.kind, project_storage::SimulationAnalysisKind::DcSweep, "DC sweep");
                        ui.selectable_value(&mut analysis.kind, project_storage::SimulationAnalysisKind::Ac, "AC sweep");
                    });
                    match analysis.kind {
                        project_storage::SimulationAnalysisKind::OperatingPoint => { ui.label("DC operating point"); }
                        project_storage::SimulationAnalysisKind::Transient => {
                            ui.add(egui::DragValue::new(&mut analysis.transient_step_s).speed(1e-6).prefix("Step s "));
                            ui.add(egui::DragValue::new(&mut analysis.transient_stop_s).speed(1e-5).prefix("Stop s "));
                        }
                        project_storage::SimulationAnalysisKind::DcSweep => {
                            ui.text_edit_singleline(&mut analysis.dc_source);
                            ui.horizontal(|ui| { ui.add(egui::DragValue::new(&mut analysis.dc_start).speed(0.1).prefix("Start ")); ui.add(egui::DragValue::new(&mut analysis.dc_stop).speed(0.1).prefix("Stop ")); });
                            ui.add(egui::DragValue::new(&mut analysis.dc_step).speed(0.01).prefix("Step "));
                        }
                        project_storage::SimulationAnalysisKind::Ac => {
                            egui::ComboBox::from_id_salt("ac-kind").selected_text(analysis.ac_kind.clone()).show_ui(ui, |ui| { for kind in ["dec", "oct", "lin"] { ui.selectable_value(&mut analysis.ac_kind, kind.to_owned(), kind); } });
                            ui.add(egui::DragValue::new(&mut analysis.ac_points).range(1..=10000).prefix("Points "));
                            ui.horizontal(|ui| { ui.add(egui::DragValue::new(&mut analysis.ac_start_hz).speed(1.0).prefix("Start Hz ")); ui.add(egui::DragValue::new(&mut analysis.ac_stop_hz).speed(1.0).prefix("Stop Hz ")); });
                            ui.label("Add an AC magnitude to a voltage/current source or supply for non-zero AC excitation.");
                        }
                    }
                    ui.add(egui::DragValue::new(&mut self.config.simulation_timeout_ms).range(1000..=300000).suffix(" ms timeout"));
                    if self.simulation_rx.is_none() {
                        if ui.button("Run operating point").clicked(){self.run_requested=true;}
                    } else if ui.button("Cancel simulation").clicked() {
                        if let Some(cancel) = &self.simulation_cancel_tx { let _ = cancel.send(()); }
                        self.status = "Cancelling isolated simulation worker…".into();
                    }
                    ui.label("Uses external ngspice through the isolated sim-worker. No backend = no results.");
                    if !self.simulation_omissions.is_empty() {
                        ui.colored_label(egui::Color32::YELLOW, format!("{} source item(s) excluded; results are partial", self.simulation_omissions.len()));
                        ui.collapsing("Simulation preflight / omissions", |ui| {
                            for omission in &self.simulation_omissions { ui.label(omission); }
                        });
                    }
                }
            });
        }
        if self.run_requested { self.run_requested=false; self.run_simulation(); }
        self.poll_simulation();
        let query=self.symbol_search.trim().to_lowercase();
        let mut symbol_results=Vec::new();
        if !query.is_empty(){ for (sheet_index,sheet) in self.project.sheets.iter().enumerate(){ for component in &sheet.components{
            let library=component.library_id.as_deref().unwrap_or(""); let haystack=format!("{} {} {} {}",component.reference,component.value,library,sheet.name).to_lowercase();
            if haystack.contains(&query){symbol_results.push((sheet_index,sheet.name.clone(),component.id.clone(),component.reference.clone(),component.value.clone(),library.to_owned(),component.position));}
        }}}
        if self.show_inspector_panel {
            egui::SidePanel::right("inspector").resizable(true).default_width(270.0).show(ctx,|ui|{
                ui.horizontal(|ui|{
                    if ui.selectable_label(!self.show_symbol_search,"Inspector").clicked(){self.show_symbol_search=false;}
                    if ui.selectable_label(self.show_symbol_search,"Symbol search").clicked(){self.show_symbol_search=true;}
                    if ui.small_button("×").clicked(){self.show_inspector_panel=false;}
                }); ui.separator();
                if self.show_symbol_search {
                    ui.label("Search imported source symbols (read-only).");ui.text_edit_singleline(&mut self.symbol_search);
                    for (sheet_index,sheet_name,id,reference,value,library,position) in &symbol_results {
                        if ui.selectable_label(self.selected_component.as_ref()==Some(id),format!("{reference} · {value}\n{sheet_name} · {library}")).clicked(){self.selected_sheet=*sheet_index;self.selected_component=Some(id.clone());self.selected_label=None;self.focus_position=Some(*position);}
                    }
                } else if self.mode==AppMode::Simulation {
                    ui.heading("Simulation properties");
                    if let Some(id)=self.selected_element.clone(){
                        if let Some(index)=self.config.simulation_design.elements.iter().position(|e|e.id==id){
                            let element=&mut self.config.simulation_design.elements[index];
                            ui.label(egui::RichText::new(&element.reference).strong().size(20.0));ui.label(format!("{:?}",element.kind));
                            ui.horizontal(|ui|{ui.label("Reference");ui.text_edit_singleline(&mut element.reference);});
                            ui.label("Terminal A");net_picker(ui,&mut element.node_a,&net_options,format!("element-a-{}",element.id));
                            ui.label("Terminal B");net_picker(ui,&mut element.node_b,&net_options,format!("element-b-{}",element.id));
                            ui.horizontal(|ui|{ui.label("Position");ui.add(egui::DragValue::new(&mut element.position.x).speed(0.1).prefix("X "));ui.add(egui::DragValue::new(&mut element.position.y).speed(0.1).prefix("Y "));});
                            ui.add(egui::DragValue::new(&mut element.rotation_deg).speed(1.0).suffix("°"));
                            if element.kind==SimulationElementKind::Diode {ui.add(egui::DragValue::new(&mut element.diode_is_a).speed(1e-15).prefix("Is A "));ui.add(egui::DragValue::new(&mut element.diode_n).speed(0.01).prefix("N "));ui.add(egui::DragValue::new(&mut element.diode_rs_ohm).speed(0.01).prefix("Rs Ω "));}
                            else {let unit=match element.kind{SimulationElementKind::Resistor=>"Ω",SimulationElementKind::Capacitor=>"F",SimulationElementKind::Inductor=>"H",SimulationElementKind::VoltageSource=>"V",SimulationElementKind::CurrentSource=>"A",SimulationElementKind::Diode=>""};ui.add(egui::DragValue::new(&mut element.value).speed(0.01).prefix(format!("Value {unit} ")));}
                            if matches!(element.kind, SimulationElementKind::VoltageSource | SimulationElementKind::CurrentSource) { optional_limit(ui, "AC magnitude", &mut element.ac_magnitude); }
                            if ui.button("Remove component").clicked(){self.config.simulation_design.elements.remove(index);self.selected_element=None;}
                        }
                    } else if let Some(component) = self.selected().cloned() {
                        ui.label(egui::RichText::new(&component.reference).strong().size(20.0));
                        kv(ui, "Source value", &component.value);
                        kv(ui, "Source ID", &component.id);
                        let override_index = self.config.simulation_component_overrides.iter().position(|entry| entry.component_id == component.id);
                        if let Some(index) = override_index {
                            let mut remove_override = false;
                            {
                                let entry = &mut self.config.simulation_component_overrides[index];
                                ui.checkbox(&mut entry.enabled, "Include source part in simulation");
                                let mut value = entry.value_override.clone().unwrap_or_else(|| component.value.clone());
                                ui.horizontal(|ui| { ui.label("Simulation-only value"); if ui.text_edit_singleline(&mut value).changed() { entry.value_override = Some(value.clone()); } });
                                if ui.small_button("Remove override").clicked() { remove_override = true; }
                            }
                            if remove_override { self.config.simulation_component_overrides.remove(index); }
                        } else if ui.button("＋ Add simulation-only value/include override").clicked() {
                            self.config.simulation_component_overrides.push(project_storage::SimulationComponentOverride { component_id: component.id.clone(), enabled: true, value_override: Some(component.value.clone()) });
                        }
                        let result_ref = safe_result_reference(&component.reference);
                        if let Some(voltage) = self.results.get(&format!("vp_{result_ref}")) { kv(ui, "Simulated terminal V", &format!("{voltage:.6e} V")); }
                        if let Some(current) = self.results.get(&format!("ip_{result_ref}")) { kv(ui, "Simulated current", &format!("{current:.6e} A")); }
                        ui.small("Imported source objects stay read-only; connectivity-derived nodes are used when supported.");
                        let limit_index = self.config.component_limits.iter().position(|limit| limit.component_id == component.id);
                        if let Some(index) = limit_index {
                            let mut remove_limit = false;
                            {
                                let limit = &mut self.config.component_limits[index];
                                ui.collapsing("Post-simulation ratings", |ui| {
                                    optional_limit(ui, "Maximum voltage (V)", &mut limit.max_voltage);
                                    optional_limit(ui, "Maximum current (A)", &mut limit.max_current);
                                    optional_limit(ui, "Maximum power (W)", &mut limit.max_power);
                                    optional_limit(ui, "Reverse voltage (V)", &mut limit.reverse_voltage);
                                    remove_limit = ui.small_button("Remove ratings").clicked();
                                });
                            }
                            if remove_limit { self.config.component_limits.remove(index); }
                        } else if ui.button("＋ Add source rating limits").clicked() {
                            self.config.component_limits.push(project_storage::ComponentLimit { component_id: component.id.clone(), max_voltage: None, max_current: None, max_power: None, reverse_voltage: None });
                        }
                        if component.reference.starts_with('D') || component.reference.starts_with('d') {
                            let mapping_index = self.config.model_mappings.iter().position(|m| m.component_id == component.id);
                            if let Some(index) = mapping_index {
                                let mapping = &mut self.config.model_mappings[index];
                                ui.horizontal(|ui| { ui.label("Diode model"); ui.text_edit_singleline(&mut mapping.model_name); });
                                let mut pin_order = mapping.pin_order.join(",");
                                if ui.text_edit_singleline(&mut pin_order).changed() { mapping.pin_order = pin_order.split(',').map(|pin| pin.trim().to_owned()).filter(|pin| !pin.is_empty()).collect(); }
                                ui.small("Anode/cathode pin numbers, in order (comma separated)");
                                ui.label("Shockley parameters");
                                for (key, default) in [("Is", "1e-14"), ("N", "1"), ("Rs", "0")] {
                                    let value = mapping.parameters.entry(key.into()).or_insert_with(|| default.into());
                                    ui.horizontal(|ui| { ui.label(key); ui.text_edit_singleline(value); });
                                }
                                if mapping.library_path.is_some() { ui.colored_label(egui::Color32::YELLOW, "External model files are recorded but not loaded by this worker."); }
                            } else if ui.button("＋ Configure diode model").clicked() {
                                let mut pin_order: Vec<_> = component.pins.iter().map(|pin| pin.number.clone()).collect();
                                pin_order.sort();
                                self.config.model_mappings.push(project_storage::ModelMapping {
                                    component_id: component.id.clone(), model_name: "DIODE".into(), library_path: None,
                                    pin_order,
                                    parameters: [("Is".into(), "1e-14".into()), ("N".into(), "1".into()), ("Rs".into(), "0".into())].into_iter().collect(),
                                    license_note: None,
                                });
                            }
                        }
                    } else {ui.label("Select a simulation element or imported electrical component in the canvas.");}
                    ui.separator();ui.heading(format!("Results · {:?}", self.config.simulation_analysis.kind));
                    if self.results.is_empty() && self.simulation_samples.is_empty(){ui.label(if self.error.is_some(){"No valid simulation result."}else{"Run the selected ngspice analysis to see measured values."});}
                    egui::ScrollArea::vertical().max_height(130.0).show(ui,|ui|{for (key,value) in &self.results{kv(ui,key,&format!("{value:.6e}"));}});
                    if !self.simulation_samples.is_empty() { draw_sample_plot(ui, &self.simulation_samples, &format!("{:?}", self.config.simulation_analysis.kind)); }
                    if !self.raw_log.is_empty(){ui.collapsing("Raw ngspice log",|ui|{ui.label(&self.raw_log);});}
                    if let Some(error)=&self.error{ui.colored_label(egui::Color32::LIGHT_RED,error);}
                } else {
                    ui.heading("Inspector");
                    if let Some(c)=self.selected(){ui.label(egui::RichText::new(&c.reference).strong().size(20.0));ui.label(&c.value);ui.separator();kv(ui,"Library",c.library_id.as_deref().unwrap_or("Unresolved"));kv(ui,"ID",&c.id);kv(ui,"Position",&format!("{:.3}, {:.3}",c.position.x,c.position.y));kv(ui,"Rotation",&format!("{}°",c.rotation_deg));for(k,v)in &c.properties{kv(ui,k,v);}}else{ui.label("Select a component on the schematic to inspect it.");}
                }
            });
        }
        egui::TopBottomPanel::bottom("status").resizable(true).default_height(if self.show_diagnostics{170.0}else{32.0}).show(ctx,|ui|{
            ui.horizontal(|ui|{ui.label(&self.status);ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{if ui.button(if self.show_diagnostics{"Hide diagnostics"}else{"Show diagnostics"}).clicked(){self.show_diagnostics=!self.show_diagnostics;}});});
            if self.show_diagnostics{ui.separator();ui.horizontal(|ui|{ui.heading("Diagnostics");ui.label(format!("{} finding(s)",self.diagnostics.len()));});egui::ScrollArea::vertical().max_height(115.0).show(ui,|ui|{
                if self.diagnostics.is_empty(){ui.label("No enabled diagnostics found. This is not a claim that the circuit is correct.");}
                for d in &self.diagnostics{let icon=match d.severity{diagnostics::Severity::Error=>"⛔",diagnostics::Severity::Warning=>"⚠",diagnostics::Severity::Info=>"ℹ"};ui.horizontal(|ui|{ui.label(icon);ui.label(egui::RichText::new(&d.title).strong());ui.label(&d.description);});}
            });}
        });
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx,|ui|{
            if let Some(error)=&self.error{ui.colored_label(egui::Color32::LIGHT_RED,error);}
            let rect=ui.available_rect_before_wrap();let response=ui.allocate_rect(rect,egui::Sense::click_and_drag());
            if let Some(sheet)=self.active_sheet().cloned(){
                if let Some(position)=self.focus_position.take(){let screen=schematic_renderer::screen_position(rect,&sheet,self.zoom,self.pan,position);self.pan+=rect.center()-screen;}
                schematic_renderer::draw(ui.painter(),rect,&sheet,self.zoom,self.pan);
                if let Some(label)=sheet.labels.iter().find(|label|self.selected_label.as_deref()==Some(label.id.as_str())){let position=schematic_renderer::screen_position(rect,&sheet,self.zoom,self.pan,label.position);ui.painter().circle_stroke(position,8.0,egui::Stroke::new(1.5_f32,egui::Color32::from_rgb(255,196,102)));}
                if let Some(component)=sheet.components.iter().find(|c|self.selected_component.as_deref()==Some(c.id.as_str())){let bounds=schematic_renderer::component_screen_bounds(rect,&sheet,component,self.zoom,self.pan);ui.painter().rect_stroke(bounds.expand(4.0),2.0,egui::Stroke::new(1.5_f32,egui::Color32::from_rgb(255,196,102)),egui::StrokeKind::Inside);}
                if self.mode==AppMode::Simulation {self.draw_simulation_overlay(ui,rect,&sheet);}
                if response.dragged(){self.pan+=response.drag_delta();}
                if response.hovered(){let scroll=ui.input(|i|i.raw_scroll_delta.y);if scroll!=0.0{self.zoom=(self.zoom*(1.0+scroll*0.001)).clamp(0.4,40.0);}if response.clicked(){if let Some(pos)=response.interact_pointer_pos(){if self.mode==AppMode::Simulation {self.selected_element=hit_sim_element(&self.config.simulation_design.elements,pos,rect,&sheet,self.zoom,self.pan);}if let Some(label_id)=hit_label(&sheet,pos,rect,self.zoom,self.pan){self.selected_label=Some(label_id);self.selected_component=None;}else{self.selected_label=None;self.selected_component=hit_component(&sheet,pos,rect,self.zoom,self.pan);}}}}
                response.context_menu(|ui|{if let Some(pos)=ui.ctx().pointer_latest_pos(){if let Some(label_id)=hit_label(&sheet,pos,rect,self.zoom,self.pan){self.selected_label=Some(label_id);self.selected_component=None;}}let target=sheet.labels.iter().find(|l|self.selected_label.as_deref()==Some(l.id.as_str())).map(|l|(l.id.clone(),l.name.clone()));if let Some((id,name))=target{let bookmarked=self.config.label_bookmarks.iter().any(|b|b.sheet_id==sheet.id&&b.label_id==id);if ui.button(if bookmarked{"Remove bookmark"}else{"Bookmark label"}).clicked(){self.toggle_label_bookmark(&sheet.id,&id,&name);}}else{ui.label("Select a label, then right-click to bookmark it.");}});
                ui.painter().text(rect.right_bottom()-egui::vec2(12.0,12.0),egui::Align2::RIGHT_BOTTOM,format!("Zoom {:.0}% · drag to pan · wheel to zoom",self.zoom/3.0*100.0),egui::FontId::proportional(11.0),egui::Color32::GRAY);
            } else {ui.centered_and_justified(|ui|{ui.label("Open or drop a KiCad schematic or Altium ASCII schematic here.");});}
        });
        if self.config != config_before {
            if self.simulation_rx.is_some() { self.cancel_current_simulation(); }
            self.results.clear(); self.simulation_samples.clear(); self.raw_log.clear();
            self.diagnostics.retain(|diagnostic| diagnostic.category != diagnostics::Category::PostSimulation);
            if self.status == status_before { self.status = "Simulation/project settings changed; run again to refresh results. Use Save settings to persist changes.".into(); }
        }
        ctx.request_repaint_after(Duration::from_millis(40));
    }
}
impl CircuitApp {
    fn draw_simulation_overlay(&self, ui:&egui::Ui, rect:egui::Rect, sheet:&Sheet) {
        let painter=ui.painter();
        for wire in &self.config.simulation_design.wires {
            let a=simulation_screen_position(rect,sheet,self.zoom,self.pan,wire.start);
            let b=simulation_screen_position(rect,sheet,self.zoom,self.pan,wire.end);
            painter.line_segment([a,b],egui::Stroke::new(2.2_f32,egui::Color32::from_rgb(70,205,200)));
            painter.text(egui::pos2((a.x+b.x)*0.5,(a.y+b.y)*0.5),egui::Align2::CENTER_CENTER,format!("{}—{}",wire.node_a,wire.node_b),egui::FontId::proportional(10.0),egui::Color32::LIGHT_BLUE);
        }
        for component in &sheet.components {
            let reference = safe_result_reference(&component.reference);
            let voltage = self.results.get(&format!("vp_{reference}")).or_else(|| self.simulation_samples.last().and_then(|sample| sample.series.get(&format!("vp_{reference}"))));
            let current = self.results.get(&format!("ip_{reference}")).or_else(|| self.simulation_samples.last().and_then(|sample| sample.series.get(&format!("ip_{reference}"))));
            if voltage.is_some() || current.is_some() {
                let pos = schematic_renderer::screen_position(rect, sheet, self.zoom, self.pan, component.position) + egui::vec2(0.0, 27.0);
                let text = format!("{}{}", voltage.map(|v| format!("{v:.3} V")).unwrap_or_default(), current.map(|i| format!("  {i:.3} A")).unwrap_or_default());
                painter.rect_filled(egui::Rect::from_center_size(pos, egui::vec2(108.0, 20.0)), 3.0, egui::Color32::from_black_alpha(220));
                painter.text(pos, egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(10.0), egui::Color32::LIGHT_GREEN);
            }
        }
        for element in &self.config.simulation_design.elements {
            let pos=simulation_screen_position(rect,sheet,self.zoom,self.pan,element.position);
            let color=if self.selected_element.as_deref()==Some(element.id.as_str()){egui::Color32::YELLOW}else{egui::Color32::from_rgb(80,170,255)};
            let size=egui::vec2(76.0,42.0);
            painter.rect_filled(egui::Rect::from_center_size(pos,size),4.0,egui::Color32::from_black_alpha(225));
            painter.rect_stroke(egui::Rect::from_center_size(pos,size),4.0,egui::Stroke::new(2.0_f32,color),egui::StrokeKind::Inside);
            painter.text(pos-egui::vec2(0.0,7.0),egui::Align2::CENTER_CENTER,format!("{} · {}",element.reference,match element.kind{SimulationElementKind::Resistor=>"R",SimulationElementKind::Capacitor=>"C",SimulationElementKind::Inductor=>"L",SimulationElementKind::Diode=>"D",SimulationElementKind::VoltageSource=>"V",SimulationElementKind::CurrentSource=>"I"}),egui::FontId::proportional(12.0),color);
            let value=if element.kind==SimulationElementKind::Diode{format!("{}→{}",element.node_a,element.node_b)}else{format!("{} · {}",engineering(element.value),element.node_a)};
            painter.text(pos+egui::vec2(0.0,9.0),egui::Align2::CENTER_CENTER,value,egui::FontId::proportional(10.0),egui::Color32::WHITE);
            let reference=safe_result_reference(&element.reference);
            let voltage=self.results.get(&format!("vp_{reference}")).or_else(||self.simulation_samples.last().and_then(|sample|sample.series.get(&format!("vp_{reference}"))));
            let current=self.results.get(&format!("ip_{reference}")).or_else(||self.simulation_samples.last().and_then(|sample|sample.series.get(&format!("ip_{reference}"))));
            if voltage.is_some()||current.is_some(){
                let result=format!("{}{}",voltage.map(|value|format!("{value:.2}V")).unwrap_or_default(),current.map(|value|format!("  {value:.2}A")).unwrap_or_default());
                painter.text(pos+egui::vec2(0.0,30.0),egui::Align2::CENTER_CENTER,result,egui::FontId::proportional(9.0),egui::Color32::LIGHT_GREEN);
            }
        }
    }
}
fn sim_worker_path() -> PathBuf {
    let executable = if cfg!(windows) { "sim-worker.exe" } else { "sim-worker" };
    if let Some(sibling) = std::env::current_exe().ok().and_then(|path| path.parent().map(|p| p.join(executable))) {
        if sibling.is_file() { return sibling; }
    }
    PathBuf::from(executable)
}
fn draw_sample_plot(ui:&mut egui::Ui,samples:&[simulation_protocol::SimulationSample],analysis:&str) {
    let size=egui::vec2(ui.available_width().max(120.0),190.0);
    let (rect,_)=ui.allocate_exact_size(size,egui::Sense::hover());
    let painter=ui.painter_at(rect);
    painter.rect_filled(rect,3.0,egui::Color32::from_rgb(22,27,35));
    let plot=rect.shrink2(egui::vec2(34.0,26.0));
    painter.line_segment([plot.left_bottom(),plot.left_top()],egui::Stroke::new(1.0_f32,egui::Color32::GRAY));
    painter.line_segment([plot.left_bottom(),plot.right_bottom()],egui::Stroke::new(1.0_f32,egui::Color32::GRAY));
    painter.text(rect.left_top()+egui::vec2(6.0,5.0),egui::Align2::LEFT_TOP,format!("{analysis} · each trace normalized"),egui::FontId::proportional(10.0),egui::Color32::LIGHT_GRAY);
    let Some(first)=samples.first() else{return};
    let Some(last)=samples.last() else{return};
    let x_min=first.x;let mut x_max=last.x;if (x_max-x_min).abs()<f64::EPSILON{x_max=x_min+1.0;}
    let names:Vec<_>=first.series.keys().cloned().collect();
    let palette=[egui::Color32::LIGHT_BLUE,egui::Color32::LIGHT_GREEN,egui::Color32::LIGHT_RED,egui::Color32::YELLOW,egui::Color32::from_rgb(214,145,255),egui::Color32::from_rgb(255,170,95)];
    for (index,name) in names.iter().enumerate(){
        let values:Vec<_>=samples.iter().filter_map(|sample|sample.series.get(name).map(|value|(sample.x,*value))).collect();
        if values.len()<2{continue;}
        let mut y_min=values.iter().map(|(_,v)|*v).fold(f64::INFINITY,f64::min);
        let mut y_max=values.iter().map(|(_,v)|*v).fold(f64::NEG_INFINITY,f64::max);
        if (y_max-y_min).abs()<f64::EPSILON{y_min-=0.5;y_max+=0.5;}
        let point=|x:f64,y:f64|egui::pos2(plot.left()+((x-x_min)/(x_max-x_min))as f32*plot.width(),plot.bottom()-((y-y_min)/(y_max-y_min))as f32*plot.height());
        for pair in values.windows(2){painter.line_segment([point(pair[0].0,pair[0].1),point(pair[1].0,pair[1].1)],egui::Stroke::new(1.4_f32,palette[index%palette.len()]));}
        painter.text(rect.left_top()+egui::vec2(7.0+((index%3)as f32)*110.0,18.0+((index/3)as f32)*11.0),egui::Align2::LEFT_TOP,name,egui::FontId::proportional(9.0),palette[index%palette.len()]);
    }
    painter.text(plot.left_bottom()+egui::vec2(0.0,4.0),egui::Align2::LEFT_TOP,format!("{x_min:.3e}"),egui::FontId::proportional(8.0),egui::Color32::GRAY);
    painter.text(plot.right_bottom()+egui::vec2(0.0,4.0),egui::Align2::RIGHT_TOP,format!("{x_max:.3e}"),egui::FontId::proportional(8.0),egui::Color32::GRAY);
}
fn safe_result_reference(reference:&str)->String {
    reference.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$').collect::<String>().to_ascii_lowercase()
}
fn simulation_screen_position(rect:egui::Rect,sheet:&Sheet,zoom:f32,pan:egui::Vec2,point:Point)->egui::Pos2{
    schematic_renderer::screen_position(rect,sheet,zoom,pan,point)
}
fn hit_sim_element(elements:&[SimulationElement],pos:egui::Pos2,rect:egui::Rect,sheet:&Sheet,zoom:f32,pan:egui::Vec2)->Option<String>{elements.iter().find_map(|e|{let p=simulation_screen_position(rect,sheet,zoom,pan,e.position);(egui::Rect::from_center_size(p,egui::vec2(82.0,48.0)).contains(pos)).then(||e.id.clone())})}
fn engineering(value:f64)->String{if value==0.0{return "0".into()}let exponent=(value.abs().log10()/3.0).floor()as i32*3;let scaled=value/10f64.powi(exponent);let suffix=match exponent{-12=>"p",-9=>"n",-6=>"µ",-3=>"m",0=>"",3=>"k",6=>"M",9=>"G",_=>"e"};if suffix=="e"{format!("{value:.3e}")}else{format!("{scaled:.3}{suffix}")}}
fn net_picker(ui:&mut egui::Ui, selected:&mut String, options:&[(String,String)], id:impl std::hash::Hash) {
    let title = options.iter().find(|(net,_)| net == selected).map(|(_,label)| label.clone()).unwrap_or_else(|| format!("Custom · {}", selected));
    egui::ComboBox::from_id_salt(id).selected_text(title).show_ui(ui, |ui| {
        ui.selectable_value(selected, "0".to_owned(), "0 · ground");
        for (net,label) in options { ui.selectable_value(selected, net.clone(), label); }
    });
    ui.text_edit_singleline(selected);
}
fn optional_limit(ui:&mut egui::Ui,label:&str,value:&mut Option<f64>) {
    let mut enabled=value.is_some();
    if ui.checkbox(&mut enabled,label).changed(){*value=enabled.then_some(1.0);}
    if let Some(number)=value { ui.add(egui::DragValue::new(number).speed(0.1)); }
}
fn kv(ui:&mut egui::Ui,k:&str,v:&str){ui.horizontal(|ui|{ui.label(egui::RichText::new(k).weak());ui.label(v);});}
fn hit_component(sheet:&Sheet,pos:egui::Pos2,rect:egui::Rect,zoom:f32,pan:egui::Vec2)->Option<String>{sheet.components.iter().find_map(|c|schematic_renderer::component_hit_test(rect,sheet,c,zoom,pan,pos).then(||c.id.clone()))}
fn hit_label(sheet:&Sheet,pos:egui::Pos2,rect:egui::Rect,zoom:f32,pan:egui::Vec2)->Option<String>{let scale=zoom.clamp(0.4,40.0);sheet.labels.iter().find_map(|label|{let anchor=schematic_renderer::screen_position(rect,sheet,zoom,pan,label.position);let shaped=label.shape.is_some()&&matches!(&label.kind,&LabelKind::Global|&LabelKind::Hierarchical);let angle=if shaped{-(label.rotation_deg as f32).to_radians()}else{0.0};let direction=egui::Vec2::new(angle.cos(),angle.sin());let normal=egui::Vec2::new(-direction.y,direction.x);let relative=pos-anchor;let along=relative.dot(direction);let across=relative.dot(normal).abs();let font_size=1.27*scale;let length=label.name.chars().count()as f32*font_size*0.65+(3.0*scale).max(7.0);let half_width=(font_size*1.5+scale).max(7.0);(along>=-(2.0*scale).max(7.0)&&along<=length&&across<=half_width).then(||label.id.clone())})}
fn main()->eframe::Result<()>{let options=eframe::NativeOptions{viewport:egui::ViewportBuilder::default().with_title("Circuit Visualizer").with_inner_size([1360.0,850.0]).with_min_inner_size([900.0,600.0]),..Default::default()};eframe::run_native("Circuit Visualizer",options,Box::new(|_cc|Ok(Box::new(CircuitApp::default()))))}
