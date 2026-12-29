# P1-12: files with several heaps

Labels: **observed**, **derived** (`Pass1Parser`, `AbstractParser`, `ParseSnapshotApp`).

1. **Question:** this file holds more than one heap; which one am I reading?
2. **Input:** an HPROF file with more than one dump (old hprof agent, appended dumps). **Arguments:** dump number, `#1`… .
3. **Output:** a list of the heaps (number, time) and, in every result's header, which one was read.
4. **Rules** (derived): one heap ends at a heap-dump-end record; a single-record dump counts as one by itself. Strings, classes and stacks are shared by all. MAT refuses to choose: without a number it lists the heaps and analyses nothing (observed). Each choice has its own index.
   - Ours today reads such a file without a word (observed: same totals as the single copy; which heap it took is not checked). Choice: keep working, take `#1` as the harness does, and say that there are others. A number that does not exist is an error.
5. **Next:** choose another heap.
6. **Headless:** `ParseHeapDump.sh <dump> -snapshot_identifier=#2 …`; index files are then named `<dump>.#2.*`.
7. **Acceptance** (observed): append to `generated-compressed.hprof` a second copy of its heap-segment and end records (15,488,668 bytes). Without a number MAT reports several snapshots; with `#2` it gives `byte[]` 10325/3857160, `DumpSet$Node` 20000/480000. The test file must use two *different* heaps (two runs of one program, merged), or it cannot show which was read.
8. **Better than MAT:** opens at once and offers the choice instead of failing.
