//! Conservative KiCad S-expression importer. Unknown records are reported rather than discarded silently.
use schematic_model::*;
use std::path::Path;
use thiserror::Error;

const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_DEPTH: usize = 256;
#[derive(Debug, Error)]
pub enum ImportError {
    #[error("file exceeds the 64 MiB import limit")]
    TooLarge,
    #[error("invalid KiCad S-expression: {0}")]
    Syntax(String),
    #[error("not a KiCad schematic (expected (kicad_sch ...))")]
    NotSchematic,
}
#[derive(Debug, Clone, PartialEq)]
enum Node {
    Atom(String),
    List(Vec<Node>),
}

struct Parser<'a> {
    input: &'a [u8],
    pos: usize,
}
impl<'a> Parser<'a> {
    fn ws(&mut self) {
        while self.pos < self.input.len() && self.input[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }
    fn node(&mut self, depth: usize) -> Result<Node, ImportError> {
        if depth > MAX_DEPTH {
            return Err(ImportError::Syntax("nesting limit exceeded".into()));
        }
        self.ws();
        if self.pos >= self.input.len() {
            return Err(ImportError::Syntax("unexpected end of file".into()));
        }
        match self.input[self.pos] {
            b'(' => {
                self.pos += 1;
                let mut out = Vec::new();
                loop {
                    self.ws();
                    match self.input.get(self.pos) {
                        Some(b')') => {
                            self.pos += 1;
                            break;
                        }
                        None => {
                            return Err(ImportError::Syntax("unclosed list".into()));
                        }
                        _ => out.push(self.node(depth + 1)?),
                    }
                }
                Ok(Node::List(out))
            }
            b')' => Err(ImportError::Syntax("unexpected closing parenthesis".into())),
            b'"' => {
                self.pos += 1;
                let mut bytes = Vec::new();
                while let Some(&c) = self.input.get(self.pos) {
                    self.pos += 1;
                    match c {
                        b'"' => {
                            return Ok(Node::Atom(String::from_utf8_lossy(&bytes).into_owned()));
                        }
                        b'\\' => {
                            let Some(&escaped) = self.input.get(self.pos) else {
                                return Err(ImportError::Syntax("trailing string escape".into()));
                            };
                            self.pos += 1;
                            bytes.push(escaped);
                        }
                        _ => bytes.push(c),
                    }
                }
                Err(ImportError::Syntax("unclosed string".into()))
            }
            _ => {
                let start = self.pos;
                while self.pos < self.input.len()
                    && !self.input[self.pos].is_ascii_whitespace()
                    && self.input[self.pos] != b'('
                    && self.input[self.pos] != b')'
                {
                    self.pos += 1;
                }
                Ok(Node::Atom(
                    String::from_utf8_lossy(&self.input[start..self.pos]).into_owned(),
                ))
            }
        }
    }
}
fn key(n: &Node) -> Option<&str> {
    match n {
        Node::List(v) => v.first().and_then(atom),
        _ => None,
    }
}
fn atom(n: &Node) -> Option<&str> {
    if let Node::Atom(s) = n {
        Some(s)
    } else {
        None
    }
}
fn children<'a>(n: &'a Node, k: &str) -> Vec<&'a Node> {
    if let Node::List(v) = n {
        v.iter().filter(|c| key(c) == Some(k)).collect()
    } else {
        vec![]
    }
}
fn child<'a>(n: &'a Node, k: &str) -> Option<&'a Node> {
    children(n, k).first().copied()
}
fn value(n: &Node) -> Option<&str> {
    if let Node::List(v) = n {
        v.get(1).and_then(atom)
    } else {
        None
    }
}
fn number(n: &Node, i: usize) -> Option<f64> {
    let value = if let Node::List(v) = n {
        v.get(i).and_then(atom)?.parse::<f64>().ok()?
    } else {
        return None;
    };
    value.is_finite().then_some(value)
}
fn point(n: &Node) -> Option<Point> {
    Some(Point::new(number(n, 1)?, number(n, 2)?))
}
fn uuid(n: &Node, fallback: &str) -> String {
    child(n, "uuid")
        .and_then(value)
        .unwrap_or(fallback)
        .to_owned()
}
fn prov(file: &str, id: &str) -> Provenance {
    Provenance::new(SourceFormat::KiCad, file, id, &[])
}

pub fn import_str(source: &str, file_name: &str) -> Result<Project, ImportError> {
    import_bytes(source.as_bytes(), file_name)
}
pub fn import_bytes(bytes: &[u8], file_name: &str) -> Result<Project, ImportError> {
    if bytes.len() > MAX_BYTES {
        return Err(ImportError::TooLarge);
    }
    let mut parser = Parser {
        input: bytes,
        pos: 0,
    };
    let root = parser.node(0)?;
    parser.ws();
    if parser.pos != bytes.len() {
        return Err(ImportError::Syntax(
            "trailing data after schematic root".into(),
        ));
    }
    if key(&root) != Some("kicad_sch") {
        return Err(ImportError::NotSchematic);
    }
    let mut project = Project::empty(
        Path::new(file_name)
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or(file_name),
    );
    project.source_files.push(file_name.into());
    let sheet_id = uuid(&root, "root");
    let mut sheet = Sheet {
        id: sheet_id.clone(),
        name: project.name.clone(),
        file: file_name.into(),
        parent: None,
        components: vec![],
        wires: vec![],
        junctions: vec![],
        labels: vec![],
        no_connects: vec![],
        texts: vec![],
        provenance: prov(file_name, &sheet_id),
    };
    let records = if let Node::List(v) = &root {
        v.iter().skip(1).collect::<Vec<_>>()
    } else {
        vec![]
    };
    let recognized = [
        "version",
        "generator",
        "generator_version",
        "uuid",
        "paper",
        "lib_symbols",
        "junction",
        "wire",
        "label",
        "global_label",
        "hierarchical_label",
        "no_connect",
        "text",
        "text_box",
        "polyline",
        "rectangle",
        "circle",
        "arc",
        "image",
        "symbol",
        "symbol_instances",
        "sheet_instances",
        "embedded_fonts",
        "page",
    ];
    for (index, rec) in records.iter().enumerate() {
        let Some(kind) = key(rec) else {
            continue;
        };
        if !recognized.contains(&kind) {
            project.warnings.push(ImportWarning {
                code: "KICAD_UNSUPPORTED_RECORD".into(),
                message: format!("Unsupported top-level KiCad record '{kind}' was not imported."),
                source: Some(prov(file_name, &format!("record-{index}"))),
            });
            continue;
        }
        let id = uuid(rec, &format!("{kind}-{index}"));
        let p = prov(file_name, &id);
        match kind {
            "wire" => {
                if let Some(pts) = child(rec, "pts") {
                    let xy = children(pts, "xy");
                    if xy.len() >= 2 {
                        if let (Some(a), Some(b)) = (point(xy[0]), point(xy[1])) {
                            sheet.wires.push(Wire {
                                id,
                                start: a,
                                end: b,
                                provenance: p,
                            });
                        } else {
                            project.warnings.push(warn(
                                file_name,
                                &id,
                                "KICAD_INVALID_WIRE",
                                "Wire endpoint has invalid or non-finite coordinates.",
                            ));
                        }
                    } else {
                        project.warnings.push(warn(
                            file_name,
                            &id,
                            "KICAD_INVALID_WIRE",
                            "Wire has fewer than two points.",
                        ));
                    }
                } else {
                    project.warnings.push(warn(
                        file_name,
                        &id,
                        "KICAD_INVALID_WIRE",
                        "Wire has no points record.",
                    ));
                }
            }
            "junction" => {
                if let Some(at) = child(rec, "at").and_then(point) {
                    sheet.junctions.push(Junction {
                        id,
                        position: at,
                        provenance: p,
                    });
                }
            }
            "label" | "global_label" | "hierarchical_label" => {
                let name = value(rec).unwrap_or("").to_owned();
                if let Some(at) = child(rec, "at").and_then(point) {
                    let kind = match kind {
                        "global_label" => LabelKind::Global,
                        "hierarchical_label" => LabelKind::Hierarchical,
                        _ => LabelKind::Local,
                    };
                    sheet.labels.push(Label {
                        id,
                        name,
                        position: at,
                        kind,
                        provenance: p,
                    });
                }
            }
            "no_connect" => {
                if let Some(at) = child(rec, "at").and_then(point) {
                    sheet.no_connects.push(NoConnect {
                        id,
                        position: at,
                        provenance: p,
                    });
                }
            }
            "text" => {
                let text = value(rec).unwrap_or("").to_owned();
                if let Some(at) = child(rec, "at").and_then(point) {
                    sheet.texts.push(GraphicText {
                        id,
                        text,
                        position: at,
                        provenance: p,
                    });
                }
            }
            "symbol" => {
                let lib = child(rec, "lib_id").and_then(value).map(str::to_owned);
                let at = child(rec, "at").and_then(point).unwrap_or_default();
                let rotation = child(rec, "at").and_then(|n| number(n, 3)).unwrap_or(0.0);
                let mut props = std::collections::BTreeMap::new();
                for prop in children(rec, "property") {
                    if let Node::List(v) = prop {
                        if let (Some(k), Some(vv)) =
                            (v.get(1).and_then(atom), v.get(2).and_then(atom))
                        {
                            props.insert(k.to_owned(), vv.to_owned());
                        }
                    }
                }
                let reference = props
                    .get("Reference")
                    .cloned()
                    .unwrap_or_else(|| "?".into());
                let val = props.get("Value").cloned().unwrap_or_default();
                let unit = child(rec, "unit")
                    .and_then(value)
                    .and_then(|s| s.parse().ok());
                sheet.components.push(Component {
                    id,
                    reference,
                    value: val,
                    library_id: lib,
                    position: at,
                    rotation_deg: rotation,
                    unit,
                    properties: props,
                    pins: vec![],
                    provenance: p,
                });
            }
            _ => {}
        }
    }
    if let Some(lib) = child(&root, "lib_symbols") {
        let n = children(lib, "symbol").len();
        if n > 0 {
            project.warnings.push(ImportWarning {
                code: "KICAD_SYMBOL_GEOMETRY_PENDING".into(),
                message: format!(
                    "Found {n} embedded symbol definitions; symbol pin/display geometry is not yet resolved in this importer."
                ),
                source: None,
            });
        }
    }
    project.sheets.push(sheet);
    Ok(project)
}
fn warn(file: &str, id: &str, code: &str, message: &str) -> ImportWarning {
    ImportWarning {
        code: code.into(),
        message: message.into(),
        source: Some(prov(file, id)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SAMPLE: &str =
        "(kicad_sch (version 20231120) (uuid \"root-id\") (paper \"A4\") (wire (pts (xy 1 2) (xy 3 4)) (uuid \"w1\")) (junction (at 3 4) (uuid \"j1\")) (label \"VIN\" (at 1 2) (uuid \"l1\")) (symbol (lib_id \"Device:R\") (at 4 5 90) (property \"Reference\" \"R1\") (property \"Value\" \"10k\") (uuid \"s1\")))";
    #[test]
    fn imports_core_objects_and_ids() {
        let p = import_str(SAMPLE, "demo.kicad_sch").unwrap();
        let s = &p.sheets[0];
        assert_eq!(s.wires.len(), 1);
        assert_eq!(s.labels[0].name, "VIN");
        assert_eq!(s.components[0].reference, "R1");
        assert_eq!(s.components[0].provenance.imported_id, "s1");
    }
    #[test]
    fn rejects_bad_or_oversized_files() {
        assert!(import_str("(not_a_schematic)", "x").is_err());
        assert!(import_bytes(&vec![b' '; MAX_BYTES + 1], "x").is_err());
    }
    #[test]
    fn reports_unknown_records() {
        let p = import_str("(kicad_sch (future_record))", "x").unwrap();
        assert!(p
            .warnings
            .iter()
            .any(|w| w.code == "KICAD_UNSUPPORTED_RECORD"));
    }
    #[test]
    fn checked_in_fixture_is_importable() {
        let p = import_str(
            include_str!("../../../fixtures/kicad/minimal.kicad_sch"),
            "minimal.kicad_sch",
        )
        .unwrap();
        assert_eq!(p.sheets[0].components[0].reference, "R1");
        assert_eq!(p.sheets[0].wires.len(), 1);
    }
}
