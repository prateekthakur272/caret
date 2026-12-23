//! Shared chrome components. Specimens live in `design/caret-components.html`.

mod button;
mod field;
mod kbd;
mod list_row;
mod panel;
mod segmented;
mod toggle;

pub use button::Button;
pub use field::Field;
pub use kbd::Kbd;
pub use list_row::ListRow;
pub use panel::Panel;
pub use segmented::Segmented;
pub use toggle::Toggle;

/// Corner radius shared by every control, in pixels.
pub const RADIUS: f32 = 3.0;

/// Font for keyboard shortcuts. Monospace fonts such as Menlo draw `⌘` and `⇧`
/// at different heights from letters; the system font aligns them.
pub const SHORTCUT_FONT: &str = ".SystemUIFont";
