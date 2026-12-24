//! Reproducible edit schedules over one draft. Each replica writes only its
//! own actor. A passive observer receives overlapping snapshots out of order.
use bd_editor::buffer::{Actor, Anchor, Bias, Buffer, EditError};

struct Schedule(u64);

impl Schedule {
    fn choose(&mut self, limit: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 32) as usize % limit
    }

    fn edit(&mut self, buffer: &mut Buffer, actor: Actor) -> Result<(), EditError> {
        match self.choose(8) {
            direction @ 0..=1 => {
                buffer.history(actor, direction == 1)?;
            }
            _ => {
                // Buffer uses scalar boundaries. The interactive draft adds
                // the stricter requirement of grapheme-safe cursor motion.
                let mut boundaries: Vec<_> = buffer.text().char_indices().map(|(i, _)| i).collect();
                boundaries.push(buffer.text().len());
                let start = self.choose(boundaries.len());
                let end = start + self.choose(boundaries.len() - start);
                let samples = ["", "a", "न", "界", "👩‍💻", "a\u{301}", "\n", "🇨🇦"];
                buffer.replace(
                    actor,
                    buffer.revision(),
                    boundaries[start]..boundaries[end],
                    samples[self.choose(samples.len())],
                )?;
            }
        }
        Ok(())
    }
}

#[test]
fn concurrent_unicode_edits_converge_under_reordering_and_duplicates() {
    for seed in 0..32 {
        let mut schedule = Schedule(seed);
        let mut human = Buffer::default();
        human.replace(Actor::Human, 0, 0..0, "edit me").unwrap();
        let mut assistant = human.clone();
        let mut observer = Buffer::default();
        let mut anchors: Vec<Anchor> = vec![Anchor::start(), Anchor::end()];
        for epoch in 0..10 {
            let late = human.clone();
            let snapshot_before = human.snapshot();
            for _ in 0..=schedule.choose(4) {
                schedule.edit(&mut human, Actor::Human).unwrap();
            }
            if let Some(a) = sample_anchor(&mut schedule, &human) {
                anchors.push(a);
            }
            for _ in 0..=schedule.choose(4) {
                schedule.edit(&mut assistant, Actor::Assistant).unwrap();
            }
            if let Some(a) = sample_anchor(&mut schedule, &assistant) {
                anchors.push(a);
            }
            let left = human.clone();
            human.merge(&assistant).unwrap();
            observer.merge(&assistant).unwrap();
            observer.merge(&late).unwrap();
            observer.merge(&left).unwrap();
            assistant.merge(&left).unwrap();
            assert_eq!(human.text(), assistant.text(), "seed {seed}, epoch {epoch}");
            assert_eq!(human.text(), observer.text(), "seed {seed}, epoch {epoch}");
            let revision = observer.revision();
            observer.merge(&human).unwrap();
            assert_eq!(revision, observer.revision(), "seed {seed}, epoch {epoch}");

            // Every anchor created on any replica resolves identically across all converged replicas.
            let snap = human.snapshot();
            for &anchor in &anchors {
                let h = human.resolve(anchor);
                let a = assistant.resolve(anchor);
                let o = observer.resolve(anchor);
                assert_eq!(h, a, "anchor mismatch seed {seed}, epoch {epoch}");
                assert_eq!(h, o, "observer anchor mismatch seed {seed}, epoch {epoch}");
                assert_eq!(h, snap.resolve(anchor), "snapshot anchor mismatch");
                let pos = h.expect("converged replica knows every anchor");
                assert!(human.text().is_char_boundary(pos));
            }

            // Attributions converge identically and partition 0..text.len() cleanly.
            let h_attr = human.attributions();
            assert_eq!(h_attr, assistant.attributions());
            assert_eq!(h_attr, observer.attributions());
            assert_eq!(h_attr, snap.attributions());
            let mut cursor = 0;
            for span in &h_attr {
                assert_eq!(span.range.start, cursor);
                assert!(span.range.end > span.range.start);
                cursor = span.range.end;
            }
            assert_eq!(cursor, human.text().len());

            // Changed spans since prior snapshot are valid sub-ranges of current text.
            for span in human.changed_spans_since(&snapshot_before) {
                assert!(human.text().get(span.range.clone()).is_some());
                assert!(!span.range.is_empty());
            }

            // Deletion-aware diff converges across all replicas and reconstructs text exactly.
            let diff = human
                .diff_since(&snapshot_before)
                .expect("converged replica knows base snapshot");
            assert_eq!(diff, assistant.diff_since(&snapshot_before).unwrap());
            assert_eq!(diff, observer.diff_since(&snapshot_before).unwrap());
            let mut rebuilt = String::new();
            let mut base_pos = 0usize;
            for change in &diff {
                assert_eq!(
                    &snapshot_before.text()[change.base_range.clone()],
                    change.removed
                );
                assert_eq!(&human.text()[change.now_range.clone()], change.inserted);
                rebuilt.push_str(&snapshot_before.text()[base_pos..change.base_range.start]);
                rebuilt.push_str(&change.inserted);
                base_pos = change.base_range.end;
            }
            rebuilt.push_str(&snapshot_before.text()[base_pos..]);
            assert_eq!(
                rebuilt,
                human.text(),
                "diff reconstruction seed {seed}, epoch {epoch}"
            );
        }
    }
}

fn sample_anchor(schedule: &mut Schedule, buffer: &Buffer) -> Option<Anchor> {
    let mut boundaries: Vec<_> = buffer.text().char_indices().map(|(i, _)| i).collect();
    boundaries.push(buffer.text().len());
    let offset = boundaries[schedule.choose(boundaries.len())];
    let bias = if schedule.choose(2) == 0 {
        Bias::Left
    } else {
        Bias::Right
    };
    buffer.anchor_at(offset, bias)
}
