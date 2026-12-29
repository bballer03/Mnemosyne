# P1-15: many long GC paths stay a usable size

Labels: **observed**, **derived** (`Path2GCRootsQuery`), **inferred**.

1. **Question:** why are these objects alive, without gigabytes of repeated chains?
2. **Input:** one object, or a query over many. **Arguments:** number of paths, default 30 (derived); references to exclude, by default the `referent` of weak, soft and phantom references and the finalizer queue (derived).
3. **Output:** MAT gives a tree, shared parts once, the first 30 paths, more on demand. In a flat query `@gcRootPath` is just an id array per row (inferred).
4. **Rules:**
   - our `SELECT @gcRootPath` prints whole chains per row: 3.2 GB on the generated dumps (ledger note)
   - limit what is written, not what is found: a cap on objects per path and on total output, shown as first and last hops with "N hops omitted" and the full length; a row cap says how many rows there are
   - JSON carries the same counts; an explicit option or export gives everything
   - a cut never looks like a complete path
5. **Next:** open one path in full.
6. **Headless:** `ParseHeapDump.sh <dump> "-command=path2gc 0x<address>" …`; `"-command=merge_shortest_paths <class>"` for many. CSV has only the top tree level (observed).
7. **Acceptance:** `SELECT @gcRootPath FROM "*"` on each generated dump prints under 10 MB in under 10 s and states what was cut; a single short path is byte-for-byte as today. Lengths agree with `path` as compared now.
8. **Better than MAT:** full lengths given up front; exact export on request.
