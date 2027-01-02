# P1-04: dominator tree and retained sizes on the compact graph

Labels: **observed**, **derived**, **inferred**.

1. **Question:** what would be freed if this object went away?
2. **Input:** the whole reachable graph. **Arguments:** none.
3. **Output:** per object: immediate dominator, dominated children (largest retained first), retained size. Percentage is retained / total reachable shallow size.
4. **Rules** (derived, `DominatorTree`): one virtual root above all GC roots; the classic Lengauer–Tarjan method with iterative depth-first search, so long chains do not overflow. Retained size = own shallow size plus that of everything dominated. Class references and class loader edges count (as P0-02 already does).
   - Retained size of a **set** without computing its retained set: keep only members not dominated by another member and add their retained sizes (derived, `getMinRetainedSize`). It is a lower bound.
   - The exact **retained set** of a set is everything no longer reachable from the roots when the set is removed (derived, `getRetainedSet`). It can hold more, e.g. objects shared by two members.
5. **Next actions:** children of a row, path to roots, retained set.
6. **Headless:** `-command=dominator_tree -format=csv -limit=N`; `-command="show_retained_set <objects>"`.
7. **Acceptance** (observed, `generated-compressed.hprof`): top rows of `dominator_tree` are `class DumpSet` 8 / 3,673,656 (0.64979); the AppClassLoader 96 / 851,272; `java.lang.Object[2285]` 9,160 / 107,600. `show_retained_set DumpSet$Leaf`: `int[]` 100 / 201,600, `byte[]` 100 / 101,600, `char[]` 100 / 52,000, `DumpSet$Leaf` 100 / 6,400. All reference dumps: every object's retained size stays equal to MAT.
8. **Better than MAT:** work in flat arrays with no second copy of the graph; report progress and accept cancel.
