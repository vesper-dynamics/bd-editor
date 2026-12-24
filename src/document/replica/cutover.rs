//! Preserve view positions at a coordinated cutover. Late branches are
//! projected against the archived history and never silently imported.
use super::{Anchor, Batch, Error, Replica, Snapshot};
use std::sync::Arc;

/// Immutable three-way review across one compaction. Only the current snapshot
/// can propose edits for the active replica. The host owns conflict resolution.
pub struct LateReview {
    /// Frozen projection shared by the old and new lineages at cutover.
    pub base: Snapshot,
    /// What the archived document would contain after accepting the batch.
    pub incoming: Snapshot,
    /// The active projection, including independent edits since cutover.
    pub current: Snapshot,
}

impl Replica {
    /// Compact under the same freeze and membership contract as [Self::compact].
    /// Recreate positions in order with their original bias. Deleted origins
    /// collapse to their current gap because the new lineage has no tombstones.
    pub fn compact_with_anchors(
        &self,
        peers: &[&Self],
        anchors: &[Anchor],
    ) -> Result<(Self, Vec<Anchor>), Error> {
        let next = self.compact(peers)?;
        let positions = anchors
            .iter()
            .map(|a| next.anchor(self.resolve(a)?, a.bias))
            .collect::<Result<_, _>>()?;
        Ok((next, positions))
    }

    /// Preview delayed work against the exact archived parent. Returns None
    /// for a batch already in the archive. This checks ordinary merge limits,
    /// including conflicts with the archived writer. Neither log changes.
    /// Track previously reconciled deliveries in the host. Stage the reviewed
    /// resolution against [LateReview::current] so intervening edits expire it.
    pub fn review_late(&self, archive: &Self, batch: &Batch) -> Result<Option<LateReview>, Error> {
        if self.parent.as_ref() != Some(&archive.version()) {
            return Err(Error::Unrelated);
        }
        archive.check(&batch.lineage)?;
        let (_, fresh) = archive.validate_batch(&batch.events, false)?;
        if fresh.is_empty() {
            return Ok(None);
        }
        let mut incoming = archive.project(&fresh)?.snapshot;
        incoming.identity = Arc::new(());
        incoming.revision = archive.snapshot().revision() + 1;
        Ok(Some(LateReview {
            base: archive.snapshot(),
            incoming,
            current: self.snapshot(),
        }))
    }
}
