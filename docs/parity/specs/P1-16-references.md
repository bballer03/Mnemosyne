# P1-16: inbound and outbound references with the class

Labels: **observed**, **derived** (`SnapshotImpl`, `IndexManager`).

1. **Question:** what does this object point to, and what points to it?
2. **Input:** an object. **Arguments:** none.
3. **Output:** lists of objects, each once per object pair as MAT counts them (check duplicates against MAT).
4. **Rules:**
   - an object's outbound list contains its class object; so a class object's inbound list contains all its instances (observed)
   - both directions come from arrays built once at parse (derived, P1-01): no scan per call
   - null fields and references to missing objects are not listed
   - everything that walks references (inspect, OQL, object diff, paths) uses the same two calls, so they agree with the dominator tree
5. **Next:** any object action.
6. **Headless:** `ParseHeapDump.sh <dump> "-command=oql \"SELECT o.@objectAddress, inbounds(o).@length, outbounds(o).@length FROM <class> o\"" -format=csv -unzip org.eclipse.mat.api:query`.
7. **Acceptance** (observed, `generated-compressed.hprof`, inbound / outbound): class object `0xf04072d0` (`DumpSet$Node`'s) 20001 / 3; `DumpSet$Node` at `0xf0400170` 1 / 1, next two 1 / 2; first `String`s 0 / 2, 0 / 2, 1 / 2. The harness compares both lengths per object for a few classes and class objects on every reference dump; `inbounds()` over all 20,000 nodes takes under 2 s.
8. **Better than MAT:** field names on both directions.
