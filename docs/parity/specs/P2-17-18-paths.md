# P2-17, P2-18: paths to GC roots, with excluded references

Labels: **observed**, **derived** (`Path2GCRootsQuery`, `SnapshotImpl`), **inferred**. Look: `design/Paths.png`, `design/Menu.png`.

1. **Question:** why is this object still alive?
2. **Input:** one object. **Arguments:** `-excludes` (list of `class[:field,field]`; a class pattern matches subclasses too); `-numberOfPaths` (30). Default excludes: `referent` of `WeakReference`, `SoftReference` and `PhantomReference`, `Finalizer:unfinalized`, `Runtime:<Unfinalized>`. This needs value arguments; our registry has only on/off flags.
3. **Output:** a tree that starts at the object; a child is an object that refers to its parent, so a leaf is a GC root. Paths share their common prefix. Columns: object (with the field name in the parent-ward link first and the root kinds last, as in P2-10), shallow, retained; no totals. The first path is open and its end selected. "Next path" adds one more without closing anything.
4. **Rules** (derived):
   - breadth-first backwards over incoming references, so paths come shortest first
   - a referrer that is a root ends a path and is never walked past; each such referrer gives its own path, before non-root referrers are queued
   - each non-root object is queued once, so paths differ in how they join, not every possible route
   - ties follow referrer order: ascending object number (inferred; check against MAT's order)
   - an excluded link is skipped only when **every** reference from that referrer to that object is in an excluded field. An entry without a field list excludes all references of the class's instances (and of the class object's static fields)
   - a root that belongs to a thread (a local) is followed by that thread, one path per thread
   - a target that is itself a root gives one path: the object (and its thread, if any)
   - no path: show one row, the object, and say "no path with these exclusions"; never guess (P0-08)
5. **Presets (P2-18):** all references; exclude weak (+ finalizer); soft; phantom; pairs; all three; all `Reference` subclasses. Plus a custom list. The chosen exclusion is shown in the tab title.
6. **Next:** every row is an object: any query runs on it.
7. **Headless:** `path2gc <address> [-excludes ...] [-numberOfPaths n]`, `-format=txt` (CSV keeps only the top row). MAT's text writer overflows on very deep paths.
8. **Acceptance** (observed, `generated-compressed.hprof`):
   - `0xf0b8c598`: `[220]` `Object[244] @ 0xf0823268` (992 / 3,672,176) → `elementData` `ArrayList @ 0xf0823250` → `ROOTS` `class DumpSet @ 0xf0800000` → two children: `appClass` `class sun.launcher.LauncherHelper` (System Class) and `[0]` `Object[19] @ 0xf0baa018`
   - the same with `-excludes java.util.ArrayList:elementData`: the object alone, no path
   - `0xf081db08` (main thread, a root): one row
9. **Better than MAT:** says plainly when no path exists; shows how many paths are loaded and whether more exist; exclusions can be changed in place without opening a new query; very long paths (P1-15) do not crash.
10. **Source:** `internal/snapshot/inspections/Path2GCRootsQuery.java`, `parser/internal/SnapshotImpl.java` (path computer) (derived).
