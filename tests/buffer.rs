use bd_editor::{
    Draft, Proposal,
    buffer::{
        Actor::*, Anchor, AnchoredProposal, Bias, Buffer, EditError, ProposalError, RebaseOutcome,
    },
};

#[test]
fn concurrent_siblings_converge_and_duplicate_delivery_is_inert() {
    let mut a = Buffer::default();
    a.replace(Human, 0, 0..0, "ab").unwrap();
    let mut b = a.clone();
    a.replace(Human, 1, 1..1, "α").unwrap();
    b.replace(Assistant, 1, 1..1, "β").unwrap();
    let old = a.clone();
    a.merge(&b).unwrap();
    b.merge(&old).unwrap();
    assert_eq!(a.text(), "aβαb");
    assert_eq!(a.text(), b.text());
    let rev = a.revision();
    a.merge(&b).unwrap();
    assert_eq!(rev, a.revision());
}

#[test]
fn undo_preserves_children_and_independent_deletions() {
    let mut a = Buffer::default();
    a.replace(Assistant, 0, 0..0, "abc").unwrap();
    a.replace(Human, 1, 1..1, "!").unwrap();
    a.history(Assistant, false).unwrap();
    assert_eq!(a.text(), "!");
    a.history(Assistant, true).unwrap();
    assert_eq!(a.text(), "a!bc");

    let mut b = a.clone();
    a.replace(Assistant, 4, 0..1, "").unwrap();
    b.replace(Human, 4, 0..1, "").unwrap();
    a.merge(&b).unwrap();
    a.history(Assistant, false).unwrap();
    assert_eq!(a.text(), "!bc");
}

#[test]
fn rejected_edits_do_not_change_revision() {
    let mut b = Buffer::default();
    b.replace(Human, 0, 0..0, "é").unwrap();
    for (rev, range, s, err) in [
        (0, 0..0, "ls", EditError::Stale),
        (1, 1..2, "", EditError::InvalidRange),
        (1, 0..2, "\x1b", EditError::InvalidText),
    ] {
        assert_eq!(b.replace(Assistant, rev, range, s), Err(err));
    }
    assert_eq!(b.text(), "é");
    assert_eq!(b.revision(), 1);
}

#[test]
fn replay_agrees_with_incremental_splices() {
    let mut replica = Buffer::default();
    let mut seed = 42_u32;
    let mut next = |limit: usize| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as usize % limit
    };
    for i in 0..300 {
        let start = next(replica.text().len() + 1);
        let end = start + next(replica.text().len() + 1 - start);
        let actor = if i % 2 == 0 { Human } else { Assistant };
        replica
            .replace(
                actor,
                replica.revision(),
                start..end,
                ["a", "bc", ""][next(3)],
            )
            .unwrap();
        let mut replay = Buffer::default();
        replay.merge(&replica).unwrap();
        assert_eq!(replay.text(), replica.text());
    }
}

#[test]
fn anchor_bias_distinguishes_insertions_at_boundary() {
    let mut b = Buffer::default();
    b.replace(Human, 0, 0..0, "ab").unwrap();
    let start = b.anchor_at(0, Bias::Left).unwrap();
    let left = b.anchor_at(1, Bias::Left).unwrap();
    let right = b.anchor_at(1, Bias::Right).unwrap();
    let end = b.anchor_at(2, Bias::Right).unwrap();

    b.replace(Human, b.revision(), 1..1, "XY").unwrap();
    assert_eq!(b.text(), "aXYb");
    assert_eq!(b.resolve(left), Some(1));
    assert_eq!(b.resolve(right), Some(3));

    b.replace(Human, b.revision(), 0..0, "0").unwrap();
    b.replace(Human, b.revision(), b.text().len()..b.text().len(), "9")
        .unwrap();
    assert_eq!(b.text(), "0aXYb9");
    assert_eq!(b.resolve(start), Some(0));
    assert_eq!(b.resolve(end), Some(b.text().len()));

    // Invalid scalar boundaries and out-of-bounds offsets return None.
    b.replace(Human, b.revision(), 0..0, "é").unwrap();
    assert_eq!(b.anchor_at(1, Bias::Left), None);
    assert_eq!(b.anchor_at(b.text().len() + 1, Bias::Right), None);
    let inverted = std::ops::Range { start: 3, end: 2 };
    assert_eq!(b.anchor_range(inverted, Bias::Left, Bias::Right), None);
}

#[test]
fn deleted_anchor_remains_deterministic_and_recovers_on_undo() {
    let mut b = Buffer::default();
    b.replace(Human, 0, 0..0, "pre mid post").unwrap();
    let target = b.anchor_range(4..7, Bias::Right, Bias::Left).unwrap();
    assert_eq!(&b.text()[b.resolve_range(target).unwrap()], "mid");

    b.replace(Human, b.revision(), 4..7, "").unwrap();
    assert_eq!(b.text(), "pre  post");
    let collapsed = b.resolve_range(target).unwrap();
    assert_eq!(collapsed, 4..4);

    // Undo restores "mid" and the anchors re-attach to it exactly.
    b.history(Human, false).unwrap();
    assert_eq!(b.text(), "pre mid post");
    assert_eq!(&b.text()[b.resolve_range(target).unwrap()], "mid");
}

#[test]
fn foreign_anchor_returns_none_until_merged() {
    let mut a = Buffer::default();
    let mut b = Buffer::default();
    b.replace(Assistant, 0, 0..0, "hello").unwrap();
    let foreign = b.anchor_at(2, Bias::Right).unwrap();
    assert_eq!(a.resolve(foreign), None);
    assert_eq!(a.resolve(Anchor::start()), Some(0));

    a.merge(&b).unwrap();
    assert_eq!(a.resolve(foreign), Some(2));
    assert_eq!(a.resolve(foreign), b.resolve(foreign));
}

#[test]
fn attributions_partition_visible_text_and_track_actors() {
    let mut b = Buffer::default();
    b.replace(Human, 0, 0..0, "fn main() {}").unwrap();
    b.replace(Assistant, b.revision(), 11..11, "hi").unwrap();
    b.replace(
        Human,
        b.revision(),
        b.text().len()..b.text().len(),
        " // ok",
    )
    .unwrap();
    assert_eq!(b.text(), "fn main() {hi} // ok");

    let spans = b.attributions();
    let rendered: Vec<_> = spans
        .iter()
        .map(|s| (s.actor, &b.text()[s.range.clone()]))
        .collect();
    assert_eq!(
        rendered,
        vec![
            (Human, "fn main() {"),
            (Assistant, "hi"),
            (Human, "}"),
            (Human, " // ok"),
        ]
    );

    b.history(Assistant, false).unwrap();
    assert!(b.attributions().iter().all(|s| s.actor == Human));
}

#[test]
fn undo_impact_detects_cross_actor_dependencies() {
    let mut b = Buffer::default();
    b.replace(Human, 0, 0..0, "header\n").unwrap();
    b.replace(
        Assistant,
        b.revision(),
        b.text().len()..b.text().len(),
        "foo bar",
    )
    .unwrap();
    let independent = b.undo_impact(Assistant).unwrap();
    assert!(!independent.affects_other_actors());

    // Editing an unrelated earlier span does not depend on Assistant's edit.
    b.replace(Human, b.revision(), 0..6, "HEADER").unwrap();
    assert!(!b.undo_impact(Assistant).unwrap().affects_other_actors());

    // Editing inside Assistant's span registers a cross-actor dependency.
    let bar = b.text().find("bar").unwrap();
    b.replace(Human, b.revision(), bar..bar + 3, "baz").unwrap();
    let impacted = b.undo_impact(Assistant).unwrap();
    assert!(impacted.affects_other_actors());
    assert_eq!(impacted.dependent_edits, 1);
}

#[test]
fn snapshot_rebases_non_overlapping_proposals_and_flags_conflicts() {
    let mut b = Buffer::default();
    b.replace(Human, 0, 0..0, "alpha beta gamma").unwrap();
    let base = b.snapshot();
    let target = base.anchor_range(6..10, Bias::Right, Bias::Left).unwrap();
    assert_eq!(&base.text()[base.resolve_range(target).unwrap()], "beta");

    // Non-overlapping edits before and after target leave the span intact.
    b.replace(Human, b.revision(), 0..0, "START ").unwrap();
    b.replace(Human, b.revision(), b.text().len()..b.text().len(), " END")
        .unwrap();
    let rebased = b.resolve_range(target).unwrap();
    assert_eq!(&b.text()[rebased], "beta");
    assert_eq!(b.has_edits_in(&base, target), Some(false));

    let changed: Vec<_> = b
        .changed_spans_since(&base)
        .iter()
        .map(|s| (s.actor, &b.text()[s.range.clone()]))
        .collect();
    assert_eq!(changed, vec![(Human, "START "), (Human, " END")]);

    // An overlapping edit inside "beta" is detected cleanly.
    let mid = b.resolve_range(target).unwrap().start + 2;
    b.replace(Human, b.revision(), mid..mid, "!").unwrap();
    assert_eq!(b.has_edits_in(&base, target), Some(true));
}

#[test]
fn draft_undo_preserves_cursor_position_via_anchor() {
    let mut d = Draft::default();
    d.insert("hello world");
    d.move_to(5, false);
    assert_eq!(d.cursor(), 5);

    // Stage an assistant replacement of "world" -> "rust" while human caret is at 5.
    d.select(6..11);
    let proposal = Proposal::for_selection("rust".into(), &d).unwrap();
    proposal.stage(&mut d).unwrap();
    d.move_to(5, false);
    assert_eq!(d.text(), "hello rust");

    // Undoing Assistant restores "world" without jumping the caret away from 5.
    d.undo(Assistant, false);
    assert_eq!(d.text(), "hello world");
    assert_eq!(d.cursor(), 5);
}

#[test]
fn diff_since_captures_pure_deletions_insertions_and_replacements() {
    let mut b = Buffer::default();
    b.replace(Human, 0, 0..0, "alpha secret omega").unwrap();
    let base = b.snapshot();

    // Pure deletion: "secret " removed with zero insertions.
    b.replace(Human, b.revision(), 6..13, "").unwrap();
    assert_eq!(b.text(), "alpha omega");
    let del = b.diff_since(&base).unwrap();
    assert_eq!(del.len(), 1);
    assert_eq!(del[0].base_range, 6..13);
    assert_eq!(del[0].now_range, 6..6);
    assert_eq!(del[0].removed, "secret ");
    assert_eq!(del[0].inserted, "");
    assert!(del[0].actors.is_empty());

    // Replacement + separate insertion in one diff.
    let mid = b.snapshot();
    b.replace(Assistant, b.revision(), 6..11, "OMEGA").unwrap();
    b.replace(Human, b.revision(), 0..0, ">> ").unwrap();
    let changes = b.diff_since(&mid).unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].removed, "");
    assert_eq!(changes[0].inserted, ">> ");
    assert_eq!(changes[0].actors, vec![Human]);
    assert_eq!(changes[1].removed, "omega");
    assert_eq!(changes[1].inserted, "OMEGA");
    assert_eq!(changes[1].actors, vec![Assistant]);

    // Unmerged foreign snapshot returns None.
    let mut foreign = Buffer::default();
    foreign.replace(Human, 0, 0..0, "other").unwrap();
    assert_eq!(b.diff_since(&foreign.snapshot()), None);
}

#[test]
fn anchored_proposal_rebases_cleanly_detects_conflicts_and_applies_atomically() {
    let mut b = Buffer::default();
    b.replace(Human, 0, 0..0, "fn a() {}\nfn b() {}\n").unwrap();
    let base = b.snapshot();

    // Two-hunk assistant proposal renaming `a` -> `alpha` and `b` -> `beta`.
    let proposal = AnchoredProposal::new(
        base,
        Assistant,
        vec![(3..4, "alpha".into()), (13..14, "beta".into())],
    )
    .unwrap();

    // Human inserts a comment above and between the functions (non-overlapping).
    b.replace(Human, b.revision(), 0..0, "// header\n").unwrap();
    let between = b.text().find("fn b").unwrap();
    b.replace(Human, b.revision(), between..between, "// mid\n")
        .unwrap();

    assert!(matches!(proposal.rebase(&b), RebaseOutcome::Clean(_)));
    let mut clean_target = b.clone();
    proposal.apply(&mut clean_target).unwrap();
    assert_eq!(
        clean_target.text(),
        "// header\nfn alpha() {}\n// mid\nfn beta() {}\n"
    );

    // If Human edits inside hunk 1 (`b` -> `bee`), rebase flags hunk 1 and apply is rejected atomically.
    let b_pos = b.text().find("fn b").unwrap() + 3;
    b.replace(Human, b.revision(), b_pos..b_pos + 1, "bee")
        .unwrap();
    let before_reject = b.text().to_owned();
    let rev_before = b.revision();
    assert!(matches!(
        proposal.rebase(&b),
        RebaseOutcome::Conflict { ref conflicts, .. } if conflicts == &[1]
    ));
    assert_eq!(
        proposal.apply(&mut b),
        Err(ProposalError::Conflict(vec![1]))
    );
    assert_eq!(b.text(), before_reject);
    assert_eq!(b.revision(), rev_before);

    // Invalid text in second hunk must not partially apply the first hunk.
    let bad = AnchoredProposal::new(
        b.snapshot(),
        Assistant,
        vec![(0..2, "/*".into()), (3..9, "\x1b".into())],
    )
    .unwrap();
    assert_eq!(
        bad.apply(&mut b),
        Err(ProposalError::Edit(EditError::InvalidText))
    );
    assert_eq!(b.text(), before_reject);
    assert_eq!(b.revision(), rev_before);

    // Overlapping edit ranges in constructor are rejected.
    assert!(
        AnchoredProposal::new(
            b.snapshot(),
            Assistant,
            vec![(0..5, "x".into()), (4..6, "y".into())]
        )
        .is_none()
    );
}

#[test]
fn equal_actor_clocks_cannot_overwrite_different_target_text() {
    use bd_editor::buffer::{Actor, AnchoredProposal, Buffer, ProposalError};

    let mut first = Buffer::default();
    let mut second = Buffer::default();
    first.replace(Actor::Human, 0, 0..0, "red").unwrap();
    second.replace(Actor::Human, 0, 0..0, "ink").unwrap();
    let change = AnchoredProposal::new(
        first.snapshot(),
        Actor::Assistant,
        vec![(0..3, "blue".into())],
    )
    .unwrap();

    assert!(matches!(
        change.apply(&mut second),
        Err(ProposalError::Conflict(_))
    ));
    assert_eq!(second.text(), "ink");
    assert_eq!(second.revision(), 1);
}
