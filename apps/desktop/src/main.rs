use eframe::egui;
use schematic_model::{
    Component, LabelKind, Point, Project, Sheet, SimulationElement, SimulationElementKind,
    SimulationWire,
};
use spice_netlist::{generate_simulation, SpiceSupply};
use std::{
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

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
    raw_log: String,
    simulation_rx: Option<std::sync::mpsc::Receiver<Result<simulation_protocol::WorkerResponse, String>>>,
}
impl Default for CircuitApp {
    fn default() -> Self {
        Self {
            project: Project::empty("Untitled project"),
            selected_sheet: 0,
            selected_component: None,
            selected_label: None,
            selected_element: None,
            zoom: 3.0,
            pan: egui::Vec2::ZERO,
            source: None,
            config: Default::default(),
            diagnostics: vec![],
            status: "Open a KiCad .kicad_sch or Altium .SchDoc file to begin.".into(),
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
            raw_log: String::new(),
            simulation_rx: None,
        }
    }
}
impl CircuitApp {
    fn open(&mut self, path: PathBuf) {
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
        if let Some(path) = &self.source {
            let dest = project_storage::sidecar_path(path);
            match project_storage::save(&dest, &self.config) {
                Ok(()) => { self.status = format!("Settings saved to {}", dest.display()); self.error = None; }
                Err(e) => self.error = Some(e.to_string()),
            }
        } else { self.status = "Open a schematic before saving project settings.".into(); }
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
        if let Some(path) = rfd::FileDialog::new().add_filter("Schematics", &["kicad_sch", "SchDoc"]).add_filter("All files", &["*"]).pick_file() { self.open(path) }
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
        while self.config.simulation_design.elements.iter().any(|e| e.reference.eq_ignore_ascii_case(&format!("{prefix}{reference_suffix}"))) { reference_suffix += 1; }
        self.config.simulation_design.elements.push(SimulationElement {
            id: id.clone(), reference: format!("{prefix}{reference_suffix}"), kind, value,
            node_a: "n1".into(), node_b: "0".into(), position: Point::new(x, y), rotation_deg: 0.0,
            diode_is_a: 1e-14, diode_n: 1.0, diode_rs_ohm: 0.0,
        });
        self.selected_element = Some(id);
        self.results.clear();
    }
    fn run_simulation(&mut self) {
        if self.config.supplies.iter().any(|s| s.enabled && (s.startup_delay_s != 0.0 || s.ramp_s != 0.0)) {
            self.error = Some("This operating-point workflow does not yet model supply startup delay or ramp. Set both to zero or use a future transient-analysis milestone.".into());
            self.results.clear();
            return;
        }
        let supplies: Vec<_> = self.config.supplies.iter().filter(|s| s.enabled).map(|s| SpiceSupply {
            id: s.id.clone(), positive_node: s.positive_net.clone(), negative_node: s.negative_net.clone(),
            voltage: if s.polarity_reversed { -s.voltage } else { s.voltage },
            output_resistance_ohm: s.output_resistance, current_limit_a: s.current_limit,
        }).collect();
        let netlist = match generate_simulation(&self.config.simulation_design, &supplies) {
            Ok(deck) => deck,
            Err(error) => { self.error = Some(error.to_string()); return; }
        };
        let timeout_ms = self.config.simulation_timeout_ms;
        let worker = sim_worker_path();
        let (tx, rx) = std::sync::mpsc::channel();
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
        self.results.clear();
        self.raw_log.clear();
        self.error = None;
        self.status = "Operating-point simulation is running in the isolated worker…".into();
    }
    fn poll_simulation(&mut self) {
        let Some(receiver) = self.simulation_rx.as_ref() else { return; };
        let outcome = receiver.try_recv();
        match outcome {
            Ok(Ok(simulation_protocol::WorkerResponse::Completed { raw_log, measurements, .. })) => {
                self.results = measurements;
                self.raw_log = raw_log;
                self.error = None;
                self.status = format!("Operating point complete: {} measured values. Results from ngspice.", self.results.len());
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
    }
}
impl eframe::App for CircuitApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()));
        if let Some(p) = dropped { self.open(p); }
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Circuit Visualizer");
                ui.separator();
                if ui.button("Open schematic…").clicked() { self.open_dialog(); }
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
                        self.config.simulation_design.wires.push(SimulationWire { id:format!("sim-wire-{index}"), node_a:"n1".into(), node_b:"n2".into(), start:Point::new(0.5,index as f64*0.6), end:Point::new(2.5,index as f64*0.6), resistance_ohm:0.0 });
                    }
                    let mut remove = None;
                    for (index, wire) in self.config.simulation_design.wires.iter_mut().enumerate() {
                        ui.collapsing(format!("Wire {}",index+1), |ui| {
                            ui.horizontal(|ui| { ui.label("A"); ui.text_edit_singleline(&mut wire.node_a); ui.label("B"); ui.text_edit_singleline(&mut wire.node_b); });
                            ui.add(egui::DragValue::new(&mut wire.resistance_ohm).speed(0.01).prefix("Ω "));
                            if ui.small_button("Remove wire").clicked() { remove=Some(index); }
                        });
                    }
                    if let Some(index)=remove { self.config.simulation_design.wires.remove(index); }
                    ui.separator(); ui.heading("Virtual supplies");
                    if ui.button("＋ Add supply").clicked() { self.config.supplies.push(project_storage::VirtualSupply { id:format!("supply-{}",self.config.supplies.len()+1), positive_net:"n1".into(), negative_net:"0".into(), voltage:5.0, current_limit:None, output_resistance:0.0, enabled:true, polarity_reversed:false, startup_delay_s:0.0, ramp_s:0.0 }); }
                    let mut remove_supply=None;
                    for (i,supply) in self.config.supplies.iter_mut().enumerate() { ui.collapsing(format!("{} · {} V",supply.id,supply.voltage),|ui|{
                        ui.checkbox(&mut supply.enabled,"Enabled"); ui.horizontal(|ui|{ui.label("+ node");ui.text_edit_singleline(&mut supply.positive_net);}); ui.horizontal(|ui|{ui.label("− node");ui.text_edit_singleline(&mut supply.negative_net);});
                        ui.add(egui::DragValue::new(&mut supply.voltage).speed(0.1).prefix("V ")); ui.add(egui::DragValue::new(&mut supply.output_resistance).speed(0.01).prefix("Ω "));
                        ui.label("Current limit is configured in the sidecar but not yet modeled by this backend."); if ui.small_button("Remove").clicked(){remove_supply=Some(i);}
                    }); }
                    if let Some(i)=remove_supply {self.config.supplies.remove(i);}
                    ui.separator(); ui.heading("Analysis"); ui.label("DC operating point only");
                    ui.add(egui::DragValue::new(&mut self.config.simulation_timeout_ms).range(1000..=300000).suffix(" ms timeout"));
                    if ui.add_enabled(self.simulation_rx.is_none(),egui::Button::new("Run operating point")).clicked(){self.run_requested=true;}
                    ui.label("Uses external ngspice through the isolated sim-worker. No backend = no results.");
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
                            ui.horizontal(|ui|{ui.label("Node A");ui.text_edit_singleline(&mut element.node_a);});ui.horizontal(|ui|{ui.label("Node B");ui.text_edit_singleline(&mut element.node_b);});
                            if element.kind==SimulationElementKind::Diode {ui.add(egui::DragValue::new(&mut element.diode_is_a).speed(1e-15).prefix("Is A "));ui.add(egui::DragValue::new(&mut element.diode_n).speed(0.01).prefix("N "));ui.add(egui::DragValue::new(&mut element.diode_rs_ohm).speed(0.01).prefix("Rs Ω "));}
                            else {let unit=match element.kind{SimulationElementKind::Resistor=>"Ω",SimulationElementKind::Capacitor=>"F",SimulationElementKind::Inductor=>"H",SimulationElementKind::VoltageSource=>"V",SimulationElementKind::CurrentSource=>"A",SimulationElementKind::Diode=>""};ui.add(egui::DragValue::new(&mut element.value).speed(0.01).prefix(format!("Value {unit} ")));}
                            if ui.button("Remove component").clicked(){self.config.simulation_design.elements.remove(index);self.selected_element=None;}
                        }
                    } else {ui.label("Select a simulation element in the canvas.");}
                    ui.separator();ui.heading("Results (ngspice operating point)");
                    if self.results.is_empty(){ui.label(if self.error.is_some(){"No valid simulation result."}else{"Run an operating point to see measured values."});}
                    egui::ScrollArea::vertical().show(ui,|ui|{for (key,value) in &self.results{kv(ui,key,&format!("{value:.6e}"));}});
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
                if let Some(label)=sheet.labels.iter().find(|label|self.selected_label.as_deref()==Some(label.id.as_str())){let position=schematic_renderer::screen_position(rect,&sheet,self.zoom,self.pan,label.position);ui.painter().circle_stroke(position,8.0,egui::Stroke::new(1.5,egui::Color32::from_rgb(255,196,102)));}
                if let Some(component)=sheet.components.iter().find(|c|self.selected_component.as_deref()==Some(c.id.as_str())){let bounds=schematic_renderer::component_screen_bounds(rect,&sheet,component,self.zoom,self.pan);ui.painter().rect_stroke(bounds.expand(4.0),2.0,egui::Stroke::new(1.5,egui::Color32::from_rgb(255,196,102)),egui::StrokeKind::Inside);}
                if self.mode==AppMode::Simulation {self.draw_simulation_overlay(ui,rect,&sheet);}
                if response.dragged(){self.pan+=response.drag_delta();}
                if response.hovered(){let scroll=ui.input(|i|i.raw_scroll_delta.y);if scroll!=0.0{self.zoom=(self.zoom*(1.0+scroll*0.001)).clamp(0.4,40.0);}if response.clicked(){if let Some(pos)=response.interact_pointer_pos(){if self.mode==AppMode::Simulation {self.selected_element=hit_sim_element(&self.config.simulation_design.elements,pos,rect,&sheet,self.zoom,self.pan);}if let Some(label_id)=hit_label(&sheet,pos,rect,self.zoom,self.pan){self.selected_label=Some(label_id);self.selected_component=None;}else{self.selected_label=None;self.selected_component=hit_component(&sheet,pos,rect,self.zoom,self.pan);}}}}
                response.context_menu(|ui|{if let Some(pos)=ui.ctx().pointer_latest_pos(){if let Some(label_id)=hit_label(&sheet,pos,rect,self.zoom,self.pan){self.selected_label=Some(label_id);self.selected_component=None;}}let target=sheet.labels.iter().find(|l|self.selected_label.as_deref()==Some(l.id.as_str())).map(|l|(l.id.clone(),l.name.clone()));if let Some((id,name))=target{let bookmarked=self.config.label_bookmarks.iter().any(|b|b.sheet_id==sheet.id&&b.label_id==id);if ui.button(if bookmarked{"Remove bookmark"}else{"Bookmark label"}).clicked(){self.toggle_label_bookmark(&sheet.id,&id,&name);}}else{ui.label("Select a label, then right-click to bookmark it.");}});
                ui.painter().text(rect.right_bottom()-egui::vec2(12.0,12.0),egui::Align2::RIGHT_BOTTOM,format!("Zoom {:.0}% · drag to pan · wheel to zoom",self.zoom/3.0*100.0),egui::FontId::proportional(11.0),egui::Color32::GRAY);
            } else {ui.centered_and_justified(|ui|{ui.label("Open or drop a KiCad schematic or Altium ASCII schematic here.");});}
        });
        ctx.request_repaint_after(Duration::from_millis(40));
    }
}
impl CircuitApp {
    fn draw_simulation_overlay(&self, ui:&egui::Ui, rect:egui::Rect, sheet:&Sheet) {
        let painter=ui.painter();
        for wire in &self.config.simulation_design.wires {
            let a=simulation_screen_position(rect,sheet,self.zoom,self.pan,wire.start);
            let b=simulation_screen_position(rect,sheet,self.zoom,self.pan,wire.end);
            painter.line_segment([a,b],egui::Stroke::new(2.2,egui::Color32::from_rgb(70,205,200)));
            painter.text((a+b)*0.5,egui::Align2::CENTER_CENTER,format!("{}—{}",wire.node_a,wire.node_b),egui::FontId::proportional(10.0),egui::Color32::LIGHT_BLUE);
        }
        for element in &self.config.simulation_design.elements {
            let pos=simulation_screen_position(rect,sheet,self.zoom,self.pan,element.position);
            let color=if self.selected_element.as_deref()==Some(element.id.as_str()){egui::Color32::YELLOW}else{egui::Color32::from_rgb(80,170,255)};
            let size=egui::vec2(76.0,42.0);
            painter.rect_filled(egui::Rect::from_center_size(pos,size),4.0,egui::Color32::from_black_alpha(225));
            painter.rect_stroke(egui::Rect::from_center_size(pos,size),4.0,egui::Stroke::new(2.0,color),egui::StrokeKind::Inside);
            painter.text(pos-egui::vec2(0.0,7.0),egui::Align2::CENTER_CENTER,format!("{} · {}",element.reference,match element.kind{SimulationElementKind::Resistor=>"R",SimulationElementKind::Capacitor=>"C",SimulationElementKind::Inductor=>"L",SimulationElementKind::Diode=>"D",SimulationElementKind::VoltageSource=>"V",SimulationElementKind::CurrentSource=>"I"}),egui::FontId::proportional(12.0),color);
            let value=if element.kind==SimulationElementKind::Diode{format!("{}→{}",element.node_a,element.node_b)}else{format!("{} · {}",engineering(element.value),element.node_a)};
            painter.text(pos+egui::vec2(0.0,9.0),egui::Align2::CENTER_CENTER,value,egui::FontId::proportional(10.0),egui::Color32::WHITE);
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
fn simulation_screen_position(rect:egui::Rect,sheet:&Sheet,zoom:f32,pan:egui::Vec2,point:Point)->egui::Pos2{
    schematic_renderer::screen_position(rect,sheet,zoom,pan,point)
}
fn hit_sim_element(elements:&[SimulationElement],pos:egui::Pos2,rect:egui::Rect,sheet:&Sheet,zoom:f32,pan:egui::Vec2)->Option<String>{elements.iter().find_map(|e|{let p=simulation_screen_position(rect,sheet,zoom,pan,e.position);(egui::Rect::from_center_size(p,egui::vec2(82.0,48.0)).contains(pos)).then(||e.id.clone())})}
fn engineering(value:f64)->String{if value==0.0{return "0".into()}let exponent=(value.abs().log10()/3.0).floor()as i32*3;let scaled=value/10f64.powi(exponent);let suffix=match exponent{-12=>"p",-9=>"n",-6=>"µ",-3=>"m",0=>"",3=>"k",6=>"M",9=>"G",_=>"e"};if suffix=="e"{format!("{value:.3e}")}else{format!("{scaled:.3}{suffix}")}}
fn kv(ui:&mut egui::Ui,k:&str,v:&str){ui.horizontal(|ui|{ui.label(egui::RichText::new(k).weak());ui.label(v);});}
fn hit_component(sheet:&Sheet,pos:egui::Pos2,rect:egui::Rect,zoom:f32,pan:egui::Vec2)->Option<String>{sheet.components.iter().find_map(|c|schematic_renderer::component_hit_test(rect,sheet,c,zoom,pan,pos).then(||c.id.clone()))}
fn hit_label(sheet:&Sheet,pos:egui::Pos2,rect:egui::Rect,zoom:f32,pan:egui::Vec2)->Option<String>{let scale=zoom.clamp(0.4,40.0);sheet.labels.iter().find_map(|label|{let anchor=schematic_renderer::screen_position(rect,sheet,zoom,pan,label.position);let shaped=label.shape.is_some()&&matches!(&label.kind,&LabelKind::Global|&LabelKind::Hierarchical);let angle=if shaped{-(label.rotation_deg as f32).to_radians()}else{0.0};let direction=egui::Vec2::new(angle.cos(),angle.sin());let normal=egui::Vec2::new(-direction.y,direction.x);let relative=pos-anchor;let along=relative.dot(direction);let across=relative.dot(normal).abs();let font_size=1.27*scale;let length=label.name.chars().count()as f32*font_size*0.65+(3.0*scale).max(7.0);let half_width=(font_size*1.5+scale).max(7.0);(along>=-(2.0*scale).max(7.0)&&along<=length&&across<=half_width).then(||label.id.clone())})}
fn main()->eframe::Result<()>{let options=eframe::NativeOptions{viewport:egui::ViewportBuilder::default().with_title("Circuit Visualizer").with_inner_size([1360.0,850.0]).with_min_inner_size([900.0,600.0]),..Default::default()};eframe::run_native("Circuit Visualizer",options,Box::new(|_cc|Ok(Box::new(CircuitApp::default()))))}
