//! Simple egui painter renderer: schematic source coordinates are treated as KiCad millimetres.
use egui::{Color32, Pos2, Rect, Stroke, Vec2};
use schematic_model::*;
pub const BACKGROUND: Color32 = Color32::from_rgb(18, 22, 29);
// Text dimensions are schematic millimetres and scale with the drawing zoom.
const LABEL_TEXT_MM: f32 = 1.27;
const COMPONENT_REFERENCE_MM: f32 = 1.27;
const COMPONENT_VALUE_MM: f32 = 1.0;
const GRAPHIC_TEXT_MM: f32 = 1.27;
const PIN_NAME_MM: f32 = 1.0;
const PIN_NUMBER_MM: f32 = 0.9;
pub fn draw(painter: &egui::Painter, rect: Rect, sheet: &Sheet, zoom: f32, pan: Vec2) {
    painter.rect_filled(rect, 0.0, BACKGROUND);
    let scale = zoom.clamp(0.4, 40.0);
    let origin = world_origin(rect, sheet, scale, pan);
    let to_screen = |p: Point| {
        Pos2::new(
            origin.x + (p.x as f32) * scale,
            origin.y + (p.y as f32) * scale,
        )
    };
    // Subtle dot grid, intentionally bounded for very large viewports.
    let spacing = (scale * 2.54).clamp(12.0, 70.0);
    let mut x = rect.left() + (origin.x - rect.left()).rem_euclid(spacing);
    while x < rect.right() {
        let mut y = rect.top() + (origin.y - rect.top()).rem_euclid(spacing);
        while y < rect.bottom() {
            painter.circle_filled(Pos2::new(x, y), 0.8, Color32::from_rgb(43, 51, 63));
            y += spacing;
        }
        x += spacing;
    }
    for bus in &sheet.buses {
        painter.line_segment(
            [to_screen(bus.start), to_screen(bus.end)],
            Stroke::new(3.0_f32, Color32::from_rgb(104, 157, 224)),
        );
    }
    for w in &sheet.wires {
        painter.line_segment(
            [to_screen(w.start), to_screen(w.end)],
            Stroke::new(2.0_f32, Color32::from_rgb(97, 194, 170)),
        );
    }
    for j in &sheet.junctions {
        painter.circle_filled(to_screen(j.position), 3.0, Color32::from_rgb(109, 220, 188));
    }
    for nc in &sheet.no_connects {
        let p = to_screen(nc.position);
        painter.line_segment(
            [p + Vec2::new(-5.0, -5.0), p + Vec2::new(5.0, 5.0)],
            Stroke::new(1.8_f32, Color32::LIGHT_RED),
        );
        painter.line_segment(
            [p + Vec2::new(-5.0, 5.0), p + Vec2::new(5.0, -5.0)],
            Stroke::new(1.8_f32, Color32::LIGHT_RED),
        );
    }
    for c in &sheet.components {
        let p = to_screen(c.position);
        if c.graphics.is_empty() {
            let r = Rect::from_center_size(p, Vec2::new(30.0, 22.0));
            painter.rect_filled(r, 3.0, Color32::from_rgb(38, 49, 63));
            painter.rect_stroke(
                r,
                3.0,
                Stroke::new(1.4_f32, Color32::from_rgb(108, 157, 201)),
                egui::StrokeKind::Inside,
            );
        } else {
            for graphic in &c.graphics {
                match graphic {
                    SymbolGraphic::Polyline { points } => {
                        draw_symbol_polyline(painter, &to_screen, c, points)
                    }
                    SymbolGraphic::Rectangle { start, end } => {
                        let points = [
                            *start,
                            Point::new(end.x, start.y),
                            *end,
                            Point::new(start.x, end.y),
                            *start,
                        ];
                        draw_symbol_polyline(painter, &to_screen, c, &points);
                    }
                    SymbolGraphic::Circle { center, radius } => {
                        let center = to_screen(component_world_point(c, *center));
                        painter.circle_stroke(
                            center,
                            (*radius as f32 * scale).abs(),
                            Stroke::new(1.4_f32, Color32::from_rgb(108, 157, 201)),
                        );
                    }
                }
            }
        }
        for pin in &c.pins {
            painter.line_segment(
                [to_screen(pin.position), to_screen(pin.end)],
                Stroke::new(1.2_f32, Color32::from_rgb(174, 189, 202)),
            );
            let direction = Vec2::new(
                (pin.end.x - pin.position.x) as f32,
                (pin.end.y - pin.position.y) as f32,
            );
            let direction_length = direction.length();
            let direction = if direction_length > 0.0 {
                direction / direction_length
            } else {
                Vec2::new(0.0, 0.0)
            };
            let normal = Vec2::new(-direction.y, direction.x);
            if pin.name_visible && !pin.name.is_empty() && pin.name != "~" {
                let name_pos = to_screen(pin.end) + normal * (scale * 0.5);
                let alignment = if direction.x > 0.5 {
                    egui::Align2::LEFT_CENTER
                } else if direction.x < -0.5 {
                    egui::Align2::RIGHT_CENTER
                } else if direction.y > 0.0 {
                    egui::Align2::CENTER_TOP
                } else {
                    egui::Align2::CENTER_BOTTOM
                };
                painter.text(
                    name_pos,
                    alignment,
                    &pin.name,
                    egui::FontId::proportional(PIN_NAME_MM * scale),
                    Color32::from_rgb(154, 220, 183),
                );
            }
            if pin.number_visible && !pin.number.is_empty() && pin.number != "~" {
                let number_pos =
                    to_screen(pin.position) + direction * (scale * 0.8) + normal * (scale * 0.65);
                painter.text(
                    number_pos,
                    egui::Align2::CENTER_CENTER,
                    &pin.number,
                    egui::FontId::proportional(PIN_NUMBER_MM * scale),
                    Color32::from_rgb(171, 191, 208),
                );
            }
        }
        let reference_pos = c
            .property_positions
            .get("Reference")
            .copied()
            .unwrap_or(Point::new(c.position.x, c.position.y - 4.0));
        let value_pos = c
            .property_positions
            .get("Value")
            .copied()
            .unwrap_or(Point::new(c.position.x, c.position.y + 4.0));
        if !c.hidden_properties.iter().any(|name| name == "Reference") {
            painter.text(
                to_screen(reference_pos),
                egui::Align2::CENTER_CENTER,
                &c.reference,
                egui::FontId::proportional(COMPONENT_REFERENCE_MM * scale),
                Color32::WHITE,
            );
        }
        if !c.hidden_properties.iter().any(|name| name == "Value") {
            painter.text(
                to_screen(value_pos),
                egui::Align2::CENTER_CENTER,
                &c.value,
                egui::FontId::proportional(COMPONENT_VALUE_MM * scale),
                Color32::from_rgb(175, 191, 208),
            );
        }
    }
    // Keep net labels above wires and symbol outlines so their text and flags stay visible.
    for label in &sheet.labels {
        draw_label(painter, &to_screen, label, scale);
    }
    for t in &sheet.texts {
        painter.text(
            to_screen(t.position),
            egui::Align2::LEFT_TOP,
            &t.text,
            egui::FontId::proportional(GRAPHIC_TEXT_MM * scale),
            Color32::from_rgb(205, 213, 224),
        );
    }
}
fn draw_label<F: Fn(Point) -> Pos2>(
    painter: &egui::Painter,
    to_screen: &F,
    label: &Label,
    scale: f32,
) {
    let anchor = to_screen(label.position);
    let color = Color32::from_rgb(255, 208, 135);
    let outline = Color32::from_rgb(244, 205, 101);
    let galley = painter.layout_no_wrap(
        label.name.clone(),
        egui::FontId::proportional(LABEL_TEXT_MM * scale),
        color,
    );
    let text_size = galley.size();
    let is_shaped = label.shape.is_some()
        && matches!(&label.kind, &LabelKind::Global | &LabelKind::Hierarchical);
    let angle = if is_shaped {
        -(label.rotation_deg as f32).to_radians()
    } else {
        0.0
    };
    let (sin, cos) = angle.sin_cos();
    let direction = Vec2::new(cos, sin);
    let normal = Vec2::new(-sin, cos);
    let center = if is_shaped {
        let pointer_length = scale * 0.8;
        let padding = scale * 0.45;
        let length = pointer_length + text_size.x + padding * 2.0;
        let half_width = text_size.y * 0.5 + padding;
        let points = vec![
            anchor,
            anchor + direction * pointer_length + normal * half_width,
            anchor + direction * length + normal * half_width,
            anchor + direction * length - normal * half_width,
            anchor + direction * pointer_length - normal * half_width,
        ];
        painter.add(egui::Shape::closed_line(
            points,
            Stroke::new((scale * 0.14).max(0.6), outline),
        ));
        anchor + direction * (pointer_length + text_size.x * 0.5 + padding)
    } else {
        painter.circle_filled(anchor, (scale * 0.2).max(0.6), outline);
        anchor + direction * (text_size.x * 0.5 + scale * 0.5)
    };
    let half_text = text_size * 0.5;
    let rotated_half = Vec2::new(
        cos * half_text.x - sin * half_text.y,
        sin * half_text.x + cos * half_text.y,
    );
    let text_shape =
        egui::epaint::TextShape::new(center - rotated_half, galley, color).with_angle(angle);
    painter.add(text_shape);
}

fn component_world_point(component: &Component, local: Point) -> Point {
    let angle = component.rotation_deg.to_radians();
    let (sin, cos) = angle.sin_cos();
    let x = local.x * cos - local.y * sin;
    let y_up = local.x * sin + local.y * cos;
    Point::new(component.position.x + x, component.position.y - y_up)
}

fn draw_symbol_polyline<F: Fn(Point) -> Pos2>(
    painter: &egui::Painter,
    to_screen: &F,
    component: &Component,
    points: &[Point],
) {
    for pair in points.windows(2) {
        let start = to_screen(component_world_point(component, pair[0]));
        let end = to_screen(component_world_point(component, pair[1]));
        painter.line_segment(
            [start, end],
            Stroke::new(1.4_f32, Color32::from_rgb(108, 157, 201)),
        );
    }
}

pub fn screen_position(rect: Rect, sheet: &Sheet, zoom: f32, pan: Vec2, p: Point) -> Pos2 {
    let scale = zoom.clamp(0.4, 40.0);
    let origin = world_origin(rect, sheet, scale, pan);
    Pos2::new(
        origin.x + (p.x as f32) * scale,
        origin.y + (p.y as f32) * scale,
    )
}

pub fn component_screen_bounds(
    rect: Rect,
    sheet: &Sheet,
    component: &Component,
    zoom: f32,
    pan: Vec2,
) -> Rect {
    let scale = zoom.clamp(0.4, 40.0);
    let origin = world_origin(rect, sheet, scale, pan);
    let to_screen = |point: Point| {
        Pos2::new(
            origin.x + point.x as f32 * scale,
            origin.y + point.y as f32 * scale,
        )
    };
    if component.graphics.is_empty() {
        return Rect::from_center_size(to_screen(component.position), Vec2::new(30.0, 22.0));
    }
    let mut bounds: Option<Rect> = None;
    let mut include = |point: Pos2| {
        bounds = Some(match bounds {
            Some(r) => r.union(Rect::from_min_max(point, point)),
            None => Rect::from_min_max(point, point),
        });
    };
    for graphic in &component.graphics {
        match graphic {
            SymbolGraphic::Polyline { points } => {
                for point in points {
                    include(to_screen(component_world_point(component, *point)));
                }
            }
            SymbolGraphic::Rectangle { start, end } => {
                for point in [
                    *start,
                    Point::new(end.x, start.y),
                    *end,
                    Point::new(start.x, end.y),
                ] {
                    include(to_screen(component_world_point(component, point)));
                }
            }
            SymbolGraphic::Circle { center, radius } => {
                let p = to_screen(component_world_point(component, *center));
                let r = (*radius as f32 * scale).abs();
                include(p - Vec2::splat(r));
                include(p + Vec2::splat(r));
            }
        }
    }
    bounds
        .unwrap_or_else(|| Rect::from_center_size(to_screen(component.position), Vec2::splat(15.0)))
}

pub fn component_hit_test(
    rect: Rect,
    sheet: &Sheet,
    component: &Component,
    zoom: f32,
    pan: Vec2,
    pos: Pos2,
) -> bool {
    component_screen_bounds(rect, sheet, component, zoom, pan)
        .expand(10.0)
        .contains(pos)
}
fn world_origin(rect: Rect, sheet: &Sheet, scale: f32, pan: Vec2) -> Pos2 {
    let mut min = Point::new(0.0, 0.0);
    let mut max = Point::new(0.0, 0.0);
    let mut add = |p: Point| {
        min.x = min.x.min(p.x);
        min.y = min.y.min(p.y);
        max.x = max.x.max(p.x);
        max.y = max.y.max(p.y);
    };
    for w in sheet.wires.iter().chain(&sheet.buses) {
        add(w.start);
        add(w.end);
    }
    for c in &sheet.components {
        add(c.position);
        for graphic in &c.graphics {
            match graphic {
                SymbolGraphic::Polyline { points } => {
                    for point in points {
                        add(component_world_point(c, *point));
                    }
                }
                SymbolGraphic::Rectangle { start, end } => {
                    for point in [
                        *start,
                        Point::new(end.x, start.y),
                        *end,
                        Point::new(start.x, end.y),
                    ] {
                        add(component_world_point(c, point));
                    }
                }
                SymbolGraphic::Circle { center, radius } => {
                    for point in [
                        Point::new(center.x - radius, center.y),
                        Point::new(center.x + radius, center.y),
                        Point::new(center.x, center.y - radius),
                        Point::new(center.x, center.y + radius),
                    ] {
                        add(component_world_point(c, point));
                    }
                }
            }
        }
        for position in c.property_positions.values() {
            add(*position);
        }
    }
    for l in &sheet.labels {
        add(l.position);
    }
    let center = Pos2::new(
        ((min.x + max.x) * 0.5) as f32,
        ((min.y + max.y) * 0.5) as f32,
    );
    Pos2::new(
        rect.center().x - center.x * scale + pan.x,
        rect.center().y - center.y * scale + pan.y,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn symbol_transform_matches_kicad_y_up_coordinates() {
        let component = Component {
            id: "c".into(),
            reference: "R1".into(),
            value: "10k".into(),
            library_id: None,
            position: Point::new(10.0, 20.0),
            rotation_deg: 0.0,
            unit: Some(1),
            convert: Some(1),
            properties: Default::default(),
            property_positions: Default::default(),
            hidden_properties: vec![],
            graphics: vec![],
            pins: vec![],
            provenance: Provenance::new(SourceFormat::Native, "", "c", &[]),
        };
        assert_eq!(
            component_world_point(&component, Point::new(3.0, -4.0)),
            Point::new(13.0, 24.0)
        );
    }

    #[test]
    fn empty_sheet_draw_bounds_are_finite() {
        let s = Sheet {
            id: "s".into(),
            name: "s".into(),
            file: "".into(),
            parent: None,
            components: vec![],
            wires: vec![],
            buses: vec![],
            junctions: vec![],
            labels: vec![],
            no_connects: vec![],
            texts: vec![],
            provenance: Provenance::new(SourceFormat::Native, "", "s", &[]),
        };
        let origin = world_origin(
            Rect::from_min_size(Pos2::ZERO, Vec2::splat(100.0)),
            &s,
            1.0,
            Vec2::ZERO,
        );
        assert!(origin.x.is_finite() && origin.y.is_finite());
    }
}
