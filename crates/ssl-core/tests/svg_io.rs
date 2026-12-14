//! Ported from tests/test_canvas.py, test_colors.py, test_groups.py,
//! test_media.py and test_editable_text.py (the SVG parts), plus loading a
//! project file the Python version saved.

use kurbo::{Affine, BezPath, PathEl, Rect, Vec2};
use ssl_core::geom::{FillRule, path};
use ssl_core::svg_io::{load_svg, parse_svg, save_svg, to_svg_string};
use ssl_core::{Document, Geometry, LineType, Rgba, Shape, TextData, TextStyle};

fn round_trip(document: &Document) -> Document {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("project.svg");
    save_svg(&file, document).unwrap();
    load_svg(&file).unwrap()
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::from_origin_size((x, y), (w, h))
}

#[test]
fn round_trip_preserves_line_type() {
    let mut doc = Document::new();
    doc.add(Shape::rect(rect(0.0, 0.0, 40.0, 40.0), LineType::Cut));
    doc.add(Shape::ellipse(rect(60.0, 0.0, 30.0, 30.0), LineType::Score));
    let loaded = round_trip(&doc);
    let types: Vec<_> = loaded.shapes.iter().map(|s| s.line_type).collect();
    assert_eq!(types, vec![LineType::Cut, LineType::Score]);
}

#[test]
fn save_writes_true_geometry_not_pen_outline() {
    let mut doc = Document::new();
    let mut shape = Shape::rect(rect(10.0, 10.0, 30.0, 20.0), LineType::Cut);
    shape.pos = Vec2::new(5.0, 0.0);
    doc.add(shape);
    let loaded = round_trip(&doc);
    let p = loaded.shapes[0].local_path();
    assert_eq!(path::bounds(&p), Some(rect(15.0, 10.0, 30.0, 20.0)));
    assert_eq!(p.elements().len(), 5); // M + 3 L + Z
}

#[test]
fn round_trip_keeps_holes_via_fill_rule() {
    let mut ring = path::rect_path(rect(0.0, 0.0, 40.0, 40.0));
    ring.extend(path::rect_path(rect(10.0, 10.0, 20.0, 20.0)));
    let mut doc = Document::new();
    doc.add(Shape::path_with_rule(
        ring,
        FillRule::EvenOdd,
        LineType::Cut,
    ));
    doc.add(Shape::path_with_rule(
        path::rect_path(rect(0.0, 0.0, 5.0, 5.0)),
        FillRule::NonZero,
        LineType::Cut,
    ));
    let loaded = round_trip(&doc);
    assert_eq!(loaded.shapes[0].fill_rule(), FillRule::EvenOdd);
    assert_eq!(loaded.shapes[1].fill_rule(), FillRule::NonZero);
}

#[test]
fn round_trip_preserves_colors_including_alpha() {
    let mut doc = Document::new();
    doc.add(
        Shape::rect(rect(0.0, 0.0, 10.0, 10.0), LineType::Cut)
            .with_colors(Rgba::rgb(255, 0, 0), Rgba::new(0, 0, 255, 128)),
    );
    let loaded = round_trip(&doc);
    assert_eq!(loaded.shapes[0].line_color, Rgba::rgb(255, 0, 0));
    let fill = loaded.shapes[0].fill_color;
    assert_eq!((fill.r, fill.g, fill.b), (0, 0, 255));
    assert!((fill.a as i32 - 128).abs() <= 1);
}

#[test]
fn old_project_without_color_attrs_falls_back_to_defaults() {
    let doc = parse_svg(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><path d="M 0 0 L 10 0 L 10 10 Z" data-ssl-line-type="score"/></svg>"#,
    )
    .unwrap();
    let shape = &doc.shapes[0];
    assert_eq!(shape.line_type, LineType::Score);
    assert_eq!(shape.line_color, Rgba::BLACK);
    assert_eq!(shape.fill_color.a, 0);
    // No attribute means SVG's default.
    assert_eq!(shape.fill_rule(), FillRule::NonZero);
}

#[test]
fn round_trip_preserves_material_color_and_roll_size() {
    let mut doc = Document::new();
    doc.media.width_mm = 305.0;
    doc.media.height_mm = 1000.0;
    doc.media.material_color = Rgba::rgb(0x20, 0x30, 0x40);
    let loaded = round_trip(&doc);
    assert_eq!(loaded.media, doc.media);
    assert_eq!(loaded.media.title(), "Roll · 305 × 1000 mm");
}

#[test]
fn groups_survive_round_trip() {
    let mut doc = Document::new();
    doc.add(
        Shape::rect(rect(0.0, 0.0, 10.0, 10.0), LineType::Cut)
            .with_groups(vec!["a".into(), "b".into()]),
    );
    doc.add(Shape::rect(rect(20.0, 0.0, 10.0, 10.0), LineType::Cut));
    let loaded = round_trip(&doc);
    assert_eq!(loaded.shapes[0].group_path, vec!["a", "b"]);
    assert!(loaded.shapes[1].group_path.is_empty());
}

#[test]
fn round_trip_keeps_text_editable() {
    let mut outline = BezPath::new();
    outline.move_to((0.0, -5.0));
    outline.line_to((4.0, -5.0));
    outline.line_to((4.0, 0.0));
    outline.close_path();
    let data = TextData {
        text: "A \"quote\" & <b>\nsecond line".into(),
        style: TextStyle {
            family: "DejaVu Sans".into(),
            height_mm: 12.5,
            bold: true,
            italic: true,
        },
        transform: Affine::new([2.0, 0.0, 0.0, 1.0, 3.0, 4.0]),
    };
    let mut shape = Shape::new(
        Geometry::Text {
            path: outline,
            fill_rule: FillRule::EvenOdd,
            text: data.clone(),
        },
        LineType::Cut,
    );
    shape.pos = Vec2::new(10.0, 20.0);
    let mut doc = Document::new();
    doc.add(shape);

    let loaded = round_trip(&doc);
    let text = loaded.shapes[0].text().expect("still editable text");
    assert_eq!(text.text, data.text);
    assert_eq!(text.style, data.style);
    // Saved in page coordinates: the position is folded into the transform.
    assert_eq!(
        text.transform,
        Affine::new([2.0, 0.0, 0.0, 1.0, 13.0, 24.0])
    );
}

#[test]
fn foreign_svg_shapes_units_and_transforms() {
    let doc = parse_svg(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="20cm" height="10cm" viewBox="0 0 400 200">
          <defs><rect width="999" height="999"/></defs>
          <g transform="translate(10 0)" style="fill:#00ff00">
            <rect x="0" y="0" width="100" height="50"/>
            <circle cx="200" cy="100" r="20" fill="none" stroke="red"/>
          </g>
          <polygon points="0,0 10,0 10,10"/>
          <path d="M 0 0 A 10 10 0 0 1 20 0"/>
        </svg>"##,
    )
    .unwrap();
    assert_eq!((doc.media.width_mm, doc.media.height_mm), (200.0, 100.0));
    assert_eq!(doc.shapes.len(), 4);
    // viewBox 400 wide on a 200 mm page: half scale, after translate(10).
    assert_eq!(doc.shapes[0].scene_bounds(), rect(5.0, 0.0, 50.0, 25.0));
    assert_eq!(doc.shapes[0].fill_color, Rgba::rgb(0, 255, 0));
    assert_eq!(doc.shapes[1].fill_color.a, 0);
    assert_eq!(doc.shapes[1].line_color, Rgba::rgb(255, 0, 0));
    assert!(matches!(
        doc.shapes[2].local_path().elements().last(),
        Some(PathEl::ClosePath)
    ));
    // Arcs become real curves, not a 4-point polyline.
    assert!(
        doc.shapes[3]
            .local_path()
            .elements()
            .iter()
            .any(|e| matches!(e, PathEl::CurveTo(..)))
    );
}

#[test]
fn loads_a_project_saved_by_the_python_version() {
    let doc = load_svg(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/python_project.svg"
    ))
    .unwrap();
    assert_eq!((doc.media.width_mm, doc.media.height_mm), (305.0, 1000.0));
    assert_eq!(doc.media.material_color, Rgba::rgb(0x20, 0x30, 0x40));
    assert_eq!(doc.shapes.len(), 4);

    let rounded = &doc.shapes[0];
    assert_eq!(rounded.scene_bounds(), rect(15.0, 10.0, 30.0, 20.0));
    assert_eq!(rounded.line_color, Rgba::rgb(255, 0, 0));
    assert_eq!(rounded.group_path, vec!["g1", "g2"]);
    // Python never wrote "Z": closed outlines are recognised anyway.
    for shape in &doc.shapes {
        for sub in path::subpaths(&shape.local_path()) {
            assert!(path::is_closed(&sub), "{:?}", shape.line_type);
        }
    }
    assert_eq!(doc.shapes[1].line_type, LineType::Score);
    assert_eq!(doc.shapes[2].line_type, LineType::Draw);
    assert_eq!(path::subpaths(&doc.shapes[2].local_path()).len(), 2);

    let text = doc.shapes[3].text().expect("text stays editable");
    assert_eq!(text.text, "Hi \"you\"\nline2");
    assert_eq!(
        text.style,
        TextStyle {
            family: "DejaVu Sans".into(),
            height_mm: 12.0,
            bold: true,
            italic: false
        }
    );
    assert_eq!(
        text.transform,
        Affine::new([1.0, 0.0, 0.0, 1.0, 20.0, 200.0])
    );
    assert_eq!(doc.shapes[3].line_type, LineType::NoCut);

    // And what we write back is the same document.
    assert_eq!(parse_svg(&to_svg_string(&doc)).unwrap().shapes.len(), 4);
}

#[test]
fn rust_shapes_match_the_python_outlines() {
    // Same rounded rect and ellipse as in the Python-saved file.
    let doc = load_svg(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/python_project.svg"
    ))
    .unwrap();
    let mut rounded = Shape::rounded_rect(rect(10.0, 10.0, 30.0, 20.0), 4.0, LineType::Cut);
    rounded.pos = Vec2::new(5.0, 0.0);
    let ellipse = Shape::ellipse(rect(60.0, 0.0, 30.0, 30.0), LineType::Score);
    for (ours, theirs) in [(rounded, &doc.shapes[0]), (ellipse, &doc.shapes[1])] {
        let a: Vec<_> = ours.scene_path().elements().to_vec();
        let b: Vec<_> = theirs.local_path().elements().to_vec();
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(&b) {
            let (pa, pb) = (x.end_point(), y.end_point());
            if let (Some(pa), Some(pb)) = (pa, pb) {
                assert!((pa - pb).hypot() < 1e-6, "{x:?} vs {y:?}");
            }
        }
    }
}
