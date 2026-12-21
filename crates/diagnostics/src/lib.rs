//! Conservative rule checks. Absence of findings is never reported as proof of correctness.
use schematic_model::*;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Import,
    ElectricalRules,
    SimulationPreflight,
    PostSimulation,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Info,
    Warning,
    Error,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    pub code: String,
    pub category: Category,
    pub severity: Severity,
    pub title: String,
    pub description: String,
    pub source_ids: Vec<ObjectId>,
    pub suggested_fixes: Vec<String>,
    pub confidence: f32,
}
pub fn check_import(project: &Project) -> Vec<Diagnostic> {
    project
        .warnings
        .iter()
        .map(|w| Diagnostic {
            code: w.code.clone(),
            category: Category::Import,
            severity: Severity::Warning,
            title: "Import warning".into(),
            description: w.message.clone(),
            source_ids: w.source.iter().map(|p| p.imported_id.clone()).collect(),
            suggested_fixes: vec!["Review the source object in the original schematic.".into()],
            confidence: 1.0,
        })
        .collect()
}
pub fn check_sheet(sheet: &Sheet) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let mut refs = std::collections::HashMap::<&str, &Component>::new();
    for c in &sheet.components {
        if c.reference.trim().is_empty() || c.reference == "?" {
            out.push(diag(
                "ERC_MISSING_REFERENCE",
                Severity::Warning,
                "Component has no reference designator",
                format!(
                    "Component '{}' has no resolved reference designator.",
                    c.value
                ),
                vec![c.id.clone()],
            ));
        } else if let Some(first) = refs.insert(&c.reference, c) {
            out.push(diag(
                "ERC_DUPLICATE_REFERENCE",
                Severity::Error,
                "Duplicate reference designator",
                format!("{} is used by both {} and {}.", c.reference, first.id, c.id),
                vec![first.id.clone(), c.id.clone()],
            ));
        }
        for key in ["Value"] {
            if let Some(v) = c.properties.get(key) {
                if let Ok(n) = v.parse::<f64>() {
                    if n <= 0.0 {
                        out.push(diag(
                            "ERC_NON_POSITIVE_VALUE",
                            Severity::Warning,
                            "Non-positive component value",
                            format!("{} has a non-positive numeric value ({v}).", c.reference),
                            vec![c.id.clone()],
                        ));
                    }
                }
            }
        }
        let is_non_electrical_mechanical_symbol = c
            .library_id
            .as_deref()
            .is_some_and(|library_id| library_id.starts_with("Mechanical:"));
        if c.pins.is_empty() && !is_non_electrical_mechanical_symbol {
            out.push(
                diag(
                    "PREFLIGHT_UNRESOLVED_PINS",
                    Severity::Warning,
                    "Component pins are unresolved",
                    format!(
                        "{} has no imported pin geometry or terminal mapping; it cannot yet be connected to a generated netlist.",
                        c.reference
                    ),
                    vec![c.id.clone()]
                )
            );
        }
    }
    for wire in &sheet.wires {
        if wire.start == wire.end {
            out.push(diag(
                "ERC_ZERO_LENGTH_WIRE",
                Severity::Warning,
                "Zero-length wire",
                format!("Wire {} has coincident endpoints.", wire.id),
                vec![wire.id.clone()],
            ));
        }
    }
    if sheet.wires.is_empty() && sheet.components.is_empty() {
        out.push(
            diag(
                "ERC_EMPTY_SHEET",
                Severity::Info,
                "No enabled diagnostics found",
                "The sheet has no recognized components or wires; this is not a statement about circuit correctness.".into(),
                vec![]
            )
        );
    }
    out
}
fn diag(
    code: &str,
    severity: Severity,
    title: &str,
    description: String,
    source_ids: Vec<ObjectId>,
) -> Diagnostic {
    Diagnostic {
        code: code.into(),
        category: Category::ElectricalRules,
        severity,
        title: title.into(),
        description,
        source_ids,
        suggested_fixes: vec![],
        confidence: 0.85,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_references_are_reported() {
        let prov = Provenance::new(SourceFormat::Native, "", "x", &[]);
        let c = |id: &str| Component {
            id: id.into(),
            reference: "R1".into(),
            value: "10k".into(),
            library_id: None,
            position: Point::default(),
            rotation_deg: 0.0,
            unit: None,
            convert: None,
            properties: Default::default(),
            property_positions: Default::default(),
            hidden_properties: vec![],
            graphics: vec![],
            pins: vec![],
            provenance: prov.clone(),
        };
        let s = Sheet {
            id: "s".into(),
            name: "s".into(),
            file: "".into(),
            parent: None,
            components: vec![c("a"), c("b")],
            wires: vec![],
            buses: vec![],
            junctions: vec![],
            labels: vec![],
            no_connects: vec![],
            texts: vec![],
            provenance: prov.clone(),
        };
        assert!(check_sheet(&s)
            .iter()
            .any(|d| d.code == "ERC_DUPLICATE_REFERENCE"));
    }
    #[test]
    fn mechanical_mounting_holes_do_not_require_electrical_pins() {
        let provenance = Provenance::new(SourceFormat::Native, "", "h1", &[]);
        let component = Component {
            id: "h1".into(),
            reference: "H1".into(),
            value: "MountingHole".into(),
            library_id: Some("Mechanical:MountingHole".into()),
            position: Point::default(),
            rotation_deg: 0.0,
            unit: Some(1),
            convert: Some(1),
            properties: Default::default(),
            property_positions: Default::default(),
            hidden_properties: vec![],
            graphics: vec![],
            pins: vec![],
            provenance: provenance.clone(),
        };
        let sheet = Sheet {
            id: "s".into(),
            name: "s".into(),
            file: "".into(),
            parent: None,
            components: vec![component],
            wires: vec![],
            buses: vec![],
            junctions: vec![],
            labels: vec![],
            no_connects: vec![],
            texts: vec![],
            provenance,
        };
        assert!(!check_sheet(&sheet)
            .iter()
            .any(|diagnostic| diagnostic.code == "PREFLIGHT_UNRESOLVED_PINS"));
    }
}
