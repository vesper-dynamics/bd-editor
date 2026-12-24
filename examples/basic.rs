//! Minimal standalone use of bd-editor.
use bd_editor::buffer::{Actor, Buffer};

fn main() -> Result<(), bd_editor::buffer::EditError> {
    let mut text = Buffer::default();
    text.replace(Actor::Human, 0, 0..0, "hello")?;
    let base = text.snapshot();

    text.replace(Actor::Assistant, text.revision(), 5..5, " world")?;
    println!("{:?}", text.diff_since(&base));
    Ok(())
}
