# P1-01, P1-02: object ids, reference arrays, index on disk

Labels: **observed** (MAT was run), **derived** (read in MAT source), **inferred**.

1. **Question:** none directly. Every later answer must be quick and fit in memory, also on a reopened dump.
2. **Input:** one dump. **Arguments:** keep unreachable objects (off by default).
3. **What MAT keeps** (derived, `IndexManager`, `IndexWriter`): dense int ids; per object id one entry in separate files:
   - id → address, ascending, so address → id is a binary search (derived, `SnapshotImpl.mapAddressToId`)
   - id → class id (the class object's own id); id → shallow size, stored only where the class size is not enough
   - outbound references as 1-to-N lists whose first entry is the class; inbound references the same way, built once
   - immediate dominator, dominated children, retained size (long); cached retained size per class and loader
   - id → position in the dump, to read values later (hprof plugin); thread stacks as a text file
4. **Rules:** unreachable objects are removed before ids are final (derived, `GarbageCleaner`). Index files sit beside the dump. On open they are reused; a dump newer than its index, or an unreadable index, is parsed again with a warning (derived, `SnapshotFactoryImpl`).
   With unreachable objects kept, some become roots (observed, row P1-82: 26 163 random graphs of 735 372 objects and `garbage-cycles.hprof`). Only references between unreachable objects count, each once, none from an object to itself. In this order, each step in address order over what no root leads to yet:
   1. every object nothing references
   2. of two objects that only each other reference, the lower
   3. objects with 2 or more referrers and at least as many references to objects not reached yet, those with the largest surplus (references minus referrers) first; a surplus above 7 counts as 7; references are counted again for each surplus
   4. every object with a reference to one that was not reached when this step began
5. **Next actions:** none.
6. **Headless:** `ParseHeapDump.sh <dump>` writes the index files; the same command again reuses them.
7. **Acceptance** (observed, `generated-compressed.hprof`, 8,787,177 bytes, 54,059 objects, 5,653,648 bytes shallow):
   - index files total 2.9 MB (54 bytes per object, a third of the dump)
   - reopen with no query: 1.2 s, nearly all of it JVM start
   - 522 MB dump: MAT peak 249 MB, ours 523 MB (gate 6). 558 MB dump, 2 M orders: MAT 18 s / 2,296 MB, ours 116 s / 8,356 MB (ledger note)
8. **Better than MAT:** one versioned index keyed to the dump's content (hash or size plus mtime plus header), in one directory we can delete safely; written to a temporary name and renamed, so a cut-off parse is never read; we can put it elsewhere when the dump's folder is read-only.
9. **For the P1-01 decision note:** the two layouts must be measured for peak memory on a 1 GB dump; take the lower (CLAUDE.md). Target: peak no higher than MAT's, reopen usable within 2 s. Same object counts, sizes and retained sizes as today on every reference dump.
