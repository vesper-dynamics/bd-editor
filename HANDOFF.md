# Document keymaps · 0.5.0-dev

[Bindings](src/document/bindings.rs) resolves basic Code, Vim and Helix keys against a snapshot and updates a single selection. The host owns its register, clipboard and focus. Resolve and apply against the same revision. Keep normal mode out of search and conversation fields.

Run `cargo test --locked bindings` and `./scripts/check`. The suite passed. Synweft also exercised Vim `dw`, Helix `wd`, undo and ordinary composer input in a private X11 window. Counts, multiple cursors, repeat and full modal compatibility remain open.

# View recovery and completion · 0.5.0-dev

Every visible completion menu consumes Enter. A single inline match preserves ordinary submission. The default layout now marks the candidate Enter will choose, including after a shared prefix. See [the line tests](tests/editing.rs) and Weft’s mixed executable and directory PTY.

The optional [replica checkpoint](docs/replicas.md#preserve-a-view) stores ordered view anchors, including hidden origins. An operation token prevents an anchor from resolving against a conflicting writer at the same clock. Compare versions for causal equality. Use `remaining_capacity()` to budget deliveries and `compact_with_anchors` during an explicit freeze. Keep the archived parent for [three-way review](docs/replicas.md#review-a-late-branch). The new reader accepts BDREPL01. Saving anchors or a parent requires BDREPL02.

`./scripts/check` passed 73 Rust test executions including 12 replica schedules and the doctest. The recovery example restored a cursor and viewport through undo and redo across three processes. A late branch after restart required review and rejected an intervening edit. No automatic import or reclamation occurs. Membership, conflict resolution, durable storage and recording prior resolutions belong to the host. A full collaborative editor application remains open.

## Dense insertion smoke test

Three unpinned release runs of `cargo run --release --locked --example replica -- dense` alternated 4,096 insertions across two disconnected writers. A single insertion now validates and splices the tree before mutating the run index in place. For the last 1,024 edits, p95 fell from 17.69–17.86 µs to 4.04–4.65 µs. Total edit time fell from 20.1–20.7 ms to 8.7–9.1 ms. A 2,048-event merge took 3.99–4.44 ms and undo took 3.53–4.27 ms after the change. These are local observations for a growing ASCII line. Many writers, repeated large deletes, long contiguous lines and replay under frequent undo need separate measurements.

## Earlier checkpoint · 2026-12-18

[Independent replicas](docs/replicas.md) now support optional local persistence. The recovery example fsyncs a private sibling, renames it and syncs its directory. The check exercises creation, undo and redo in separate processes with a partial file left beside the committed version. Full history survives restart. Compaction requires an explicit coordinated stop and equal logs for every known writer. Keep the old lineage available until all members have switched.

`./scripts/check` passed 69 test executions including the doctest. Nine replica cases cover two independently recovered partitions, duplicate and delayed batches, a randomized three-writer restart schedule, overlapping deletes, local undo, stale review, anchored views, refusal at 8,192 events and rejoining a compacted lineage. Checkpoint validation rejects torn writes, bad dependencies and impossible spans. See [the example](examples/recovery.rs). No persistence feature is enabled for ordinary Weft input.

Three unpinned release runs of `examples/replica.rs` measured 158–166 µs edit p95 and 2.38–2.99 ms to merge 50 edits on one million ASCII bytes. The baseline here measured 1.93 ms and 18.34 ms. The million short lines measured 2.95–3.87 µs and 0.183–0.195 ms after the change. Long lines still require a contiguous allocation. Snapshot publication is cheap, while replay and dense span edits need further measurement.

Next work includes durable view coordinates, recovery for disconnected writers across a coordinated cutover, admission limits for untrusted exchange and storage that avoids copying a whole long line. Keep the snapshot identity check on reviewed proposals.

## Earlier checkpoint · 2026-12-17

## Local verification

See [replicas](docs/replicas.md). scripts/check passed, including a three-writer partition, missing history, duplicate batches, selective undo and a 240-step command oracle. Line::merge_peer invalidates approvals. Opaque exchange is in memory. History is capped at 8,192 events. No automatic reclamation or persistence.

Release smoke on a shared Linux host, 100 alternating edits and a 50-operation merge. One million short lines took 16.0 ms to seed and fork, 0.195 ms for 10,000 snapshots, 3.09 µs edit p95 and 0.192 ms to merge. RSS rose from 21,268 to 21,484 KiB. One million bytes on one line took 1.0 ms to seed and fork, 0.195 ms for snapshots, 2.41 ms edit p95 and 18.7 ms to merge. RSS rose from 3,824 to 14,588 KiB. Prioritize long-line storage and history replay next.

A replacement anchors descendants at the end of the deleted run, matching Buffer when a later undo restores that run. Keep one writer per ID across disconnected branches.

## Original acceptance criteria

Deliver independent replicated editing for large documents and verify full CRDT behavior through the line editor. [Current models](docs/documents.md) differ. Document uses host ordering and global undo. Buffer is a bounded two-writer RGA. Two views sharing one Document do not prove convergence.

1. Start with [document tests](tests/document.rs), [replica schedules](tests/convergence.rs) and [line editing](tests/editing.rs). Fork peers from one base, edit offline, exchange changes in opposite orders with duplicates and missing dependencies, then reconnect. Require identical content and stable anchor resolution after delivery. Exercise the public document and line APIs.
2. Specify document lineage, unique participant and operation IDs, causal dependencies, deterministic concurrent ordering and idempotent merge. Keep one writer per actor. Support incremental exchange, snapshot join and explicit recovery for missing history. Reject foreign or conflicting identities atomically. Keep replication independent of transport.
3. Preserve indexed reads, immutable snapshots, independent views, stable selections and viewport anchors, grapheme-safe editing, atomic multi-hunk review and actor-specific undo/redo that preserves peers' changes. Keep command revision checks strict, invalidate stale approvals and require explicit human submission. Verify Weft as a consumer.
4. Check concurrent inserts at one gap, overlapping deletes, remote edits during undo or review, emoji, tabs, newlines, partitions and delayed delivery across three or more document peers. Compare small compatible schedules against Buffer. Measure large-document creation, memory growth, snapshots, merge and edit latency on a million short lines and a long line. Avoid per-character expansion of the initial file. Document history limits and safe reclamation conditions.

Run `cargo test --locked --test convergence --test document --test editing --test buffer` and `./scripts/check`. Exercise the [showcase](../bd-showcase/HANDOFF.md). Record any remaining gaps explicitly. Shared views, host serialization or rebasing alone do not satisfy this goal.

## Prior checkpoint

Add shared document snapshots, indexed line storage, grapheme motion, reviewed edits, transaction history and view rebasing. See [the document guide](docs/documents.md). Keep command replication and strict revision checks independent.

**Development branch.** Edit a replicated text buffer and drive a line editor from host events.

Read [src/buffer/proposal.rs](src/buffer/proposal.rs) and [tests/buffer.rs](tests/buffer.rs) for the current contract. Use `./scripts/check` for formatting, type checks, Clippy, tests, Rustdoc and the example. The ecosystem [verification record](../baby-dragon/HANDOFF.md) distinguishes exercised paths from pending work.

**Next investigation.** Retain the bounded RGA as an oracle for document-scale storage. Compare randomized replicas, snapshot costs and tail latency. General participant IDs, compaction, persistence and graphical editing remain open.
