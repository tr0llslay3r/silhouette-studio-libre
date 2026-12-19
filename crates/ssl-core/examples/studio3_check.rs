//! Checks the .studio3 reader on real files: for each file given, the page
//! size and the shapes by kind (DETAIL=1: each shape); writes NAME.svg and
//! the file's own preview NAME.preview.png into the output directory (the
//! first argument), to compare.
use ssl_core::media::Media;
use ssl_core::studio3::read_studio3;

fn main() {
    let mut args = std::env::args().skip(1);
    let out = std::path::PathBuf::from(args.next().expect("output dir"));
    for path in args {
        let path = std::path::PathBuf::from(path);
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        match read_studio3(&path) {
            Ok(d) => {
                let mut kinds = std::collections::BTreeMap::new();
                for s in &d.shapes {
                    *kinds.entry(s.kind.clone()).or_insert(0) += 1;
                }
                println!(
                    "{stem}: page {:?}, {} shapes {:?}",
                    d.page_mm,
                    d.shapes.len(),
                    kinds
                );
                if std::env::var_os("DETAIL").is_some() {
                    for s in &d.shapes {
                        let svg = s.path.to_svg();
                        let b = kurbo::Shape::bounding_box(&s.path);
                        println!(
                            "  @{:>8} {:<16} len {:>7} bbox ({:.1},{:.1})-({:.1},{:.1}) hash {:x}",
                            s.offset,
                            s.kind,
                            svg.len(),
                            b.x0,
                            b.y0,
                            b.x1,
                            b.y1,
                            svg.bytes()
                                .fold(0u64, |h, c| h.wrapping_mul(31).wrapping_add(c as u64))
                        );
                    }
                }
                let doc = d.to_document(&Media::default());
                ssl_core::svg_io::save_svg(out.join(format!("{stem}.svg")), &doc).unwrap();
                if let Some(png) = &d.preview_png {
                    std::fs::write(out.join(format!("{stem}.preview.png")), png).unwrap();
                }
            }
            Err(e) => println!("{stem}: ERROR {e}"),
        }
    }
}
