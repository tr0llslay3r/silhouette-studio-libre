//! Results compared against what the Python version computed for the same
//! input (fixtures in tests/data, written by it).

use kurbo::{CubicBez, ParamCurve, Point};
use serde_json::Value;
use ssl_core::geom::smoothing::fit_curves;

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn point(v: &Value) -> Point {
    Point::new(v[0].as_f64().unwrap(), v[1].as_f64().unwrap())
}

#[test]
fn smoothing_matches_python() {
    for case in fixture("python_smoothing.json").as_array().unwrap() {
        let points: Vec<Point> = case["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(point)
            .collect();
        let tolerance = case["tolerance"].as_f64().unwrap();
        let closed = case["closed"].as_bool().unwrap();
        let ours = fit_curves(&points, tolerance, closed);
        let theirs = case["segments"].as_array().unwrap();
        assert_eq!(ours.len(), theirs.len());
        if closed {
            // Closed outlines take split tangents from a local fit where the
            // Python version used a degenerate whole-ring fit (fragile: one
            // ulp of input could turn 6 curves into 27), so the curves
            // differ; they must still follow the points as closely.
            let samples: Vec<Point> = ours
                .iter()
                .flat_map(|c| {
                    let cubic = CubicBez::new(c[0], c[1], c[2], c[3]);
                    (0..=200).map(move |k| cubic.eval(k as f64 / 200.0))
                })
                .collect();
            for p in &points {
                let nearest = samples
                    .iter()
                    .map(|s| (*s - *p).hypot())
                    .fold(f64::INFINITY, f64::min);
                assert!(nearest <= tolerance + 0.05, "{p:?} is {nearest} away");
            }
            continue;
        }
        for (a, b) in ours.iter().zip(theirs) {
            for (p, q) in a.iter().zip(b.as_array().unwrap()) {
                assert!((*p - point(q)).hypot() < 1e-6, "{p:?} vs {q:?}");
            }
        }
    }
}
