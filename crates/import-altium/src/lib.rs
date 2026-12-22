//! Altium file sniffing and an intentionally isolated ASCII record importer.
//! Binary OLE/CFB parsing is a separate future backend; it is never misread as text.
use schematic_model::*;
use std::path::Path;
use thiserror::Error;
const MAX_BYTES: usize = 64 * 1024 * 1024;
const CFB_MAGIC: [u8; 8] = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
#[derive(Debug, Error)]
pub enum ImportError {
    #[error("file exceeds the 64 MiB import limit")]
    TooLarge,
    #[error("unrecognized Altium schematic encoding")]
    UnknownFormat,
    #[error("invalid UTF-8 in ASCII Altium file")]
    InvalidText,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Ascii,
    BinaryCfb,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub fields: Vec<(String, String)>,
}
impl Record {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.fields
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }
}
pub fn sniff(bytes: &[u8]) -> Option<Encoding> {
    if bytes.starts_with(&CFB_MAGIC) {
        Some(Encoding::BinaryCfb)
    } else if bytes.starts_with(b"|HEADER=") || bytes.starts_with(b"\xef\xbb\xbf|HEADER=") {
        Some(Encoding::Ascii)
    } else {
        None
    }
}
pub fn import_bytes(bytes: &[u8], file: &str) -> Result<Project, ImportError> {
    if bytes.len() > MAX_BYTES {
        return Err(ImportError::TooLarge);
    }
    match sniff(bytes) {
        Some(Encoding::BinaryCfb) => import_binary_notice(file),
        Some(Encoding::Ascii) => {
            let text = std::str::from_utf8(bytes).map_err(|_| ImportError::InvalidText)?;
            import_ascii(text, file)
        }
        None => Err(ImportError::UnknownFormat),
    }
}
fn import_binary_notice(file: &str) -> Result<Project, ImportError> {
    let mut p = Project::empty(
        Path::new(file)
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or(file),
    );
    p.source_files.push(file.into());
    p.warnings.push(ImportWarning {
        code: "ALTIUM_BINARY_NOT_IMPLEMENTED".into(),
        message: "This file is a binary Compound File (OLE/CFB) Altium schematic. The binary parser is intentionally separate and is not implemented yet; no records were imported.".into(),
        source: None,
    });
    Ok(p)
}
pub fn import_ascii(text: &str, file: &str) -> Result<Project, ImportError> {
    if !text.starts_with("|HEADER=") && !text.starts_with("\u{feff}|HEADER=") {
        return Err(ImportError::UnknownFormat);
    }
    let mut project = Project::empty(
        Path::new(file)
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or(file),
    );
    project.source_files.push(file.into());
    let mut sheet = Sheet {
        id: "altium-root".into(),
        name: project.name.clone(),
        file: file.into(),
        parent: None,
        components: vec![],
        wires: vec![],
        buses: vec![],
        junctions: vec![],
        labels: vec![],
        no_connects: vec![],
        texts: vec![],
        provenance: Provenance::new(SourceFormat::AltiumAscii, file, "root", &[]),
    };
    for (idx, line) in text.lines().enumerate() {
        let line = line.trim_start_matches('\u{feff}').trim();
        if !line.starts_with("|RECORD=") {
            continue;
        }
        let fields = parse_fields(line);
        let record = Record { fields };
        let Some(record_type) = record.get("RECORD") else {
            continue;
        };
        let id = record
            .get("UniqueID")
            .map(str::to_owned)
            .unwrap_or_else(|| format!("record-{idx}"));
        let prov = Provenance::new(SourceFormat::AltiumAscii, file, id.clone(), &[]);
        match record_type {
            // Altium ASCII record type 1 represents a placed component.
            "1" => {
                let x = parse_coord(record.get("Location.X"));
                let y = parse_coord(record.get("Location.Y"));
                let mut props = std::collections::BTreeMap::new();
                for k in ["LibReference", "Designator", "Comment", "Footprint"] {
                    if let Some(v) = record.get(k) {
                        props.insert(k.to_owned(), v.to_owned());
                    }
                }
                let reference = record.get("Designator").unwrap_or("?").to_owned();
                let value = record.get("Comment").unwrap_or("").to_owned();
                sheet.components.push(Component {
                    id: id.clone(),
                    reference,
                    value,
                    library_id: record.get("LibReference").map(str::to_owned),
                    position: Point::new(x, y),
                    rotation_deg: parse_coord(record.get("Rotation")),
                    unit: None,
                    convert: None,
                    properties: props,
                    property_positions: Default::default(),
                    hidden_properties: vec![],
                    graphics: vec![],
                    pins: vec![],
                    provenance: prov,
                });
            }
            _ =>
                project.warnings.push(ImportWarning {
                    code: "ALTIUM_UNSUPPORTED_RECORD".into(),
                    message: format!(
                        "ASCII Altium record type {record_type} was recognized but is not imported yet."
                    ),
                    source: Some(prov),
                }),
        }
    }
    project.sheets.push(sheet);
    Ok(project)
}
fn parse_coord(v: Option<&str>) -> f64 {
    v.and_then(|x| x.trim().parse::<f64>().ok())
        .filter(|x| x.is_finite())
        .unwrap_or(0.0)
}
fn parse_fields(line: &str) -> Vec<(String, String)> {
    let mut result = Vec::new();
    for field in line.split('|').filter(|s| !s.is_empty()) {
        if let Some((k, v)) = field.split_once('=') {
            result.push((k.trim().to_owned(), v.trim().to_owned()));
        }
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects_ascii_and_binary_independently() {
        assert_eq!(sniff(b"|HEADER=foo"), Some(Encoding::Ascii));
        assert_eq!(sniff(&CFB_MAGIC), Some(Encoding::BinaryCfb));
        assert_eq!(sniff(b"garbage"), None);
    }
    #[test]
    fn imports_ascii_component_and_preserves_source() {
        let txt =
            "|HEADER=Protel for Windows - Schematic Capture|\n|RECORD=1|LibReference=Device:R|Designator=R3|Comment=4k7|Location.X=100|Location.Y=200|UniqueID=abc|";
        let p = import_ascii(txt, "demo.SchDoc").unwrap();
        assert_eq!(p.sheets[0].components[0].reference, "R3");
        assert_eq!(
            p.sheets[0].components[0].provenance.source.format,
            SourceFormat::AltiumAscii
        );
    }
    #[test]
    fn checked_in_fixture_imports_and_reports_unknown_records() {
        let p = import_ascii(
            include_str!("../../../fixtures/altium/minimal.SchDoc"),
            "minimal.SchDoc",
        )
        .unwrap();
        assert_eq!(p.sheets[0].components.len(), 2);
        assert!(p
            .warnings
            .iter()
            .any(|w| w.code == "ALTIUM_UNSUPPORTED_RECORD"));
    }
    #[test]
    fn binary_path_never_attempts_utf8() {
        let p = import_bytes(&CFB_MAGIC, "x.SchDoc").unwrap();
        assert_eq!(p.warnings[0].code, "ALTIUM_BINARY_NOT_IMPLEMENTED");
    }
}
