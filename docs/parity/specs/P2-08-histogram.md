# P2-08: class histogram screen

Labels: **observed**, **derived** (`HistogramQuery`, `Histogram`, `HistogramPane`), **inferred**. Numbers and filters: `P1-09-column-operations.md`; table: `P2-02-table.md`. Look: `design/Main.png`, `HistogramLight.png`.

1. **Question:** which classes use the heap?
2. **Input:** the whole heap, or a set of objects (then the tab says of what). **Arguments:** group by class (default), package, superclass, class loader; class filter (regex).
3. **Output:** class, objects, shallow size, retained size, share of heap; sorted by shallow size, largest first (derived). Groups are trees with summed objects and shallow sizes. Totals for objects and shallow.
4. **Rules:**
   - the grouping buttons run the same query again with `by_package`, `by_superclass` or `by_class_loader`; the filter then applies to the grouped rows as in P1-09
   - retained size: the cell says Calculate until asked (how is P2-09). No total
   - sizes in MB, the unit in the cell below 1 MB; the share is of used heap, by shallow size until a retained size is there (inferred)
   - classes with no objects in the set are not listed
   - comparing with another dump is P5-04
5. **Next:** a row stands for that class's objects in this set; a group row for all objects under it.
6. **Headless:** `-command="histogram -groupBy BY_PACKAGE"` (also `BY_SUPERCLASS`, `BY_CLASSLOADER`).
7. **Acceptance** (observed, `generated-compressed.hprof`): `DumpSet$Node` 20,000 / 480,000, `byte[]` 10,325 / 3,857,160, `java.lang.String` 8,238 / 197,712; first row by shallow size is `byte[]`; by class loader: bootstrap 32,047 / 5,134,968, app loader 22,011 / 518,664, `DumpSet$OwnLoader` 1 / 16; by superclass one top group `java.lang.Object` 54,059 / 5,653,648; engine equality with MAT stays with diff.py.
8. **Better than MAT:** grouping and filter are on the toolbar, not in a drop-down; group totals are always shown.
9. **Source:** `inspections/HistogramQuery.java`, `snapshot/Histogram.java`, `ui/snapshot/panes/HistogramPane.java` (derived).
