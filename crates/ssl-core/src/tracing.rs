//! Turning a raster image into a cut contour.
//!
//! PNGs with transparency are traced along the edge of their visible part,
//! like Silhouette's PNG import; images without transparency along their
//! dark areas, below a brightness threshold. The tracing itself is potrace
//! (the system library, GPL-2.0+), the algorithm Inkscape uses, so the
//! result is smooth curves rather than pixel staircases.

use std::path::Path as FilePath;

use image::{RgbaImage, imageops::FilterType};
use kurbo::{Affine, BezPath};

use crate::geom::boolean::outer_outline;

/// Larger images are scaled down before tracing: at 2000 px a 30 cm cut is
/// still ~0.15 mm per pixel, well below what a blade can follow.
pub const MAX_TRACE_SIDE_PX: u32 = 2000;
const FALLBACK_DPI: f64 = 96.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TraceOptions {
    /// Alpha (transparency mode) or brightness (otherwise), 0..255.
    pub threshold: u8,
    /// Trace the light areas instead of the dark ones (no transparency).
    pub invert: bool,
    pub outer_edge_only: bool,
    /// Ignore blobs smaller than this many source pixels.
    pub speck_area_px: u32,
}

impl Default for TraceOptions {
    fn default() -> Self {
        TraceOptions {
            threshold: 128,
            invert: false,
            outer_edge_only: false,
            speck_area_px: 4,
        }
    }
}

/// A loaded image with its resolution, if the file says.
pub struct SourceImage {
    pub pixels: RgbaImage,
    /// Dots per mm from the file's metadata (PNG pHYs, JPEG JFIF, BMP).
    pub dots_per_mm: Option<f64>,
}

pub fn load_image(file_path: impl AsRef<FilePath>) -> Result<SourceImage, String> {
    let bytes = std::fs::read(file_path).map_err(|e| e.to_string())?;
    let decoded = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
    Ok(SourceImage {
        pixels: decoded.to_rgba8(),
        dots_per_mm: dots_per_mm(&bytes),
    })
}

/// True if the image actually uses its alpha channel (a fully opaque one
/// doesn't count).
pub fn has_transparency(image: &RgbaImage) -> bool {
    image.pixels().any(|p| p.0[3] < 255)
}

/// Row-major, true where the contour should enclose.
pub fn image_mask(image: &RgbaImage, options: &TraceOptions) -> Vec<bool> {
    if has_transparency(image) {
        return image
            .pixels()
            .map(|p| p.0[3] >= options.threshold)
            .collect();
    }
    image
        .pixels()
        .map(|p| {
            let [r, g, b, _] = p.0;
            let luminance = r as f64 * 0.299 + g as f64 * 0.587 + b as f64 * 0.114;
            (luminance < options.threshold as f64) != options.invert
        })
        .collect()
}

/// The contour as a path in the image's own pixel coordinates (even when
/// it was scaled down for tracing). Even-odd: nested curves alternate
/// outline and hole.
pub fn trace_image(image: &RgbaImage, options: &TraceOptions, max_side: u32) -> BezPath {
    let (w, h) = image.dimensions();
    let mut scale = (max_side as f64 / w.max(h).max(1) as f64).min(1.0);
    let scaled;
    let traced = if scale < 1.0 {
        let (sw, sh) = (
            ((w as f64 * scale).round() as u32).max(1),
            ((h as f64 * scale).round() as u32).max(1),
        );
        scaled = image::imageops::resize(image, sw, sh, FilterType::Triangle);
        scale = sw as f64 / w as f64;
        &scaled
    } else {
        image
    };
    let mask = image_mask(traced, options);
    let speck_area = (options.speck_area_px as f64 * scale * scale).round() as i32;
    let mut path = potrace::trace(
        &mask,
        traced.width() as usize,
        traced.height() as usize,
        speck_area,
    );
    if options.outer_edge_only {
        path = outer_outline(&path);
    }
    if scale != 1.0 {
        path.apply_affine(Affine::scale(1.0 / scale));
    }
    path
}

/// Physical size from the image's resolution, if it has a sane one, else
/// at 96 dpi.
pub fn image_size_mm(width_px: u32, height_px: u32, dots_per_mm: Option<f64>) -> (f64, f64) {
    let dots = dots_per_mm
        .filter(|d| *d > 0.5)
        .unwrap_or(FALLBACK_DPI / 25.4);
    (width_px as f64 / dots, height_px as f64 / dots)
}

/// Horizontal resolution from PNG pHYs, JPEG JFIF or BMP headers.
pub fn dots_per_mm(bytes: &[u8]) -> Option<f64> {
    let be32 = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    let be16 = |b: &[u8]| u16::from_be_bytes([b[0], b[1]]) as f64;
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let mut at = 8;
        while at + 12 <= bytes.len() {
            let length = be32(&bytes[at..]) as usize;
            let kind = &bytes[at + 4..at + 8];
            if kind == b"pHYs" && length >= 9 && at + 17 <= bytes.len() {
                let x = be32(&bytes[at + 8..]) as f64;
                return (bytes[at + 16] == 1).then_some(x / 1000.0);
            }
            if kind == b"IDAT" {
                return None;
            }
            at += 12 + length;
        }
        return None;
    }
    if bytes.starts_with(&[0xFF, 0xD8]) {
        let mut at = 2;
        while at + 4 <= bytes.len() && bytes[at] == 0xFF {
            let marker = bytes[at + 1];
            let length = be16(&bytes[at + 2..]) as usize;
            if marker == 0xE0
                && bytes.get(at + 4..at + 9) == Some(b"JFIF\0")
                && at + 16 <= bytes.len()
            {
                let (units, x) = (bytes[at + 11], be16(&bytes[at + 12..]));
                return match units {
                    1 => Some(x / 25.4), // per inch
                    2 => Some(x / 10.0), // per cm
                    _ => None,
                };
            }
            if marker == 0xDA {
                break;
            }
            at += 2 + length;
        }
        return None;
    }
    if bytes.starts_with(b"BM") && bytes.len() >= 42 {
        let x = i32::from_le_bytes([bytes[38], bytes[39], bytes[40], bytes[41]]);
        return (x > 0).then_some(x as f64 / 1000.0);
    }
    None
}

mod potrace {
    //! Minimal bindings to libpotrace (potracelib.h).

    use std::os::raw::{c_double, c_int, c_ulong, c_void};

    use kurbo::BezPath;

    type Word = c_ulong;
    const BITS: usize = Word::BITS as usize;
    const CURVETO: c_int = 1;

    #[repr(C)]
    struct Progress {
        callback: Option<extern "C" fn(c_double, *mut c_void)>,
        data: *mut c_void,
        min: c_double,
        max: c_double,
        epsilon: c_double,
    }

    #[repr(C)]
    struct Param {
        turdsize: c_int,
        turnpolicy: c_int,
        alphamax: c_double,
        opticurve: c_int,
        opttolerance: c_double,
        progress: Progress,
    }

    #[repr(C)]
    struct Bitmap {
        w: c_int,
        h: c_int,
        dy: c_int,
        map: *mut Word,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct DPoint {
        x: c_double,
        y: c_double,
    }

    #[repr(C)]
    struct Curve {
        n: c_int,
        tag: *mut c_int,
        c: *mut [DPoint; 3],
    }

    #[repr(C)]
    struct PathNode {
        area: c_int,
        sign: c_int,
        curve: Curve,
        next: *mut PathNode,
        childlist: *mut PathNode,
        sibling: *mut PathNode,
        private: *mut c_void,
    }

    #[repr(C)]
    struct State {
        status: c_int,
        plist: *mut PathNode,
        private: *mut c_void,
    }

    unsafe extern "C" {
        fn potrace_param_default() -> *mut Param;
        fn potrace_param_free(p: *mut Param);
        fn potrace_trace(param: *const Param, bm: *const Bitmap) -> *mut State;
        fn potrace_state_free(st: *mut State);
    }

    /// Trace the true pixels of a row-major mask; coordinates are pixels
    /// with y down, like the image.
    pub fn trace(mask: &[bool], width: usize, height: usize, turdsize: c_int) -> BezPath {
        let mut path = BezPath::new();
        if width == 0 || height == 0 || !mask.iter().any(|m| *m) {
            return path;
        }
        let dy = width.div_ceil(BITS);
        let mut words: Vec<Word> = vec![0; dy * height];
        for y in 0..height {
            for x in 0..width {
                if mask[y * width + x] {
                    words[y * dy + x / BITS] |= (1 as Word) << (BITS - 1 - x % BITS);
                }
            }
        }
        let bitmap = Bitmap {
            w: width as c_int,
            h: height as c_int,
            dy: dy as c_int,
            map: words.as_mut_ptr(),
        };
        // SAFETY: the param and state come from potrace and are freed with
        // its own functions; the bitmap's words outlive the trace call, and
        // curve arrays are read within their stated lengths.
        unsafe {
            let param = potrace_param_default();
            if param.is_null() {
                return path;
            }
            (*param).turdsize = turdsize;
            let state = potrace_trace(param, &bitmap);
            potrace_param_free(param);
            if state.is_null() {
                return path;
            }
            if (*state).status == 0 {
                let mut node = (*state).plist;
                while !node.is_null() {
                    let curve = &(*node).curve;
                    let n = curve.n as usize;
                    if n > 0 {
                        let tags = std::slice::from_raw_parts(curve.tag, n);
                        let points = std::slice::from_raw_parts(curve.c, n);
                        let p = |d: DPoint| (d.x, d.y);
                        path.move_to(p(points[n - 1][2]));
                        for (tag, c) in tags.iter().zip(points) {
                            if *tag == CURVETO {
                                path.curve_to(p(c[0]), p(c[1]), p(c[2]));
                            } else {
                                // A corner: straight to the corner point, then on.
                                path.line_to(p(c[1]));
                                path.line_to(p(c[2]));
                            }
                        }
                        path.close_path();
                    }
                    node = (*node).next;
                }
            }
            potrace_state_free(state);
        }
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::path::bounds;
    use image::Rgba;
    use kurbo::{Point, Rect, Shape};

    fn image(w: u32, h: u32, background: [u8; 4]) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba(background))
    }

    fn fill(img: &mut RgbaImage, color: [u8; 4], inside: impl Fn(f64, f64) -> bool) {
        for (x, y, p) in img.enumerate_pixels_mut() {
            if inside(x as f64 + 0.5, y as f64 + 0.5) {
                *p = Rgba(color);
            }
        }
    }

    fn circle(cx: f64, cy: f64, r: f64) -> impl Fn(f64, f64) -> bool {
        move |x, y| (x - cx).hypot(y - cy) <= r
    }

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> impl Fn(f64, f64) -> bool {
        move |x, y| x >= x0 && x < x1 && y >= y0 && y < y1
    }

    fn circle_png() -> RgbaImage {
        let mut img = image(200, 200, [0, 0, 0, 0]);
        fill(&mut img, [255, 0, 0, 255], circle(100.0, 100.0, 50.0));
        img
    }

    fn contains(path: &BezPath, x: f64, y: f64) -> bool {
        path.winding(Point::new(x, y)) % 2 != 0
    }

    #[test]
    fn transparency_is_detected_only_when_actually_used() {
        assert!(has_transparency(&circle_png()));
        assert!(!has_transparency(&image(10, 10, [255, 255, 255, 255])));
    }

    #[test]
    fn png_transparency_traces_the_visible_shape_as_curves() {
        let path = trace_image(&circle_png(), &TraceOptions::default(), MAX_TRACE_SIDE_PX);
        assert!(contains(&path, 100.0, 100.0));
        assert!(!contains(&path, 10.0, 10.0));
        let b = bounds(&path).unwrap();
        assert!(
            (b.x0 - 50.0).abs() < 1.5 && (b.x1 - 150.0).abs() < 1.5,
            "{b:?}"
        );
        let curves = path
            .elements()
            .iter()
            .filter(|e| matches!(e, kurbo::PathEl::CurveTo(..)))
            .count();
        assert!(curves >= 4 && path.elements().len() < 100);
    }

    #[test]
    fn image_without_transparency_traces_dark_areas_or_light_ones_inverted() {
        let mut img = image(200, 200, [255, 255, 255, 255]);
        fill(&mut img, [0, 0, 0, 255], rect(40.0, 60.0, 120.0, 110.0));
        let path = trace_image(&img, &TraceOptions::default(), MAX_TRACE_SIDE_PX);
        assert!(contains(&path, 80.0, 85.0) && !contains(&path, 10.0, 10.0));
        assert!((bounds(&path).unwrap().width() - 80.0).abs() < 1.5);

        let inverted = trace_image(
            &img,
            &TraceOptions {
                invert: true,
                ..Default::default()
            },
            MAX_TRACE_SIDE_PX,
        );
        assert!(contains(&inverted, 10.0, 10.0) && !contains(&inverted, 80.0, 85.0));
    }

    #[test]
    fn holes_are_kept_unless_outer_edge_only() {
        let mut ring = image(200, 200, [0, 0, 0, 0]);
        fill(&mut ring, [0, 0, 255, 255], circle(100.0, 100.0, 80.0));
        fill(&mut ring, [0, 0, 0, 0], circle(100.0, 100.0, 30.0));
        let full = trace_image(&ring, &TraceOptions::default(), MAX_TRACE_SIDE_PX);
        assert!(contains(&full, 40.0, 100.0) && !contains(&full, 100.0, 100.0));
        let outer = trace_image(
            &ring,
            &TraceOptions {
                outer_edge_only: true,
                ..Default::default()
            },
            MAX_TRACE_SIDE_PX,
        );
        assert!(contains(&outer, 100.0, 100.0));
    }

    #[test]
    fn specks_are_ignored() {
        let mut img = image(200, 200, [0, 0, 0, 0]);
        fill(&mut img, [0, 0, 0, 255], rect(20.0, 20.0, 120.0, 120.0));
        fill(&mut img, [0, 0, 0, 255], rect(170.0, 170.0, 172.0, 172.0));
        let speck = |o: TraceOptions| {
            bounds(&trace_image(&img, &o, MAX_TRACE_SIDE_PX))
                .unwrap()
                .contains(Point::new(171.0, 171.0))
        };
        assert!(!speck(TraceOptions {
            speck_area_px: 10,
            ..Default::default()
        }));
        assert!(speck(TraceOptions {
            speck_area_px: 0,
            ..Default::default()
        }));
    }

    #[test]
    fn large_images_are_traced_downscaled_but_returned_in_source_pixels() {
        let mut big = image(4000, 4000, [0, 0, 0, 0]);
        fill(&mut big, [255, 0, 0, 255], circle(2000.0, 2000.0, 1000.0));
        let b = bounds(&trace_image(&big, &TraceOptions::default(), 500)).unwrap();
        assert!(
            (b.x0 - 1000.0).abs() < 20.0 && (b.x1 - 3000.0).abs() < 20.0,
            "{b:?}"
        );
    }

    #[test]
    fn empty_image_gives_empty_path() {
        assert!(
            trace_image(
                &image(50, 50, [0, 0, 0, 0]),
                &TraceOptions::default(),
                MAX_TRACE_SIDE_PX
            )
            .elements()
            .is_empty()
        );
    }

    #[test]
    fn size_from_resolution_or_96_dpi_fallback() {
        let (w, h) = image_size_mm(300, 150, Some(300.0 / 25.4));
        assert!((w - 25.4).abs() < 0.01 && (h - 12.7).abs() < 0.01);
        let (w, _) = image_size_mm(300, 150, Some(1.0 / 25.4));
        assert!((w - 300.0 / 96.0 * 25.4).abs() < 0.01);
    }

    #[test]
    fn png_resolution_is_read() {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, 2, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_pixel_dims(Some(png::PixelDimensions {
                xppu: 11811,
                yppu: 11811,
                unit: png::Unit::Meter,
            }));
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&[0; 16])
                .unwrap();
        }
        assert!((dots_per_mm(&bytes).unwrap() - 11.811).abs() < 1e-9);
        let _ = Rect::ZERO;
    }
}
