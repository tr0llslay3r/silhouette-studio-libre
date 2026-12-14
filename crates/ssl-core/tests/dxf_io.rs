//! Ported from tests/test_dxf.py; the drawings were written by ezdxf, and
//! python_dxf.json holds what the Python version imported from them.

use std::fmt::Write as _;
use std::time::Instant;

use kurbo::{PathEl, Point, Rect, Shape};
use ssl_core::dxf_io::{DxfDrawing, parse_dxf, read_dxf};
use ssl_core::geom::path::{bounds, subpaths};

fn read(name: &str) -> DxfDrawing {
    read_dxf(format!(
        "{}/tests/data/dxf/{name}.dxf",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn close(a: Rect, b: Rect) -> bool {
    [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)]
        .iter()
        .all(|(p, q)| (p - q).abs() < 0.01)
}

fn contains(path: &kurbo::BezPath, x: f64, y: f64) -> bool {
    path.winding(Point::new(x, y)) % 2 != 0
}

#[test]
fn four_loose_lines_become_one_closed_rectangle() {
    let drawing = read("loose_lines");
    assert_eq!(drawing.paths.len(), 1);
    assert!(close(
        bounds(&drawing.paths[0]).unwrap(),
        Rect::new(0.0, -30.0, 40.0, 0.0)
    ));
    assert!(contains(&drawing.paths[0], 20.0, -15.0));
}

#[test]
fn units_are_converted_to_mm() {
    assert!(close(
        bounds(&read("units_cm").paths[0]).unwrap(),
        Rect::new(0.0, -10.0, 20.0, 0.0)
    ));
    let inches = read("units_in");
    assert!((bounds(&inches.paths[0]).unwrap().width() - 50.8).abs() < 0.01);
    assert_eq!(inches.unit_name, "inches");
}

#[test]
fn missing_units_are_assumed_mm() {
    let drawing = read("no_units");
    assert!(drawing.unit_name.contains("assumed mm"));
    assert!((bounds(&drawing.paths[0]).unwrap().width() - 10.0).abs() < 0.01);
}

#[test]
fn y_axis_is_flipped_so_layout_isnt_mirrored() {
    let mut centers: Vec<f64> = read("two_circles")
        .paths
        .iter()
        .map(|p| bounds(p).unwrap().center().y)
        .collect();
    centers.sort_by(f64::total_cmp);
    assert!((centers[0] + 50.0).abs() < 0.01 && centers[1].abs() < 0.01);
}

#[test]
fn curves_stay_curves() {
    let drawing = read("curves");
    assert_eq!(drawing.paths.len(), 3);
    for path in &drawing.paths {
        assert!(
            path.elements()
                .iter()
                .any(|e| matches!(e, PathEl::CurveTo(..)))
        );
    }
}

#[test]
fn nested_outlines_become_one_shape_with_a_hole() {
    let drawing = read("nested");
    assert_eq!(drawing.paths.len(), 2);
    let plate = drawing
        .paths
        .iter()
        .find(|p| bounds(p).unwrap().width() > 30.0)
        .unwrap();
    assert!(contains(plate, 5.0, -5.0));
    assert!(!contains(plate, 20.0, -20.0));
}

#[test]
fn open_chains_stay_open_and_separate() {
    let paths = read("open_chains").paths;
    assert_eq!(paths.len(), 2);
    let mut widths: Vec<f64> = paths
        .iter()
        .map(|p| bounds(p).unwrap().width().round())
        .collect();
    widths.sort_by(f64::total_cmp);
    assert_eq!(widths, vec![10.0, 10.0]);
    let l_shape = paths.iter().max_by_key(|p| p.elements().len()).unwrap();
    assert_eq!(l_shape.elements().len(), 3); // move + two lines, no closing segment
}

#[test]
fn block_references_are_exploded_at_their_insertion_point() {
    let mut rects: Vec<Rect> = read("blocks")
        .paths
        .iter()
        .map(|p| bounds(p).unwrap())
        .collect();
    rects.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    assert_eq!(
        rects.iter().map(|r| r.x0.round()).collect::<Vec<_>>(),
        vec![100.0, 200.0, 290.0]
    );
    // The third is rotated 90° and scaled 2x.
    assert!(close(rects[2], Rect::new(290.0, -10.0, 300.0, 0.0)));
}

#[test]
fn text_and_other_non_geometry_is_skipped_and_counted() {
    let drawing = read("text");
    assert_eq!(drawing.paths.len(), 1);
    assert_eq!(drawing.skipped["TEXT"], 2);
    assert_eq!(drawing.skipped["POINT"], 1);
}

#[test]
fn hatch_boundaries_are_imported() {
    let drawing = read("hatch");
    assert_eq!(drawing.paths.len(), 2);
    let mut rects: Vec<Rect> = drawing.paths.iter().map(|p| bounds(p).unwrap()).collect();
    rects.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    assert!(close(rects[0], Rect::new(0.0, -10.0, 10.0, 0.0)));
    // Lines and an arc bulging to the right.
    assert!(close(rects[1], Rect::new(20.0, -10.0, 35.0, 0.0)));
}

#[test]
fn many_loose_lines_join_quickly() {
    // 400 squares from 1600 shuffled LINEs, written as a minimal R12 file.
    let mut text = String::from("0\nSECTION\n2\nENTITIES\n");
    let mut state = 1u64;
    for i in 0..400 {
        let (x, y) = ((i % 20) as f64 * 10.0, (i / 20) as f64 * 10.0);
        let corners = [(x, y), (x + 5.0, y), (x + 5.0, y + 5.0), (x, y + 5.0)];
        let mut segments: Vec<_> = (0..4).map(|k| (corners[k], corners[(k + 1) % 4])).collect();
        for k in (1..4).rev() {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            segments.swap(k, (state >> 33) as usize % (k + 1));
        }
        for (k, (a, b)) in segments.into_iter().enumerate() {
            let (a, b) = if k % 2 == 1 { (a, b) } else { (b, a) };
            let _ = write!(
                text,
                "0\nLINE\n8\n0\n10\n{}\n20\n{}\n11\n{}\n21\n{}\n",
                a.0, a.1, b.0, b.1
            );
        }
    }
    text.push_str("0\nENDSEC\n0\nEOF\n");
    let started = Instant::now();
    let drawing = parse_dxf(&text).unwrap();
    assert_eq!(drawing.paths.len(), 400);
    assert!(started.elapsed().as_secs_f64() < 5.0);
}

#[test]
fn garbage_raises_a_clear_error() {
    assert!(parse_dxf("this is not a dxf").is_err());
    assert!(parse_dxf("").is_err());
}

#[test]
fn r12_files_without_units_work() {
    let drawing = read("r12_lines");
    assert_eq!(drawing.paths.len(), 1);
    assert!(close(
        bounds(&drawing.paths[0]).unwrap(),
        Rect::new(0.0, -10.0, 10.0, 0.0)
    ));
}

#[test]
fn misc_entities() {
    let drawing = read("misc");
    assert!(drawing.skipped.is_empty(), "{:?}", drawing.skipped);
    assert_eq!(drawing.paths.len(), 6);
    // The closed 2D polyline is a closed outline.
    let triangle = drawing
        .paths
        .iter()
        .find(|p| close(bounds(p).unwrap(), Rect::new(0.0, -60.0, 10.0, -50.0)))
        .unwrap();
    assert_eq!(subpaths(triangle).len(), 1);
}

#[test]
fn every_drawing_matches_what_python_imported() {
    let expected: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/python_dxf.json"
        ))
        .unwrap(),
    )
    .unwrap();
    for (file, result) in expected.as_object().unwrap() {
        let drawing = read(file.trim_end_matches(".dxf"));
        assert_eq!(
            drawing.unit_name,
            result["unit"].as_str().unwrap(),
            "{file}"
        );
        let skipped: usize = result["skipped"]
            .as_object()
            .unwrap()
            .values()
            .map(|v| v.as_u64().unwrap() as usize)
            .sum();
        assert_eq!(drawing.skipped.values().sum::<usize>(), skipped, "{file}");
        let mut ours: Vec<Rect> = drawing.paths.iter().map(|p| bounds(p).unwrap()).collect();
        ours.sort_by(|a, b| (a.x0, a.y0).partial_cmp(&(b.x0, b.y0)).unwrap());
        let theirs: Vec<Rect> = result["paths"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let v: Vec<f64> = r
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|n| n.as_f64().unwrap())
                    .collect();
                Rect::new(v[0], v[1], v[2], v[3])
            })
            .collect();
        assert_eq!(ours.len(), theirs.len(), "{file}");
        for (a, b) in ours.iter().zip(&theirs) {
            assert!(close(*a, *b), "{file}: {a:?} vs {b:?}");
        }
    }
}
