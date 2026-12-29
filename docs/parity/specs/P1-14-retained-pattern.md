# P1-14: retained size of a set (several classes)

Labels: **observed**, **derived** (`RetainedSetQuery`, `SnapshotImpl`).

1. **Question:** how much memory would go away if all these objects did?
2. **Input:** an object set (P1-06): here all instances of the classes matching a regular expression. **Arguments:** field names whose references to ignore (optional, not needed for this row).
3. **Output:** retained bytes and object count; MAT shows the retained set as a class histogram.
4. **Rules** (derived):
   - retained set: the objects reachable from GC roots only through the set. It is not the sum of the members' retained sizes
   - MAT also offers a lower bound, the sum over the set's top ancestors in the dominator tree (`getMinRetainedSize`). It misses objects held jointly by two members, so it is not used for a policy limit
   - method: mark the set as walls, walk from the roots, everything reachable only via the walls is retained
   - a pattern that matches nothing gives 0 with a note; a set member that is a GC root still counts
5. **Next:** list the retained objects.
6. **Headless:** `ParseHeapDump.sh <dump> "-command=show_retained_set <pattern>" -format=csv -unzip org.eclipse.mat.api:query`; sum the shallow column.
7. **Acceptance** (observed, `generated-compressed.hprof`, objects / bytes): `DumpSet$Node` 20,000 / 480,000; `DumpSet.*` 24,245 / 1,144,888; `java\.util\..*` 33,073 / 4,780,864. The harness compares a `retained_size` rule's value for these, and for two patterns on every reference dump.
8. **Better than MAT:** usable as a CI limit; says which classes the pattern matched.
