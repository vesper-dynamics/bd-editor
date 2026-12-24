//! Independent offline schedules. No shared mutable document or ordering service.
use bd_editor::{
    Bias,
    buffer::{Actor::*, Buffer},
    document::{Document, Error, replica::Replica},
};
use std::ops::Range;
fn new(s: &str) -> Replica {
    Replica::new(Document::new(s).unwrap().snapshot(), 1)
}
fn text(r: &Replica) -> String {
    let s = r.snapshot();
    s.read(0..s.bytes()).unwrap()
}
fn edit(r: &mut Replica, span: Range<usize>, s: &str) {
    r.apply(r.snapshot().propose(Human, vec![(span, s.into())]).unwrap())
        .unwrap()
}
#[test]
fn delayed_dependencies_duplicates_and_conflicting_writers() {
    let mut a = new("abc");
    let mut b = a.fork(2).unwrap();
    let mut c = a.fork(3).unwrap();
    let mut impostor = a.fork(2).unwrap();
    edit(&mut a, 1..1, "👩‍💻");
    b.merge(&a.history()).unwrap();
    edit(&mut b, 0..1, "\t");
    let late = b.since(&a.version()).unwrap();
    assert_eq!(late.count(), 1);
    assert_eq!(c.merge(&late), Err(Error::Expired));
    assert_eq!(text(&c), "abc");
    c.merge(&b.history()).unwrap();
    assert!(!c.merge(&late).unwrap());
    assert_eq!(text(&c), "\t👩‍💻bc");
    edit(&mut impostor, 1..1, "fake");
    assert_eq!(c.merge(&impostor.history()), Err(Error::Conflict));
    assert_eq!(c.merge(&new("abc").history()), Err(Error::Unrelated));
    assert_eq!(text(&c), text(&b));
}
#[test]
fn overlapping_deletes_and_selective_undo_keep_peer_children() {
    let mut a = new("abcdef");
    let mut b = a.fork(2).unwrap();
    let mut c = a.fork(3).unwrap();
    let anchor = a.anchor(4, Bias::Right).unwrap();
    edit(&mut a, 1..4, "X");
    edit(&mut b, 2..5, "");
    edit(&mut c, 3..3, "\n");
    let stale = c
        .snapshot()
        .propose(Human, vec![(0..1, "?".into())])
        .unwrap();
    let (x, y, z) = (a.history(), b.history(), c.history());
    for batch in [&y, &z] {
        a.merge(batch).unwrap();
    }
    for batch in [&z, &x] {
        b.merge(batch).unwrap();
    }
    for batch in [&x, &y] {
        c.merge(batch).unwrap();
    }
    assert_eq!(c.apply(stale), Err(Error::Conflict));
    for peer in [&a, &b, &c] {
        assert_eq!(text(peer), "a\nXf");
        assert_eq!(peer.resolve(&anchor).unwrap(), 3)
    }
    edit(&mut c, 3..3, "Z");
    a.undo().unwrap();
    a.merge(&c.history()).unwrap();
    c.merge(&a.history()).unwrap();
    assert_eq!(text(&a), "ab\nZf");
    assert_eq!(text(&a), text(&c));
    a.redo().unwrap();
    assert_eq!(text(&a), "a\nXZf");
}
#[test]
fn same_gap_matches_bounded_rga() {
    let mut a = new("ab");
    let mut b = a.fork(2).unwrap();
    let mut x = Buffer::default();
    x.replace(Human, 0, 0..0, "ab").unwrap();
    let mut y = x.clone();
    for (writer, r, oracle, s) in [
        (Human, &mut a, &mut x, "e\u{301}"),
        (Assistant, &mut b, &mut y, "界"),
    ] {
        edit(r, 1..1, s);
        oracle.replace(writer, oracle.revision(), 1..1, s).unwrap();
    }
    a.merge(&b.history()).unwrap();
    b.merge(&a.history()).unwrap();
    x.merge(&y).unwrap();
    assert_eq!(text(&a), x.text());
    assert_eq!(text(&b), x.text());
}
#[test]
fn atomic_hunks_and_stable_views() {
    let mut a = new("abc\nxyz");
    let old = a.snapshot();
    let mut b = a.fork(2).unwrap();
    let left = a.anchor(2, Bias::Left).unwrap();
    let right = a.anchor(2, Bias::Right).unwrap();
    a.apply(
        old.propose(Human, vec![(0..1, "A".into()), (4..7, "Z".into())])
            .unwrap(),
    )
    .unwrap();
    edit(&mut b, 2..2, "界");
    a.merge(&b.history()).unwrap();
    assert_eq!(text(&a), "Ab界c\nZ");
    assert_eq!((a.resolve(&left), a.resolve(&right)), (Ok(2), Ok(5)));
    a.undo().unwrap();
    assert_eq!(text(&a), "ab界c\nxyz");
    assert_eq!(old.line(1), Some("xyz"));
}

#[test]
fn partitioned_edits_match_command_oracle() {
    let mut seed = 14u64;
    let mut random = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 32) as usize % n
    };
    let mut a = new("");
    let mut b = a.fork(2).unwrap();
    let (mut x, mut y) = (Buffer::default(), Buffer::default());
    for step in 0..240 {
        let (r, other, oracle, remote, actor) = if random(2) == 0 {
            (&mut a, &b, &mut x, &y, Human)
        } else {
            (&mut b, &a, &mut y, &x, Assistant)
        };
        match random(7) {
            0 | 1 => {
                r.merge(&other.since(&r.version()).unwrap()).unwrap();
                oracle.merge(remote).unwrap();
            }
            2 => {
                let redo = random(3) == 0;
                let changed = if redo { r.redo() } else { r.undo() };
                assert_eq!(changed.unwrap(), oracle.history(actor, redo).unwrap());
            }
            _ => {
                let n = oracle.text().len();
                let i = random(n + 1);
                let j = i + random((n - i).min(3) + 1);
                let s = if j > i && random(2) == 0 {
                    String::new()
                } else {
                    format!("[{step}]")
                };
                edit(r, i..j, &s);
                oracle.replace(actor, oracle.revision(), i..j, &s).unwrap();
            }
        }
        assert_eq!(text(r), oracle.text(), "step {step}");
    }
}

#[test]
fn compaction_requires_the_complete_known_frontier() {
    let mut a = new("hello");
    let mut b = a.fork(2).unwrap();
    let old = a.anchor(0, Bias::Right).unwrap();
    edit(&mut b, 0..2, "ce");
    assert!(matches!(a.compact(&[&b]), Err(Error::Conflict)));
    a.merge(&b.history()).unwrap();
    assert!(matches!(a.compact(&[]), Err(Error::Expired)));
    let reborn = a.compact(&[&b]).unwrap();
    assert_eq!(text(&reborn), "cello");
    assert_eq!(reborn.resolve(&old), Err(Error::Unrelated));
    let mut joined = reborn.fork(2).unwrap();
    assert_eq!(joined.merge(&b.history()), Err(Error::Unrelated));
    assert_eq!(joined.history().count(), 0);
    assert!(b.undo().unwrap());
    assert_eq!(text(&b), "hello");
    assert_eq!(text(&joined), "cello");
}

#[test]
fn exhausted_history_stops_then_reseeds_without_reusing_previous_ids() {
    let mut a = new("x");
    let mut b = a.fork(2).unwrap();
    for _ in 0..8192 {
        edit(&mut a, 0..0, "");
    }
    let last = a.snapshot();
    assert_eq!(
        a.apply(last.propose(Human, vec![(0..1, "y".into())]).unwrap()),
        Err(Error::Capacity)
    );
    assert_eq!(text(&a), "x");
    b.merge(&a.history()).unwrap();
    let mut next = a.compact(&[&b]).unwrap();
    let mut joined = next.fork(2).unwrap();
    edit(&mut next, 0..1, "y");
    joined
        .merge(&next.since(&joined.version()).unwrap())
        .unwrap();
    assert_eq!(text(&joined), "y");
    assert_eq!(next.merge(&a.history()), Err(Error::Unrelated));
    assert_eq!(a.history().count(), 8192);
}

#[cfg(feature = "persistence")]
#[test]
fn independent_restarts_keep_causality_anchors_and_local_undo() {
    let mut a = new("A👩‍💻B\n");
    let mut b = a.fork(2).unwrap();
    let anchor = b.anchor(1, Bias::Right).unwrap();
    edit(&mut a, 1..1, "x");
    b.merge(&a.history()).unwrap();
    edit(&mut b, 0..1, "猫");
    edit(&mut a, 1..2, "q");
    assert!(a.undo().unwrap());
    let stale = a
        .snapshot()
        .propose(Human, vec![(0..1, "!".into())])
        .unwrap();
    let bytes = a.checkpoint().unwrap();
    let mut a = Replica::recover(&bytes).unwrap();
    assert_eq!(a.checkpoint().unwrap(), bytes);
    assert_eq!(a.apply(stale), Err(Error::Conflict));
    let mut b = Replica::recover(&b.checkpoint().unwrap()).unwrap();
    a.merge(&b.since(&a.version()).unwrap()).unwrap();
    b.merge(&a.since(&b.version()).unwrap()).unwrap();
    assert_eq!(text(&a), "猫x👩‍💻B\n");
    assert_eq!(text(&a), text(&b));
    assert_eq!(a.resolve(&anchor), Ok(4));
    assert!(!b.merge(&a.history()).unwrap());
    assert!(a.redo().unwrap());
    assert!(b.undo().unwrap());
    a.merge(&b.history()).unwrap();
    b.merge(&a.history()).unwrap();
    assert_eq!(text(&a), "Aq👩‍💻B\n");
    assert_eq!(text(&a), text(&b));
    let mut broken = bytes.clone();
    let n = broken.len() / 2;
    broken[n] ^= 1;
    assert!(Replica::recover(&broken).is_err());
    for n in 0..bytes.len() {
        assert!(Replica::recover(&bytes[..n]).is_err());
    }
}

#[cfg(feature = "persistence")]
#[test]
fn three_writers_restart_across_random_partitions() {
    let a = new("abcdefgh");
    let mut peers = [a.fork(2).unwrap(), a.fork(3).unwrap(), a];
    let mut seed = 17u64;
    let mut random = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 32) as usize % n
    };
    for _ in 0..200 {
        let i = random(3);
        let j = (i + 1 + random(2)) % 3;
        match random(8) {
            0 => peers[i] = Replica::recover(&peers[i].checkpoint().unwrap()).unwrap(),
            1 | 2 => {
                let delta = peers[j].since(&peers[i].version()).unwrap();
                peers[i].merge(&delta).unwrap();
                assert!(!peers[i].merge(&delta).unwrap());
            }
            3 => {
                peers[i].undo().unwrap();
            }
            4 => {
                peers[i].redo().unwrap();
            }
            _ => {
                let s = peers[i].snapshot();
                let pos = s.snap(random(s.bytes() + 1), Bias::Left);
                let end = if random(2) == 0 {
                    s.step(pos, false)
                } else {
                    pos
                };
                edit(
                    &mut peers[i],
                    pos..end,
                    ["a", "猫", "\n", "", "👩‍💻"][random(5)],
                );
            }
        }
    }
    let histories = peers.each_ref().map(|r| r.history());
    for (i, peer) in peers.iter_mut().enumerate() {
        for k in 1..=3 {
            peer.merge(&histories[(i + k) % 3]).unwrap();
        }
    }
    assert_eq!(text(&peers[0]), text(&peers[1]));
    assert_eq!(text(&peers[0]), text(&peers[2]));
}

#[test]
fn anchors_distinguish_conflicting_writers_at_the_same_clock() {
    let seed = new("");
    let mut a = seed.fork(2).unwrap();
    let mut b = seed.fork(2).unwrap();
    edit(&mut a, 0..0, "a");
    edit(&mut b, 0..0, "b");
    let caret = a.anchor(1, Bias::Left).unwrap();
    assert_eq!(seed.resolve(&caret), Err(Error::Expired));
    assert_eq!(b.resolve(&caret), Err(Error::Conflict));
}

#[cfg(feature = "persistence")]
#[test]
fn restart_retains_deleted_anchor_origins_and_bias_through_cutover() {
    let mut r = new("a\nb");
    edit(&mut r, 2..2, "猫");
    let views = [
        r.anchor(0, Bias::Left).unwrap(),
        r.anchor(2, Bias::Right).unwrap(),
        r.anchor(5, Bias::Left).unwrap(),
    ];
    r.undo().unwrap();
    let version = r.version();
    let bytes = r.checkpoint_with_anchors(&views).unwrap();
    let (mut restored, anchors) = Replica::recover_with_anchors(&bytes).unwrap();
    assert!(restored.version() == version);
    let offsets = |peer: &Replica, aa: &[bd_editor::document::replica::Anchor]| {
        aa.iter()
            .map(|a| peer.resolve(a).unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(offsets(&restored, &anchors), [0, 2, 2]);
    restored.redo().unwrap();
    assert_eq!(offsets(&restored, &anchors), [0, 2, 5]);
    let (mut next, migrated) = restored.compact_with_anchors(&[], &anchors).unwrap();
    assert!(next.checkpoint_with_anchors(&anchors).is_err());
    assert!(
        next.checkpoint_with_anchors(&vec![migrated[0].clone(); 1025])
            .is_err()
    );
    edit(&mut next, 5..5, "!");
    edit(&mut next, 2..2, "!");
    assert_eq!(offsets(&next, &migrated), [0, 3, 6]);
    let (_, empty) = Replica::recover_with_anchors(&next.checkpoint().unwrap()).unwrap();
    assert!(empty.is_empty());
}

#[cfg(feature = "persistence")]
#[test]
fn late_work_after_restart_is_a_three_way_review_not_a_merge() {
    let mut old = new("ab");
    let mut peer = old.fork(2).unwrap();
    edit(&mut old, 0..0, "x");
    peer.merge(&old.history()).unwrap();
    let fresh = old.compact(&[&peer]).unwrap();
    let mut current = Replica::recover(&fresh.checkpoint().unwrap()).unwrap();
    let archive = Replica::recover(&old.checkpoint().unwrap()).unwrap();
    assert!(
        current
            .review_late(&archive, &peer.history())
            .unwrap()
            .is_none()
    );
    edit(&mut peer, 2..3, "B");
    edit(&mut current, 1..2, "A");
    let late = peer.since(&archive.version()).unwrap();
    assert_eq!(current.merge(&late), Err(Error::Unrelated));
    assert!(current.review_late(&new("xab"), &late).is_err());
    let review = current.review_late(&archive, &late).unwrap().unwrap();
    assert_eq!(review.base.line(0), Some("xab"));
    assert_eq!(review.incoming.line(0), Some("xaB"));
    assert_eq!(review.current.line(0), Some("xAb"));
    assert_eq!(text(&archive), "xab");
    assert_eq!(text(&current), "xAb");
    let proposal = review
        .current
        .propose(Human, vec![(2..3, "B".into())])
        .unwrap();
    edit(&mut current, 3..3, "!");
    assert_eq!(current.apply(proposal), Err(Error::Conflict));
    let reviewed = current.review_late(&archive, &late).unwrap().unwrap();
    current
        .apply(
            reviewed
                .current
                .propose(Human, vec![(2..3, "B".into())])
                .unwrap(),
        )
        .unwrap();
    assert_eq!(text(&current), "xAB!");
    assert_eq!(current.remaining_capacity(), 8189);
    old.merge(&late).unwrap();
    assert!(current.review_late(&old, &late).is_err());
}
