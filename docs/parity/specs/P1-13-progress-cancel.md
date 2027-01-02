# P1-13: progress and cancel

Labels: **derived** (`IProgressListener`, `SnapshotFactoryImpl`, `HprofIndexBuilder`), **inferred**.

1. **Question:** is it still working, how far is it, and can I stop it?
2. **Input:** the parse and every query. **Arguments:** none.
3. **Output:** stage name, done and total units (bytes while reading, objects or steps later), and a final state: done, cancelled or failed.
4. **Rules:**
   - MAT's stages: a first and a second pass over the file, removal of unreachable objects, then indexes and dominators; each long loop checks for cancel (derived)
   - one progress-and-cancel handle is passed through the parse, the Snapshot API and every query; CLI draws it on stderr only (stdout unchanged), desktop, server and MCP send it as events
   - cancel takes effect within 1 s, returns a distinct "cancelled" result and a non-zero exit, and never a partial result shown as whole
   - a cancelled parse leaves no index that could be opened later (temporary name then rename, P1-02; inferred)
   - a dump cut short is progress to its real end, not to the declared length
5. **Next:** run again.
6. **Headless:** `ParseHeapDump.sh` prints task names and a progress bar; no number to compare.
7. **Acceptance:** on a 500 MB dump, progress events only rise and end at the total; Ctrl-C during the parse and during a long query exits within 1 s, and the next run parses from the start and gives the same numbers; a browser test cancels from the UI (with P1-10).
8. **Better than MAT:** machine-readable progress for CI and agents, and a time limit option later (new row if wanted).
