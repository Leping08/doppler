//! The pictures on buttons, drawn in lines, 24 points to a side.

use super::*;

pub const RADAR: &str = "M12 21A9 9 0 1 1 21 12M12 16.6A4.6 4.6 0 1 1 16.6 12M12 12L18.6 5.4";
pub const CLOUD: &str = "M7 18.5H17A4 4 0 0 0 17.6 10.6A6 6 0 0 0 6.2 9.8A4.4 4.4 0 0 0 7 18.5Z";
pub const DROP: &str = "M12 3.5C12 3.5 6 10.2 6 14.8A6 6 0 0 0 18 14.8C18 10.2 12 3.5 12 3.5Z";
pub const AHEAD: &str = "M19.4 9.4A8 8 0 1 0 19.8 13.6M19.8 4.8V9.6H15M12 7.8V12.2L15 14.4";
pub const LAYERS: &str = "M12 4L21 9L12 14L3 9ZM3.6 13.6L12 18.3L20.4 13.6";
pub const HERE: &str =
    "M12 5.5A6.5 6.5 0 1 1 12 18.5A6.5 6.5 0 1 1 12 5.5ZM12 2V5.5M12 18.5V22M2 12H5.5M18.5 12H22M12 11.4A0.6 0.6 0 1 1 12 12.6A0.6 0.6 0 1 1 12 11.4Z";
pub const MORE: &str = "M5 7H19M5 12H19M5 17H19";
pub const CLOSE: &str = "M7 7L17 17M17 7L7 17";
pub const BACK: &str = "M14.5 5.5L8 12L14.5 18.5";
pub const ONWARD: &str = "M9.5 5.5L16 12L9.5 18.5";
pub const UP: &str = "M6 14.5L12 8.5L18 14.5";
pub const DOWN: &str = "M6 9.5L12 15.5L18 9.5";
pub const TICK: &str = "M4 12.5L9.5 18L20 6";

pub fn icon(path: &'static str, color: Color) -> El {
    canvas(Shape::new().stroke_svg(path, 1.8, LineCap::Round, color)).size(24.0, 24.0)
}

/// The same, this many points to a side.
pub fn small(path: &'static str, size: f32, color: Color) -> El {
    row().size(size, size).items_center().justify_center().child(icon(path, color).scale(size / 24.0))
}
