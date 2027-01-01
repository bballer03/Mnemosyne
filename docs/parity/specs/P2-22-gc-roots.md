# P2-22: GC roots by type

Labels: **observed**, **derived** (`GCRootsQuery`).

1. **Question:** what are the starting points of the heap, and of what kind?
2. **Input:** the whole heap. **Arguments:** none.
3. **Output:** a tree: root type → class → object → outgoing references (P2-10). Columns: name, objects (type and class rows), shallow and retained (object rows only). Total objects on the top level. Types and classes sort by count descending, then name. An object row ends with all its root kinds.
4. **Rules** (derived):
   - an object with several root types is counted under each of them
   - objects held only by a thread's stack are not roots in MAT: the thread is the root and they are its references. No "Java local" type appears
   - a type row stands for all its objects, a class row for its objects
5. **Next:** any query on a type, class or object row.
6. **Headless:** `gc_roots`, `-format=txt`.
7. **Acceptance** (observed, `generated-compressed.hprof`): System Class 773, JNI Global 56, Thread 7; total 836.
8. **Better than MAT:** shallow totals per type and class (MAT leaves those cells empty).
9. **Source:** `inspections/GCRootsQuery.java` (derived).
