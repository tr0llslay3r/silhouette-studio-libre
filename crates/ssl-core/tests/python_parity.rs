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

#[test]
fn cut_plan_matches_python() {
    use ssl_core::cut::plan_cut;
    let doc = ssl_core::svg_io::load_svg(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/python_project.svg"
    ))
    .unwrap();
    let ours = plan_cut(&doc.shapes, Some(doc.media.rect()), Point::ZERO);
    let theirs = fixture("python_cut_plan.json");
    let strokes = theirs["strokes"].as_array().unwrap();
    assert_eq!(ours.strokes.len(), strokes.len());
    for (a, b) in ours.strokes.iter().zip(strokes) {
        assert_eq!(a.line_type.as_str(), b["line_type"].as_str().unwrap());
        assert_eq!(a.closed, b["closed"].as_bool().unwrap());
        let points: Vec<Point> = b["points"].as_array().unwrap().iter().map(point).collect();
        assert_eq!(a.points.len(), points.len());
        for (p, q) in a.points.iter().zip(&points) {
            assert!((*p - *q).hypot() < 1e-9, "{p:?} vs {q:?}");
        }
    }
    assert_eq!(
        ours.outside_media as u64,
        theirs["outside"].as_u64().unwrap()
    );
    assert!((ours.estimated_seconds(10.0, 1) - theirs["seconds"].as_f64().unwrap()).abs() < 1e-9);
}
