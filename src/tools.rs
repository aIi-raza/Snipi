//! The editing tools and the settings each one draws with.

use egui::{Color32, Key};
use serde::{Deserialize, Serialize};

use crate::icons::Icon;
use crate::model::{FontChoice, RedactMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Crop,
    Text,
    Arrow,
    Rectangle,
    Ellipse,
    Pen,
    Highlighter,
    Step,
    Redact,
}

impl Tool {
    pub const ALL: [Tool; 10] = [
        Tool::Select,
        Tool::Crop,
        Tool::Text,
        Tool::Arrow,
        Tool::Rectangle,
        Tool::Ellipse,
        Tool::Pen,
        Tool::Highlighter,
        Tool::Step,
        Tool::Redact,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "Select and move",
            Tool::Crop => "Crop",
            Tool::Text => "Text",
            Tool::Arrow => "Arrow",
            Tool::Rectangle => "Rectangle",
            Tool::Ellipse => "Ellipse",
            Tool::Pen => "Pen",
            Tool::Highlighter => "Highlighter",
            Tool::Step => "Step number",
            Tool::Redact => "Blur",
        }
    }

    pub fn key(self) -> Key {
        match self {
            Tool::Select => Key::V,
            Tool::Crop => Key::C,
            Tool::Text => Key::T,
            Tool::Arrow => Key::A,
            Tool::Rectangle => Key::R,
            Tool::Ellipse => Key::E,
            Tool::Pen => Key::P,
            Tool::Highlighter => Key::H,
            Tool::Step => Key::S,
            Tool::Redact => Key::B,
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Tool::Select => Icon::Select,
            Tool::Crop => Icon::Crop,
            Tool::Text => Icon::Text,
            Tool::Arrow => Icon::Arrow,
            Tool::Rectangle => Icon::Rectangle,
            Tool::Ellipse => Icon::Ellipse,
            Tool::Pen => Icon::Pen,
            Tool::Highlighter => Icon::Highlighter,
            Tool::Step => Icon::Step,
            Tool::Redact => Icon::Blur,
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Tool::Select => "Drag to move. Snips snap together; hold Alt to stop that. Double-click text to edit it.",
            Tool::Crop => "Click a snip, then drag its handles. Press Enter when done. Nothing is deleted.",
            Tool::Text => "Click where the text should go. Press Esc to finish.",
            Tool::Arrow => "Drag from tail to tip. Hold Shift for straight angles.",
            Tool::Rectangle => "Drag to draw. Hold Shift for a square.",
            Tool::Ellipse => "Drag to draw. Hold Shift for a circle.",
            Tool::Pen => "Drag to draw.",
            Tool::Highlighter => "Drag to highlight.",
            Tool::Step => "Click to place the next number.",
            Tool::Redact => "Drag over anything private. Copies and exports hide it; saved projects keep the original.",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolSettings {
    pub pen_color: Color32,
    pub pen_width: f32,
    pub highlighter_color: Color32,
    pub highlighter_width: f32,
    pub shape_color: Color32,
    pub shape_width: f32,
    pub text_color: Color32,
    pub text_size: f32,
    pub text_background: Color32,
    pub text_bold: bool,
    pub text_font: FontChoice,
    pub step_color: Color32,
    pub step_size: f32,
    pub redact_mode: RedactMode,
    pub redact_strength: f32,
}

const RED: Color32 = Color32::from_rgb(211, 34, 42);

impl Default for ToolSettings {
    fn default() -> Self {
        Self {
            pen_color: RED,
            pen_width: 4.0,
            highlighter_color: Color32::from_rgba_unmultiplied(255, 230, 0, 110),
            highlighter_width: 18.0,
            shape_color: RED,
            shape_width: 4.0,
            text_color: RED,
            text_size: 28.0,
            text_background: Color32::TRANSPARENT,
            text_bold: true,
            text_font: FontChoice::SegoeUi,
            step_color: RED,
            step_size: 36.0,
            redact_mode: RedactMode::Pixelate,
            redact_strength: 14.0,
        }
    }
}

/// Drawing colours offered in the colour menu.
pub const DRAWING_COLORS: [(Color32, &str); 8] = [
    (RED, "Red"),
    (Color32::from_rgb(242, 140, 40), "Orange"),
    (Color32::from_rgb(255, 230, 0), "Yellow"),
    (Color32::from_rgb(46, 139, 87), "Green"),
    (Color32::from_rgb(36, 104, 216), "Blue"),
    (Color32::from_rgb(136, 23, 152), "Purple"),
    (Color32::from_rgb(20, 33, 40), "Black"),
    (Color32::from_rgb(255, 255, 255), "White"),
];
