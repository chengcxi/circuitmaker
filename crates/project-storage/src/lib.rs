//! Versioned application sidecar. The source schematic is never written by these APIs.
use schematic_model::SimulationDesign;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use thiserror::Error;
pub const SCHEMA_VERSION: u32 = 1;
fn default_simulation_timeout_ms() -> u64 {
    30_000
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectConfig {
    pub schema_version: u32,
    pub source_hashes: BTreeMap<String, String>,
    pub model_mappings: Vec<ModelMapping>,
    #[serde(default)]
    pub simulation_component_overrides: Vec<SimulationComponentOverride>,
    pub supplies: Vec<VirtualSupply>,
    pub wire_resistance: Vec<WireResistance>,
    pub probes: Vec<Probe>,
    pub component_limits: Vec<ComponentLimit>,
    pub diagnostic_overrides: BTreeMap<String, bool>,
    #[serde(default)]
    pub label_bookmarks: Vec<LabelBookmark>,
    #[serde(default)]
    pub simulation_design: SimulationDesign,
    #[serde(default = "default_simulation_timeout_ms")]
    pub simulation_timeout_ms: u64,
    #[serde(default)]
    pub simulation_analysis: SimulationAnalysisSettings,
    pub ui: UiState,
}
impl Default for ProjectConfig {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            source_hashes: BTreeMap::new(),
            model_mappings: vec![],
            simulation_component_overrides: vec![],
            supplies: vec![],
            wire_resistance: vec![],
            probes: vec![],
            component_limits: vec![],
            diagnostic_overrides: BTreeMap::new(),
            label_bookmarks: vec![],
            simulation_design: SimulationDesign::default(),
            simulation_timeout_ms: default_simulation_timeout_ms(),
            simulation_analysis: SimulationAnalysisSettings::default(),
            ui: UiState::default(),
        }
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SimulationAnalysisKind { #[default] OperatingPoint, Transient, DcSweep, Ac }
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SimulationAnalysisSettings {
    pub kind: SimulationAnalysisKind,
    pub transient_step_s: f64,
    pub transient_stop_s: f64,
    pub dc_source: String,
    pub dc_start: f64,
    pub dc_stop: f64,
    pub dc_step: f64,
    pub ac_kind: String,
    pub ac_points: usize,
    pub ac_start_hz: f64,
    pub ac_stop_hz: f64,
}
impl Default for SimulationAnalysisSettings {
    fn default() -> Self {
        Self { kind: SimulationAnalysisKind::OperatingPoint, transient_step_s: 1e-5, transient_stop_s: 1e-3,
            dc_source: "VSUP1".into(), dc_start: 0.0, dc_stop: 5.0, dc_step: 0.1,
            ac_kind: "dec".into(), ac_points: 10, ac_start_hz: 1.0, ac_stop_hz: 1e6 }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LabelBookmark {
    pub sheet_id: String,
    pub label_id: String,
    pub name: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelMapping {
    pub component_id: String,
    pub model_name: String,
    pub library_path: Option<String>,
    pub pin_order: Vec<String>,
    pub parameters: BTreeMap<String, String>,
    pub license_note: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SimulationComponentOverride {
    pub component_id: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub value_override: Option<String>,
}
fn default_true() -> bool { true }
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VirtualSupply {
    pub id: String,
    pub positive_net: String,
    pub negative_net: String,
    pub voltage: f64,
    pub current_limit: Option<f64>,
    pub output_resistance: f64,
    #[serde(default)]
    pub ac_magnitude: Option<f64>,
    pub enabled: bool,
    pub polarity_reversed: bool,
    pub startup_delay_s: f64,
    pub ramp_s: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WireResistance {
    pub wire_id: String,
    pub resistance_ohms: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Probe {
    pub name: String,
    pub net_or_component_id: String,
    pub quantity: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ComponentLimit {
    pub component_id: String,
    pub max_voltage: Option<f64>,
    pub max_current: Option<f64>,
    pub max_power: Option<f64>,
    pub reverse_voltage: Option<f64>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct UiState {
    pub selected_sheet: Option<String>,
    pub zoom: f32,
    pub pan: [f32; 2],
    pub analysis: Option<String>,
}
#[derive(Debug, Error)]
pub enum StorageError {
    #[error("sidecar I/O failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid sidecar JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unsupported sidecar schema version {0}")]
    Version(u32),
}
pub fn sidecar_path(source: &Path) -> PathBuf {
    let mut p = source.to_path_buf();
    let name = p.file_name().unwrap_or_default().to_string_lossy();
    let stem = name
        .rsplit_once('.')
        .map(|x| x.0)
        .unwrap_or(&name)
        .to_owned();
    p.set_file_name(format!("{stem}.circuitviz.json"));
    p
}
pub fn load(path: &Path) -> Result<ProjectConfig, StorageError> {
    let cfg: ProjectConfig = serde_json::from_slice(&fs::read(path)?)?;
    if cfg.schema_version != SCHEMA_VERSION {
        return Err(StorageError::Version(cfg.schema_version));
    }
    Ok(cfg)
}
pub fn save(path: &Path, cfg: &ProjectConfig) -> Result<(), StorageError> {
    let mut cfg = cfg.clone();
    cfg.schema_version = SCHEMA_VERSION;
    let bytes = serde_json::to_vec_pretty(&cfg)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(tmp, path)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn derives_sidecar_name() {
        assert_eq!(
            sidecar_path(Path::new("/tmp/design.kicad_pro")),
            PathBuf::from("/tmp/design.circuitviz.json")
        );
    }
    #[test]
    fn older_sidecars_default_to_no_label_bookmarks() {
        let legacy = r#"{
            "schema_version": 1,
            "source_hashes": {},
            "model_mappings": [],
            "supplies": [],
            "wire_resistance": [],
            "probes": [],
            "component_limits": [],
            "diagnostic_overrides": {},
            "ui": {"selected_sheet": null, "zoom": 0.0, "pan": [0.0, 0.0], "analysis": null}
        }"#;
        let config: ProjectConfig = serde_json::from_str(legacy).unwrap();
        assert!(config.label_bookmarks.is_empty());
        assert!(config.simulation_design.elements.is_empty());
        assert_eq!(config.simulation_timeout_ms, 30_000);
        assert_eq!(config.simulation_analysis.kind, SimulationAnalysisKind::OperatingPoint);
        assert!(config.simulation_component_overrides.is_empty());
    }
    #[test]
    fn default_round_trip() {
        let cfg = ProjectConfig::default();
        let encoded = serde_json::to_vec(&cfg).unwrap();
        assert_eq!(
            serde_json::from_slice::<ProjectConfig>(&encoded).unwrap(),
            cfg
        );
    }
}
