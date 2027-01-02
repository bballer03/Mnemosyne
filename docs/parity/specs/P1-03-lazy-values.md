# P1-03: read field values from the dump when asked

Labels: **observed**, **derived**, **inferred**.

1. **Question:** what is in this object (fields, statics, array elements, string text)?
2. **Input:** one object id. **Arguments:** none.
3. **Output:** the object with class, address, fields in declaration order (own class first, then superclasses), statics for a class object, elements for arrays.
4. **Rules** (derived, `HprofRandomAccessParser`, `HprofHeapObjectReader`): the index maps id → position in the dump; only that record is read, and recently read objects are cached. Gzipped dumps are read through a chunked random-access reader, so no unpacked copy is needed (derived, `ChunkedGZIPRandomAccessFile`; opening `.hprof.gz` observed). The dump must still be there and unchanged; values are not copied into the index.
5. **Next actions:** follow a reference to another object.
6. **Headless:** `-command="list_objects 0x<address>"` shows the object; values appear in the UI inspector.
7. **Acceptance:** `list_objects 0xf041c5a0` on `generated-compressed.hprof` gives one row `DumpSet$Leaf`, shallow 64, retained 3616 (observed). Field values: every output that uses them today (inspect, strings, collections, threads, OQL) stays equal to MAT, with no second parse and no `--retain-field-data`.
8. **Better than MAT:** say "not available: dump file missing or changed" instead of failing; a large array is read in pages, never whole.
