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

type LibraryGraphics =
    std::collections::HashMap<String, std::collections::HashMap<i64, Vec<(i64, SymbolGraphic)>>>;
type LibraryPins =
    std::collections::HashMap<String, std::collections::HashMap<i64, Vec<(i64, LibraryPin)>>>;

#[derive(Debug, Clone)]
struct LibraryPin {
    name: String,
    number: String,
    electrical_type: Option<String>,
    position: Point,
    end: Point,
    name_visible: bool,
    number_visible: bool,
}

fn parse_library(root: &Node) -> (LibraryGraphics, LibraryPins) {
    let mut graphics_result = LibraryGraphics::new();
    let mut pins_result = LibraryPins::new();
    let Some(library) = child(root, "lib_symbols") else {
        return (graphics_result, pins_result);
    };
    for definition in children(library, "symbol") {
        let Node::List(items) = definition else {
            continue;
        };
        let Some(name) = items.get(1).and_then(atom) else {
            continue;
        };
        let mut graphics_by_unit = std::collections::HashMap::new();
        let mut pins_by_unit = std::collections::HashMap::new();
        let name_visible = child(definition, "pin_names")
            .and_then(|node| child(node, "hide"))
            .and_then(value)
            != Some("yes");
        let number_visible = child(definition, "pin_numbers")
            .and_then(|node| child(node, "hide"))
            .and_then(value)
            != Some("yes");
        for unit in children(definition, "symbol") {
            let Node::List(unit_items) = unit else {
                continue;
            };
            let Some(unit_name) = unit_items.get(1).and_then(atom) else {
                continue;
            };
            let mut suffixes = unit_name.rsplit('_');
            let style = suffixes
                .next()
                .and_then(|n| n.parse::<i64>().ok())
                .unwrap_or(1);
            let unit_number = suffixes
                .next()
                .and_then(|n| n.parse::<i64>().ok())
                .unwrap_or(0);
            let graphics = parse_graphics(unit);
            if !graphics.is_empty() {
                graphics_by_unit
                    .entry(unit_number)
                    .or_insert_with(Vec::new)
                    .extend(graphics.into_iter().map(|graphic| (style, graphic)));
            }
            let pins = parse_library_pins(unit, name_visible, number_visible);
            if !pins.is_empty() {
                pins_by_unit
                    .entry(unit_number)
                    .or_insert_with(Vec::new)
                    .extend(pins.into_iter().map(|pin| (style, pin)));
            }
        }
        graphics_result.insert(name.to_owned(), graphics_by_unit);
        pins_result.insert(name.to_owned(), pins_by_unit);
    }
    (graphics_result, pins_result)
}

fn parse_library_pins(unit: &Node, name_visible: bool, number_visible: bool) -> Vec<LibraryPin> {
    children(unit, "pin")
        .into_iter()
        .filter_map(|pin| {
            let at_node = child(pin, "at")?;
            let position = point(at_node)?;
            let angle = number(at_node, 3)?.to_radians();
            let length = child(pin, "length").and_then(|n| number(n, 1))?;
            let end = Point::new(
                position.x + length * angle.cos(),
                position.y + length * angle.sin(),
            );
            let name = child(pin, "name").and_then(value).unwrap_or("").to_owned();
            let number = child(pin, "number")
                .and_then(value)
                .unwrap_or("")
                .to_owned();
            let electrical_type = if let Node::List(items) = pin {
                items.get(1).and_then(atom).map(str::to_owned)
            } else {
                None
            };
            let show_name = name_visible && !name.is_empty() && name != "~";
            let show_number = number_visible && !number.is_empty() && number != "~";
            Some(LibraryPin {
                name,
                number,
                electrical_type,
                position,
                end,
                name_visible: show_name,
                number_visible: show_number,
            })
        })
        .collect()
}

fn component_graphics(
    library: &LibraryGraphics,
    lib_id: Option<&str>,
    unit: Option<i64>,
    convert: Option<i64>,
) -> Vec<SymbolGraphic> {
    let Some(units) = lib_id.and_then(|id| library.get(id)) else {
        return Vec::new();
    };
    let selected_unit = unit.unwrap_or(1);
    let selected_style = convert.unwrap_or(1);
    let mut selected = units.get(&0).cloned().unwrap_or_default();
    if selected_unit != 0 {
        if let Some(unit_graphics) = units.get(&selected_unit) {
            selected.extend(unit_graphics.clone());
        } else if selected.is_empty() {
            if let Some((_, fallback)) = units.iter().min_by_key(|(unit, _)| *unit) {
                selected.extend(fallback.clone());
            }
        }
    }
    selected
        .into_iter()
        .filter_map(|(style, graphic)| (style == 0 || style == selected_style).then_some(graphic))
        .collect()
}

fn component_pins(
    library: &LibraryPins,
    lib_id: Option<&str>,
    unit: Option<i64>,
    convert: Option<i64>,
) -> Vec<LibraryPin> {
    let Some(units) = lib_id.and_then(|id| library.get(id)) else {
        return Vec::new();
    };
    let selected_unit = unit.unwrap_or(1);
    let selected_style = convert.unwrap_or(1);
    let mut selected = units.get(&0).cloned().unwrap_or_default();
    if selected_unit != 0 {
        if let Some(unit_pins) = units.get(&selected_unit) {
            selected.extend(unit_pins.clone());
        } else if selected.is_empty() {
            if let Some((_, fallback)) = units.iter().min_by_key(|(unit, _)| *unit) {
                selected.extend(fallback.clone());
            }
        }
    }
    selected
        .into_iter()
        .filter_map(|(style, pin)| (style == 0 || style == selected_style).then_some(pin))
        .collect()
}

fn parse_graphics(unit: &Node) -> Vec<SymbolGraphic> {
    let mut out = Vec::new();
    for primitive in children(unit, "polyline") {
        let points = child(primitive, "pts")
            .map(|pts| {
                children(pts, "xy")
                    .into_iter()
                    .filter_map(|xy| point(xy))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if points.len() >= 2 {
            out.push(SymbolGraphic::Polyline { points });
        }
    }
    for primitive in children(unit, "rectangle") {
        if let (Some(start), Some(end)) = (
            child(primitive, "start").and_then(point),
            child(primitive, "end").and_then(point),
        ) {
            out.push(SymbolGraphic::Rectangle { start, end });
        }
    }
    for primitive in children(unit, "circle") {
        if let Some(center) = child(primitive, "center").and_then(point) {
            let radius = child(primitive, "radius")
                .and_then(|n| number(n, 1))
                .or_else(|| {
                    child(primitive, "end")
                        .and_then(point)
                        .map(|end| (center.x - end.x).hypot(center.y - end.y))
                });
            if let Some(radius) = radius.filter(|radius| *radius > 0.0) {
                out.push(SymbolGraphic::Circle { center, radius });
            }
        }
    }
    for primitive in children(unit, "arc") {
        if let (Some(start), Some(mid), Some(end)) = (
            child(primitive, "start").and_then(point),
            child(primitive, "mid").and_then(point),
            child(primitive, "end").and_then(point),
        ) {
            out.push(SymbolGraphic::Polyline {
                points: arc_points(start, mid, end),
            });
        }
    }
    for pin in children(unit, "pin") {
        if let (Some(at), Some(angle), Some(length)) = (
            child(pin, "at").and_then(point),
            child(pin, "at").and_then(|n| number(n, 3)),
            child(pin, "length").and_then(|n| number(n, 1)),
        ) {
            let angle = angle.to_radians();
            let end = Point::new(at.x + length * angle.cos(), at.y + length * angle.sin());
            out.push(SymbolGraphic::Polyline {
                points: vec![at, end],
            });
        }
    }
    out
}

fn transform_symbol_point(origin: Point, rotation_deg: f64, local: Point) -> Point {
    let angle = rotation_deg.to_radians();
    let (sin, cos) = angle.sin_cos();
    Point::new(
        origin.x + local.x * cos - local.y * sin,
        origin.y - (local.x * sin + local.y * cos),
    )
}

fn arc_points(start: Point, mid: Point, end: Point) -> Vec<Point> {
    let (x1, y1, x2, y2, x3, y3) = (start.x, start.y, mid.x, mid.y, end.x, end.y);
    let d = 2.0 * (x1 * (y2 - y3) + x2 * (y3 - y1) + x3 * (y1 - y2));
    if d.abs() < f64::EPSILON {
        return vec![start, mid, end];
    }
    let c1 = x1 * x1 + y1 * y1;
    let c2 = x2 * x2 + y2 * y2;
    let c3 = x3 * x3 + y3 * y3;
    let cx = (c1 * (y2 - y3) + c2 * (y3 - y1) + c3 * (y1 - y2)) / d;
    let cy = (c1 * (x3 - x2) + c2 * (x1 - x3) + c3 * (x2 - x1)) / d;
    let a1 = (y1 - cy).atan2(x1 - cx);
    let am = (y2 - cy).atan2(x2 - cx);
    let a3 = (y3 - cy).atan2(x3 - cx);
    let tau = std::f64::consts::TAU;
    let ccw = (a3 - a1).rem_euclid(tau);
    let mid_ccw = (am - a1).rem_euclid(tau);
    let sweep = if mid_ccw <= ccw { ccw } else { ccw - tau };
    let radius = (x1 - cx).hypot(y1 - cy);
    let steps = ((sweep.abs() / (std::f64::consts::PI / 12.0)).ceil() as usize).clamp(2, 48);
    (0..=steps)
        .map(|i| {
            let a = a1 + sweep * i as f64 / steps as f64;
            Point::new(cx + radius * a.cos(), cy + radius * a.sin())
        })
        .collect()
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
    let (library_graphics, library_pins) = parse_library(&root);
    let sheet_id = uuid(&root, "root");
    let mut sheet = Sheet {
        id: sheet_id.clone(),
        name: project.name.clone(),
        file: file_name.into(),
        parent: None,
        components: vec![],
        wires: vec![],
        buses: vec![],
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
        "bus",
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
            "bus" => {
                if let Some(pts) = child(rec, "pts") {
                    let xy = children(pts, "xy");
                    if xy.len() >= 2 {
                        if let (Some(start), Some(end)) = (point(xy[0]), point(xy[1])) {
                            sheet.buses.push(Wire {
                                id,
                                start,
                                end,
                                provenance: p,
                            });
                        } else {
                            project.warnings.push(warn(
                                file_name,
                                &id,
                                "KICAD_INVALID_BUS",
                                "Bus endpoint has invalid coordinates.",
                            ));
                        }
                    } else {
                        project.warnings.push(warn(
                            file_name,
                            &id,
                            "KICAD_INVALID_BUS",
                            "Bus has fewer than two points.",
                        ));
                    }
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
                    let rotation_deg = child(rec, "at")
                        .and_then(|node| number(node, 3))
                        .unwrap_or(0.0);
                    let shape = child(rec, "shape").and_then(value).map(str::to_owned);
                    let kind = match kind {
                        "global_label" => LabelKind::Global,
                        "hierarchical_label" => LabelKind::Hierarchical,
                        _ => LabelKind::Local,
                    };
                    sheet.labels.push(Label {
                        id,
                        name,
                        position: at,
                        rotation_deg,
                        shape,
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
                let convert = child(rec, "convert")
                    .and_then(value)
                    .and_then(|s| s.parse().ok());
                let mut property_positions = std::collections::BTreeMap::new();
                let mut hidden_properties = Vec::new();
                for prop in children(rec, "property") {
                    let Node::List(items) = prop else {
                        continue;
                    };
                    let Some(name) = items.get(1).and_then(atom) else {
                        continue;
                    };
                    if let Some(at) = child(prop, "at").and_then(point) {
                        property_positions.insert(name.to_owned(), at);
                    }
                    if child(prop, "hide").and_then(value) == Some("yes") {
                        hidden_properties.push(name.to_owned());
                    }
                }
                let graphics = component_graphics(&library_graphics, lib.as_deref(), unit, convert);
                let pins = component_pins(&library_pins, lib.as_deref(), unit, convert)
                    .into_iter()
                    .enumerate()
                    .map(|(index, pin)| {
                        let pin_id = format!("{id}:pin:{index}");
                        let mut pin_provenance = p.clone();
                        pin_provenance.imported_id = pin_id.clone();
                        pin_provenance.source.source_id = Some(pin_id.clone());
                        Pin {
                            id: pin_id,
                            number: pin.number,
                            name: pin.name,
                            electrical_type: pin.electrical_type,
                            position: transform_symbol_point(at, rotation, pin.position),
                            end: transform_symbol_point(at, rotation, pin.end),
                            name_visible: pin.name_visible,
                            number_visible: pin.number_visible,
                            provenance: pin_provenance,
                        }
                    })
                    .collect();
                if graphics.is_empty() && lib.is_some() {
                    project.warnings.push(ImportWarning {
                        code: "KICAD_SYMBOL_GEOMETRY_UNRESOLVED".into(),
                        message: format!("No supported embedded display geometry was found for component {} ({}).", reference, lib.as_deref().unwrap_or("unknown library symbol")),
                        source: Some(p.clone()),
                    });
                }
                sheet.components.push(Component {
                    id,
                    reference,
                    value: val,
                    library_id: lib,
                    position: at,
                    rotation_deg: rotation,
                    unit,
                    convert,
                    properties: props,
                    property_positions,
                    hidden_properties,
                    graphics,

                    pins,
                    provenance: p,
                });
            }
            _ => {}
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

    #[test]
    fn hotfire_board_import_inventory_regression() {
        let p = import_str(
            include_str!("../../../Hotfire-Board.kicad_sch"),
            "Hotfire-Board.kicad_sch",
        )
        .unwrap();
        let sheet = &p.sheets[0];
        assert_eq!(sheet.components.len(), 470);
        assert_eq!(sheet.wires.len(), 605);
        assert_eq!(sheet.buses.len(), 27);
        assert_eq!(sheet.junctions.len(), 205);
        assert_eq!(sheet.labels.len(), 152);
        for name in ["SW", "BAT_IN", "BAT_FUSE", "ANODE"] {
            let label = sheet
                .labels
                .iter()
                .find(|label| label.name == name && matches!(&label.kind, &LabelKind::Global))
                .unwrap_or_else(|| panic!("global label {name} should be imported"));
            assert!(
                label.shape.is_some(),
                "global label {name} should retain its shape"
            );
            assert_ne!(
                label.rotation_deg, 0.0,
                "global label {name} should retain its orientation"
            );
        }
        assert_eq!(sheet.no_connects.len(), 38);
        assert_eq!(sheet.texts.len(), 10);
        assert!(sheet
            .components
            .iter()
            .all(|component| !component.graphics.is_empty()));
        for reference in ["H1", "H2", "H3", "H4"] {
            let mounting_hole = sheet
                .components
                .iter()
                .find(|component| component.reference == reference)
                .expect("mounting-hole component should import");
            assert!(mounting_hole.graphics.iter().any(|graphic| matches!(
                graphic,
                SymbolGraphic::Circle { radius, .. } if *radius > 0.0
            )));
        }
        let imported_pins: Vec<_> = sheet
            .components
            .iter()
            .flat_map(|component| &component.pins)
            .collect();
        assert!(
            !imported_pins.is_empty(),
            "embedded symbol pins should import"
        );
        assert!(imported_pins
            .iter()
            .any(|pin| pin.name_visible && !pin.name.is_empty()));
        assert!(imported_pins
            .iter()
            .any(|pin| pin.number_visible && !pin.number.is_empty()));
        assert!(!p
            .warnings
            .iter()
            .any(|warning| warning.code == "KICAD_UNSUPPORTED_RECORD"));
    }
}
