# Independent ownership of bd-editor

**Accepted for the local development layout, 2026-12-16.**

Edit a replicated text buffer and drive a line editor from host events. Embedding this behavior in a single application would couple its tests and release policy to that host. The project therefore has an independent manifest, test entry point and history. Derived from the tracked Weft source at `9ec77472c43c595b4a873b20128f6551098765f3`. Earlier history remains in the original repository.

Keep one writer per actor per lineage. Scope operations to a document in the host. A clean document rebase never relaxes strict command revision checks. Only a human can submit a command.

The tradeoff is a coordinated checkout for unpublished path dependencies. A lockfile alone does not freeze a sibling directory. The overview repository records tested revisions. Verify the local contract with `./scripts/check` and the actual consumer before changing an interface.
