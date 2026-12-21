//! Simple egui painter renderer: schematic source coordinates are treated as KiCad millimetres.
use egui::{Color32, Pos2, Rect, Stroke, Vec2};
use schematic_model::*;
pub const BACKGROUND: Color32 = Color32::from_rgb(18, 22, 29);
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
    for l in &sheet.labels {
        let p = to_screen(l.position);
        painter.circle_filled(p, 2.5, Color32::from_rgb(255, 196, 102));
        painter.text(
            p + Vec2::new(6.0, -8.0),
            egui::Align2::LEFT_BOTTOM,
            &l.name,
            egui::FontId::proportional(13.0),
            Color32::from_rgb(255, 208, 135),
        );
    }
    for c in &sheet.components {
        let p = to_screen(c.position);
        let size = Vec2::new(30.0, 22.0);
        let r = Rect::from_center_size(p, size);
        painter.rect_filled(r, 3.0, Color32::from_rgb(38, 49, 63));
        painter.rect_stroke(
            r,
            3.0,
            Stroke::new(1.4_f32, Color32::from_rgb(108, 157, 201)),
            egui::StrokeKind::Inside,
        );
        painter.text(
            p,
            egui::Align2::CENTER_CENTER,
            &c.reference,
            egui::FontId::proportional(11.0),
            Color32::WHITE,
        );
        painter.text(
            p + Vec2::new(0.0, 17.0),
            egui::Align2::CENTER_TOP,
            &c.value,
            egui::FontId::proportional(10.0),
            Color32::from_rgb(175, 191, 208),
        );
    }
    for t in &sheet.texts {
        painter.text(
            to_screen(t.position),
            egui::Align2::LEFT_TOP,
            &t.text,
            egui::FontId::proportional(12.0),
            Color32::from_rgb(205, 213, 224),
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
fn world_origin(rect: Rect, sheet: &Sheet, scale: f32, pan: Vec2) -> Pos2 {
    let mut min = Point::new(0.0, 0.0);
    let mut max = Point::new(0.0, 0.0);
    let mut add = |p: Point| {
        min.x = min.x.min(p.x);
        min.y = min.y.min(p.y);
        max.x = max.x.max(p.x);
        max.y = max.y.max(p.y);
    };
    for w in &sheet.wires {
        add(w.start);
        add(w.end);
    }
    for c in &sheet.components {
        add(c.position);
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
    fn empty_sheet_draw_bounds_are_finite() {
        let s = Sheet {
            id: "s".into(),
            name: "s".into(),
            file: "".into(),
            parent: None,
            components: vec![],
            wires: vec![],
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
