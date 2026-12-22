//! Geometry-based wire connectivity. Crossings connect only at endpoints or explicit junctions.
use schematic_model::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use thiserror::Error;
#[derive(Debug, Error)]
pub enum ConnectivityError {
    #[error("invalid coordinate tolerance")]
    InvalidTolerance,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Net {
    pub id: String,
    pub nodes: Vec<Point>,
    pub segments: Vec<ObjectId>,
    pub labels: BTreeSet<String>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Connectivity {
    pub nets: Vec<Net>,
    pub segment_net: HashMap<ObjectId, String>,
    /// Imported component terminal `(component id, pin number)` to canonical net id.
    pub terminal_net: BTreeMap<(ObjectId, String), String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Key(i64, i64);
fn key(p: Point, t: f64) -> Key {
    Key((p.x / t).round() as i64, (p.y / t).round() as i64)
}
#[derive(Default)]
struct Dsu {
    p: Vec<usize>,
    rank: Vec<u8>,
}
impl Dsu {
    fn add(&mut self) -> usize {
        let i = self.p.len();
        self.p.push(i);
        self.rank.push(0);
        i
    }
    fn find(&mut self, x: usize) -> usize {
        if self.p[x] != x {
            self.p[x] = self.find(self.p[x]);
        }
        self.p[x]
    }
    fn union(&mut self, a: usize, b: usize) {
        let (mut a, mut b) = (self.find(a), self.find(b));
        if a == b {
            return;
        }
        if self.rank[a] < self.rank[b] {
            std::mem::swap(&mut a, &mut b);
        }
        self.p[b] = a;
        if self.rank[a] == self.rank[b] {
            self.rank[a] += 1;
        }
    }
}
pub fn build(sheet: &Sheet, tolerance: f64) -> Result<Connectivity, ConnectivityError> {
    if !tolerance.is_finite() || tolerance <= 0.0 {
        return Err(ConnectivityError::InvalidTolerance);
    }
    let mut keys = BTreeMap::<Key, usize>::new();
    let mut points = Vec::<Point>::new();
    let mut dsu = Dsu::default();
    let get =
        |p: Point, keys: &mut BTreeMap<Key, usize>, points: &mut Vec<Point>, dsu: &mut Dsu| {
            let k = key(p, tolerance);
            *keys.entry(k).or_insert_with(|| {
                let i = dsu.add();
                points.push(p);
                i
            })
        };
    for w in &sheet.wires {
        get(w.start, &mut keys, &mut points, &mut dsu);
        get(w.end, &mut keys, &mut points, &mut dsu);
    }
    let mut join_points: Vec<Point> = sheet.junctions.iter().map(|j| j.position).collect();
    join_points.extend(sheet.labels.iter().map(|l| l.position));
    // A pin's imported `position` is the electrical connection point; pin ends are graphic stubs.
    join_points.extend(sheet.components.iter().flat_map(|component| component.pins.iter().map(|pin| pin.position)));
    for p in &join_points {
        get(*p, &mut keys, &mut points, &mut dsu);
    }
    for w in &sheet.wires {
        let a = keys[&key(w.start, tolerance)];
        let b = keys[&key(w.end, tolerance)];
        dsu.union(a, b);
    }
    // A junction/label snaps to every segment it lies on; an unmarked interior crossing stays disconnected.
    for p in join_points {
        let pi = keys[&key(p, tolerance)];
        for w in &sheet.wires {
            if on_segment(p, w.start, w.end, tolerance) {
                let a = keys[&key(w.start, tolerance)];
                let b = keys[&key(w.end, tolerance)];
                dsu.union(pi, a);
                dsu.union(pi, b);
            }
        }
    }
    // Same-sheet labels with identical names declare a shared electrical net.
    let mut named = BTreeMap::<String, usize>::new();
    for label in &sheet.labels {
        let i = keys[&key(label.position, tolerance)];
        if let Some(prev) = named.insert(label.name.trim().to_owned(), i) {
            dsu.union(prev, i);
        }
    }
    let mut groups: BTreeMap<usize, Net> = BTreeMap::new();
    for (i, p) in points.iter().enumerate() {
        let root = dsu.find(i);
        groups
            .entry(root)
            .or_insert_with(|| Net {
                id: format!("net_{}", root),
                nodes: vec![],
                segments: vec![],
                labels: BTreeSet::new(),
            })
            .nodes
            .push(*p);
    }
    for w in &sheet.wires {
        let root = dsu.find(keys[&key(w.start, tolerance)]);
        if let Some(net) = groups.get_mut(&root) {
            net.segments.push(w.id.clone());
        }
    }
    for l in &sheet.labels {
        let root = dsu.find(keys[&key(l.position, tolerance)]);
        if let Some(net) = groups.get_mut(&root) {
            net.labels.insert(l.name.clone());
        }
    }
    let mut nets: Vec<_> = groups.into_values().collect();
    nets.sort_by(|a, b| a.id.cmp(&b.id));
    let mut segment_net = HashMap::new();
    for n in &nets {
        for s in &n.segments {
            segment_net.insert(s.clone(), n.id.clone());
        }
    }
    let mut terminal_net = BTreeMap::new();
    for component in &sheet.components {
        for pin in &component.pins {
            let explicitly_unconnected = sheet.no_connects.iter().any(|marker| {
                (marker.position.x - pin.position.x).hypot(marker.position.y - pin.position.y)
                    <= tolerance
            });
            if explicitly_unconnected {
                continue;
            }
            let root = dsu.find(keys[&key(pin.position, tolerance)]);
            terminal_net.insert(
                (component.id.clone(), pin.number.clone()),
                format!("net_{root}"),
            );
        }
    }
    Ok(Connectivity {
        nets,
        segment_net,
        terminal_net,
    })
}
fn on_segment(p: Point, a: Point, b: Point, t: f64) -> bool {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len2 = dx * dx + dy * dy;
    if len2 == 0.0 {
        return (p.x - a.x).hypot(p.y - a.y) <= t;
    }
    let cross = ((p.x - a.x) * dy - (p.y - a.y) * dx).abs() / len2.sqrt();
    let dot = (p.x - a.x) * dx + (p.y - a.y) * dy;
    cross <= t && dot >= -t && dot <= len2 + t
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CurrentDistribution {
    Tree,
    IndeterminateLoop,
    Disconnected,
}
/// Returns `None` for cycles: ideal-wire loop current is not uniquely defined.
pub fn classify_wire_current(nodes: usize, edges: usize) -> CurrentDistribution {
    if nodes == 0 {
        CurrentDistribution::Disconnected
    } else if edges + 1 == nodes {
        CurrentDistribution::Tree
    } else if edges >= nodes {
        CurrentDistribution::IndeterminateLoop
    } else {
        CurrentDistribution::Disconnected
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample(wires: Vec<Wire>, junctions: Vec<Junction>, labels: Vec<Label>) -> Sheet {
        Sheet {
            id: "s".into(),
            name: "s".into(),
            file: "".into(),
            parent: None,
            components: vec![],
            wires,
            buses: vec![],
            junctions,
            labels,
            no_connects: vec![],
            texts: vec![],
            provenance: Provenance::new(SourceFormat::Native, "", "s", &[]),
        }
    }
    fn wire(id: &str, a: Point, b: Point) -> Wire {
        Wire {
            id: id.into(),
            start: a,
            end: b,
            provenance: Provenance::new(SourceFormat::Native, "", id, &[]),
        }
    }
    #[test]
    fn crossing_only_connects_with_junction() {
        let ws = vec![
            wire("a", Point::new(-1.0, 0.0), Point::new(1.0, 0.0)),
            wire("b", Point::new(0.0, -1.0), Point::new(0.0, 1.0)),
        ];
        let separate = build(&sample(ws.clone(), vec![], vec![]), 0.01).unwrap();
        assert_eq!(separate.nets.len(), 2);
        let connected = build(
            &sample(
                ws,
                vec![Junction {
                    id: "j".into(),
                    position: Point::new(0.0, 0.0),
                    provenance: Provenance::new(SourceFormat::Native, "", "j", &[]),
                }],
                vec![],
            ),
            0.01,
        )
        .unwrap();
        assert_eq!(connected.nets.len(), 1);
    }
    #[test]
    fn labels_join_distinct_wire_segments() {
        let ws = vec![
            wire("a", Point::new(0.0, 0.0), Point::new(1.0, 0.0)),
            wire("b", Point::new(5.0, 0.0), Point::new(6.0, 0.0)),
        ];
        let mut s = sample(ws, vec![], vec![]);
        for x in [0.0, 5.0] {
            s.labels.push(Label {
                id: format!("l{x}"),
                name: "VCC".into(),
                position: Point::new(x, 0.0),
                rotation_deg: 0.0,
                shape: None,
                kind: LabelKind::Global,
                provenance: Provenance::new(SourceFormat::Native, "", "l", &[]),
            });
        }
        assert_eq!(build(&s, 0.01).unwrap().nets.len(), 1);
    }
    #[test]
    fn maps_imported_component_pins_to_intersecting_wire_nets() {
        let mut sheet = sample(vec![wire("w1", Point::new(0.0, 0.0), Point::new(2.0, 0.0))], vec![], vec![]);
        let provenance = Provenance::new(SourceFormat::Native, "", "R1", &[]);
        sheet.components.push(Component {
            id: "R1-id".into(), reference: "R1".into(), value: "1k".into(),
            library_id: None, position: Point::new(1.0, 1.0), rotation_deg: 0.0,
            unit: None, convert: None, properties: BTreeMap::new(), property_positions: BTreeMap::new(),
            hidden_properties: vec![], graphics: vec![],
            pins: vec![Pin {
                id: "p1".into(), number: "1".into(), name: "A".into(), electrical_type: None,
                position: Point::new(1.0, 0.0), end: Point::new(1.0, 0.5),
                name_visible: true, number_visible: true, provenance: provenance.clone(),
            }], provenance,
        });
        let built = build(&sheet, 0.01).unwrap();
        let terminal_key = ("R1-id".to_owned(), "1".to_owned());
        assert_eq!(built.terminal_net[&terminal_key], built.segment_net["w1"]);
    }

    #[test]
    fn loop_current_is_never_guessed() {
        assert_eq!(
            classify_wire_current(3, 3),
            CurrentDistribution::IndeterminateLoop
        );
    }
}
