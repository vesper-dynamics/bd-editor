//! Review a delayed assistant proposal while a person keeps working elsewhere.
use bd_editor::{
    buffer::Actor,
    document::{Document, Error, Selection},
};

fn main() -> Result<(), Error> {
    let mut doc = Document::new("tea\nmilk")?;
    let base = doc.snapshot();
    let mut second = Selection::at(4);
    let proposal = base.propose(Actor::Assistant, vec![(0..3, "coffee".into())])?;
    second.rebase(&doc.edit(Actor::Human, 8..8, " and sugar")?);
    let targets = doc.review(&proposal)?;
    assert_eq!(targets[0], 0..3);
    // In a real application, show the target and new text and wait for consent here.
    let accepted = doc.apply(proposal)?;
    second.rebase(&accepted);
    assert_eq!(second.head, 7);
    assert_eq!(accepted.snapshot().line(1), Some("milk and sugar"));
    assert_eq!(base.line(0), Some("tea"));
    assert_eq!(
        doc.undo().ok_or(Error::Expired)?.snapshot().line(0),
        Some("tea")
    );
    Ok(())
}
