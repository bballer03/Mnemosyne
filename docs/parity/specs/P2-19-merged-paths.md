# P2-19: merged shortest paths to GC roots

Labels: **observed**, **derived** (`MultiplePath2GCRootsQuery`, `MultiplePathsFromGCRootsComputerImpl`), **inferred**. Exclusions and presets: `P2-17-18-paths.md`.

1. **Question:** what keeps this whole group of objects alive, and through which few places?
2. **Input:** an object set. **Arguments:** `-excludes` (same default); `-groupBy` `FROM_GC_ROOTS` (default), `FROM_GC_ROOTS_BY_CLASS`, `FROM_OBJECTS_BY_CLASS`.
3. **Output:** a tree, largest count first.
   - by object, from roots: object, referenced objects (how many of the set are reached through this row), shallow, shallow sum of those referenced objects, retained. Top rows are roots; children go towards the set
   - by class, from roots: class, objects (distinct objects of this class on this level), referenced objects, their shallow sum
   - by class, from the objects: the same columns, the tree reversed: top rows are the set's classes, children go towards roots
4. **Rules** (derived):
   - one shortest path per object of the set: breadth-first forwards from all roots at once, each level in ascending object number; the first referrer found is the parent
   - an object with no path (excluded links) is left out; the header must say how many of the set have a path
   - a set object on another's path is counted both as its own end and as a step
   - changing the grouping reuses the paths; it does not search again
5. **Next:** a row stands for its object, or for the class row's distinct objects; "the objects behind it" (the referenced ones) is a second choice in the menu.
6. **Headless:** `merge_shortest_paths <set> [-groupBy G] [-excludes ...]`; `-format=txt` for levels below the first.
7. **Acceptance** (observed, `generated-compressed.hprof`):
   - `DumpSet$Node`: one top row, `java.lang.Thread @ 0xf081db08` main: 20,000 referenced, 104, 480,000, 472. By class from roots: `java.lang.Thread` 1 / 20,000 / 480,000; from objects: `DumpSet$Node` 20,000 / 20,000 / 480,000
   - `DumpSet$Value` excluding `WeakReference:referent`: main thread 1,800 (28,800); `class sun.launcher.LauncherHelper` 2 (32)
   - `DumpSet$Value` excluding `java.util.ArrayList:elementData`: no rows
8. **Better than MAT:** says "1,802 of 1,802 objects have a path"; open arrows only where there are children.
9. **Source:** the two classes above, in `internal/snapshot/inspections` and `parser/internal/snapshot` (derived).
