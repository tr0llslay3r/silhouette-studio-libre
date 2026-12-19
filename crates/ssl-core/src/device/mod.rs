//! Talking to the cutter: the commands of a cut job (`commands`), the USB
//! connection (`usb`) and running a job in the background (`job`).
//!
//! The protocol is Graphtec's GPGL dialect as the Silhouette machines speak
//! it, as documented by inkscape-silhouette and robocut: ASCII commands
//! ended by ETX (0x03), a few ESC sequences for status queries, and
//! coordinates in device units of 1/20 mm, y (feed direction) first.

pub mod commands;
pub mod job;
pub mod usb;

pub use commands::{CutJob, JobSettings, ToolSettings, build_job};
pub use job::{JobHandle, JobPhase, JobProgress};
pub use usb::{Cutter, CutterInfo, DeviceError, Status, find_cutters};

pub const VENDOR_GRAPHTEC: u16 = 0x0b4d;
pub const VENDOR_CAMEO5_ALPHA: u16 = 0x3844;

/// A Silhouette model: what it is called and what it can do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Model {
    pub vendor: u16,
    pub product: u16,
    pub name: &'static str,
    /// Cuttable width (mm).
    pub width_mm: f64,
    /// Two tool holders (Cameo 3 and later, not the Portraits).
    pub two_tools: bool,
    /// Speaks the Cameo 4 dialect (also the Cameo 5 and Portrait 3/4): mats
    /// (TG), per-tool commands, tool setup query. The others are recognised
    /// but not supported yet.
    pub modern: bool,
    pub max_force: u32,
    pub max_speed: u32,
}

#[allow(clippy::too_many_arguments)]
const fn model(
    vendor: u16,
    product: u16,
    name: &'static str,
    width_mm: f64,
    two_tools: bool,
    modern: bool,
    max_force: u32,
    max_speed: u32,
) -> Model {
    Model {
        vendor,
        product,
        name,
        width_mm,
        two_tools,
        modern,
        max_force,
        max_speed,
    }
}

/// inkscape-silhouette's device table (Graphtec.py), the models it knows.
pub const MODELS: &[Model] = &[
    model(
        VENDOR_GRAPHTEC,
        0x110a,
        "Craft ROBO CC200-20",
        200.0,
        false,
        false,
        33,
        10,
    ),
    model(
        VENDOR_GRAPHTEC,
        0x111a,
        "Craft ROBO CC300-20",
        200.0,
        false,
        false,
        33,
        10,
    ),
    model(
        VENDOR_GRAPHTEC,
        0x111c,
        "Silhouette SD 1",
        200.0,
        false,
        false,
        33,
        10,
    ),
    model(
        VENDOR_GRAPHTEC,
        0x111d,
        "Silhouette SD 2",
        200.0,
        false,
        false,
        33,
        10,
    ),
    model(
        VENDOR_GRAPHTEC,
        0x1121,
        "Silhouette Cameo",
        304.0,
        false,
        false,
        33,
        10,
    ),
    model(
        VENDOR_GRAPHTEC,
        0x112b,
        "Silhouette Cameo 2",
        304.0,
        false,
        false,
        33,
        10,
    ),
    model(
        VENDOR_GRAPHTEC,
        0x112f,
        "Silhouette Cameo 3",
        304.8,
        true,
        false,
        33,
        10,
    ),
    model(
        VENDOR_GRAPHTEC,
        0x1137,
        "Silhouette Cameo 4",
        304.8,
        true,
        true,
        33,
        30,
    ),
    model(
        VENDOR_GRAPHTEC,
        0x1138,
        "Silhouette Cameo 4 Plus",
        372.0,
        true,
        true,
        33,
        30,
    ),
    model(
        VENDOR_GRAPHTEC,
        0x1139,
        "Silhouette Cameo 4 Pro",
        600.0,
        true,
        true,
        33,
        30,
    ),
    model(
        VENDOR_GRAPHTEC,
        0x1140,
        "Silhouette Cameo 5",
        330.2,
        true,
        true,
        33,
        30,
    ),
    model(
        VENDOR_GRAPHTEC,
        0x1141,
        "Silhouette Cameo 5 Plus",
        372.0,
        true,
        true,
        33,
        30,
    ),
    model(
        VENDOR_GRAPHTEC,
        0x1146,
        "Silhouette Cameo Pro MK II",
        609.0,
        true,
        true,
        33,
        30,
    ),
    model(
        VENDOR_GRAPHTEC,
        0x1123,
        "Silhouette Portrait",
        206.0,
        false,
        false,
        33,
        10,
    ),
    model(
        VENDOR_GRAPHTEC,
        0x1132,
        "Silhouette Portrait 2",
        203.0,
        false,
        false,
        33,
        10,
    ),
    model(
        VENDOR_GRAPHTEC,
        0x113a,
        "Silhouette Portrait 3",
        203.0,
        false,
        true,
        33,
        30,
    ),
    model(
        VENDOR_GRAPHTEC,
        0x113f,
        "Silhouette Portrait 4",
        216.0,
        false,
        true,
        33,
        30,
    ),
    model(
        VENDOR_CAMEO5_ALPHA,
        0x0001,
        "Silhouette Cameo 5 Alpha",
        330.2,
        true,
        true,
        40,
        30,
    ),
    model(
        VENDOR_CAMEO5_ALPHA,
        0x0002,
        "Silhouette Cameo 5 Alpha Plus",
        372.0,
        true,
        true,
        40,
        30,
    ),
];

pub fn model_for(vendor: u16, product: u16) -> Option<&'static Model> {
    MODELS
        .iter()
        .find(|m| m.vendor == vendor && m.product == product)
}

/// What a Cameo 4 reports in a tool holder (ESC NAK).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Empty,
    RatchetBlade,
    AutoBlade,
    DeepCutBlade,
    KraftBlade,
    RotaryBlade,
    Pen,
    Unknown(u32),
}

impl Tool {
    pub fn from_code(code: u32) -> Tool {
        match code {
            0 => Tool::Empty,
            1 => Tool::RatchetBlade,
            2 => Tool::AutoBlade,
            3 => Tool::DeepCutBlade,
            4 => Tool::KraftBlade,
            5 => Tool::RotaryBlade,
            7 => Tool::Pen,
            other => Tool::Unknown(other),
        }
    }

    /// English name; translate with `tr`.
    pub fn name(self) -> &'static str {
        use crate::i18n::tr_noop;
        match self {
            Tool::Empty => tr_noop("empty"),
            Tool::RatchetBlade => tr_noop("Ratchet Blade"),
            Tool::AutoBlade => tr_noop("AutoBlade"),
            Tool::DeepCutBlade => tr_noop("Deep-Cut Blade"),
            Tool::KraftBlade => tr_noop("Kraft Blade"),
            Tool::RotaryBlade => tr_noop("Rotary Blade"),
            Tool::Pen => tr_noop("Pen"),
            Tool::Unknown(_) => tr_noop("unknown tool"),
        }
    }
}

/// " 2, 0" -> [AutoBlade, Empty].
pub fn parse_tool_setup(response: &str) -> Vec<Tool> {
    response
        .split(',')
        .filter_map(|part| part.trim().parse::<u32>().ok())
        .map(Tool::from_code)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_and_tools() {
        let cameo4 = model_for(0x0b4d, 0x1137).unwrap();
        assert_eq!(cameo4.name, "Silhouette Cameo 4");
        assert!(cameo4.modern && cameo4.two_tools);
        assert!(model_for(0x0b4d, 0xffff).is_none());
        assert_eq!(
            parse_tool_setup(" 2, 0"),
            vec![Tool::AutoBlade, Tool::Empty]
        );
        assert_eq!(parse_tool_setup("7,1"), vec![Tool::Pen, Tool::RatchetBlade]);
        assert_eq!(parse_tool_setup(""), vec![]);
    }
}
