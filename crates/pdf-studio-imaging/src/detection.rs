use crate::filters::{otsu, quantile};
use crate::geometry::cross;
use crate::{ImageError, Point, Quad, RgbaImage, resize};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DetectionOptions {
    pub max_analysis_dimension: u32,
    pub min_area_ratio: f64,
    pub min_confidence: f64,
    /// Inset in analysis pixels to avoid a dark desk fringe in rectified scans.
    pub inset_pixels: f64,
}
impl Default for DetectionOptions {
    fn default() -> Self {
        Self {
            max_analysis_dimension: 960,
            min_area_ratio: 0.08,
            min_confidence: 0.40,
            inset_pixels: 1.0,
        }
    }
}

/// Absence of a reliable page is explicit: a full-frame crop is never reported
/// as a successful detection. Coordinates always refer to the original image.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DocumentDetection {
    pub quad: Option<Quad>,
    pub confidence: f64,
    pub reason: String,
    pub analysis_width: u32,
    pub analysis_height: u32,
}

/// Multi-cue document detection: adaptive edge hysteresis, connected edge and
/// luminance components, convex hull simplification, then edge-support scoring.
/// No neural model or camera calibration is required. It is intentionally
/// conservative on blank/ambiguous scenes; manual corners remain available.
pub fn detect_document(
    image: &RgbaImage,
    options: &DetectionOptions,
) -> Result<DocumentDetection, ImageError> {
    if !(128..=2048).contains(&options.max_analysis_dimension)
        || !options.min_area_ratio.is_finite()
        || !(0.01..=0.8).contains(&options.min_area_ratio)
        || !options.min_confidence.is_finite()
        || !(0.0..=1.0).contains(&options.min_confidence)
        || !options.inset_pixels.is_finite()
        || !(0.0..=8.0).contains(&options.inset_pixels)
    {
        return Err(ImageError::InvalidParameter("document detection options"));
    }
    let scale =
        (options.max_analysis_dimension as f64 / image.width().max(image.height()) as f64).min(1.0);
    let w = (image.width() as f64 * scale).round().max(1.0) as u32;
    let h = (image.height() as f64 * scale).round().max(1.0) as u32;
    let preview = if w != image.width() || h != image.height() {
        resize(image, w, h)?
    } else {
        image.clone()
    };
    let mut result = DocumentDetection {
        quad: None,
        confidence: 0.0,
        reason: "No reliable document boundary found. Adjust the four crop corners manually."
            .into(),
        analysis_width: w,
        analysis_height: h,
    };
    if w < 12 || h < 12 {
        return Ok(result);
    }
    let w = w as usize;
    let h = h as usize;
    let gray = preview.gray();
    let blurred = blur3(&gray, w, h);
    let gradients = sobel(&blurred, w, h);
    let mut candidates = Vec::<(Quad, f64)>::new();
    let edges = connected_edges(&gradients, w, h);
    let mut edge_mask = dilate(&edges, w, h);
    collect_candidates(
        &mut edge_mask,
        w,
        h,
        true,
        &gradients,
        options,
        &mut candidates,
    );
    // Segmentation complements edges when print intersects a page border or
    // when a soft camera shadow fragments the edge graph.
    let mut histogram = [0u64; 256];
    for &v in &blurred {
        histogram[v as usize] += 1;
    }
    let mut thresholds = [
        otsu(&blurred),
        quantile(&histogram, (blurred.len() as f64 * 0.35) as u64),
        quantile(&histogram, (blurred.len() as f64 * 0.70) as u64),
    ];
    thresholds.sort_unstable();
    for (i, &threshold) in thresholds.iter().enumerate() {
        if i > 0 && thresholds[i - 1] == threshold {
            continue;
        }
        for light in [true, false] {
            let mut mask = blurred
                .iter()
                .map(|&v| u8::from(if light { v > threshold } else { v <= threshold }))
                .collect::<Vec<_>>();
            collect_candidates(&mut mask, w, h, false, &gradients, options, &mut candidates);
        }
    }
    if let Some((quad, confidence)) = candidates.into_iter().max_by(|a, b| a.1.total_cmp(&b.1)) {
        result.confidence = confidence;
        if confidence >= options.min_confidence {
            let refined = refine(quad, &gradients, w, h).unwrap_or(quad);
            let refined = inset(refined, options.inset_pixels).unwrap_or(refined);
            let sx = (image.width() - 1) as f64 / (w - 1) as f64;
            let sy = (image.height() - 1) as f64 / (h - 1) as f64;
            result.quad = Some(Quad {
                points: refined.points.map(|p| {
                    Point::new(
                        (p.x * sx).clamp(0.0, (image.width() - 1) as f64),
                        (p.y * sy).clamp(0.0, (image.height() - 1) as f64),
                    )
                }),
            });
            result.reason = if confidence >= 0.75 {
                "Document boundary detected. Review the corners before applying.".into()
            } else {
                "Possible document boundary detected. Review and adjust the corners.".into()
            };
        }
    }
    Ok(result)
}

fn blur3(gray: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = gray.to_vec();
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            let sum = gray[i - w - 1] as u32
                + 2 * gray[i - w] as u32
                + gray[i - w + 1] as u32
                + 2 * gray[i - 1] as u32
                + 4 * gray[i] as u32
                + 2 * gray[i + 1] as u32
                + gray[i + w - 1] as u32
                + 2 * gray[i + w] as u32
                + gray[i + w + 1] as u32;
            out[i] = ((sum + 8) / 16) as u8;
        }
    }
    out
}

fn sobel(gray: &[u8], w: usize, h: usize) -> Vec<f32> {
    let mut out = vec![0.0; w * h];
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            let gx = gray[i - w + 1] as f32 + 2.0 * gray[i + 1] as f32 + gray[i + w + 1] as f32
                - gray[i - w - 1] as f32
                - 2.0 * gray[i - 1] as f32
                - gray[i + w - 1] as f32;
            let gy = gray[i + w - 1] as f32 + 2.0 * gray[i + w] as f32 + gray[i + w + 1] as f32
                - gray[i - w - 1] as f32
                - 2.0 * gray[i - w] as f32
                - gray[i - w + 1] as f32;
            out[i] = gx.hypot(gy);
        }
    }
    out
}

fn connected_edges(magnitude: &[f32], w: usize, h: usize) -> Vec<u8> {
    let mut hist = [0u64; 256];
    let mut count = 0;
    for &v in magnitude {
        if v >= 4.0 {
            hist[(v / 4.0).min(255.0) as usize] += 1;
            count += 1;
        }
    }
    let high = (quantile(&hist, (count as f64 * 0.72) as u64) as f32 * 4.0).clamp(24.0, 160.0);
    let low = high * 0.38;
    let mut edges = vec![0u8; w * h];
    let mut queue = Vec::new();
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            if magnitude[i] >= high {
                edges[i] = 1;
                queue.push(i);
            }
        }
    }
    let mut start = 0;
    while start < queue.len() {
        let i = queue[start];
        start += 1;
        let x = i % w;
        let y = i / w;
        for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
            for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                let j = yy * w + xx;
                if edges[j] == 0 && magnitude[j] >= low {
                    edges[j] = 1;
                    queue.push(j);
                }
            }
        }
    }
    edges
}

fn dilate(input: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0; input.len()];
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            if input[i] != 0 {
                for dy in -1isize..=1 {
                    for dx in -1isize..=1 {
                        out[(i as isize + dy * w as isize + dx) as usize] = 1;
                    }
                }
            }
        }
    }
    out
}

fn collect_candidates(
    mask: &mut [u8],
    w: usize,
    h: usize,
    edge: bool,
    gradients: &[f32],
    options: &DetectionOptions,
    candidates: &mut Vec<(Quad, f64)>,
) {
    let mut queue = Vec::<usize>::new();
    let mut row_min = vec![usize::MAX; h];
    let mut row_max = vec![0usize; h];
    for start in 0..mask.len() {
        if mask[start] == 0 {
            continue;
        }
        queue.clear();
        queue.push(start);
        mask[start] = 0;
        let mut cursor = 0;
        let mut miny = h;
        let mut maxy = 0;
        let mut minx = w;
        let mut maxx = 0;
        while cursor < queue.len() {
            let i = queue[cursor];
            cursor += 1;
            let x = i % w;
            let y = i / w;
            row_min[y] = row_min[y].min(x);
            row_max[y] = row_max[y].max(x);
            miny = miny.min(y);
            maxy = maxy.max(y);
            minx = minx.min(x);
            maxx = maxx.max(x);
            for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let j = yy * w + xx;
                    if mask[j] != 0 {
                        mask[j] = 0;
                        queue.push(j);
                    }
                }
            }
        }
        let count = queue.len();
        let bounds_area = (maxx - minx + 1) * (maxy - miny + 1);
        let useful = count >= if edge { 32 } else { 64 }
            && bounds_area as f64 >= (w * h) as f64 * options.min_area_ratio
            && maxx - minx >= w / 10
            && maxy - miny >= h / 10;
        let mut points = Vec::new();
        for y in miny..=maxy {
            if row_min[y] != usize::MAX {
                if useful {
                    points.push(Point::new(row_min[y] as f64, y as f64));
                    points.push(Point::new(row_max[y] as f64, y as f64));
                }
                row_min[y] = usize::MAX;
                row_max[y] = 0;
            }
        }
        if !useful {
            continue;
        }
        let hull = convex_hull(points);
        if hull.len() < 4 {
            continue;
        }
        let hull_area = polygon_area(&hull);
        if let Some(quad) = simplify_to_quad(hull)
            && let Some(score) =
                score_candidate(quad, hull_area, gradients, w, h, options.min_area_ratio)
        {
            candidates.push((quad, score));
        }
    }
}

fn convex_hull(mut points: Vec<Point>) -> Vec<Point> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let mut lower = Vec::new();
    for &p in &points {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper = Vec::new();
    for &p in points.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

fn polygon_area(points: &[Point]) -> f64 {
    (0..points.len())
        .map(|i| {
            let a = points[i];
            let b = points[(i + 1) % points.len()];
            a.x * b.y - b.x * a.y
        })
        .sum::<f64>()
        .abs()
        * 0.5
}

fn simplify_to_quad(mut points: Vec<Point>) -> Option<Quad> {
    // Remove the convex-hull vertex with the least lost area at each step.
    // This is stable for raster stair steps and does not assume right angles.
    while points.len() > 4 {
        let n = points.len();
        let index = (0..n)
            .min_by(|&a, &b| {
                cross(points[(a + n - 1) % n], points[a], points[(a + 1) % n])
                    .abs()
                    .total_cmp(
                        &cross(points[(b + n - 1) % n], points[b], points[(b + 1) % n]).abs(),
                    )
            })
            .unwrap();
        points.remove(index);
    }
    Quad::ordered(points.try_into().ok()?).ok()
}

fn score_candidate(
    quad: Quad,
    hull_area: f64,
    gradients: &[f32],
    w: usize,
    h: usize,
    min_area: f64,
) -> Option<f64> {
    let area = quad.area();
    let ratio = area / (w * h) as f64;
    if ratio < min_area || ratio > 0.985 || hull_area <= 0.0 || area / hull_area < 0.72 {
        return None;
    }
    let mut support = 0.0;
    let mut intensity = 0.0;
    for side in 0..4 {
        let a = quad.points[side];
        let b = quad.points[(side + 1) % 4];
        if a.distance(b) < 12.0 {
            return None;
        }
        let mut side_support = 0.0;
        for i in 0..48 {
            let t = (i as f64 + 0.5) / 48.0;
            let x = (a.x + (b.x - a.x) * t).round() as i32;
            let y = (a.y + (b.y - a.y) * t).round() as i32;
            let mut peak = 0f32;
            for dy in -3..=3 {
                for dx in -3..=3 {
                    let xx = x + dx;
                    let yy = y + dy;
                    if xx >= 0 && yy >= 0 && xx < w as i32 && yy < h as i32 {
                        peak = peak.max(gradients[yy as usize * w + xx as usize]);
                    }
                }
            }
            side_support += if peak >= 12.0 { 1.0 } else { 0.0 };
            intensity += (peak as f64 / 100.0).min(1.0);
        }
        if side_support / 48.0 < 0.2 {
            return None;
        }
        support += side_support;
    }
    support /= 192.0;
    intensity /= 192.0;
    if support < 0.5 {
        return None;
    }
    Some(
        (0.49 * support + 0.17 * intensity + 0.18 * ratio.sqrt() + 0.16 * (area / hull_area))
            .clamp(0.0, 1.0),
    )
}

fn refine(quad: Quad, gradients: &[f32], w: usize, h: usize) -> Option<Quad> {
    let mut lines = [(0.0, 0.0, 0.0); 4];
    for (side, line) in lines.iter_mut().enumerate() {
        let a = quad.points[side];
        let b = quad.points[(side + 1) % 4];
        let length = a.distance(b);
        let normal = Point::new(-(b.y - a.y) / length, (b.x - a.x) / length);
        let mut samples = Vec::new();
        for i in 0..32 {
            let t = 0.1 + 0.8 * (i as f64 + 0.5) / 32.0;
            let p = Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
            let mut best = (0f32, 0.0);
            for step in -10..=10 {
                let d = step as f64 * 0.5;
                let x = (p.x + normal.x * d).round() as i32;
                let y = (p.y + normal.y * d).round() as i32;
                if x > 0 && y > 0 && x < w as i32 - 1 && y < h as i32 - 1 {
                    let value = gradients[y as usize * w + x as usize];
                    if value > best.0 {
                        best = (value, d);
                    }
                }
            }
            if best.0 > 10.0 {
                samples.push(Point::new(p.x + normal.x * best.1, p.y + normal.y * best.1));
            }
        }
        if samples.len() < 8 {
            return None;
        }
        let n = samples.len() as f64;
        let mx = samples.iter().map(|p| p.x).sum::<f64>() / n;
        let my = samples.iter().map(|p| p.y).sum::<f64>() / n;
        let xx = samples.iter().map(|p| (p.x - mx).powi(2)).sum::<f64>();
        let yy = samples.iter().map(|p| (p.y - my).powi(2)).sum::<f64>();
        let xy = samples.iter().map(|p| (p.x - mx) * (p.y - my)).sum::<f64>();
        let theta = 0.5 * (2.0 * xy).atan2(xx - yy);
        let (s, c) = theta.sin_cos();
        *line = (-s, c, s * mx - c * my);
    }
    let mut points = [Point::default(); 4];
    for i in 0..4 {
        let (a, b, c) = lines[(i + 3) % 4];
        let (d, e, f) = lines[i];
        let det = a * e - b * d;
        if det.abs() < 1e-6 {
            return None;
        }
        points[i] = Point::new(
            ((b * f - c * e) / det).clamp(0.0, (w - 1) as f64),
            ((c * d - a * f) / det).clamp(0.0, (h - 1) as f64),
        );
        if points[i].distance(quad.points[i]) > 12.0 {
            return None;
        }
    }
    let refined = Quad { points };
    refined.validate(w as u32, h as u32).ok()?;
    Some(refined)
}

fn inset(quad: Quad, distance: f64) -> Option<Quad> {
    let lines = std::array::from_fn::<_, 4, _>(|i| {
        let a = quad.points[i];
        let b = quad.points[(i + 1) % 4];
        let length = a.distance(b);
        let nx = -(b.y - a.y) / length;
        let ny = (b.x - a.x) / length;
        (nx, ny, nx * a.x + ny * a.y + distance)
    });
    let mut points = [Point::default(); 4];
    for i in 0..4 {
        let (a, b, c) = lines[(i + 3) % 4];
        let (d, e, f) = lines[i];
        let determinant = a * e - b * d;
        if determinant.abs() < 1e-8 {
            return None;
        }
        points[i] = Point::new((c * e - b * f) / determinant, (a * f - c * d) / determinant);
    }
    Quad::ordered(points).ok()
}
