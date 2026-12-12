//! Build a shop setup sheet from a saved or live Chipwise job snapshot.

mod diagram;
mod format;
pub mod input;
mod model;
pub mod program_facts;
mod render;
mod text;

pub use input::ReportInput;
pub use model::{
    build_model, generated_at, Hold, HoldCause, HoldSetup, HoldTarget, SheetModel, Warning,
};
pub use render::{render_html, render_html_with_text_link, render_json};
pub use text::render_text;
