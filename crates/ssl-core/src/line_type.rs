//! Cut/score/draw/no-cut: the cutting instruction for a shape, stored as
//! a custom SVG attribute rather than inferred from stroke color (colors
//! are a separate, purely visual preview), and shown by dash pattern.

use crate::i18n::tr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum LineType {
    #[default]
    Cut,
    Score,
    Draw,
    NoCut,
}

pub const SSL_LINE_TYPE_ATTR: &str = "data-ssl-line-type";

impl LineType {
    pub const ALL: [LineType; 4] = [
        LineType::Cut,
        LineType::Score,
        LineType::Draw,
        LineType::NoCut,
    ];

    /// The value saved in project files.
    pub fn as_str(self) -> &'static str {
        match self {
            LineType::Cut => "cut",
            LineType::Score => "score",
            LineType::Draw => "draw",
            LineType::NoCut => "no_cut",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        LineType::ALL.into_iter().find(|t| t.as_str() == value)
    }

    /// English label; also the undo text.
    pub fn english_label(self) -> &'static str {
        match self {
            LineType::Cut => crate::i18n::tr_noop("Cut"),
            LineType::Score => crate::i18n::tr_noop("Score"),
            LineType::Draw => crate::i18n::tr_noop("Draw"),
            LineType::NoCut => crate::i18n::tr_noop("No cut"),
        }
    }

    pub fn label(self) -> String {
        tr(self.english_label())
    }
}
