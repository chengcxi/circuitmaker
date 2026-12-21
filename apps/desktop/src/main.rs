use eframe::egui;
use schematic_model::{Component, LabelKind, Point, Project, Sheet};
use std::{path::PathBuf, time::Duration};

struct CircuitApp {
    project: Project,
    selected_sheet: usize,
    selected_component: Option<String>,
    selected_label: Option<String>,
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
}
impl Default for CircuitApp {
    fn default() -> Self {
        Self {
            project: Project::empty("Untitled project"),
            selected_sheet: 0,
            selected_component: None,
            selected_label: None,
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
                self.focus_position = None;
                self.pan = egui::Vec2::ZERO;
                self.error = None;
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
                    "Imported {} sheet(s), {} component(s), {} wire(s), {} bus segment(s).",
                    self.project.sheets.len(),
                    self.project
                        .sheets
                        .iter()
                        .map(|s| s.components.len())
                        .sum::<usize>(),
                    self.project
                        .sheets
                        .iter()
                        .map(|s| s.wires.len())
                        .sum::<usize>(),
                    self.project
                        .sheets
                        .iter()
                        .map(|s| s.buses.len())
                        .sum::<usize>()
                );
            }
            Err(e) => {
                self.error = Some(e);
            }
        }
    }
    fn active_sheet(&self) -> Option<&Sheet> {
        self.project.sheets.get(self.selected_sheet)
    }
    fn save_config(&mut self) {
        if let Some(path) = &self.source {
            let dest = project_storage::sidecar_path(path);
            match project_storage::save(&dest, &self.config) {
                Ok(()) => {
                    self.status = format!("Settings saved to {}", dest.display());
                    self.error = None;
                }
                Err(e) => {
                    self.error = Some(e.to_string());
                }
            }
        } else {
            self.status = "Open a schematic before saving project settings.".into();
        }
    }
    fn selected(&self) -> Option<&Component> {
        let id = self.selected_component.as_ref()?;
        self.active_sheet()?.components.iter().find(|c| &c.id == id)
    }
    fn toggle_label_bookmark(&mut self, sheet_id: &str, label_id: &str, name: &str) {
        let existing = self
            .config
            .label_bookmarks
            .iter()
            .any(|bookmark| bookmark.sheet_id == sheet_id && bookmark.label_id == label_id);
        if existing {
            self.config
                .label_bookmarks
                .retain(|bookmark| bookmark.sheet_id != sheet_id || bookmark.label_id != label_id);
        } else {
            self.config
                .label_bookmarks
                .push(project_storage::LabelBookmark {
                    sheet_id: sheet_id.to_owned(),
                    label_id: label_id.to_owned(),
                    name: name.to_owned(),
                });
        }
        self.save_config();
    }
    fn open_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Schematics", &["kicad_sch", "SchDoc"])
            .add_filter("All files", &["*"])
            .pick_file()
        {
            self.open(path)
        }
    }
}
impl eframe::App for CircuitApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()));
        if let Some(p) = dropped {
            self.open(p);
        }
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Circuit Visualizer");
                ui.separator();
                if ui.button("Open schematic…").clicked() {
                    self.open_dialog();
                }
                if ui.button("Save settings").clicked() {
                    self.save_config();
                }
                ui.separator();
                if ui
                    .selectable_label(self.show_project_panel, "Project panel")
                    .clicked()
                {
                    self.show_project_panel = !self.show_project_panel;
                }
                if ui
                    .selectable_label(self.show_inspector_panel, "Inspector panel")
                    .clicked()
                {
                    self.show_inspector_panel = !self.show_inspector_panel;
                }
                ui.separator();
                ui.label(if self.project.sheets.is_empty() {
                    "No schematic loaded"
                } else {
                    "Read-only view"
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label("Simulation backend: not bundled in this build");
                });
            });
        });
        let label_bookmarks: Vec<(usize, String, String, String, Point)> = self
            .config
            .label_bookmarks
            .iter()
            .filter_map(|bookmark| {
                self.project
                    .sheets
                    .iter()
                    .enumerate()
                    .find_map(|(sheet_index, sheet)| {
                        if sheet.id != bookmark.sheet_id {
                            return None;
                        }
                        sheet
                            .labels
                            .iter()
                            .find(|label| label.id == bookmark.label_id)
                            .map(|label| {
                                (
                                    sheet_index,
                                    sheet.name.clone(),
                                    label.id.clone(),
                                    label.name.clone(),
                                    label.position,
                                )
                            })
                    })
            })
            .collect();
        if self.show_project_panel {
            egui::SidePanel::left("project_tree")
                .resizable(true)
                .default_width(190.0)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.heading("Project");
                        if ui
                            .small_button("×")
                            .on_hover_text("Hide project panel")
                            .clicked()
                        {
                            self.show_project_panel = false;
                        }
                    });
                    ui.label(&self.project.name);
                    ui.separator();
                    ui.label("Sheets");
                    for (i, s) in self.project.sheets.iter().enumerate() {
                        if ui
                            .selectable_label(i == self.selected_sheet, &s.name)
                            .clicked()
                        {
                            self.selected_sheet = i;
                            self.selected_component = None;
                            self.selected_label = None;
                            self.focus_position = None;
                        }
                    }
                    ui.separator();
                    ui.heading("Label bookmarks");
                    if label_bookmarks.is_empty() {
                        ui.small("Right-click a label to bookmark it.");
                    }
                    for (sheet_index, sheet_name, label_id, name, position) in &label_bookmarks {
                        if ui
                            .small_button(format!("↗ {name} · {sheet_name}"))
                            .clicked()
                        {
                            self.selected_sheet = *sheet_index;
                            self.selected_label = Some(label_id.clone());
                            self.selected_component = None;
                            self.focus_position = Some(*position);
                        }
                    }
                    ui.separator();
                    ui.heading("Virtual supplies");
                    if ui.button("＋ Add supply").clicked() {
                        self.config.supplies.push(project_storage::VirtualSupply {
                            id: format!("supply-{}", self.config.supplies.len() + 1),
                            positive_net: String::new(),
                            negative_net: "0".into(),
                            voltage: 5.0,
                            current_limit: None,
                            output_resistance: 0.0,
                            enabled: true,
                            polarity_reversed: false,
                            startup_delay_s: 0.0,
                            ramp_s: 0.0,
                        });
                    }
                    let mut remove = None;
                    for (i, supply) in self.config.supplies.iter_mut().enumerate() {
                        ui.collapsing(format!("{} · {} V", supply.id, supply.voltage), |ui| {
                            ui.checkbox(&mut supply.enabled, "Enabled");
                            ui.horizontal(|ui| {
                                ui.label("+ net");
                                ui.text_edit_singleline(&mut supply.positive_net);
                            });
                            ui.horizontal(|ui| {
                                ui.label("− net");
                                ui.text_edit_singleline(&mut supply.negative_net);
                            });
                            ui.add(
                                egui::DragValue::new(&mut supply.voltage)
                                    .speed(0.1)
                                    .prefix("V "),
                            );
                            ui.add(
                                egui::DragValue::new(&mut supply.output_resistance)
                                    .speed(0.01)
                                    .prefix("Ω "),
                            );
                            if ui.small_button("Remove").clicked() {
                                remove = Some(i);
                            }
                        });
                    }
                    if let Some(i) = remove {
                        self.config.supplies.remove(i);
                    }
                    ui.separator();
                    ui.heading("Analysis");
                    ui.label("DC operating point");
                    ui.label("DC sweep · Transient · AC");
                    ui.add_enabled(false, egui::Button::new("Run simulation"));
                    ui.small("Simulation worker requires bundled ngspice.");
                });
        }
        let query = self.symbol_search.trim().to_lowercase();
        let mut symbol_results: Vec<(usize, String, String, String, String, String, Point)> =
            Vec::new();
        if !query.is_empty() {
            for (sheet_index, sheet) in self.project.sheets.iter().enumerate() {
                for component in &sheet.components {
                    let library = component.library_id.as_deref().unwrap_or("");
                    let haystack = format!(
                        "{} {} {} {}",
                        component.reference, component.value, library, sheet.name
                    )
                    .to_lowercase();
                    if haystack.contains(&query) {
                        symbol_results.push((
                            sheet_index,
                            sheet.name.clone(),
                            component.id.clone(),
                            component.reference.clone(),
                            component.value.clone(),
                            library.to_owned(),
                            component.position,
                        ));
                    }
                }
            }
        }
        if self.show_inspector_panel {
            egui::SidePanel::right("inspector")
                .resizable(true)
                .default_width(245.0)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(!self.show_symbol_search, "Inspector")
                            .clicked()
                        {
                            self.show_symbol_search = false;
                        }
                        if ui
                            .selectable_label(self.show_symbol_search, "Symbol search")
                            .clicked()
                        {
                            self.show_symbol_search = true;
                        }
                        if ui
                            .small_button("×")
                            .on_hover_text("Hide inspector panel")
                            .clicked()
                        {
                            self.show_inspector_panel = false;
                        }
                    });
                    ui.separator();
                    if self.show_symbol_search {
                        ui.label("Search symbols in this project (read-only).");
                        ui.text_edit_singleline(&mut self.symbol_search);
                        ui.separator();
                        if self.symbol_search.trim().is_empty() {
                            ui.label("Search by reference, value, or library ID.");
                        } else if symbol_results.is_empty() {
                            ui.label("No matching symbols.");
                        }
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            for (
                                sheet_index,
                                sheet_name,
                                id,
                                reference,
                                value,
                                library,
                                position,
                            ) in &symbol_results
                            {
                                let title = format!("{reference} · {value}");
                                let subtitle = if library.is_empty() {
                                    sheet_name.clone()
                                } else {
                                    format!("{sheet_name} · {library}")
                                };
                                if ui
                                    .selectable_label(
                                        self.selected_component.as_ref() == Some(id),
                                        format!("{title}\n{subtitle}"),
                                    )
                                    .clicked()
                                {
                                    self.selected_sheet = *sheet_index;
                                    self.selected_component = Some(id.clone());
                                    self.selected_label = None;
                                    self.focus_position = Some(*position);
                                }
                            }
                        });
                    } else {
                        ui.heading("Inspector");
                        if let Some(c) = self.selected() {
                            ui.label(egui::RichText::new(&c.reference).strong().size(20.0));
                            ui.label(&c.value);
                            ui.separator();
                            kv(
                                ui,
                                "Library",
                                c.library_id.as_deref().unwrap_or("Unresolved"),
                            );
                            kv(ui, "ID", &c.id);
                            kv(
                                ui,
                                "Position",
                                &format!("{:.3}, {:.3}", c.position.x, c.position.y),
                            );
                            kv(ui, "Rotation", &format!("{}°", c.rotation_deg));
                            ui.separator();
                            ui.label("Properties");
                            for (k, v) in &c.properties {
                                kv(ui, k, v);
                            }
                            ui.separator();
                            ui.label("SPICE model mapping is stored in the project sidecar.");
                        } else {
                            ui.label("Select a component on the schematic to inspect it.");
                        }
                    }
                });
        }
        egui::TopBottomPanel
            ::bottom("status")
            .resizable(true)
            .default_height(if self.show_diagnostics { 170.0 } else { 32.0 })
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(&self.status);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if
                            ui
                                .button(
                                    if self.show_diagnostics {
                                        "Hide diagnostics"
                                    } else {
                                        "Show diagnostics"
                                    }
                                )
                                .clicked()
                        {
                            self.show_diagnostics = !self.show_diagnostics;
                        }
                    });
                });
                if self.show_diagnostics {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.heading("Diagnostics");
                        ui.label(format!("{} finding(s)", self.diagnostics.len()));
                    });
                    egui::ScrollArea
                        ::vertical()
                        .max_height(115.0)
                        .show(ui, |ui| {
                            if self.diagnostics.is_empty() {
                                ui.label(
                                    "No enabled diagnostics found. This is not a claim that the circuit is correct."
                                );
                            }
                            for d in &self.diagnostics {
                                let icon = match d.severity {
                                    diagnostics::Severity::Error => "⛔",
                                    diagnostics::Severity::Warning => "⚠",
                                    diagnostics::Severity::Info => "ℹ",
                                };
                                ui.horizontal(|ui| {
                                    ui.label(icon);
                                    ui.label(egui::RichText::new(&d.title).strong());
                                    ui.label(&d.description);
                                });
                            }
                        });
                }
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                if let Some(err) = &self.error {
                    ui.colored_label(egui::Color32::LIGHT_RED, err);
                }
                let rect = ui.available_rect_before_wrap();
                let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
                if let Some(sheet) = self.active_sheet().cloned() {
                    if let Some(position) = self.focus_position.take() {
                        let screen = schematic_renderer::screen_position(
                            rect, &sheet, self.zoom, self.pan, position,
                        );
                        self.pan += rect.center() - screen;
                    }
                    schematic_renderer::draw(ui.painter(), rect, &sheet, self.zoom, self.pan);
                    if let Some(label) = sheet
                        .labels
                        .iter()
                        .find(|label| self.selected_label.as_deref() == Some(label.id.as_str()))
                    {
                        let position = schematic_renderer::screen_position(
                            rect,
                            &sheet,
                            self.zoom,
                            self.pan,
                            label.position,
                        );
                        ui.painter().circle_stroke(
                            position,
                            8.0,
                            egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(255, 196, 102)),
                        );
                    }
                    if let Some(component) = sheet.components.iter().find(|component| {
                        self.selected_component.as_deref() == Some(component.id.as_str())
                    }) {
                        let bounds = schematic_renderer::component_screen_bounds(
                            rect, &sheet, component, self.zoom, self.pan,
                        );
                        ui.painter().rect_stroke(
                            bounds.expand(4.0),
                            2.0,
                            egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(255, 196, 102)),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if response.dragged() {
                        self.pan += response.drag_delta();
                    }
                    if response.hovered() {
                        let scroll = ui.input(|i| i.raw_scroll_delta.y);
                        if scroll != 0.0 {
                            self.zoom = (self.zoom * (1.0 + scroll * 0.001)).clamp(0.4, 40.0);
                        }
                        if response.clicked() {
                            if let Some(pos) = response.interact_pointer_pos() {
                                if let Some(label_id) =
                                    hit_label(&sheet, pos, rect, self.zoom, self.pan)
                                {
                                    self.selected_label = Some(label_id);
                                    self.selected_component = None;
                                } else {
                                    self.selected_label = None;
                                    self.selected_component =
                                        hit_component(&sheet, pos, rect, self.zoom, self.pan);
                                }
                            }
                        }
                    }
                    response.context_menu(|ui| {
                        if let Some(pos) = ui.ctx().pointer_latest_pos() {
                            if let Some(label_id) =
                                hit_label(&sheet, pos, rect, self.zoom, self.pan)
                            {
                                self.selected_label = Some(label_id);
                                self.selected_component = None;
                            }
                        }
                        let target = sheet
                            .labels
                            .iter()
                            .find(|label| self.selected_label.as_deref() == Some(label.id.as_str()))
                            .map(|label| (label.id.clone(), label.name.clone()));
                        if let Some((label_id, label_name)) = target {
                            let is_bookmarked =
                                self.config.label_bookmarks.iter().any(|bookmark| {
                                    bookmark.sheet_id == sheet.id && bookmark.label_id == label_id
                                });
                            ui.label(format!("Label: {label_name}"));
                            if ui
                                .button(if is_bookmarked {
                                    "Remove bookmark"
                                } else {
                                    "Bookmark label"
                                })
                                .clicked()
                            {
                                self.toggle_label_bookmark(&sheet.id, &label_id, &label_name);
                            }
                        } else {
                            ui.label("Select a label, then right-click to bookmark it.");
                        }
                    });
                    let zoom = self.zoom;
                    ui.painter().text(
                        rect.right_bottom() - egui::vec2(12.0, 12.0),
                        egui::Align2::RIGHT_BOTTOM,
                        format!(
                            "Zoom {:.0}% · drag to pan · wheel to zoom",
                            zoom / 3.0 * 100.0
                        ),
                        egui::FontId::proportional(11.0),
                        egui::Color32::GRAY,
                    );
                } else {
                    ui.centered_and_justified(|ui| {
                        ui.label("Open or drop a KiCad schematic or Altium ASCII schematic here.");
                    });
                }
            });
        ctx.request_repaint_after(Duration::from_millis(40));
    }
}
fn kv(ui: &mut egui::Ui, k: &str, v: &str) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(k).weak());
        ui.label(v);
    });
}
fn hit_component(
    sheet: &Sheet,
    pos: egui::Pos2,
    rect: egui::Rect,
    zoom: f32,
    pan: egui::Vec2,
) -> Option<String> {
    sheet.components.iter().find_map(|c| {
        schematic_renderer::component_hit_test(rect, sheet, c, zoom, pan, pos).then(|| c.id.clone())
    })
}
fn hit_label(
    sheet: &Sheet,
    pos: egui::Pos2,
    rect: egui::Rect,
    zoom: f32,
    pan: egui::Vec2,
) -> Option<String> {
    let scale = zoom.clamp(0.4, 40.0);
    sheet.labels.iter().find_map(|label| {
        let anchor = schematic_renderer::screen_position(rect, sheet, zoom, pan, label.position);
        let is_shaped = label.shape.is_some()
            && matches!(&label.kind, &LabelKind::Global | &LabelKind::Hierarchical);
        let angle = if is_shaped {
            -(label.rotation_deg as f32).to_radians()
        } else {
            0.0
        };
        let direction = egui::Vec2::new(angle.cos(), angle.sin());
        let normal = egui::Vec2::new(-direction.y, direction.x);
        let relative = pos - anchor;
        let along = relative.dot(direction);
        let across = relative.dot(normal).abs();
        let font_size = 1.27 * scale;
        let length = label.name.chars().count() as f32 * font_size * 0.65 + (3.0 * scale).max(7.0);
        let half_width = (font_size * 1.5 + scale).max(7.0);
        (along >= -(2.0 * scale).max(7.0) && along <= length && across <= half_width)
            .then(|| label.id.clone())
    })
}
fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Circuit Visualizer")
            .with_inner_size([1360.0, 850.0])
            .with_min_inner_size([900.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Circuit Visualizer",
        options,
        Box::new(|_cc| Ok(Box::new(CircuitApp::default()))),
    )
}
