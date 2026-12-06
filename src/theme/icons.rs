// Crisp vector icons painted with `egui::Painter`.
//
// NodCode never relies on Unicode glyphs for chrome: every icon below is drawn
// from lines, circles and polygons, so it renders identically regardless of the
// installed fonts.
use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};

/// Icon shapes used across the IDE chrome.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Explorer,
    Canvas,
    Terminal,
    Gear,
    Search,
    Save,
    Close,
    ChevronLeft,
    ChevronRight,
    ChevronUp,
    ChevronDown,
    Folder,
    File,
    Play,
    Check,
    Chart,
    Harness,
}

/// Paints one icon centred on `center` inside a `size` square.
pub fn paint(painter: &Painter, center: Pos2, size: f32, color: Color32, icon: Icon) {
    let half = size.max(4.0) * 0.5;
    let stroke = Stroke::new((size * 0.11).clamp(1.1, 1.8), color);
    let point = |x: f32, y: f32| Pos2::new(center.x + x * half, center.y + y * half);

    match icon {
        Icon::Search => {
            painter.circle_stroke(point(-0.16, -0.16), half * 0.56, stroke);
            painter.line_segment([point(0.24, 0.24), point(0.72, 0.72)], stroke);
        }
        Icon::Save => {
            let body = Rect::from_center_size(center, Vec2::splat(half * 1.42));
            painter.rect_stroke(body, CornerRadius::same(1), stroke, StrokeKind::Inside);
            painter.rect_filled(
                Rect::from_min_max(point(-0.28, -0.66), point(0.22, -0.22)),
                CornerRadius::ZERO,
                color,
            );
            painter.rect_stroke(
                Rect::from_min_max(point(-0.34, 0.14), point(0.34, 0.66)),
                CornerRadius::same(1),
                stroke,
                StrokeKind::Inside,
            );
        }
        Icon::Close => {
            painter.line_segment([point(-0.5, -0.5), point(0.5, 0.5)], stroke);
            painter.line_segment([point(0.5, -0.5), point(-0.5, 0.5)], stroke);
        }
        Icon::ChevronLeft => {
            painter.line_segment([point(0.28, -0.48), point(-0.24, 0.0)], stroke);
            painter.line_segment([point(-0.24, 0.0), point(0.28, 0.48)], stroke);
        }
        Icon::ChevronRight => {
            painter.line_segment([point(-0.28, -0.48), point(0.24, 0.0)], stroke);
            painter.line_segment([point(0.24, 0.0), point(-0.28, 0.48)], stroke);
        }
        Icon::ChevronUp => {
            painter.line_segment([point(-0.48, 0.24), point(0.0, -0.24)], stroke);
            painter.line_segment([point(0.0, -0.24), point(0.48, 0.24)], stroke);
        }
        Icon::ChevronDown => {
            painter.line_segment([point(-0.48, -0.24), point(0.0, 0.24)], stroke);
            painter.line_segment([point(0.0, 0.24), point(0.48, -0.24)], stroke);
        }
        Icon::Folder => {
            let outline = vec![
                point(-0.72, -0.32),
                point(-0.30, -0.32),
                point(-0.18, -0.54),
                point(0.20, -0.54),
                point(0.30, -0.32),
                point(0.72, -0.32),
                point(0.72, 0.56),
                point(-0.72, 0.56),
            ];
            painter.add(Shape::closed_line(outline, stroke));
        }
        Icon::File => {
            let outline = vec![
                point(-0.50, -0.72),
                point(0.16, -0.72),
                point(0.50, -0.36),
                point(0.50, 0.72),
                point(-0.50, 0.72),
            ];
            painter.add(Shape::closed_line(outline, stroke));
            painter.line_segment([point(0.16, -0.72), point(0.16, -0.36)], stroke);
            painter.line_segment([point(0.16, -0.36), point(0.50, -0.36)], stroke);
            painter.line_segment([point(-0.26, 0.16), point(0.26, 0.16)], stroke);
            painter.line_segment([point(-0.26, 0.42), point(0.26, 0.42)], stroke);
        }
        Icon::Play => {
            painter.add(Shape::convex_polygon(
                vec![point(-0.34, -0.55), point(0.55, 0.0), point(-0.34, 0.55)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Check => {
            painter.line_segment([point(-0.52, 0.02), point(-0.12, 0.42)], stroke);
            painter.line_segment([point(-0.12, 0.42), point(0.56, -0.46)], stroke);
        }
        Icon::Terminal => {
            let body = Rect::from_center_size(center, Vec2::splat(half * 1.5));
            painter.rect_stroke(
                body,
                CornerRadius::same(2),
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment([point(-0.42, -0.22), point(-0.14, 0.0)], stroke);
            painter.line_segment([point(-0.14, 0.0), point(-0.42, 0.22)], stroke);
            painter.line_segment([point(0.04, 0.26), point(0.44, 0.26)], stroke);
        }
        Icon::Canvas => {
            let top_left = point(-0.52, -0.38);
            let top_right = point(0.52, -0.38);
            let bottom = point(0.0, 0.52);
            painter.line_segment([top_left, top_right], stroke);
            painter.line_segment([top_left, bottom], stroke);
            painter.line_segment([top_right, bottom], stroke);
            painter.circle_filled(top_left, half * 0.16, color);
            painter.circle_filled(top_right, half * 0.16, color);
            painter.circle_filled(bottom, half * 0.16, color);
        }
        Icon::Explorer => {
            let body = Rect::from_center_size(center, Vec2::new(half * 1.5, half * 1.4));
            painter.rect_stroke(
                body,
                CornerRadius::same(1),
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment([point(-0.30, -0.30), point(0.14, -0.30)], stroke);
            painter.line_segment([point(-0.30, 0.0), point(0.30, 0.0)], stroke);
            painter.line_segment([point(-0.30, 0.30), point(0.14, 0.30)], stroke);
        }
        Icon::Gear => {
            painter.circle_stroke(center, half * 0.34, stroke);
            for index in 0..8 {
                let angle = index as f32 * std::f32::consts::TAU / 8.0;
                let direction = Vec2::new(angle.cos(), angle.sin());
                let inner = center + direction * (half * 0.56);
                let outer = center + direction * (half * 0.82);
                painter.line_segment([inner, outer], Stroke::new(stroke.width * 1.5, color));
            }
        }
        Icon::Chart => {
            // Axis lines.
            painter.line_segment([point(-0.60, -0.62), point(-0.60, 0.62)], stroke);
            painter.line_segment([point(-0.60, 0.62), point(0.64, 0.62)], stroke);
            // Three activity bars.
            let bars = [(-0.42_f32, 0.42_f32), (-0.10, 0.86), (0.22, 0.62)];
            for (left, height) in bars {
                painter.rect_filled(
                    Rect::from_min_max(
                        point(left, 0.62 - height),
                        point(left + 0.16, 0.62),
                    ),
                    CornerRadius::same(0),
                    color,
                );
            }
            // Growth curve over the bars.
            let curve = vec![
                point(-0.52, 0.30),
                point(-0.20, 0.02),
                point(0.06, 0.20),
                point(0.58, -0.44),
            ];
            painter.add(Shape::line(curve, Stroke::new(stroke.width, color)));
            painter.circle_filled(point(0.58, -0.44), stroke.width * 0.9, color);
        }
        Icon::Harness => {
            // Chat bubble with a local-model spark.
            let body = Rect::from_min_max(point(-0.66, -0.46), point(0.58, 0.30));
            painter.rect_stroke(
                body,
                CornerRadius::same(3),
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment([point(-0.22, 0.30), point(-0.34, 0.66)], stroke);
            painter.line_segment([point(-0.34, 0.66), point(0.08, 0.30)], stroke);
            painter.line_segment([point(-0.34, -0.12), point(-0.08, -0.12)], stroke);
            painter.line_segment([point(0.04, -0.12), point(0.28, -0.12)], stroke);
            // Spark above the bubble.
            painter.line_segment([point(0.44, -0.74), point(0.44, -0.42)], stroke);
            painter.line_segment([point(0.28, -0.58), point(0.60, -0.58)], stroke);
        }
    }
}
