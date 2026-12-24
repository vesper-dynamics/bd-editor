# Human and assistant editing

Choose the authority model before choosing storage.

| Use | Type | Concurrency and history |
| --- | --- | --- |
| Weft command | `Line`, `Draft`, `Proposal` | The exact draft and revision must still match. Only a human can submit. |
| Bounded replicated text | `buffer::Buffer`, `AnchoredProposal` | Two writers, one per actor, causal anchors, merge and per-actor undo |
| Large shared document | `document::Document`, `document::Proposal` | One host orders accepted edits from either author. Global transaction undo and redo. |
| Independent document peers | `document::replica::Replica` | Causal exchange, reviewed transactions and per-writer undo |

The [document example](../examples/document.rs) takes an immutable snapshot, stages a proposed replacement, applies a human edit elsewhere and rebases the proposal without changing the old snapshot. Run `cargo run --locked --example document`.

## Review and commit

1. Create a document with LF separators or feed logical lines to `from_lines`. Supply the final empty line to preserve a trailing LF. Reject unsupported controls. A file adapter owns decoding, newline policy, save and external change detection.
2. Share a snapshot with each view. Request proposals only over content approved by the host. Nothing here reads files or calls a model. Convert allowed edits to half-open UTF-8 byte ranges against the originating snapshot.
3. `Snapshot::propose` validates all ranges and replacement text. Keep the resulting proposal with its original identity. `Document::review` translates disjoint changes and rejects conflicts, foreign identity and an expired journal.
4. Show the author, target and replacement at the current revision. If that revision changes while waiting for consent, review again. `apply` rechecks translation and publishes one transition. The host owns consent and attribution. A proposal cannot generate a submission event.
5. Apply the returned `Delta` to each view exactly once in order. Use `Selection::rebase` for the active and fixed ends. Map a saved viewport byte offset with `Bias::Right` to follow the original text through an insertion. Convert back using `position`. `column` and `at_column` account for tabs and grapheme widths.
6. Undo and redo each return a new delta with a fresh revision. A new edit after undo clears the redo branch. Each multi-hunk proposal is one undo step. Global undo can reverse the other author's latest accepted edit, so show users what will change.

## Storage and limits

A persistent AVL tree indexes line and byte counts. Each leaf packs up to 128 lines, usually within 8 KiB. An unusually long line occupies its own leaf. Cloning a snapshot shares the tree. Replacing text copies boundary content and rebuilds affected paths. The cost includes the lengths of affected lines and the inserted text. A million short lines and one enormous line are different workloads.

`new` retains 256 history steps and a 256-transition rebase window. `with_history` and `from_lines` accept a caller bound. Zero disables history and stale rebasing. These are transaction counts, not memory ceilings. Bound documents, proposals and outstanding snapshots in the host. A snapshot held by an application keeps its old content alive.

For disconnected writers use [independent replicas](replicas.md) over the same indexed snapshot type. The independent command buffer keeps its 8,192-event and 65,536-atom guards. See [document regressions](../tests/document.rs) and [replica schedules](../tests/convergence.rs).
