//! Turn jittery polylines (freehand strokes, traced outlines, DXF
//! polylines) into a few smooth cubic Bézier curves:
//!
//! 1. drop near-duplicate points,
//! 2. split at sharp corners, so they stay corners,
//! 3. fit each piece with cubics by least squares, splitting a piece at its
//!    worst point until every curve stays within the tolerance.
//!
//! Where a curve meets nothing (the stroke's ends, a corner) its handle is
//! solved for freely. Only where two fitted curves meet is the direction
//! pinned, so they join smoothly, and that direction is taken from the
//! curve already fitted there, not from the jittery points.

use kurbo::{BezPath, PathEl, Point, Vec2};

use super::path;

/// A turn sharper than this (between the directions into and out of a
/// point, measured over a short window) is kept as a corner.
pub const CORNER_ANGLE_DEG: f64 = 60.0;
const MAX_REPARAMETERIZE: usize = 12;
/// Jitter is averaged out over this many tolerances of arc length on each
/// side of a point (see `denoise`).
const DENOISE_REACH: f64 = 2.0;
const MAX_DEPTH: usize = 40;
/// A fit further off than this many tolerances says nothing about the
/// direction of the points (see `fit`).
const BAD_FIT_TOLERANCES: f64 = 10.0;
/// How far around a point (in tolerances of arc length) its direction is
/// measured.
const SEAM_REACH_TOLERANCES: f64 = 30.0;
/// Flattening of curved input before refitting, in mm.
const INPUT_FLATTEN_TOLERANCE: f64 = 0.01;

pub type Cubic = [Point; 4];

fn normalized(v: Vec2) -> Vec2 {
    let length = v.hypot();
    if length > 0.0 { v / length } else { Vec2::ZERO }
}

// -- preparing the points -------------------------------------------------------

/// Drop points closer than `min_distance` to the previously kept one,
/// keeping the very last point so the stroke still ends where it did.
fn dedupe(points: &[Point], min_distance: f64) -> Vec<Point> {
    let Some(first) = points.first() else {
        return Vec::new();
    };
    let mut kept = vec![*first];
    for p in &points[1..] {
        if (*p - *kept.last().unwrap()).hypot() >= min_distance {
            kept.push(*p);
        }
    }
    let last = *points.last().unwrap();
    if last != *kept.last().unwrap() {
        if kept.len() > 1 {
            *kept.last_mut().unwrap() = last;
        } else {
            kept.push(last);
        }
    }
    kept
}

/// 1 - cos of the turn at points[i], directions measured over about
/// `window` of arc length (so jitter doesn't look like a corner).
/// 0 = straight, 2 = reversal.
fn turn_at(points: &[Point], i: usize, window: f64) -> f64 {
    let n = points.len();
    let mut before = i;
    while before > 0 && (points[i] - points[before]).hypot() < window {
        before -= 1;
    }
    let mut after = i;
    while after < n - 1 && (points[after] - points[i]).hypot() < window {
        after += 1;
    }
    let incoming = normalized(points[i] - points[before]);
    let outgoing = normalized(points[after] - points[i]);
    if incoming == Vec2::ZERO || outgoing == Vec2::ZERO {
        return 0.0;
    }
    1.0 - incoming.dot(outgoing)
}

fn corner_indices(points: &[Point], window: f64) -> Vec<usize> {
    let limit = 1.0 - CORNER_ANGLE_DEG.to_radians().cos();
    let mut corners: Vec<usize> = Vec::new();
    for i in 1..points.len().saturating_sub(1) {
        let turn = turn_at(points, i, window);
        if turn <= limit {
            continue;
        }
        // One corner smeared over neighbouring points: keep the sharpest.
        match corners.last_mut() {
            Some(last) if (points[i] - points[*last]).hypot() < window => {
                if turn > turn_at(points, *last, window) {
                    *last = i;
                }
            }
            _ => corners.push(i),
        }
    }
    corners
}

/// Average each point with its neighbours within `reach` of arc length on
/// either side; the end points stay put. Precise input whose points are
/// further apart than `reach` is left unchanged.
fn denoise(points: &[Point], reach: f64) -> Vec<Point> {
    let n = points.len();
    if n < 3 || reach <= 0.0 {
        return points.to_vec();
    }
    let mut arc = vec![0.0];
    for pair in points.windows(2) {
        arc.push(arc.last().unwrap() + (pair[1] - pair[0]).hypot());
    }
    let mut result = vec![points[0]];
    let (mut low, mut high) = (0usize, 0usize);
    for i in 1..n - 1 {
        // Symmetric window, shrunk near the ends so they don't drag the
        // average sideways.
        let r = reach.min(arc[i] - arc[0]).min(arc[n - 1] - arc[i]);
        while arc[low] < arc[i] - r {
            low += 1;
        }
        high = high.max(i);
        while high + 1 < n && arc[high + 1] <= arc[i] + r {
            high += 1;
        }
        let window = &points[low..=high];
        let sum = window.iter().fold(Vec2::ZERO, |acc, p| acc + p.to_vec2());
        result.push((sum / window.len() as f64).to_point());
    }
    result.push(points[n - 1]);
    result
}

// -- Bézier evaluation ------------------------------------------------------------

fn bezier(c: &Cubic, t: f64) -> Point {
    let mt = 1.0 - t;
    let (a, b, cc, d) = (mt * mt * mt, 3.0 * mt * mt * t, 3.0 * mt * t * t, t * t * t);
    (c[0].to_vec2() * a + c[1].to_vec2() * b + c[2].to_vec2() * cc + c[3].to_vec2() * d).to_point()
}

fn bezier_d1(c: &Cubic, t: f64) -> Vec2 {
    let mt = 1.0 - t;
    (c[1] - c[0]) * (3.0 * mt * mt) + (c[2] - c[1]) * (6.0 * mt * t) + (c[3] - c[2]) * (3.0 * t * t)
}

fn bezier_d2(c: &Cubic, t: f64) -> Vec2 {
    let first = c[2].to_vec2() - c[1].to_vec2() * 2.0 + c[0].to_vec2();
    let second = c[3].to_vec2() - c[2].to_vec2() * 2.0 + c[1].to_vec2();
    first * (6.0 * (1.0 - t)) + second * (6.0 * t)
}

// -- fitting ---------------------------------------------------------------------

/// Initial curve parameter per point: its share of the arc length.
fn chord_parameters(points: &[Point]) -> Vec<f64> {
    let mut distances = vec![0.0];
    for pair in points.windows(2) {
        distances.push(distances.last().unwrap() + (pair[1] - pair[0]).hypot());
    }
    let total = *distances.last().unwrap();
    if total <= 0.0 {
        let n = (points.len() - 1) as f64;
        return (0..points.len()).map(|i| i as f64 / n).collect();
    }
    distances.into_iter().map(|d| d / total).collect()
}

/// Least squares via the normal equations; None if (nearly) singular.
fn least_squares(columns: &[Vec<f64>], rhs: &[f64]) -> Option<Vec<f64>> {
    let k = columns.len();
    let mut m = vec![vec![0.0; k + 1]; k];
    for i in 0..k {
        for j in 0..k {
            m[i][j] = columns[i].iter().zip(&columns[j]).map(|(a, b)| a * b).sum();
        }
        m[i][k] = columns[i].iter().zip(rhs).map(|(a, b)| a * b).sum();
    }
    let scale = (0..k).map(|i| m[i][i].abs()).fold(0.0, f64::max);
    if scale == 0.0 {
        return None;
    }
    for col in 0..k {
        let pivot = (col..k).max_by(|&a, &b| m[a][col].abs().total_cmp(&m[b][col].abs()))?;
        if m[pivot][col].abs() <= 1e-12 * scale {
            return None;
        }
        m.swap(col, pivot);
        for row in 0..k {
            if row != col {
                let factor = m[row][col] / m[col][col];
                let pivot_row = m[col].clone();
                for (cell, pivot_cell) in m[row].iter_mut().zip(pivot_row).skip(col) {
                    *cell -= factor * pivot_cell;
                }
            }
        }
    }
    let solution: Vec<f64> = (0..k).map(|i| m[i][k] / m[i][i]).collect();
    solution.iter().all(|v| v.is_finite()).then_some(solution)
}

/// Least-squares cubic through both end points. An end with a tangent
/// gets its handle along it (only the length is solved for); an end with
/// None gets a free handle.
fn generate_bezier(
    points: &[Point],
    params: &[f64],
    tan_start: Option<Vec2>,
    tan_end: Option<Vec2>,
) -> Cubic {
    let (first, last) = (points[0], *points.last().unwrap());
    let n = points.len();
    let b = |t: f64| {
        let mt = 1.0 - t;
        (mt * mt * mt, 3.0 * mt * mt * t, 3.0 * mt * t * t, t * t * t)
    };
    let mut target: Vec<Vec2> = points
        .iter()
        .zip(params)
        .map(|(p, &t)| {
            let (b0, _, _, b3) = b(t);
            p.to_vec2() - first.to_vec2() * b0 - last.to_vec2() * b3
        })
        .collect();
    let b1: Vec<f64> = params.iter().map(|&t| b(t).1).collect();
    let b2: Vec<f64> = params.iter().map(|&t| b(t).2).collect();
    let zeros = vec![0.0; n];
    let concat = |x: &[f64], y: &[f64]| [x, y].concat();

    // Each column: x rows then y rows.
    let mut columns: Vec<Vec<f64>> = Vec::new();
    match tan_start {
        None => {
            columns.push(concat(&b1, &zeros));
            columns.push(concat(&zeros, &b1));
        }
        Some(t) => {
            let xs: Vec<f64> = b1.iter().map(|v| v * t.x).collect();
            let ys: Vec<f64> = b1.iter().map(|v| v * t.y).collect();
            columns.push(concat(&xs, &ys));
            for (target, w) in target.iter_mut().zip(&b1) {
                *target -= first.to_vec2() * *w;
            }
        }
    }
    match tan_end {
        None => {
            columns.push(concat(&b2, &zeros));
            columns.push(concat(&zeros, &b2));
        }
        Some(t) => {
            let xs: Vec<f64> = b2.iter().map(|v| v * t.x).collect();
            let ys: Vec<f64> = b2.iter().map(|v| v * t.y).collect();
            columns.push(concat(&xs, &ys));
            for (target, w) in target.iter_mut().zip(&b2) {
                *target -= last.to_vec2() * *w;
            }
        }
    }
    let rhs: Vec<f64> = target
        .iter()
        .map(|v| v.x)
        .chain(target.iter().map(|v| v.y))
        .collect();
    let chord = (last - first).hypot();
    let fallback_start =
        || first + tan_start.unwrap_or_else(|| normalized(last - first)) * (chord / 3.0);
    let fallback_end =
        || last + tan_end.unwrap_or_else(|| normalized(first - last)) * (chord / 3.0);

    let Some(values) = least_squares(&columns, &rhs) else {
        return [first, fallback_start(), fallback_end(), last];
    };
    let mut values = values.into_iter();
    let c1 = match tan_start {
        None => Point::new(values.next().unwrap(), values.next().unwrap()),
        Some(t) => {
            let alpha = values.next().unwrap();
            // A backwards or vanishing handle along a pinned tangent would
            // make a cusp; use the usual third of the chord instead.
            if alpha > 1e-6 * chord {
                first + t * alpha
            } else {
                fallback_start()
            }
        }
    };
    let c2 = match tan_end {
        None => Point::new(values.next().unwrap(), values.next().unwrap()),
        Some(t) => {
            let alpha = values.next().unwrap();
            if alpha > 1e-6 * chord {
                last + t * alpha
            } else {
                fallback_end()
            }
        }
    };
    [first, c1, c2, last]
}

fn max_error(points: &[Point], ctrl: &Cubic, params: &[f64]) -> (f64, usize) {
    let (mut worst, mut worst_index) = (0.0, points.len() / 2);
    for (i, (p, &t)) in points.iter().zip(params).enumerate() {
        let distance = (bezier(ctrl, t) - *p).hypot();
        if distance > worst {
            worst = distance;
            worst_index = i;
        }
    }
    (worst, worst_index)
}

/// One Newton step per point towards the parameter of the closest point
/// on the curve.
fn reparameterize(points: &[Point], ctrl: &Cubic, params: &[f64]) -> Vec<f64> {
    let mut result: Vec<f64> = points
        .iter()
        .zip(params)
        .map(|(p, &t)| {
            let diff = bezier(ctrl, t) - *p;
            let (d1, d2) = (bezier_d1(ctrl, t), bezier_d2(ctrl, t));
            let denominator = d1.dot(d1) + diff.dot(d2);
            let t = if denominator.abs() > 1e-12 {
                t - diff.dot(d1) / denominator
            } else {
                t
            };
            t.clamp(0.0, 1.0)
        })
        .collect();
    // Keep the parameters in order; Newton can swap neighbours on tight bends.
    for i in 1..result.len() {
        result[i] = result[i].max(result[i - 1]);
    }
    result
}

/// Append cubics for `points` to `out`. `tan_start` points from the first
/// point into the curve; `tan_end` from the last point back into it.
fn fit(
    points: &[Point],
    tan_start: Option<Vec2>,
    tan_end: Option<Vec2>,
    tolerance: f64,
    out: &mut Vec<Cubic>,
    depth: usize,
) {
    if points.len() == 2 {
        let third = (points[1] - points[0]).hypot() / 3.0;
        let forward = normalized(points[1] - points[0]);
        let start_dir = tan_start.unwrap_or(forward);
        let end_dir = tan_end.unwrap_or(-forward);
        out.push([
            points[0],
            points[0] + start_dir * third,
            points[1] + end_dir * third,
            points[1],
        ]);
        return;
    }
    let mut params = chord_parameters(points);
    let mut ctrl = generate_bezier(points, &params, tan_start, tan_end);
    let (mut error, mut split) = max_error(points, &ctrl, &params);
    if error > tolerance {
        for _ in 0..MAX_REPARAMETERIZE {
            params = reparameterize(points, &ctrl, &params);
            ctrl = generate_bezier(points, &params, tan_start, tan_end);
            (error, split) = max_error(points, &ctrl, &params);
            if error <= tolerance {
                break;
            }
        }
    }
    if error <= tolerance || depth >= MAX_DEPTH || points.len() < 4 {
        out.push(ctrl);
        return;
    }
    let split = split.clamp(1, points.len() - 2);
    // Both halves leave the split point in the same direction, taken from
    // the (smooth) curve just fitted rather than the noisy neighbours --
    // unless that curve is nowhere near the points (a whole closed
    // outline in one cubic), when its direction is arbitrary and a local
    // fit around the split point is used instead.
    let mut direction = if error <= BAD_FIT_TOLERANCES * tolerance {
        normalized(bezier_d1(&ctrl, params[split]))
    } else {
        local_direction(points, split, tolerance * SEAM_REACH_TOLERANCES).unwrap_or(Vec2::ZERO)
    };
    if direction == Vec2::ZERO {
        direction = normalized(points[split + 1] - points[split - 1]);
    }
    fit(
        &points[..=split],
        tan_start,
        Some(-direction),
        tolerance,
        out,
        depth + 1,
    );
    fit(
        &points[split..],
        Some(direction),
        tan_end,
        tolerance,
        out,
        depth + 1,
    );
}

/// The direction of the points through points[index], from a free fit to
/// the points within `reach` of arc length on either side.
fn local_direction(points: &[Point], index: usize, reach: f64) -> Option<Vec2> {
    let (mut low, mut travelled) = (index, 0.0);
    while low > 0 && travelled < reach {
        travelled += (points[low] - points[low - 1]).hypot();
        low -= 1;
    }
    let (mut high, mut travelled) = (index, 0.0);
    while high + 1 < points.len() && travelled < reach {
        travelled += (points[high + 1] - points[high]).hypot();
        high += 1;
    }
    let window = &points[low..=high];
    if window.len() < 4 {
        return None;
    }
    let params = chord_parameters(window);
    let ctrl = generate_bezier(window, &params, None, None);
    let direction = normalized(bezier_d1(&ctrl, params[index - low]));
    (direction != Vec2::ZERO).then_some(direction)
}

/// For a closed outline: the direction of the outline through its start
/// point, from a free fit across the seam.
fn seam_direction(points: &[Point], reach: f64) -> Option<Vec2> {
    let ring = &points[..points.len() - 1]; // last point repeats the first
    let n = ring.len();
    if n < 4 {
        return None;
    }
    let mut before = Vec::new();
    let (mut travelled, mut i) = (0.0, 0usize);
    while travelled < reach && i < n / 2 {
        i += 1;
        let newer = if i > 1 { ring[n - i + 1] } else { ring[0] };
        travelled += (newer - ring[n - i]).hypot();
        before.push(ring[n - i]);
    }
    let mut after = Vec::new();
    let (mut travelled, mut j) = (0.0, 0usize);
    while travelled < reach && j < n / 2 {
        j += 1;
        travelled += (ring[j] - ring[j - 1]).hypot();
        after.push(ring[j]);
    }
    let window: Vec<Point> = before
        .iter()
        .rev()
        .copied()
        .chain([ring[0]])
        .chain(after)
        .collect();
    if window.len() < 4 {
        return None;
    }
    let params = chord_parameters(&window);
    let ctrl = generate_bezier(&window, &params, None, None);
    let direction = normalized(bezier_d1(&ctrl, params[before.len()]));
    (direction != Vec2::ZERO).then_some(direction)
}

/// Cubic segments approximating the polyline within `tolerance`, with
/// sharp corners kept. For a closed outline, the last point should equal
/// the first.
pub fn fit_curves(points: &[Point], tolerance: f64, closed: bool) -> Vec<Cubic> {
    let points = dedupe(points, tolerance * 0.25);
    if points.len() < 2 {
        return Vec::new();
    }
    let window = tolerance * 4.0;
    let corners = corner_indices(&points, window);

    // The Python version only did this when the seam was no corner, but
    // measured the turn over a zero window, which never sees one; kept as is.
    let (mut tan_start, mut tan_end) = (None, None);
    if closed
        && points.len() > 3
        && let Some(seam) = seam_direction(&points, tolerance * SEAM_REACH_TOLERANCES)
    {
        tan_start = Some(seam);
        tan_end = Some(-seam);
    }

    let cuts: Vec<usize> = [0]
        .into_iter()
        .chain(corners)
        .chain([points.len() - 1])
        .collect();
    let mut segments = Vec::new();
    for (index, pair) in cuts.windows(2).enumerate() {
        let piece = denoise(&points[pair[0]..=pair[1]], tolerance * DENOISE_REACH);
        if piece.len() < 2 {
            continue;
        }
        let (first_piece, last_piece) = (index == 0, index == cuts.len() - 2);
        fit(
            &piece,
            if first_piece { tan_start } else { None },
            if last_piece { tan_end } else { None },
            tolerance,
            &mut segments,
            0,
        );
    }
    segments
}

pub fn smooth_polyline(points: &[Point], tolerance: f64, closed: bool) -> BezPath {
    let mut path = BezPath::new();
    let segments = fit_curves(points, tolerance, closed);
    if segments.is_empty() {
        if let Some((first, rest)) = points.split_first() {
            path.move_to(*first);
            rest.iter().for_each(|p| path.line_to(*p));
        }
        return path;
    }
    path.move_to(segments[0][0]);
    for [_, c1, c2, end] in &segments {
        path.curve_to(*c1, *c2, *end);
    }
    if closed {
        path.close_path();
    }
    path
}

/// Every subpath refitted; closed subpaths stay closed (the fill rule is
/// the caller's, so holes stay holes).
pub fn smooth_path(bez: &BezPath, tolerance: f64) -> BezPath {
    let mut result = BezPath::new();
    for (mut points, closed) in path::flatten(bez, INPUT_FLATTEN_TOLERANCE) {
        if points.len() < 2 {
            continue;
        }
        if closed {
            points.push(points[0]);
        }
        result.extend(smooth_polyline(&points, tolerance, closed).iter());
    }
    result
}

/// The path's nodes: move/line targets and curve end points, without the
/// control points (a closing segment back to the start adds none).
pub fn on_curve_points(bez: &BezPath) -> Vec<Point> {
    bez.elements()
        .iter()
        .filter_map(|el| match el {
            PathEl::ClosePath => None,
            el => el.end_point(),
        })
        .collect()
}

pub fn node_count(bez: &BezPath) -> usize {
    on_curve_points(bez).len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{ParamCurve, ParamCurveArclen, Shape};
    use std::f64::consts::PI;

    /// Small deterministic generator for jitter.
    struct Rng(u64);

    impl Rng {
        fn uniform(&mut self, low: f64, high: f64) -> f64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            low + (high - low) * ((self.0 >> 11) as f64 / (1u64 << 53) as f64)
        }
    }

    fn distance_to_polyline(p: Point, polygon: &[Point]) -> f64 {
        polygon
            .windows(2)
            .map(|w| {
                let (a, b) = (w[0], w[1]);
                let d = b - a;
                let l2 = d.hypot2();
                let t = if l2 == 0.0 {
                    0.0
                } else {
                    ((p - a).dot(d) / l2).clamp(0.0, 1.0)
                };
                (p - (a + d * t)).hypot()
            })
            .fold(f64::INFINITY, f64::min)
    }

    fn max_deviation(bez: &BezPath, points: &[Point]) -> f64 {
        let polygon: Vec<Point> = bez
            .segments()
            .flat_map(|seg| (0..=400).map(move |k| seg.eval(k as f64 / 400.0)))
            .collect();
        points
            .iter()
            .map(|p| distance_to_polyline(*p, &polygon))
            .fold(0.0, f64::max)
    }

    fn jittery_arc() -> Vec<Point> {
        let mut rng = Rng(1);
        let n = 300;
        (0..=n)
            .map(|i| {
                let a = PI * i as f64 / n as f64;
                Point::new(
                    40.0 * a.cos() + rng.uniform(-0.1, 0.1),
                    40.0 * a.sin() + rng.uniform(-0.1, 0.1),
                )
            })
            .collect()
    }

    #[test]
    fn jittery_arc_becomes_a_few_curves_within_tolerance() {
        let points = jittery_arc();
        let path = smooth_polyline(&points, 0.3, false);
        assert!(node_count(&path) <= 6, "{}", node_count(&path));
        assert!(max_deviation(&path, &points) <= 0.45);
        let els = path.elements();
        assert_eq!(els[0].end_point(), Some(points[0]));
        assert_eq!(
            els.last().unwrap().end_point(),
            Some(*points.last().unwrap())
        );
        let _ = path.segments().map(|s| s.arclen(0.01)).sum::<f64>();
    }

    #[test]
    fn straight_jittery_line_becomes_one_segment() {
        let mut rng = Rng(2);
        let points: Vec<Point> = (0..200)
            .map(|i| Point::new(i as f64 * 0.5, rng.uniform(-0.05, 0.05)))
            .collect();
        assert_eq!(fit_curves(&points, 0.3, false).len(), 1);
    }

    #[test]
    fn sharp_corners_stay_corners() {
        let points: Vec<Point> = (0..41)
            .map(|i| Point::new(i as f64 * 0.5, 0.0))
            .chain((1..41).map(|i| Point::new(20.0, -(i as f64) * 0.5)))
            .collect();
        let path = smooth_polyline(&points, 0.2, false);
        assert!(
            on_curve_points(&path)
                .iter()
                .any(|n| (*n - Point::new(20.0, 0.0)).hypot() < 1e-6)
        );
        assert!(max_deviation(&path, &points) <= 0.25);
    }

    #[test]
    fn closed_subpaths_stay_closed_and_holes_stay_holes() {
        let mut ring = BezPath::new();
        for radius in [30.0, 15.0] {
            let steps = 120;
            ring.move_to((radius, 0.0));
            for i in 1..steps {
                let a = 2.0 * PI * i as f64 / steps as f64;
                ring.line_to((radius * a.cos(), radius * a.sin()));
            }
            ring.close_path();
        }
        let smoothed = smooth_path(&ring, 0.1);
        let subs = path::subpaths(&smoothed);
        assert_eq!(subs.len(), 2);
        assert!(subs.iter().all(path::is_closed));
        assert_eq!(smoothed.winding(Point::ZERO) % 2, 0);
        assert_ne!(smoothed.winding(Point::new(22.0, 0.0)) % 2, 0);
        assert!(node_count(&smoothed) < 40, "{}", node_count(&smoothed));
    }
}
