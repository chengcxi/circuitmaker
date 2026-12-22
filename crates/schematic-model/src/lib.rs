//! GUI-independent, provenance-preserving schematic representation.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

pub type ObjectId = String;

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}
impl Point {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceRef {
    pub format: SourceFormat,
    pub file: String,
    pub source_id: Option<String>,
    pub record: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceFormat {
    KiCad,
    AltiumAscii,
    AltiumBinary,
    Native,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Provenance {
    pub source: SourceRef,
    pub sheet_path: Vec<String>,
    pub imported_id: String,
}
impl Provenance {
    pub fn new(format: SourceFormat, file: &str, id: impl Into<String>, sheet: &[String]) -> Self {
        let imported_id = id.into();
        Self {
            source: SourceRef {
                format,
                file: file.into(),
                source_id: Some(imported_id.clone()),
                record: None,
            },
            sheet_path: sheet.to_vec(),
            imported_id,
        }
    }
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    pub id: ObjectId,
    pub number: String,
    pub name: String,
    pub electrical_type: Option<String>,
    pub position: Point,
    #[serde(default)]
    pub end: Point,
    #[serde(default = "default_true")]
    pub name_visible: bool,
    #[serde(default = "default_true")]
    pub number_visible: bool,
    pub provenance: Provenance,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SymbolGraphic {
    Polyline { points: Vec<Point> },
    Rectangle { start: Point, end: Point },
    Circle { center: Point, radius: f64 },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Component {
    pub id: ObjectId,
    pub reference: String,
    pub value: String,
    pub library_id: Option<String>,
    pub position: Point,
    pub rotation_deg: f64,
    pub unit: Option<i64>,
    #[serde(default)]
    pub convert: Option<i64>,
    pub properties: BTreeMap<String, String>,
    #[serde(default)]
    pub property_positions: BTreeMap<String, Point>,
    #[serde(default)]
    pub hidden_properties: Vec<String>,
    #[serde(default)]
    pub graphics: Vec<SymbolGraphic>,
    pub pins: Vec<Pin>,
    pub provenance: Provenance,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wire {
    pub id: ObjectId,
    pub start: Point,
    pub end: Point,
    pub provenance: Provenance,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Junction {
    pub id: ObjectId,
    pub position: Point,
    pub provenance: Provenance,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LabelKind {
    Local,
    Global,
    Hierarchical,
    Port,
    Power,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Label {
    pub id: ObjectId,
    pub name: String,
    pub position: Point,
    #[serde(default)]
    pub rotation_deg: f64,
    #[serde(default)]
    pub shape: Option<String>,
    pub kind: LabelKind,
    pub provenance: Provenance,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoConnect {
    pub id: ObjectId,
    pub position: Point,
    pub provenance: Provenance,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphicText {
    pub id: ObjectId,
    pub text: String,
    pub position: Point,
    pub provenance: Provenance,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sheet {
    pub id: ObjectId,
    pub name: String,
    pub file: String,
    pub parent: Option<String>,
    pub components: Vec<Component>,
    pub wires: Vec<Wire>,
    #[serde(default)]
    pub buses: Vec<Wire>,
    pub junctions: Vec<Junction>,
    pub labels: Vec<Label>,
    pub no_connects: Vec<NoConnect>,
    pub texts: Vec<GraphicText>,
    pub provenance: Provenance,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SimulationElementKind {
    Resistor,
    Capacitor,
    Inductor,
    Diode,
    VoltageSource,
    CurrentSource,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimulationElement {
    pub id: ObjectId,
    pub reference: String,
    pub kind: SimulationElementKind,
    /// SI units: ohms, farads, henries, volts, or amps.
    pub value: f64,
    /// Optional validated SPICE literal used by imported source components (e.g. `4.7k`).
    #[serde(default)]
    pub spice_value: Option<String>,
    #[serde(default)]
    pub ac_magnitude: Option<f64>,
    pub node_a: String,
    pub node_b: String,
    pub position: Point,
    pub rotation_deg: f64,
    /// Shockley diode model parameters (Is in amps, N dimensionless, Rs in ohms).
    #[serde(default = "default_diode_is")]
    pub diode_is_a: f64,
    #[serde(default = "default_diode_n")]
    pub diode_n: f64,
    #[serde(default)]
    pub diode_rs_ohm: f64,
    #[serde(default)]
    pub diode_model_name: Option<String>,
}
fn default_diode_is() -> f64 {
    1e-14
}
fn default_diode_n() -> f64 {
    1.0
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimulationWire {
    pub id: ObjectId,
    pub node_a: String,
    pub node_b: String,
    pub start: Point,
    pub end: Point,
    /// Zero means ideal wire; a positive value adds a physical series resistor.
    pub resistance_ohm: f64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SimulationDesign {
    pub elements: Vec<SimulationElement>,
    pub wires: Vec<SimulationWire>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportWarning {
    pub code: String,
    pub message: String,
    pub source: Option<Provenance>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: ObjectId,
    pub name: String,
    pub source_files: Vec<String>,
    pub sheets: Vec<Sheet>,
    pub warnings: Vec<ImportWarning>,
}
impl Project {
    pub fn empty(name: impl Into<String>) -> Self {
        let name = name.into();
        Self {
            id: Uuid::new_v4().to_string(),
            name,
            source_files: vec![],
            sheets: vec![],
            warnings: vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_round_trips_json() {
        let p = Project::empty("demo");
        let text = serde_json::to_string(&p).unwrap();
        let copy: Project = serde_json::from_str(&text).unwrap();
        assert_eq!(copy.name, "demo");
    }
}
