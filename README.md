# bd-editor

Build a collaborative line editor or a multi-view text editor. Use the replicated command buffer for Weft and the persistent document tree for larger edits with either host ordering or [independent replicas](docs/replicas.md). Both accept human and assistant contributions.

See [the editing models](docs/documents.md) and run `cargo run --locked --example document` to review a proposal after a human edit.

Buffer stores at most 8,192 events and 65,536 atoms. Snapshot capture still walks the buffer, while cloning a snapshot shares immutable storage. AnchoredProposal stages all hunks before committing. Draft and Line add cursor, selection and review. Actor has two roles. Document identity, approval and saving belong to the host.

## Try it

Use Rust 1.100.1 on Linux. Keep local dependencies in sibling directories. Direct siblings — `bd-search`. Each sibling has its own lockfile and lists its dependencies in turn. The [project guide](../baby-dragon/README.md) can print the complete checkout set.

```sh
cargo run --locked --example basic
cargo test --locked --all-features
./scripts/check
```

Read the [working example](examples/basic.rs), [architecture](docs/architecture.md) or [current checkpoint](HANDOFF.md). Run `cargo doc --locked --no-deps --all-features` for the public API.

## Contract

Keep one writer per actor per lineage. Scope operations to a document in the host. A clean document rebase never relaxes strict command revision checks. Only a human can submit a command.

## Document integration

Use `Document` when one host orders edits. Use `Replica` when writers can disconnect. Compare `version()` for causal equality across replicas. Each snapshot’s numeric revision measures local publications, which can differ after batching. The host coordinates writer membership, authorizes changes and publishes checkpoints.

With the optional `persistence` feature, [save cursors and viewport anchors](docs/replicas.md#preserve-a-view) with the document. [Review delayed work](docs/replicas.md#review-a-late-branch) against the archived cutover before proposing changes to a newer lineage.

## Command integration

Create one Editor per session and a fresh Line for each command. For each physical key, call Editor::handle with the line, working directory and instruction flag. Process the returned Intent. Search and completion menus consume Enter to choose a result in every layout. A unique inline completion leaves no visible menu, so Enter can submit immediately. Only Submit permits the host to check whether a program is complete. No callback executes a command.

`Key::F1` returns `Intent::Help` even inside a menu or search. Print help above the current line and redraw it without changing the draft or expiring its proposal. Hosts can use `key_action` to resolve ordinary bindings against active preferences.

The host handles `Key::F2` before editor dispatch. Leave the entire Line parked while the [workspace](../weft/docs/interfaces.md) has focus. Call `forget_recall` if a privacy change invalidates history, and `enter_insert` after changing mode. Use `set_literal_quotes` to distinguish a prefix apostrophe from a paired quote. [Shared filters](../weft/docs/search.md) operate on the host-supplied snapshot.

A Line owns its draft, selection, transient menu, history query and up to eight saved alternatives. The register, preferences and bounded History belong to the Editor. Keep history stable while browsing. A proposal can replace the selected range or the whole command, subject to draft identity and revision matching.

Use `Line::rows_at` for prompt-relative completion or search results. Call `Line::set_hint_space` before `Line::ghost` so a hidden suffix cannot be accepted. These outputs contain untrusted text. Clip and sanitize them before rendering. Use the host parser for language-specific selections and validation.

For background output, keep a Messages queue with the renderer and pass clones of Messages::printer() to producers. Each call to ExternalPrinter::print is nonblocking. Handle TooLong, Full and Closed. Drain between frames and sanitize before printing above the draft. See the [host and user guide](../weft/docs/editor.md).
