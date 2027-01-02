# P1-11: open `.hprof.gz` directly

Labels: **observed**, **derived** (`SeekableStream`, `ChunkedGZIPRandomAccessFile`, `plugin.xml`), **inferred**.

1. **Question:** can I analyse the compressed dump as it came from the server?
2. **Input:** a gzip file holding HPROF, one or several gzip members (`jcmd GC.heap_dump -gz=` writes many). **Arguments:** none.
3. **Output:** every result identical to the unpacked dump's.
4. **Rules:**
   - recognise gzip by its first bytes, not by the name (derived)
   - the parse streams it; nothing unpacked is written beside the dump
   - later reads of field values (P1-03) need random access: MAT records restart points in the stream (derived). We do the same: an offset table in the index, built during the parse (inferred)
   - a cut-off or corrupt stream is an error that says so, unless the rest is readable as a truncated dump is today
5. **Next:** as for any dump.
6. **Headless:** `ParseHeapDump.sh <dump>.hprof.gz`, then the usual queries.
7. **Acceptance** (observed): `generated-compressed.hprof` gzipped (8,787,177 → 1,361,578 bytes) gives in MAT `byte[]` 10325/3857160, `DumpSet$Node` 20000/480000, `int[]` 625/353920 first, as unpacked. Ours today fails with a header error. Also run a many-member `-gz=1` dump from `jcmd` against its plain copy.
8. **Better than MAT:** works from the CLI, MCP and CI alike, with progress in compressed bytes.
