# Working on bd-editor

Edit a replicated text buffer and drive a line editor from host events.

1. Check `git status -sb`, recent commits and [HANDOFF.md](HANDOFF.md). Preserve local work.
2. Start in [src/buffer/proposal.rs](src/buffer/proposal.rs) and [tests/buffer.rs](tests/buffer.rs). Read [ownership](docs/architecture.md) when the change touches another subsystem. Keep requests narrow and examples synthetic.
3. Keep one writer per actor per lineage. Scope operations to a document in the host. A clean document rebase never relaxes strict command revision checks. Only a human can submit a command.
4. Keep modules focused. Use a `//!` ownership header, Rustdoc for public APIs, blank lines between decisions and comments explaining constraints or unusual behavior. Format with Rustfmt.
5. Run `./scripts/check`. Check callers for changed behavior and document any missed coverage. Never collect credentials, personal logs or session material as test data.
6. Review the staged diff. Include `Agent:` and `Requested-by:` trailers on each commit. Keep commits local unless publishing is explicitly requested.

Next design question — Retain the bounded RGA as an oracle for document-scale storage. Compare randomized replicas, snapshot costs and tail latency. General participant IDs, compaction, persistence and graphical editing remain open.
