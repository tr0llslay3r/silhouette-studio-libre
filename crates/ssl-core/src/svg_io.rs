//! SVG is the project format (we deliberately avoid the undocumented,
//! proprietary .studio3 format). What other programs don't know about
//! round-trips through custom `data-ssl-*` attributes, so a project reopens
//! losslessly and still shows fine in any SVG viewer.
//!
//! The root `<svg>` width/height are the page (mat/roll) size in mm. Shapes
//! are saved as paths in page coordinates, bottom-most first.

use std::fmt::Write as _;
use std::path::Path as FilePath;
use std::str::FromStr;

use kurbo::{Affine, BezPath, Point, Rect};

use crate::color::Rgba;
use crate::document::Document;
use crate::geom::{FillRule, path};
use crate::line_type::{LineType, SSL_LINE_TYPE_ATTR};
use crate::shape::{DEFAULT_FILL_COLOR, DEFAULT_LINE_COLOR, Geometry, Shape, TextData, TextStyle};

pub const PROJECT_EXTENSION: &str = "svg";

pub const SSL_MATERIAL_COLOR_ATTR: &str = "data-ssl-material-color";
/// Space-separated group ids, outermost first, flat rather than nested <g>.
pub const SSL_GROUPS_ATTR: &str = "data-ssl-groups";
/// Editable text: the text, its style, and the transform from the plain
/// outline to the saved (page-coordinate) path. The path itself is still
/// the outline, so other programs -- and this one, if the font is
/// missing -- show exactly what will be cut.
pub const SSL_TEXT_ATTR: &str = "data-ssl-text";
pub const SSL_FONT_ATTR: &str = "data-ssl-font";
pub const SSL_TEXT_HEIGHT_ATTR: &str = "data-ssl-text-height";
/// "bold", "italic", "bold italic" or "".
pub const SSL_TEXT_STYLE_ATTR: &str = "data-ssl-text-style";
/// "m11 m12 m21 m22 dx dy"
pub const SSL_TEXT_TRANSFORM_ATTR: &str = "data-ssl-text-transform";

#[derive(Debug)]
pub enum SvgError {
    Io(std::io::Error),
    Xml(roxmltree::Error),
    NotSvg,
}

impl std::fmt::Display for SvgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SvgError::Io(e) => write!(f, "{e}"),
            SvgError::Xml(e) => write!(f, "{e}"),
            SvgError::NotSvg => write!(f, "not an SVG file"),
        }
    }
}

impl std::error::Error for SvgError {}

impl From<std::io::Error> for SvgError {
    fn from(e: std::io::Error) -> Self {
        SvgError::Io(e)
    }
}

/// Read a project (or any SVG) into a fresh document.
pub fn load_svg(file_path: impl AsRef<FilePath>) -> Result<Document, SvgError> {
    let text = std::fs::read_to_string(file_path)?;
    parse_svg(&text)
}

pub fn parse_svg(text: &str) -> Result<Document, SvgError> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let xml = roxmltree::Document::parse_with_options(text, options).map_err(SvgError::Xml)?;
    let root = xml.root_element();
    if root.tag_name().name() != "svg" {
        return Err(SvgError::NotSvg);
    }

    let mut document = Document::new();
    let view_box = root.attribute("viewBox").and_then(parse_view_box);
    let width = root
        .attribute("width")
        .and_then(length_mm)
        .filter(|w| *w > 0.0);
    let height = root
        .attribute("height")
        .and_then(length_mm)
        .filter(|h| *h > 0.0);
    // Unitless sizes are user units, which this app treats as millimetres.
    let (page_w, page_h) = match (width, height, view_box) {
        (Some(w), Some(h), _) => (Some(w), Some(h)),
        (_, _, Some(vb)) => (
            Some(width.unwrap_or(vb.width())),
            Some(height.unwrap_or(vb.height())),
        ),
        _ => (width, height),
    };
    if let (Some(w), Some(h)) = (page_w, page_h) {
        document.media.width_mm = w;
        document.media.height_mm = h;
    }
    if let Some(color) = root
        .attribute(SSL_MATERIAL_COLOR_ATTR)
        .and_then(Rgba::parse)
    {
        document.media.material_color = color;
    }
    let root_transform = match (view_box, page_w, page_h) {
        (Some(vb), Some(w), Some(h)) if vb.width() > 0.0 && vb.height() > 0.0 => {
            Affine::scale_non_uniform(w / vb.width(), h / vb.height())
                * Affine::translate((-vb.x0, -vb.y0))
        }
        _ => Affine::IDENTITY,
    };

    let style = Style::default().inherit(root);
    for child in root.children().filter(|n| n.is_element()) {
        walk(child, root_transform, &style, &mut document);
    }
    Ok(document)
}

/// Presentation attributes that inherit down the tree.
#[derive(Clone, Default)]
struct Style {
    fill: Option<String>,
    fill_opacity: Option<String>,
    stroke: Option<String>,
    stroke_opacity: Option<String>,
    fill_rule: Option<String>,
}

impl Style {
    fn inherit(&self, node: roxmltree::Node) -> Style {
        let mut style = self.clone();
        let mut set = |name: &str, value: &str| {
            let value = Some(value.trim().to_string());
            match name.trim() {
                "fill" => style.fill = value,
                "fill-opacity" => style.fill_opacity = value,
                "stroke" => style.stroke = value,
                "stroke-opacity" => style.stroke_opacity = value,
                "fill-rule" => style.fill_rule = value,
                _ => {}
            }
        };
        for attr in node.attributes() {
            set(attr.name(), attr.value());
        }
        // The style attribute wins over presentation attributes.
        if let Some(css) = node.attribute("style") {
            for declaration in css.split(';') {
                if let Some((name, value)) = declaration.split_once(':') {
                    set(name, value);
                }
            }
        }
        style
    }
}

const SKIPPED: [&str; 13] = [
    "defs",
    "clipPath",
    "mask",
    "symbol",
    "marker",
    "pattern",
    "linearGradient",
    "radialGradient",
    "style",
    "metadata",
    "title",
    "desc",
    "text",
];

fn walk(
    node: roxmltree::Node,
    parent_transform: Affine,
    parent_style: &Style,
    document: &mut Document,
) {
    let name = node.tag_name().name();
    if SKIPPED.contains(&name) || node.attribute("display") == Some("none") {
        return;
    }
    let transform = parent_transform
        * node
            .attribute("transform")
            .map(parse_transform)
            .unwrap_or_default();
    let style = parent_style.inherit(node);
    if matches!(name, "g" | "svg" | "a" | "switch") {
        for child in node.children().filter(|n| n.is_element()) {
            walk(child, transform, &style, document);
        }
        return;
    }
    let Some(local) = element_path(node) else {
        return;
    };
    let bez = path::normalized(&path::transformed(&local, transform));
    if path::is_empty(&bez) {
        return;
    }
    let fill_rule = if style.fill_rule.as_deref() == Some("evenodd") {
        FillRule::EvenOdd
    } else {
        FillRule::NonZero
    };
    let line_type = node
        .attribute(SSL_LINE_TYPE_ATTR)
        .and_then(LineType::parse)
        .unwrap_or_default();
    let line_color = parse_color(
        style.stroke.as_deref(),
        style.stroke_opacity.as_deref(),
        DEFAULT_LINE_COLOR,
    );
    let fill_color = parse_color(
        style.fill.as_deref(),
        style.fill_opacity.as_deref(),
        DEFAULT_FILL_COLOR,
    );
    let group_path = node
        .attribute(SSL_GROUPS_ATTR)
        .map(|groups| groups.split_whitespace().map(String::from).collect())
        .unwrap_or_default();
    let geometry = match text_from_attrs(node) {
        Some(text) => Geometry::Text {
            path: bez,
            fill_rule,
            text,
        },
        None => Geometry::Path {
            path: bez,
            fill_rule,
        },
    };
    let mut shape = Shape::new(geometry, line_type).with_colors(line_color, fill_color);
    shape.group_path = group_path;
    document.add(shape);
}

fn number(node: roxmltree::Node, name: &str) -> f64 {
    node.attribute(name)
        .and_then(length_user_units)
        .unwrap_or(0.0)
}

fn element_path(node: roxmltree::Node) -> Option<BezPath> {
    match node.tag_name().name() {
        "path" => BezPath::from_svg(node.attribute("d")?).ok(),
        "rect" => {
            let rect = Rect::from_origin_size(
                (number(node, "x"), number(node, "y")),
                (number(node, "width"), number(node, "height")),
            );
            if rect.width() <= 0.0 || rect.height() <= 0.0 {
                return None;
            }
            let rx = node.attribute("rx").and_then(length_user_units);
            let ry = node.attribute("ry").and_then(length_user_units);
            let radius = rx
                .or(ry)
                .unwrap_or(0.0)
                .min(rect.width() / 2.0)
                .min(rect.height() / 2.0);
            Some(path::rounded_rect_path(rect, radius))
        }
        "circle" => {
            let (cx, cy, r) = (number(node, "cx"), number(node, "cy"), number(node, "r"));
            (r > 0.0).then(|| path::ellipse_path(Rect::new(cx - r, cy - r, cx + r, cy + r)))
        }
        "ellipse" => {
            let (cx, cy) = (number(node, "cx"), number(node, "cy"));
            let (rx, ry) = (number(node, "rx"), number(node, "ry"));
            (rx > 0.0 && ry > 0.0)
                .then(|| path::ellipse_path(Rect::new(cx - rx, cy - ry, cx + rx, cy + ry)))
        }
        "line" => {
            let mut bez = BezPath::new();
            bez.move_to((number(node, "x1"), number(node, "y1")));
            bez.line_to((number(node, "x2"), number(node, "y2")));
            Some(bez)
        }
        name @ ("polyline" | "polygon") => {
            let points: Vec<Point> = svgtypes::PointsParser::from(node.attribute("points")?)
                .map(|(x, y)| Point::new(x, y))
                .collect();
            let (first, rest) = points.split_first()?;
            let mut bez = BezPath::new();
            bez.move_to(*first);
            rest.iter().for_each(|p| bez.line_to(*p));
            if name == "polygon" {
                bez.close_path();
            }
            Some(bez)
        }
        _ => None,
    }
}

fn parse_view_box(text: &str) -> Option<Rect> {
    let numbers: Vec<f64> = text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    match numbers[..] {
        [x, y, w, h] => Some(Rect::from_origin_size((x, y), (w, h))),
        _ => None,
    }
}

/// A root width/height in mm; unitless means user units, i.e. mm here.
fn length_mm(text: &str) -> Option<f64> {
    use svgtypes::LengthUnit as U;
    let length = svgtypes::Length::from_str(text.trim()).ok()?;
    let factor = match length.unit {
        U::None | U::Mm => 1.0,
        U::Cm => 10.0,
        U::In => 25.4,
        U::Px => 25.4 / 96.0,
        U::Pt => 25.4 / 72.0,
        U::Pc => 25.4 / 6.0,
        _ => return None,
    };
    Some(length.number * factor)
}

/// A coordinate inside the drawing (user units; units ignored).
fn length_user_units(text: &str) -> Option<f64> {
    svgtypes::Length::from_str(text.trim())
        .ok()
        .map(|l| l.number)
}

fn parse_transform(text: &str) -> Affine {
    svgtypes::Transform::from_str(text)
        .map(|t| Affine::new([t.a, t.b, t.c, t.d, t.e, t.f]))
        .unwrap_or(Affine::IDENTITY)
}

fn parse_color(color: Option<&str>, opacity: Option<&str>, default: Rgba) -> Rgba {
    let Some(color) = color else { return default };
    if color == "none" {
        return Rgba::TRANSPARENT;
    }
    let Some(parsed) = Rgba::parse(color) else {
        return default;
    };
    match opacity.and_then(|o| o.trim().parse::<f64>().ok()) {
        Some(alpha) => parsed.with_alpha_f(alpha),
        None => parsed,
    }
}

fn text_from_attrs(node: roxmltree::Node) -> Option<TextData> {
    let text = node.attribute(SSL_TEXT_ATTR)?;
    let height: f64 = node.attribute(SSL_TEXT_HEIGHT_ATTR)?.trim().parse().ok()?;
    let numbers: Vec<f64> = node
        .attribute(SSL_TEXT_TRANSFORM_ATTR)?
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    if numbers.len() != 6 || height <= 0.0 {
        return None;
    }
    let words: Vec<&str> = node
        .attribute(SSL_TEXT_STYLE_ATTR)
        .unwrap_or("")
        .split_whitespace()
        .collect();
    Some(TextData {
        text: text.to_string(),
        style: TextStyle {
            family: node.attribute(SSL_FONT_ATTR).unwrap_or("").to_string(),
            height_mm: height,
            bold: words.contains(&"bold"),
            italic: words.contains(&"italic"),
        },
        transform: Affine::new(numbers.try_into().unwrap()),
    })
}

// -- saving -------------------------------------------------------------------

pub fn save_svg(file_path: impl AsRef<FilePath>, document: &Document) -> std::io::Result<()> {
    std::fs::write(file_path, to_svg_string(document))
}

/// The page is the mat, not an auto-cropped bounding box of the shapes, so
/// the coordinate space always matches the cutter's mat origin.
pub fn to_svg_string(document: &Document) -> String {
    let (w, h) = (document.media.width_mm, document.media.height_mm);
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let _ = writeln!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.3}\" height=\"{h:.3}\" viewBox=\"0.000 0.000 {w:.3} {h:.3}\" {SSL_MATERIAL_COLOR_ATTR}=\"{}\">",
        document.media.material_color.name()
    );
    // Bottom-most first: SVG paints in document order, and loading adds
    // shapes in document order, so stacking survives a reload.
    for shape in &document.shapes {
        let geometry = shape.scene_path();
        let _ = write!(
            out,
            "  <path d=\"{}\" fill-rule=\"{}\" {} {} {SSL_LINE_TYPE_ATTR}=\"{}\"",
            path_to_svg_d(&geometry),
            shape.fill_rule().svg_name(),
            color_attrs("fill", shape.fill_color),
            color_attrs("stroke", shape.line_color),
            shape.line_type.as_str(),
        );
        if !shape.group_path.is_empty() {
            let _ = write!(
                out,
                " {SSL_GROUPS_ATTR}=\"{}\"",
                escape(&shape.group_path.join(" "))
            );
        }
        if let Some(text) = shape.text() {
            out.push_str(&text_attrs(text, shape));
        }
        out.push_str(" />\n");
    }
    out.push_str("</svg>");
    out
}

/// fill="..."/stroke="..." (+ opacity if not opaque), or "none" when fully
/// transparent.
fn color_attrs(prefix: &str, color: Rgba) -> String {
    if color.a == 0 {
        return format!("{prefix}=\"none\"");
    }
    let mut attrs = format!("{prefix}=\"{}\"", color.name());
    if color.a != 255 {
        let _ = write!(attrs, " {prefix}-opacity=\"{:.3}\"", color.alpha_f());
    }
    attrs
}

pub fn path_to_svg_d(bez: &BezPath) -> String {
    use kurbo::PathEl::*;
    let mut parts = Vec::new();
    for el in bez.elements() {
        parts.push(match *el {
            MoveTo(p) => format!("M {} {}", p.x, p.y),
            LineTo(p) => format!("L {} {}", p.x, p.y),
            QuadTo(c, p) => format!("Q {} {} {} {}", c.x, c.y, p.x, p.y),
            CurveTo(a, b, p) => format!("C {} {} {} {} {} {}", a.x, a.y, b.x, b.y, p.x, p.y),
            ClosePath => "Z".to_string(),
        });
    }
    parts.join(" ")
}

/// The text's transform is saved in page coordinates, like the path.
fn text_attrs(text: &TextData, shape: &Shape) -> String {
    let scene = Affine::translate(shape.pos) * text.transform;
    let numbers: Vec<String> = scene.as_coeffs().iter().map(|n| format_float(*n)).collect();
    let mut words = Vec::new();
    if text.style.bold {
        words.push("bold");
    }
    if text.style.italic {
        words.push("italic");
    }
    format!(
        " {SSL_TEXT_ATTR}=\"{}\" {SSL_FONT_ATTR}=\"{}\" {SSL_TEXT_HEIGHT_ATTR}=\"{}\" {SSL_TEXT_STYLE_ATTR}=\"{}\" {SSL_TEXT_TRANSFORM_ATTR}=\"{}\"",
        escape(&text.text),
        escape(&text.style.family),
        format_float(text.style.height_mm),
        words.join(" "),
        numbers.join(" "),
    )
}

/// Like Python's repr(float): always with a decimal point.
fn format_float(value: f64) -> String {
    let text = format!("{value}");
    if text.contains(['.', 'e', 'i', 'N']) {
        text
    } else {
        format!("{text}.0")
    }
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            c => out.push(c),
        }
    }
    out
}
