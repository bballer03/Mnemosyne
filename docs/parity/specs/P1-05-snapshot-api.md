# P1-05: the Snapshot API, the only way to read the heap

Labels: **derived** (`ISnapshot`), **inferred**.

1. **Question:** none; it is the contract every query is written against.
2. **What MAT offers** (derived), by group:
   - facts: dump info (counts, id size, date), all classes, classes by exact name or regex, with or without subclasses
   - objects: by id; class of; shallow size of one or many; is class / class loader / array / GC root; address ↔ id
   - references: inbound and outbound ids of one object or a set
   - roots: all roots, root kinds of one object (several allowed)
   - dominators: immediate dominator, immediate dominated, top ancestors of a set, dominators grouped by class
   - sets: retained set (also leaving out named fields or references), minimum retained size
   - paths: from roots for one object (next path on demand) or merged for many, with fields excluded per class
   - histogram of the heap or of a set; thread stack of an object
3. **Rules:** ids are dense and stable for one index. An unknown id or address is an error, not an empty result (derived). Long operations take a progress listener that can cancel.
4. **Acceptance:** after the change no module outside the API touches the parser's structures (check with a search and, where possible, Rust visibility); every reference dump gives byte-equal results to before.
5. **Better than MAT:** methods return slices or iterators over the mapped index, so asking costs no copy; "not available" is a typed error with the reason.
6. **Size:** define the trait with what today's features call. Add retained set, paths and histogram-of-a-set with the rows that need them.
