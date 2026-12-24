# Collaborative editor ownership

Buffer stores at most 8,192 events and 65,536 atoms. Snapshot capture still walks the buffer, while cloning a snapshot shares immutable storage. AnchoredProposal stages all hunks before committing. Draft and Line add cursor, selection and review. Actor has two roles. Document identity, approval and saving belong to the host.

## Invariant

Keep one writer per actor per lineage. Scope operations to a document in the host. A clean document rebase never relaxes strict command revision checks. Only a human can submit a command.

## Change one behavior

Start with [src/buffer/proposal.rs](../src/buffer/proposal.rs). Reproduce it in [tests/buffer.rs](../tests/buffer.rs) before changing the implementation. Run `cargo run --locked --example basic` for a small working example.

Direct sibling dependencies in the manifest — `bd-search`. Other packages resolve through Cargo.lock.

## Large documents

See [host-ordered document transactions](documents.md). A persistent line tree and revision journal allow independent views, optimistic review and global transaction history. The host owns permissions, writer attribution and file operations. The command CRDT and its atom budget remain independent.
