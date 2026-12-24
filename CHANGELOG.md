# Change history

## 0.5.0-dev · 2026-12-17 · unreleased

Add shared document snapshots, indexed line storage, grapheme motion, reviewed edits, transaction history and view rebasing. See [the document guide](docs/documents.md). Keep command replication and strict revision checks independent.

## 0.5.0-dev · 2026-12-16 · unreleased

Derived from the tracked Weft source at `9ec77472c43c595b4a873b20128f6551098765f3`. Earlier history remains in the original repository.

Buffer stores at most 8,192 events and 65,536 atoms. Snapshot capture still walks the buffer, while cloning a snapshot shares immutable storage. AnchoredProposal stages all hunks before committing. Draft and Line add cursor, selection and review. Actor has two roles. Document identity, approval and saving belong to the host.
