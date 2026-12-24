//! A single host serializes reviewed document transactions from both writers.
use bd_editor::{
    buffer::{Actor::*, Bias},
    document::*,
};

#[test]
fn two_views_and_reviewed_hunks() {
    let mut doc = Document::new(&"αβ\n".repeat(100_000)).unwrap();
    let base = doc.snapshot();
    let anchor = base.offset(90_000).unwrap();
    let mut view = Selection::at(anchor);
    let proposal = base
        .propose(
            Assistant,
            vec![(0..2, "hello".into()), (5..7, "世界".into())],
        )
        .unwrap();
    let shift = doc.edit(Human, 4..4, "!\n").unwrap();
    view.rebase(&shift);
    let accepted = doc.apply(proposal).unwrap();
    view.rebase(&accepted);
    assert_eq!(accepted.actor(), Assistant);
    assert_eq!(doc.snapshot().line(0), Some("helloβ!"));
    assert_eq!(doc.snapshot().line(2), Some("世界β"));
    assert_eq!(base.line(0), Some("αβ"));
    assert_eq!(doc.snapshot().position(view.head), Some((90_001, 0)));
    view.rebase(&doc.undo().unwrap());
    assert_eq!(view.head, anchor + 2);
    view.rebase(&doc.redo().unwrap());
    assert_eq!(view.head, anchor + 9);
}
#[test]
fn conflict_identity_and_atomicity() {
    let mut doc = Document::new("a👩‍💻b\nc").unwrap();
    let s = doc.snapshot();
    assert!(s.propose(Assistant, vec![(1..5, "bad".into())]).is_err());
    let p = s
        .propose(Assistant, vec![(0..1, "A".into()), (14..15, "C".into())])
        .unwrap();
    let mut other = Document::new("a👩‍💻b\nc").unwrap();
    assert_eq!(other.apply(p.clone()).err(), Some(Error::Unrelated));
    let delta = doc.edit(Human, 14..15, "d").unwrap();
    assert_eq!(delta.map(14, Bias::Left), 14);
    assert_eq!(doc.apply(p).err(), Some(Error::Conflict));
    assert_eq!(doc.snapshot().line(0), s.line(0));
    assert_eq!(doc.snapshot().revision(), 1);
}

#[test]
fn deterministic_replay_agrees_with_command_crdt() {
    use bd_editor::buffer::Buffer;
    let mut doc = Document::new("").unwrap();
    let mut crdt = Buffer::default();
    let mut x = 7u32;
    for i in 0..150 {
        x = x.wrapping_mul(1664525).wrapping_add(1013904223);
        let n = crdt.text().len();
        let a = x as usize % (n + 1);
        let b = (a + (i % 3)).min(n);
        let actor = if i % 2 == 0 { Human } else { Assistant };
        let text = ["xyz", "a\nb", "\n", "", "Q"][i % 5];
        crdt.replace(actor, crdt.revision(), a..b, text).unwrap();
        doc.edit(actor, a..b, text).unwrap();
        let s = doc.snapshot();
        assert_eq!(s.read(0..s.bytes()).unwrap(), crdt.text());
    }
}
#[test]
fn blocks_survive_random_multiline_splices_and_expiry() {
    let mut flat = "alpha\nbeta\ngamma\n".repeat(1000);
    let mut doc = Document::with_history(&flat, 8).unwrap();
    let old = doc
        .snapshot()
        .propose(Assistant, vec![(0..0, "hi".into())])
        .unwrap();
    for i in 0..1000 {
        let a = (i * 3791) % flat.len();
        let b = (a + i % 12).min(flat.len());
        let add = ["a\n", "\n\nb\nc", "1234567\n", "\nx\n\nyy"][i % 4];
        flat.replace_range(a..b, add);
        doc.edit(Human, a..b, add).unwrap();
        let s = doc.snapshot();
        let (line, col) = s.position(a).unwrap();
        assert_eq!(s.offset(line).unwrap() + col, a);
        if i % 100 == 0 {
            assert_eq!(s.read(0..s.bytes()).unwrap(), flat)
        }
    }
    assert_eq!(doc.review(&old), Err(Error::Expired));
    assert_eq!(doc.snapshot().read(0..flat.len()).unwrap(), flat);
}

#[test]
fn vertical_motion_preserves_cell_goals_across_tabs_and_clusters() {
    let s = Document::new("猫\te\u{301}\n123456789").unwrap().snapshot();
    assert_eq!(s.column(4, 4), Some(4));
    assert_eq!(s.at_column(0, 3, 4), Some(3));
    assert_eq!(s.at_column(1, 4, 4), Some(12));
    assert_eq!(s.at_column(0, 5, 4), Some(7));
}

#[test]
fn stream_preserves_final_lf_and_rejects_malformed_input() {
    let s = Document::from_lines(["alpha", "", "beta", ""], 0)
        .unwrap()
        .snapshot();
    assert_eq!(s.read(0..s.bytes()).unwrap(), "alpha\n\nbeta\n");
    assert!(Document::from_lines(["a\nb"], 1).is_err());
    assert_eq!(
        Document::from_lines(std::iter::empty::<String>(), 1)
            .unwrap()
            .snapshot()
            .lines(),
        1
    );
}

#[test]
fn adjacent_deletions_undo_at_a_single_right_biased_boundary() {
    let mut d = Document::new("abc").unwrap();
    let p = d
        .snapshot()
        .propose(
            Assistant,
            vec![(0..1, String::new()), (1..2, String::new())],
        )
        .unwrap();
    let delta = d.apply(p).unwrap();
    assert_eq!(delta.map(2, Bias::Right), 0);
    let inverse = d.undo().unwrap();
    assert_eq!(inverse.map(0, Bias::Left), 0);
    assert_eq!(inverse.map(0, Bias::Right), 2);
    d.edit(Human, 0..0, "new").unwrap();
    assert!(d.redo().is_none());
}

#[test]
fn every_byte_snaps_like_full_segmentation() {
    use unicode_segmentation::UnicodeSegmentation;
    for s in [
        "",
        "a👩‍💻e\u{301}b🦀",
        "字🎆🇦🇧🇨🇩🇪尾",
        "क्\u{200d}ष\u{301}",
        "👩🏽‍🚀!",
    ] {
        let snap = Document::new(s).unwrap().snapshot();
        let boundaries: Vec<_> = s
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .chain([s.len()])
            .collect();
        for n in 0..=s.len() {
            let left = boundaries.iter().rfind(|&&i| i <= n).unwrap();
            let right = boundaries.iter().find(|&&i| i >= n).unwrap();
            assert_eq!(snap.snap(n, Bias::Left), *left, "{s} at {n}");
            assert_eq!(snap.snap(n, Bias::Right), *right, "{s} at {n}");
        }
    }
}
