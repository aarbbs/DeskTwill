//! Original one-color line icons on a 24-unit grid, embedded in the executable.
use gpui::{Svg, prelude::*, px, rgb, svg};

#[derive(Clone, Copy)]
pub enum Icon {
    Home,
    Picture,
    Fullscreen,
    Monitor,
    Timer,
    Rotate,
    Previous,
    Next,
    Minus,
    Fit,
    Folder,
    Grid,
    Settings,
    Search,
    History,
    Note,
    Pin,
    Sidebar,
    Trash,
    Plus,
    Roll,
    Film,
    Mic,
    Slash,
    Click,
    Tune,
    Scan,
    Grip,
    Up,
    Down,
    Capture,
    Copy,
    Save,
    Close,
    Minimize,
    Maximize,
    Restore,
    Move,
    Keys,
    Shield,
    Network,
    Bell,
    Refresh,
    Select,
    Crop,
    Box,
    Arrow,
    Text,
    Brush,
    Mosaic,
    Undo,
    Redo,
    Check,
    Back,
    Play,
    Pause,
    Volume,
    Muted,
}

pub fn icon(glyph: Icon, size: f32, color: u32) -> Svg {
    let d = match glyph {
        Icon::Monitor => "M5 4H19Q21 4 21 6V15Q21 17 19 17H5Q3 17 3 15V6Q3 4 5 4ZM12 17V21M8 21H16",
        Icon::Timer => {
            "M9 2H15M12 2V5M18 7L20 5M20 13A8 8 0 1 1 4 13A8 8 0 1 1 20 13M12 9V13L15 15"
        }
        Icon::Fullscreen => "M9 4H4V9M15 4H20V9M4 15V20H9M20 15V20H15",
        Icon::Rotate => "M5 8A8 8 0 1 0 12 4H5M9 1L5 4L9 7M9 11H15V16H9Z",
        Icon::Picture => {
            "M5 4H19Q21 4 21 6V18Q21 20 19 20H5Q3 20 3 18V6Q3 4 5 4ZM3 16L8 11L13 16L16 13L21 18M14 9a1.5 1.5 0 1 0 3 0a1.5 1.5 0 1 0-3 0"
        }
        Icon::Previous => "M15 5L8 12L15 19",
        Icon::Next => "M9 5L16 12L9 19",
        Icon::Minus => "M5 12H19",
        Icon::Fit => "M8 4H3V9M16 4H21V9M3 15V20H8M21 15V20H16M7 9H17V15H7Z",
        Icon::Folder => {
            "M3 17V6Q3 4 5 4H10L13 7H19Q21 7 21 9V10M3 18L5 11H22L20 18Q19.7 20 18 20H5Q3 20 3 18Z"
        }
        Icon::Home => "M3 10.5 12 3l9 7.5V20a1 1 0 0 1-1 1h-5v-8H9v8H4a1 1 0 0 1-1-1z",
        Icon::Grid => "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
        Icon::Settings => {
            "M10 2h4l.7 2.6 2.2 1.3 2.6-.7 2 3.5-1.9 2v2.6l1.9 2-2 3.5-2.6-.7-2.2 1.3L14 22h-4l-.7-2.6-2.2-1.3-2.6.7-2-3.5 1.9-2v-2.6l-1.9-2 2-3.5 2.6.7 2.2-1.3ZM15.4 12a3.4 3.4 0 1 1-6.8 0 3.4 3.4 0 1 1 6.8 0"
        }
        Icon::Search => "M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 0 1 15 0M16 16l5 5",
        Icon::History => "M4 9A9 9 0 1 1 4 16M4 4V9H9M12 7V12L16 14",
        Icon::Note => {
            "M5 3H19Q21 3 21 5V14L14 21H5Q3 21 3 19V5Q3 3 5 3ZM14 21V16Q14 14 16 14H21M7 8H16M7 12H11"
        }
        Icon::Pin => "M6 3H18L15 6V11L19 15H5L9 11V6ZM12 15V21",
        Icon::Sidebar => "M5 4H19Q21 4 21 6V18Q21 20 19 20H5Q3 20 3 18V6Q3 4 5 4ZM9 4V20",
        Icon::Trash => {
            "M3 6H21M9 6V3H15V6M6 6L7 20Q7 21 8 21H16Q17 21 17 20L18 6M10 10V17M14 10V17"
        }
        Icon::Plus => "M5 12H19M12 5V19",
        Icon::Back => "M20 12H4M11 5L4 12L11 19",
        Icon::Play => "M6 4L20 12L6 20Z",
        Icon::Pause => "M8 5V19M16 5V19",
        Icon::Volume => "M3 9H7L12 5V19L7 15H3ZM16 9Q19 12 16 15M19 6Q25 12 19 18",
        Icon::Muted => "M3 9H7L12 5V19L7 15H3ZM16 9L22 15M22 9L16 15",
        Icon::Up => "M6 15l6-6 6 6",
        Icon::Down => "M6 9l6 6 6-6",
        Icon::Grip => "M8 5h.9M15 5h.9M8 12h.9M15 12h.9M8 19h.9M15 19h.9",
        Icon::Roll => {
            "M4 8V5Q4 3 6 3H18Q20 3 20 5V8M20 16V19Q20 21 18 21H6Q4 21 4 19V16M12 7V17M8.5 10.5L12 7L15.5 10.5M8.5 13.5L12 17L15.5 13.5"
        }
        Icon::Film => {
            "M4 5H15Q17 5 17 7V17Q17 19 15 19H4Q2 19 2 17V7Q2 5 4 5ZM17 10L22 7V17L17 14M6 9H9"
        }
        Icon::Slash => "M3 3L21 21",
        Icon::Click => {
            "M9 3V6M3 9H6M4 4L6 6M13 6L15 4M4 15L6 13M9 9L21 13L16 15L20 19L18 21L14 17L13 21Z"
        }
        Icon::Mic => "M9 6A3 3 0 0 1 15 6V12A3 3 0 0 1 9 12ZM5 11A7 7 0 0 0 19 11M12 18V21M9 21H15",
        Icon::Tune => {
            "M3 7H7M11 7H21M3 17H13M17 17H21M7 7A2 2 0 1 0 11 7A2 2 0 1 0 7 7M13 17A2 2 0 1 0 17 17A2 2 0 1 0 13 17"
        }
        Icon::Scan => "M6 3H3V7M18 3H21V7M6 21H3V17M18 21H21V17M7 8V7H17V8M12 7V17M9 17H15",
        Icon::Select => "M5 3L20 13L13 14L10 21Z M13 14L19 21",
        Icon::Crop => {
            "M3 3L8 8M3 8H8V3 M21 3L16 8M21 8H16V3 M3 21L8 16M3 16H8V21 M21 21L16 16M21 16H16V21"
        }
        Icon::Box => "M5 4H19Q21 4 21 6V18Q21 20 19 20H5Q3 20 3 18V6Q3 4 5 4Z",
        Icon::Arrow => "M4 20L20 4M9 4H20V15",
        Icon::Text => "M4 8V4H20V8M12 4V20M8 20H16",
        Icon::Brush => "M4 16L16 4Q18 2 20 4Q22 6 20 8L8 20L3 21Z M14 6L18 10M4 16L8 20",
        Icon::Mosaic => {
            "M3 3H21V21H3Z M9 3V21M15 3V21 M3 9H21M3 15H21 M5 6H7 M11 12H13M17 18H19 M17 6H19 M5 18H7"
        }
        Icon::Undo => "M9 4L3 10L9 16M4 10H14Q21 10 21 17V19",
        Icon::Redo => "M15 4L21 10L15 16M20 10H10Q3 10 3 17V19",
        Icon::Check => "M4 12L10 18L20 6",
        Icon::Capture => {
            "M3 8V5Q3 3 5 3H8 M16 3H19Q21 3 21 5V8 M21 16V19Q21 21 19 21H16 M8 21H5Q3 21 3 19V16 M12 8V16 M8 12H16"
        }
        Icon::Save => "M12 3V15 M7 10L12 15L17 10 M4 15V19Q4 21 6 21H18Q20 21 20 19V15",
        Icon::Copy => {
            "M5 15Q3 15 3 13V5Q3 3 5 3H13Q15 3 15 5 M10 8H19Q21 8 21 10V19Q21 21 19 21H10Q8 21 8 19V10Q8 8 10 8Z"
        }
        Icon::Close => "M5 5L19 19 M19 5L5 19",
        Icon::Minimize => "M4 12H20",
        Icon::Maximize => "M5 5H19V19H5Z",
        Icon::Restore => "M4 8H16V20H4Z M8 8V4H20V16H16",
        Icon::Move => {
            "M3 8V4H7 M10 4H13 M16 4H20V8 M3 11V14 M3 17V20H7 M10 20H12 M20 11V12 M13 13L16 22L18 18L22 16Z"
        }
        Icon::Keys => {
            "M4 5H20Q22 5 22 7V17Q22 19 20 19H4Q2 19 2 17V7Q2 5 4 5Z M6 9H6.5 M10 9H10.5 M14 9H14.5 M18 9H18.5 M8 14H16"
        }
        Icon::Bell => "M5 10a7 7 0 0 1 14 0v3l2 4H3l2-4ZM10 20a2.4 2.4 0 0 0 4 0",
        Icon::Network => {
            "M2 12A10 10 0 1 0 22 12A10 10 0 1 0 2 12M2 12H22M12 2C6 8 6 16 12 22C18 16 18 8 12 2Z"
        }
        Icon::Shield => "M12 2L20 5V11Q20 18 12 22Q4 18 4 11V5Z M12 8V13 M12 16V16.2",
        Icon::Refresh => "M4 10A8 8 0 1 1 5 17 M4 4V10H10",
    };
    let svg_data = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24"><path d="{d}" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
    );
    svg()
        .data(svg_data.as_bytes())
        .size(px(size))
        .text_color(rgb(color))
}
