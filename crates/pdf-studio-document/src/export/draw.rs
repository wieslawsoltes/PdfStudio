use super::font::{FontPlan, FONT_NAME};
use crate::{Annotation, Bounds, OcrWord, PageGeometry, Point};
use pdf_writer::{
    types::{LineCapStyle, LineJoinStyle, TextRenderingMode},
    Content, Name, Str,
};

fn rectangle(content: &mut Content, geometry: &PageGeometry, bounds: Bounds) {
    let p = [
        geometry.point(bounds.x, bounds.y),
        geometry.point(bounds.x + bounds.width, bounds.y),
        geometry.point(bounds.x + bounds.width, bounds.y + bounds.height),
        geometry.point(bounds.x, bounds.y + bounds.height),
    ];
    content.move_to(p[0][0], p[0][1]);
    for point in &p[1..] {
        content.line_to(point[0], point[1]);
    }
    content.close_path();
}

fn orientation(geometry: &PageGeometry) -> ([f32; 2], [f32; 2], f32, f32) {
    let [a, b, c, d, _, _] = geometry.image_matrix;
    let sx = a.hypot(b);
    let sy = c.hypot(d);
    ([a / sx, b / sx], [c / sy, d / sy], sx, sy)
}

pub(crate) fn annotation(
    content: &mut Content,
    geometry: &PageGeometry,
    annotation: &Annotation,
    state: Name<'_>,
    font: &FontPlan,
) {
    content.save_state();
    content.set_parameters(state);
    match annotation {
        Annotation::Text {
            at,
            text,
            size,
            color,
        } => {
            content.set_fill_rgb(color[0], color[1], color[2]);
            let (right, up, _, _) = orientation(geometry);
            let point = geometry.point(at.x, at.y);
            for (line, text) in text.split('\n').enumerate() {
                let text = text.replace('\t', "    ");
                let offset = *size * (1.0 + line as f32 * 1.2);
                let bytes = font.encode(&text);
                content
                    .begin_text()
                    .set_font(FONT_NAME, *size)
                    .set_text_matrix([
                        right[0],
                        right[1],
                        up[0],
                        up[1],
                        point[0] - up[0] * offset,
                        point[1] - up[1] * offset,
                    ])
                    .show(Str(&bytes))
                    .end_text();
            }
        }
        Annotation::Rectangle {
            bounds,
            color,
            width,
            fill,
            ..
        } => {
            content
                .set_stroke_rgb(color[0], color[1], color[2])
                .set_fill_rgb(color[0], color[1], color[2])
                .set_line_width(*width);
            rectangle(content, geometry, *bounds);
            if *fill {
                content.fill_nonzero();
            } else {
                content.stroke();
            }
        }
        Annotation::Highlight { bounds, color, .. } => {
            content.set_fill_rgb(color[0], color[1], color[2]);
            rectangle(content, geometry, *bounds);
            content.fill_nonzero();
        }
        Annotation::Ink {
            points,
            color,
            width,
            ..
        } => stroke(content, geometry, points.iter().copied(), *color, *width),
        Annotation::Line {
            from,
            to,
            color,
            width,
            ..
        } => stroke(content, geometry, [*from, *to].into_iter(), *color, *width),
    }
    content.restore_state();
}

fn stroke(
    content: &mut Content,
    geometry: &PageGeometry,
    points: impl IntoIterator<Item = Point>,
    color: [f32; 3],
    width: f32,
) {
    content
        .set_stroke_rgb(color[0], color[1], color[2])
        .set_line_width(width)
        .set_line_cap(LineCapStyle::RoundCap)
        .set_line_join(LineJoinStyle::RoundJoin);
    for (i, point) in points.into_iter().enumerate() {
        let [x, y] = geometry.point(point.x, point.y);
        if i == 0 {
            content.move_to(x, y);
        } else {
            content.line_to(x, y);
        }
    }
    content.stroke();
}

pub(crate) fn ocr(
    content: &mut Content,
    geometry: &PageGeometry,
    words: &[OcrWord],
    font: &FontPlan,
) {
    let (right, up, sx, sy) = orientation(geometry);
    content.save_state();
    for word in words {
        if word.text.trim().is_empty() {
            continue;
        }
        let bounds = word.bounds;
        let size = bounds.height * sy / 1.2;
        let actual_width = font.width(&word.text, size);
        if actual_width <= 0.0 {
            continue;
        }
        let horizontal_scale = bounds.width * sx / actual_width;
        let point = geometry.point(bounds.x, bounds.y + bounds.height * 0.82);
        let bytes = font.encode(&word.text);
        content
            .begin_text()
            .set_font(FONT_NAME, size)
            .set_text_rendering_mode(TextRenderingMode::Invisible)
            .set_text_matrix([
                right[0] * horizontal_scale,
                right[1] * horizontal_scale,
                up[0],
                up[1],
                point[0],
                point[1],
            ])
            .show(Str(&bytes))
            .end_text();
    }
    content.restore_state();
}

pub(crate) fn page_number(
    content: &mut Content,
    geometry: &PageGeometry,
    index: usize,
    total: usize,
    font: &FontPlan,
) {
    let text = format!("{} / {total}", index + 1);
    let size = 9.0;
    let bytes = font.encode(&text);
    let x = (geometry.width - font.width(&text, size)) * 0.5;
    let y = (geometry.clip[1] * 0.5 - size * 0.3).max(8.0);
    content
        .save_state()
        .set_fill_rgb(0.3, 0.3, 0.3)
        .begin_text()
        .set_font(FONT_NAME, size)
        .set_text_matrix([1.0, 0.0, 0.0, 1.0, x, y])
        .show(Str(&bytes))
        .end_text()
        .restore_state();
}
