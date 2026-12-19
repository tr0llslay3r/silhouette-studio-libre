//! Reading Silhouette Studio's own files (.studio3, "silhouette05;", as
//! written by Silhouette Studio 4.x/5.x). The format is undocumented; this
//! follows the reverse-engineered description of studio3svg (MIT,
//! github.com/zaydmulani09/studio3svg, SPEC.md):
//!
//! - a header: the magic, then a table of u64 section sizes; the sections
//!   follow from 0x400. Section 0 is the document, section 2 a PNG
//!   preview.
//! - the document is a tree of blocks: 0x01, u32 size (counting itself),
//!   body. Blocks aren't typed and raw data can look like a block header,
//!   so every plausible block start is indexed and shape records are
//!   recognised by their layout:
//!   0x00, block A (properties), 65 bytes (transform), block P (the
//!   outline in page millimetres), 0x01 u64 serial, block C, u32 name length,
//!   name ("Polygon", "Linear Freehand", ...).
//! - outlines: i32 last subpath index, then per subpath u32 byte size,
//!   u8 closed, i32 last point index, then per point f32 x, f32 y and an
//!   in and out handle (u8 0, or u8 1 and f32 dx, dy relative to the
//!   point). A segment is a cubic if either of its handles is present.
//!
//! Only outlines and the page size are read: no colours, line types, cut
//! settings, layers, text (letters are outlines anyway) or images.

use std::collections::HashMap;
use std::path::Path;

use kurbo::{BezPath, Point};

use crate::document::Document;
use crate::geom::FillRule;
use crate::line_type::LineType;
use crate::media::Media;
use crate::shape::Shape;

pub const MAGIC: &[u8] = b"silhouette05;";
const SECTION_TABLE: usize = 0x10;
const SECTION_TABLE_END: usize = 0x3e8;
const FIRST_SECTION: usize = 0x400;
const TRANSFORM_BYTES: usize = 65;
/// Section index of the PNG preview.
const PREVIEW_SECTION: usize = 2;

#[derive(Debug, PartialEq)]
pub enum Studio3Error {
    /// Not a Silhouette Studio file, or an older one ("silhouette04;").
    NotStudio3(Option<String>),
    Truncated,
}

impl std::fmt::Display for Studio3Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Studio3Error::NotStudio3(Some(magic)) => write!(
                f,
                "this is a \"{magic}\" file; only Silhouette Studio 4.4 and later files (\"silhouette05\") can be read"
            ),
            Studio3Error::NotStudio3(None) => write!(f, "not a Silhouette Studio file"),
            Studio3Error::Truncated => write!(f, "the file is incomplete"),
        }
    }
}

impl std::error::Error for Studio3Error {}

#[derive(Clone, Debug, PartialEq)]
pub struct Studio3Shape {
    /// Silhouette Studio's kind of object ("Polygon", "Linear Freehand", ...).
    pub kind: String,
    /// In mm, page coordinates, y down.
    pub path: BezPath,
    /// Position of the record in the file, to keep the stacking order.
    pub offset: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Studio3Drawing {
    /// Page width and height (mm), if found.
    pub page_mm: Option<(f64, f64)>,
    pub shapes: Vec<Studio3Shape>,
    /// The PNG preview Silhouette Studio stored, if any.
    pub preview_png: Option<Vec<u8>>,
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn i32_at(b: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

fn f32_at(b: &[u8], at: usize) -> Option<f32> {
    Some(f32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The sections as byte ranges of the file.
fn sections(b: &[u8]) -> Vec<std::ops::Range<usize>> {
    let mut sizes = Vec::new();
    let mut at = SECTION_TABLE;
    while at < SECTION_TABLE_END {
        let Some(size) = u64_at(b, at) else { break };
        // The table is zero-padded; the first slots can be legitimately empty.
        if size == 0 && sizes.len() > 13 {
            break;
        }
        sizes.push(size as usize);
        at += 8;
    }
    let mut ranges = Vec::new();
    let mut offset = FIRST_SECTION;
    for size in sizes {
        let Some(end) = offset.checked_add(size) else {
            break;
        };
        // Studio 4 files may declare a last section past the end of the file.
        if end > b.len() {
            break;
        }
        ranges.push(offset..end);
        offset = end;
    }
    ranges
}

/// Every offset that could start a block, with where that block would end.
fn index_blocks(b: &[u8]) -> HashMap<usize, usize> {
    let mut blocks = HashMap::new();
    for q in MAGIC.len()..b.len().saturating_sub(4) {
        if b[q] != 1 {
            continue;
        }
        let size = u32_at(b, q + 1).unwrap() as usize;
        if size >= 4 && q + 1 + size <= b.len() {
            blocks.insert(q, q + 1 + size);
        }
    }
    blocks
}

struct PathPoint {
    at: Point,
    handle_in: Option<Point>,
    handle_out: Option<Point>,
}

/// An outline filling exactly `b[p..end]`, as subpaths (closed flag, points).
fn read_path(b: &[u8], mut p: usize, end: usize) -> Option<Vec<(bool, Vec<PathPoint>)>> {
    let last_sub = i32_at(b, p)?;
    p += 4;
    if last_sub < -1 || end.checked_sub(p)? < 9 * (last_sub + 1) as usize {
        return None;
    }
    let mut subpaths = Vec::new();
    for _ in 0..=last_sub {
        let start = p;
        let size = u32_at(b, p)? as usize;
        p += 4;
        let closed = *b.get(p)?;
        p += 1;
        if closed > 1 {
            return None;
        }
        let last_point = i32_at(b, p)?;
        p += 4;
        if last_point < -1 || end.checked_sub(p)? < 10 * (last_point + 1) as usize {
            return None;
        }
        let mut points = Vec::new();
        for _ in 0..=last_point {
            let x = f32_at(b, p)?;
            let y = f32_at(b, p + 4)?;
            p += 8;
            let mut handles = [None, None];
            for handle in &mut handles {
                let flag = *b.get(p)?;
                p += 1;
                match flag {
                    0 => {}
                    1 => {
                        let (dx, dy) = (f32_at(b, p)?, f32_at(b, p + 4)?);
                        p += 8;
                        if !dx.is_finite() || !dy.is_finite() {
                            return None;
                        }
                        *handle = Some(Point::new(dx as f64, dy as f64));
                    }
                    _ => return None,
                }
            }
            if !x.is_finite() || !y.is_finite() || p > end {
                return None;
            }
            points.push(PathPoint {
                at: Point::new(x as f64, y as f64),
                handle_in: handles[0],
                handle_out: handles[1],
            });
        }
        if p - start != size {
            return None;
        }
        subpaths.push((closed == 1, points));
    }
    (p == end).then_some(subpaths)
}

fn to_bezpath(subpaths: &[(bool, Vec<PathPoint>)]) -> BezPath {
    let mut path = BezPath::new();
    for (closed, points) in subpaths {
        let Some(first) = points.first() else {
            continue;
        };
        path.move_to(first.at);
        let mut segment = |a: &PathPoint, b: &PathPoint| match (a.handle_out, b.handle_in) {
            (None, None) => path.line_to(b.at),
            (out, inn) => {
                let c1 = a.at + out.map_or(kurbo::Vec2::ZERO, |h| h.to_vec2());
                let c2 = b.at + inn.map_or(kurbo::Vec2::ZERO, |h| h.to_vec2());
                path.curve_to(c1, c2, b.at)
            }
        };
        for pair in points.windows(2) {
            segment(&pair[0], &pair[1]);
        }
        if *closed && points.len() > 1 {
            segment(points.last().unwrap(), first);
            path.close_path();
        }
    }
    path
}

/// The page size: two f32 in the block after the root's first child.
fn read_page(doc: &[u8], blocks: &HashMap<usize, usize>) -> Option<(f64, f64)> {
    let first = MAGIC.len() + 5;
    let first_end = *blocks.get(&first)?;
    let at = first_end + 5 + 0x29;
    let (w, h) = (f32_at(doc, at)? as f64, f32_at(doc, at + 4)? as f64);
    (w > 0.0 && h > 0.0 && w < 1e5 && h < 1e5).then_some((w, h))
}

fn read_shapes(doc: &[u8], blocks: &HashMap<usize, usize>) -> Vec<Studio3Shape> {
    let mut starts: Vec<usize> = blocks.keys().copied().collect();
    starts.sort_unstable();
    let mut shapes = Vec::new();
    // Blocks nested at the end of block A end where it ends, so several
    // starts lead to the same outline: the first (outermost) one counts.
    let mut seen_outlines = std::collections::HashSet::new();
    for a_start in starts {
        if a_start == 0 || doc[a_start - 1] != 0 {
            continue;
        }
        let a_end = blocks[&a_start];
        let p_start = a_end + TRANSFORM_BYTES;
        if !seen_outlines.insert(p_start) {
            continue;
        }
        let Some(&p_end) = blocks.get(&p_start) else {
            continue;
        };
        let Some(subpaths) = read_path(doc, p_start + 5, p_end) else {
            continue;
        };
        if subpaths.iter().all(|(_, points)| points.is_empty()) {
            continue; // layers, groups, empty objects
        }
        let mut kind = String::new();
        if doc.get(p_end) == Some(&1)
            && let Some(&name_at) = blocks.get(&(p_end + 9))
            && let Some(len) = u32_at(doc, name_at)
            && len < 4096
            && let Some(name) = doc.get(name_at + 4..name_at + 4 + len as usize)
        {
            kind = String::from_utf8_lossy(name).into_owned();
        }
        shapes.push(Studio3Shape {
            kind,
            path: to_bezpath(&subpaths),
            offset: a_start,
        });
    }
    shapes
}

pub fn parse_studio3(b: &[u8]) -> Result<Studio3Drawing, Studio3Error> {
    if !b.starts_with(MAGIC) {
        let magic = b
            .iter()
            .position(|c| *c == b';')
            .filter(|end| *end < 32)
            .map(|end| String::from_utf8_lossy(&b[..end]).into_owned())
            .filter(|m| m.starts_with("silhouette"));
        return Err(Studio3Error::NotStudio3(magic));
    }
    let sections = sections(b);
    let document = sections.first().ok_or(Studio3Error::Truncated)?;
    let doc = &b[document.clone()];
    if !doc.starts_with(MAGIC) {
        return Err(Studio3Error::NotStudio3(None));
    }
    let blocks = index_blocks(doc);
    let preview_png = sections
        .get(PREVIEW_SECTION)
        .map(|r| &b[r.clone()])
        .filter(|png| png.starts_with(b"\x89PNG"))
        .map(<[u8]>::to_vec);
    Ok(Studio3Drawing {
        page_mm: read_page(doc, &blocks),
        shapes: read_shapes(doc, &blocks),
        preview_png,
    })
}

pub fn read_studio3(path: &Path) -> Result<Studio3Drawing, Box<dyn std::error::Error>> {
    Ok(parse_studio3(&std::fs::read(path)?)?)
}

impl Studio3Drawing {
    /// A document with the file's page size and its outlines as cut paths
    /// (even-odd, so letters keep their holes).
    pub fn to_document(&self, fallback_media: &Media) -> Document {
        let mut media = fallback_media.clone();
        if let Some((w, h)) = self.page_mm {
            media.width_mm = w;
            media.height_mm = h;
        }
        Document {
            media,
            shapes: self
                .shapes
                .iter()
                .map(|s| Shape::path_with_rule(s.path.clone(), FillRule::EvenOdd, LineType::Cut))
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(body: &[u8]) -> Vec<u8> {
        let mut out = vec![1];
        out.extend((body.len() as u32 + 4).to_le_bytes());
        out.extend(body);
        out
    }

    /// A subpath: (closed, [(x, y, in, out)]).
    type TestPoint = (f32, f32, Option<(f32, f32)>, Option<(f32, f32)>);

    fn outline(subpaths: &[(bool, Vec<TestPoint>)]) -> Vec<u8> {
        let mut out = (subpaths.len() as i32 - 1).to_le_bytes().to_vec();
        for (closed, points) in subpaths {
            let mut body = vec![*closed as u8];
            body.extend((points.len() as i32 - 1).to_le_bytes());
            for (x, y, h_in, h_out) in points {
                body.extend(x.to_le_bytes());
                body.extend(y.to_le_bytes());
                for h in [h_in, h_out] {
                    match h {
                        None => body.push(0),
                        Some((dx, dy)) => {
                            body.push(1);
                            body.extend(dx.to_le_bytes());
                            body.extend(dy.to_le_bytes());
                        }
                    }
                }
            }
            out.extend((body.len() as u32 + 4).to_le_bytes());
            out.extend(body);
        }
        out
    }

    fn record(path: &[u8], name: &str) -> Vec<u8> {
        let mut out = vec![0];
        out.extend(block(b"props"));
        out.extend([0u8; TRANSFORM_BYTES]);
        out.extend(block(path));
        out.push(1);
        out.extend(7u64.to_le_bytes());
        out.extend(block(&[0; 12]));
        out.extend((name.len() as u32).to_le_bytes());
        out.extend(name.as_bytes());
        out
    }

    /// A small file in the layout described above.
    fn file(records: &[Vec<u8>], page: (f32, f32)) -> Vec<u8> {
        let mut doc = MAGIC.to_vec();
        let mut root = Vec::new();
        root.extend(block(b"first child"));
        let mut second = vec![0u8; 0x29];
        second.extend(page.0.to_le_bytes());
        second.extend(page.1.to_le_bytes());
        root.extend(block(&second));
        for r in records {
            root.extend(r);
        }
        doc.extend(block(&root));
        let mut out = MAGIC.to_vec();
        out.resize(0x400, 0);
        out[0x10..0x18].copy_from_slice(&(doc.len() as u64).to_le_bytes());
        out.extend(doc);
        out
    }

    #[test]
    fn reads_page_and_outlines() {
        let square = outline(&[(
            true,
            vec![
                (10.0, 10.0, None, None),
                (30.0, 10.0, None, None),
                (30.0, 30.0, None, None),
                (10.0, 30.0, None, None),
            ],
        )]);
        let curve = outline(&[(
            false,
            vec![
                (0.0, 0.0, None, Some((5.0, 0.0))),
                (10.0, 10.0, Some((0.0, -5.0)), None),
            ],
        )]);
        let empty = outline(&[]);
        let bytes = file(
            &[
                record(&square, "Polygon"),
                record(&empty, "Layer 1"),
                record(&curve, "Curve"),
            ],
            (304.8, 609.6),
        );
        let drawing = parse_studio3(&bytes).unwrap();
        let (w, h) = drawing.page_mm.unwrap();
        assert!((w - 304.8).abs() < 1e-4 && (h - 609.6).abs() < 1e-4);
        assert_eq!(drawing.shapes.len(), 2);
        assert_eq!(drawing.shapes[0].kind, "Polygon");
        assert_eq!(
            drawing.shapes[0].path.to_svg(),
            "M10,10 L30,10 L30,30 L10,30 L10,10 Z"
        );
        // Handles are relative to their points.
        assert_eq!(drawing.shapes[1].path.to_svg(), "M0,0 C5,0 10,5 10,10");
        let document = drawing.to_document(&Media::default());
        assert_eq!(document.shapes.len(), 2);
        assert!((document.media.height_mm - 609.6).abs() < 1e-4);
    }

    #[test]
    fn rejects_other_files() {
        assert_eq!(
            parse_studio3(b"silhouette04;\0\0\0"),
            Err(Studio3Error::NotStudio3(Some("silhouette04".into())))
        );
        assert_eq!(
            parse_studio3(b"<svg/>"),
            Err(Studio3Error::NotStudio3(None))
        );
        assert_eq!(parse_studio3(MAGIC), Err(Studio3Error::Truncated));
    }
}
