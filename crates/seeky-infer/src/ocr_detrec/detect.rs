//! Differentiable-binarization (DB) text detection: page sizing and the
//! post-processing that turns a probability map into line quadrilaterals in
//! reading order (SPEC-0009-R2, R9). Every threshold comes from the manifest's
//! [`DbDetectorSpec`]; the code fixes only the evaluation order.

use seeky_core::{DbDetectorSpec, ResizePolicy};

/// One detected line: corners top-left, top-right, bottom-right, bottom-left,
/// in the coordinates of the bounded page.
pub(crate) type Quad = [[f64; 2]; 4];

/// Round half to even, the reference runtime's rounding rule.
fn round_even(value: f64) -> f64 {
    value.round_ties_even()
}

fn to_multiple(value: f64, multiple: u32) -> usize {
    let multiple = f64::from(multiple.max(1));
    (round_even(value.trunc() / multiple) * multiple).max(0.0) as usize
}

/// Page size after the page bounds: a page above `page_max_side` is scaled
/// down, a page below `page_min_side` scaled up, both to the stride multiple.
/// `None` means the page is used as is; `Some((0, _))` cannot be processed.
pub(crate) fn bounded_page_size(
    width: usize,
    height: usize,
    spec: &DbDetectorSpec,
) -> Option<(usize, usize)> {
    let mut size = None;
    let (mut w, mut h) = (width as f64, height as f64);
    let max_side = f64::from(spec.page_max_side);
    if w.max(h) > max_side {
        let ratio = if h > w { max_side / h } else { max_side / w };
        let next = (
            to_multiple(w * ratio, spec.size_multiple),
            to_multiple(h * ratio, spec.size_multiple),
        );
        size = Some(next);
        (w, h) = (next.0 as f64, next.1 as f64);
    }
    let min_side = f64::from(spec.page_min_side);
    if w.min(h) < min_side && w > 0.0 && h > 0.0 {
        let ratio = if h < w { min_side / h } else { min_side / w };
        size = Some((
            to_multiple(w * ratio, spec.size_multiple),
            to_multiple(h * ratio, spec.size_multiple),
        ));
    }
    size
}

/// Detector input size for a bounded page: the limit side rule of the
/// component's preprocessing (`width` = limit side length), then the stride
/// multiple. `None` when either side rounds to zero.
pub(crate) fn detector_input_size(
    width: usize,
    height: usize,
    limit_side: u32,
    policy: ResizePolicy,
    spec: &DbDetectorSpec,
) -> Option<(usize, usize)> {
    let (w, h) = (width as f64, height as f64);
    let limit = f64::from(limit_side);
    let ratio = match policy {
        ResizePolicy::LongestEdge if w.max(h) > limit => {
            if h > w {
                limit / h
            } else {
                limit / w
            }
        }
        ResizePolicy::ShortestEdge if w.min(h) < limit => {
            if h < w {
                limit / h
            } else {
                limit / w
            }
        }
        _ => 1.0,
    };
    let size = (
        to_multiple(w * ratio, spec.size_multiple),
        to_multiple(h * ratio, spec.size_multiple),
    );
    (size.0 > 0 && size.1 > 0).then_some(size)
}

/// Turn a `map_width` x `map_height` probability map into line quads in the
/// coordinates of a `page_width` x `page_height` page, in reading order.
pub(crate) fn boxes_from_map(
    map: &[f32],
    map_width: usize,
    map_height: usize,
    page_width: usize,
    page_height: usize,
    spec: &DbDetectorSpec,
) -> Vec<Quad> {
    if map_width == 0 || map_height == 0 || map.len() != map_width * map_height {
        return Vec::new();
    }
    let threshold = spec.binarize_threshold;
    let mut mask: Vec<bool> = map.iter().map(|value| *value > threshold).collect();
    if spec.dilate {
        mask = dilate(&mask, map_width, map_height);
    }
    let min_side = f64::from(spec.min_box_side);
    let mut quads = Vec::new();
    for points in regions(&mask, map_width, map_height, spec.max_candidates as usize) {
        let hull = convex_hull(points);
        let Some(rect) = min_area_rect(&hull) else {
            continue;
        };
        if rect.short_side() < min_side {
            continue;
        }
        let corners = mini_box(&rect.corners());
        let score = box_score(map, map_width, map_height, &corners);
        if score < f64::from(spec.box_threshold) {
            continue;
        }
        let grown = rect.unclipped(f64::from(spec.unclip_ratio));
        if grown.short_side() < min_side + 2.0 {
            continue;
        }
        let mut quad = mini_box(&grown.corners());
        for point in &mut quad {
            point[0] = round_even(point[0] / map_width as f64 * page_width as f64)
                .clamp(0.0, page_width as f64);
            point[1] = round_even(point[1] / map_height as f64 * page_height as f64)
                .clamp(0.0, page_height as f64);
        }
        let quad = clip_quad(order_clockwise(quad), page_width, page_height);
        let width = distance(quad[0], quad[1]).trunc();
        let height = distance(quad[0], quad[3]).trunc();
        if width <= 3.0 || height <= 3.0 {
            continue;
        }
        quads.push(quad);
    }
    sort_reading_order(quads, f64::from(spec.line_y_tolerance))
}

/// 2x2 dilation anchored at the kernel's bottom-right cell.
fn dilate(mask: &[bool], width: usize, height: usize) -> Vec<bool> {
    let mut out = vec![false; mask.len()];
    for y in 0..height {
        for x in 0..width {
            let index = y * width + x;
            out[index] = mask[index]
                || (x > 0 && mask[index - 1])
                || (y > 0 && mask[index - width])
                || (x > 0 && y > 0 && mask[index - width - 1]);
        }
    }
    out
}

/// 8-connected regions in raster discovery order, each reduced to its
/// left-most and right-most pixel per row (enough for the convex hull).
fn regions(mask: &[bool], width: usize, height: usize, limit: usize) -> Vec<Vec<(i64, i64)>> {
    let mut seen = vec![false; mask.len()];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..mask.len() {
        if !mask[start] || seen[start] {
            continue;
        }
        if out.len() >= limit {
            break;
        }
        // Per-row extremes: (row, min x, max x), rows found in any order.
        let mut extremes: Vec<(usize, usize, usize)> = Vec::new();
        seen[start] = true;
        stack.push(start);
        while let Some(index) = stack.pop() {
            let (x, y) = (index % width, index / width);
            match extremes.iter_mut().find(|entry| entry.0 == y) {
                Some(entry) => {
                    entry.1 = entry.1.min(x);
                    entry.2 = entry.2.max(x);
                }
                None => extremes.push((y, x, x)),
            }
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                    if nx < 0 || ny < 0 || nx >= width as i64 || ny >= height as i64 {
                        continue;
                    }
                    let next = ny as usize * width + nx as usize;
                    if mask[next] && !seen[next] {
                        seen[next] = true;
                        stack.push(next);
                    }
                }
            }
        }
        extremes.sort_unstable();
        let mut points = Vec::with_capacity(extremes.len() * 2);
        for (y, left, right) in extremes {
            points.push((left as i64, y as i64));
            if right != left {
                points.push((right as i64, y as i64));
            }
        }
        out.push(points);
    }
    out
}

/// Andrew's monotone chain; collinear points dropped, counter-clockwise.
fn convex_hull(mut points: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    points.sort_unstable();
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    fn cross(o: (i64, i64), a: (i64, i64), b: (i64, i64)) -> i64 {
        (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
    }
    let mut hull: Vec<(i64, i64)> = Vec::with_capacity(points.len() * 2);
    for &point in points.iter().chain(points.iter().rev().skip(1)) {
        while hull.len() >= 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], point) <= 0 {
            hull.pop();
        }
        hull.push(point);
    }
    hull.pop();
    hull
}

/// A rotated rectangle: centre, unit axis `u`, and half extents along `u`
/// and its perpendicular.
#[derive(Clone, Copy, Debug)]
struct Rect {
    center: [f64; 2],
    axis: [f64; 2],
    half_u: f64,
    half_v: f64,
}

impl Rect {
    fn short_side(&self) -> f64 {
        (2.0 * self.half_u).min(2.0 * self.half_v)
    }

    fn corners(&self) -> Quad {
        let [ux, uy] = self.axis;
        let (vx, vy) = (-uy, ux);
        let [cx, cy] = self.center;
        let corner = |su: f64, sv: f64| {
            [
                cx + su * self.half_u * ux + sv * self.half_v * vx,
                cy + su * self.half_u * uy + sv * self.half_v * vy,
            ]
        };
        [
            corner(-1.0, -1.0),
            corner(1.0, -1.0),
            corner(1.0, 1.0),
            corner(-1.0, 1.0),
        ]
    }

    /// Grow every side by `area * ratio / perimeter` (a round-joined offset
    /// of a rectangle has exactly this minimum-area bounding rectangle).
    fn unclipped(&self, ratio: f64) -> Self {
        let (w, h) = (2.0 * self.half_u, 2.0 * self.half_v);
        let perimeter = 2.0 * (w + h);
        let grow = if perimeter > 0.0 {
            w * h * ratio / perimeter
        } else {
            0.0
        };
        Self {
            half_u: self.half_u + grow,
            half_v: self.half_v + grow,
            ..*self
        }
    }
}

/// Minimum-area enclosing rectangle by rotating calipers over hull edges;
/// the first minimum wins, so the result is deterministic.
fn min_area_rect(hull: &[(i64, i64)]) -> Option<Rect> {
    let first = *hull.first()?;
    if hull.len() == 1 {
        return Some(Rect {
            center: [first.0 as f64, first.1 as f64],
            axis: [1.0, 0.0],
            half_u: 0.0,
            half_v: 0.0,
        });
    }
    let mut best: Option<(f64, Rect)> = None;
    let count = hull.len();
    let edges = if count == 2 { 1 } else { count };
    for index in 0..edges {
        let a = hull[index];
        let b = hull[(index + 1) % count];
        let (dx, dy) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
        let length = (dx * dx + dy * dy).sqrt();
        if length == 0.0 {
            continue;
        }
        let (ux, uy) = (dx / length, dy / length);
        let (vx, vy) = (-uy, ux);
        let (mut min_u, mut max_u, mut min_v, mut max_v) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for point in hull {
            let (px, py) = (point.0 as f64, point.1 as f64);
            let pu = px * ux + py * uy;
            let pv = px * vx + py * vy;
            min_u = min_u.min(pu);
            max_u = max_u.max(pu);
            min_v = min_v.min(pv);
            max_v = max_v.max(pv);
        }
        let area = (max_u - min_u) * (max_v - min_v);
        if best.as_ref().is_none_or(|(value, _)| area < *value - 1e-9) {
            let (cu, cv) = ((min_u + max_u) / 2.0, (min_v + max_v) / 2.0);
            best = Some((
                area,
                Rect {
                    center: [cu * ux + cv * vx, cu * uy + cv * vy],
                    axis: [ux, uy],
                    half_u: (max_u - min_u) / 2.0,
                    half_v: (max_v - min_v) / 2.0,
                },
            ));
        }
    }
    best.map(|(_, rect)| rect)
}

/// Order rectangle corners as the reference does: by x, then the upper of
/// each side pair first, giving top-left, top-right, bottom-right, bottom-left.
fn mini_box(corners: &Quad) -> Quad {
    let mut points = *corners;
    points.sort_by(|left, right| left[0].total_cmp(&right[0]));
    let (top_left, bottom_left) = if points[1][1] > points[0][1] {
        (points[0], points[1])
    } else {
        (points[1], points[0])
    };
    let (top_right, bottom_right) = if points[3][1] > points[2][1] {
        (points[2], points[3])
    } else {
        (points[3], points[2])
    };
    [top_left, top_right, bottom_right, bottom_left]
}

/// Mean map probability inside the quad, over its clipped bounding box.
fn box_score(map: &[f32], width: usize, height: usize, quad: &Quad) -> f64 {
    let max_x = (width - 1) as f64;
    let max_y = (height - 1) as f64;
    let xs = quad.iter().map(|point| point[0]);
    let ys = quad.iter().map(|point| point[1]);
    let x_min = xs
        .clone()
        .fold(f64::MAX, f64::min)
        .floor()
        .clamp(0.0, max_x);
    let x_max = xs.fold(f64::MIN, f64::max).ceil().clamp(0.0, max_x);
    let y_min = ys
        .clone()
        .fold(f64::MAX, f64::min)
        .floor()
        .clamp(0.0, max_y);
    let y_max = ys.fold(f64::MIN, f64::max).ceil().clamp(0.0, max_y);
    // Vertices relative to the box, truncated to integers like the reference.
    let polygon: Vec<[f64; 2]> = quad
        .iter()
        .map(|point| [(point[0] - x_min).trunc(), (point[1] - y_min).trunc()])
        .collect();
    let (x0, y0) = (x_min as usize, y_min as usize);
    let (box_w, box_h) = ((x_max - x_min) as usize + 1, (y_max - y_min) as usize + 1);
    let (mut sum, mut count) = (0f64, 0usize);
    for row in 0..box_h {
        let Some((left, right)) = scanline_span(&polygon, row as f64) else {
            continue;
        };
        let start = left.ceil().max(0.0) as usize;
        let end = (right.floor() as i64).min(box_w as i64 - 1);
        if end < start as i64 {
            continue;
        }
        for column in start..=end as usize {
            sum += f64::from(map[(y0 + row) * width + x0 + column]);
            count += 1;
        }
    }
    if count == 0 { 0.0 } else { sum / count as f64 }
}

/// Leftmost and rightmost intersection of a horizontal line with the polygon.
fn scanline_span(polygon: &[[f64; 2]], y: f64) -> Option<(f64, f64)> {
    let mut span: Option<(f64, f64)> = None;
    let mut include = |x: f64| {
        span = Some(match span {
            None => (x, x),
            Some((left, right)) => (left.min(x), right.max(x)),
        });
    };
    for index in 0..polygon.len() {
        let [x1, y1] = polygon[index];
        let [x2, y2] = polygon[(index + 1) % polygon.len()];
        if y1 == y2 {
            if y == y1 {
                include(x1);
                include(x2);
            }
        } else if y >= y1.min(y2) && y <= y1.max(y2) {
            include(x1 + (y - y1) * (x2 - x1) / (y2 - y1));
        }
    }
    span
}

/// Top-left, top-right, bottom-right, bottom-left by x then y.
fn order_clockwise(quad: Quad) -> Quad {
    let mut points = quad;
    points.sort_by(|left, right| left[0].total_cmp(&right[0]));
    let mut left = [points[0], points[1]];
    let mut right = [points[2], points[3]];
    left.sort_by(|a, b| a[1].total_cmp(&b[1]));
    right.sort_by(|a, b| a[1].total_cmp(&b[1]));
    [left[0], right[0], right[1], left[1]]
}

fn clip_quad(mut quad: Quad, width: usize, height: usize) -> Quad {
    for point in &mut quad {
        point[0] = point[0].clamp(0.0, (width - 1) as f64).trunc();
        point[1] = point[1].clamp(0.0, (height - 1) as f64).trunc();
    }
    quad
}

pub(crate) fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Stable sort top to bottom; boxes whose top-left y differs from the
/// previous one by less than `tolerance` share a line and are ordered left
/// to right (SPEC-0009-R9: stable line order).
pub(crate) fn sort_reading_order(mut quads: Vec<Quad>, tolerance: f64) -> Vec<Quad> {
    quads.sort_by(|left, right| left[0][1].total_cmp(&right[0][1]));
    let mut line = 0usize;
    let mut keyed: Vec<(usize, Quad)> = Vec::with_capacity(quads.len());
    for (index, quad) in quads.into_iter().enumerate() {
        if index > 0 && quad[0][1] - keyed[index - 1].1[0][1] >= tolerance {
            line += 1;
        }
        keyed.push((line, quad));
    }
    keyed.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then(left.1[0][0].total_cmp(&right.1[0][0]))
    });
    keyed.into_iter().map(|(_, quad)| quad).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn spec() -> DbDetectorSpec {
        DbDetectorSpec {
            page_max_side: 2000,
            page_min_side: 30,
            size_multiple: 32,
            binarize_threshold: 0.2,
            box_threshold: 0.4,
            unclip_ratio: 1.4,
            max_candidates: 3000,
            min_box_side: 3.0,
            dilate: true,
            line_y_tolerance: 10,
            rotate_tall_crop_ratio: 1.5,
        }
    }

    fn quad(x: f64, y: f64) -> Quad {
        [[x, y], [x + 20.0, y], [x + 20.0, y + 8.0], [x, y + 8.0]]
    }

    // SPEC-0009-R9
    #[test]
    fn boxes_sort_top_to_bottom_then_left_to_right_within_a_line() {
        let input = vec![
            quad(100.0, 52.0),
            quad(10.0, 55.0),
            quad(50.0, 10.0),
            quad(5.0, 12.0),
            quad(40.0, 90.0),
        ];
        let sorted = sort_reading_order(input, 10.0);
        let starts: Vec<(f64, f64)> = sorted.iter().map(|q| (q[0][0], q[0][1])).collect();
        assert_eq!(
            starts,
            vec![
                (5.0, 12.0),
                (50.0, 10.0),
                (10.0, 55.0),
                (100.0, 52.0),
                (40.0, 90.0)
            ]
        );
    }

    // SPEC-0009-R9: the order is a pure function of the boxes.
    #[test]
    fn box_order_is_independent_of_input_order() {
        let boxes = vec![
            quad(30.0, 5.0),
            quad(5.0, 7.0),
            quad(5.0, 40.0),
            quad(60.0, 41.0),
        ];
        let mut reversed = boxes.clone();
        reversed.reverse();
        assert_eq!(
            sort_reading_order(boxes, 10.0),
            sort_reading_order(reversed, 10.0)
        );
    }

    fn map_with_bars(
        width: usize,
        height: usize,
        bars: &[(usize, usize, usize, usize)],
    ) -> Vec<f32> {
        let mut map = vec![0.0f32; width * height];
        for &(x0, y0, x1, y1) in bars {
            for y in y0..y1 {
                for x in x0..x1 {
                    map[y * width + x] = 0.9;
                }
            }
        }
        map
    }

    #[test]
    fn two_text_bars_become_two_ordered_lines() {
        let map = map_with_bars(64, 32, &[(4, 20, 40, 26), (4, 4, 50, 10)]);
        let quads = boxes_from_map(&map, 64, 32, 128, 64, &spec());
        assert_eq!(quads.len(), 2);
        // Upper bar first, scaled by 2 to the page, expanded by the unclip.
        assert!(quads[0][0][1] < quads[1][0][1]);
        assert!(quads[0][0][0] < 8.0 && quads[0][1][0] > 100.0);
        for quad in &quads {
            assert!(quad[0][0] <= quad[1][0] && quad[0][1] <= quad[3][1]);
        }
    }

    #[test]
    fn faint_specks_and_empty_maps_yield_no_boxes() {
        assert!(boxes_from_map(&vec![0.0; 64 * 32], 64, 32, 64, 32, &spec()).is_empty());
        // A 2x2 speck is below the minimum box side.
        let speck = map_with_bars(64, 32, &[(10, 10, 12, 12)]);
        assert!(boxes_from_map(&speck, 64, 32, 64, 32, &spec()).is_empty());
        // A region above the binarization threshold but below the box score.
        let mut faint = vec![0.0f32; 64 * 32];
        for y in 5..15 {
            for x in 5..40 {
                faint[y * 64 + x] = 0.25;
            }
        }
        assert!(boxes_from_map(&faint, 64, 32, 64, 32, &spec()).is_empty());
        // A malformed map length is not a panic.
        assert!(boxes_from_map(&[0.5; 3], 64, 32, 64, 32, &spec()).is_empty());
    }

    #[test]
    fn page_bounds_and_detector_sizes_follow_the_recipe() {
        let spec = spec();
        // A4 at 300 dpi is bounded to the 2000 px longest side, stride 32.
        assert_eq!(bounded_page_size(2480, 3508, &spec), Some((1408, 1984)));
        assert_eq!(bounded_page_size(800, 600, &spec), None);
        assert_eq!(bounded_page_size(400, 10, &spec), Some((1216, 32)));
        assert_eq!(
            detector_input_size(1408, 1984, 736, ResizePolicy::ShortestEdge, &spec),
            Some((1408, 1984))
        );
        assert_eq!(
            detector_input_size(300, 100, 736, ResizePolicy::ShortestEdge, &spec),
            Some((2208, 736))
        );
        assert_eq!(
            detector_input_size(1000, 500, 640, ResizePolicy::LongestEdge, &spec),
            Some((640, 320))
        );
        assert_eq!(
            detector_input_size(5, 5, 736, ResizePolicy::LongestEdge, &spec),
            None
        );
    }

    #[test]
    fn min_area_rect_of_a_rotated_square_is_tight() {
        let hull = convex_hull(vec![(0, 5), (5, 0), (10, 5), (5, 10)]);
        let rect = min_area_rect(&hull).expect("rect");
        let side = 2.0 * rect.half_u;
        assert!((side - 50f64.sqrt()).abs() < 1e-9);
        assert!((rect.half_u - rect.half_v).abs() < 1e-9);
    }
}
