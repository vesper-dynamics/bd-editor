# Editing across a partition

Start with one immutable document snapshot. Give each participant a distinct writer number, including participants that have yet to synchronize. Fork each peer from the same lineage. Recreating the seed from equal text establishes a separate document.

```rust
use bd_editor::{Bias, buffer::Actor, document::{Document, replica::Replica}};

let mut a = Replica::new(Document::new("ab")?.snapshot(), 1);
let mut b = a.fork(2)?;
let caret = b.anchor(1, Bias::Right)?;
let offer = a.snapshot().propose(Actor::Human, vec![(1..1, "猫".into())])?;
// The host reviews the offer before applying it.
a.apply(offer)?;
b.merge(&a.since(&b.version())?)?;
assert_eq!(b.resolve(&caret)?, 4);
# Ok::<(), bd_editor::document::Error>(())
```

Each operation has a Lamport clock and writer number. Every writer extends one chain. A batch contains immutable operations and references to the heads observed when each operation was created. The receiver checks lineage, predecessor identities and the complete chain before publishing. Duplicates are inert. On Expired request the sender's history and retry. A writer conflict requires a new writer assignment and explicit reconciliation. Never infer consent from convergence. Proposal review binds to a precise snapshot. Any intervening operation requires fresh review.

The initial file is a single logical run. Edits split runs at touched boundaries, name observed deletions by run interval and insert after the last replaced byte. Concurrent siblings follow descending clock and then descending writer order. A later undo disables only the author's transaction. Its invisible insertion still locates peer descendants. Other writers' deletions remain effective. Save each selection endpoint and the viewport as separate anchors. Resolve them against the latest projection, which snaps to grapheme boundaries.

## Costs and limits

A snapshot shares an indexed immutable tree. Forking also copies run metadata and shares operation records. Single insertions at the end of the causal order splice the tree before changing the run index in place. Other appended transactions copy the run index. Locating and shifting runs still takes linear time in the number of pieces. Late operations and toggles replay the log. Dense edits, many writers, long lines and repeated undo increase work. Each operation carries a writer frontier. Set host limits on writer count, transaction bytes, hunks and retained snapshots.

## Stop and compact

The 8,192-operation limit includes undo and redo. The next operation fails with `Error::Capacity` without changing the replica. Use `remaining_capacity()` to schedule a coordinated stop early. Reserve room for every writer’s outstanding operations. Two partitions whose union exceeds the limit need host reconciliation.

1. Freeze all writers, including anyone who has never published an operation. The host owns membership. Do not infer that an unobserved writer has no pending edits.
2. Exchange histories until every replica has the same operations. Gather the ordered anchors for each view. Retire proposals and pending deliveries. Confirm that the old undo history can stay with the archived version.
3. Call `leader.compact(&[&peer_a, &peer_b])`. A missing known writer yields `Expired`. Duplicate writers and unequal logs yield `Conflict`. The result starts a separate lineage at the current projection with an empty history. All original replicas remain unchanged.
4. Persist the new leader, fork the other writer numbers from that exact replica, then restore views and resume. Keep the old checkpoints until every writer acknowledges cutover. A late old batch is unrelated. Use the archived checkpoint for review. Never join by seeding equal text twice.

## Recover a writer

Enable the optional `persistence` feature. `Replica::checkpoint()` returns a versioned byte vector containing the seed, lineage, writer, revision, immutable edits, causal identities and toggles. A shared token receives its random 128-bit identity on first export. Recovered replicas can exchange batches with other recovered or still-live peers. `Replica::recover(&bytes)` reconstructs the indexed projection and the local undo and redo stacks. A saved checkpoint is sensitive because it includes deleted content. Keep one active instance per writer, including across crashes and backups.

The [Linux example](../examples/recovery.rs) demonstrates atomic replacement in a caller-owned private directory. Run `./scripts/check` to exercise separate process lifetimes. Publish only after a successful write, file sync, rename and directory sync. If the last sync fails, inspect the surviving committed file before retrying. The example has one exclusive publisher. Production hosts must supply locking, retention and backup policy.

The local format has a 64 MiB encoded limit, a version tag and a checksum for accidental damage. It assumes trustworthy storage. It provides no authentication, encryption, network authorization, crash journal between saves or automatic migration. Full replay can be expensive. Reviewed proposals expire on recovery. Commands use none of this storage.

## Preserve a view

Use `checkpoint_with_anchors(&[cursor, selection_end, viewport_top])` and `recover_with_anchors`. Keep a consistent order for up to 1,024 anchors. The host decides which slots belong to each view and stores other preferences separately. The [recovery example](../examples/recovery.rs) carries positions through undo, restart and redo. A saved anchor retains its run and bias even when the text disappears. A conflicting writer reusing the same clock cannot supply its origin.

Plain `checkpoint()` omits positions. Plain `recover()` validates and discards them. The reader accepts the original BDREPL01 format. Files with anchors or a compaction parent use BDREPL02 and require the new reader.

At a coordinated stop, call `compact_with_anchors(peers, anchors)` in place of `compact`. This resolves every anchor in the old projection and creates a new one with the same bias. Deleted origins collapse to their visible gap. Keep originals with the archive.

## Review a late branch

Compare `version()` to test whether two replicas have the same lineage and causal heads. Local revision counters can differ when batches arrive in different groups.

After one compaction, call `current.review_late(&archive, &batch)` with the frozen parent and an old batch. Supply an archive from a different writer than the sender of new events. A changed parent or unrelated batch fails. A duplicate already present in the archive yields `None`. Missing dependencies, writer collisions and capacity limits follow the normal merge rules.

A successful [review](../src/document/replica/cutover.rs) exposes the base, the old projection with the batch included, and the current projection. Compare all three. Propose the chosen edits against `review.current`, obtain approval and apply them to the current replica. Any intervening operation requires fresh review. The preview leaves both histories unchanged. The host must record which late changes it has reconciled. Repeating the same preview cannot establish that a human already accepted it. Older cutovers need their own archives and separate review.

For a command use one human Line and one trusted Peer from Line::peer. Reserve the assistant writer for that peer. Merge only authorized changes with merge_peer. Ordinary model output still goes through exact revision Proposal::stage. The host alone handles an explicit human Submit.

Run `cargo test --locked --test replica --test editing` and `cargo run --release --locked --example replica`. Add `-- long` to the example for one million ASCII bytes on one line. RSS samples cover the process including allocator retention. Times exclude transport and display.

For dense edits run `cargo run --release --locked --example replica -- dense`. Two writers alternate 4,096 insertions while disconnected. The report includes p95 and p99 for the final 1,024 edits, one 2,048-event merge and one undo. It checks convergence and length. This measures one growing region with short ASCII inserts. Large pastes, many writers and arbitrary delete patterns need separate workloads.
