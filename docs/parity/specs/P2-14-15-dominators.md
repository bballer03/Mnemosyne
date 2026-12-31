# P2-14, P2-15: dominator tree, grouped, and for a set

Labels: **observed**, **derived** (`DominatorQuery`, `ShowInDominatorQuery`, `DominatorPane`), **inferred**. Tree: `P1-04-dominators.md`. Look: `design/Dominators.png`.

1. **Question:** which objects, classes, loaders or packages keep the heap alive?
2. **Input:** the whole heap, or an object set (P2-15). **Arguments:** group by none (default), class, class loader, package.
3. **Output:** ungrouped: object, shallow, retained, share of used heap. Grouped: name, objects, shallow, retained, share. Largest retained first. Share with two decimals.
4. **Rules** (derived):
   - ungrouped: the top level is what the virtual root dominates; a row's children are what it dominates. A child row starts with the field or `[i]` of the parent that holds it, when the parent refers to it directly (arrays only below 512 bytes, plus `<class>`); a GC root row ends with its root kinds
   - by class: groups the top level by class; opening a class row groups, by class, everything its objects dominate. Retained is the sum of the members' retained sizes
   - by class loader: top rows are loaders (a class object counts for its own loader, a loader object for itself, any other object for its class's loader; the bootstrap loader has a name of its own). Below a loader are class rows, below a class row its objects
   - by package: splits the class name at the dots; a class object is filed under the class it describes; a class with no package is a top row itself. Only top level dominators are counted, so nothing is counted twice
   - for a set (P2-15): first drop members dominated by another member; the rest are the top rows. Grouping works on these rows in the same way
   - changing the grouping keeps the same roots
5. **Next:** every row stands for its object or objects.
6. **Headless:** `dominator_tree -groupBy BY_CLASS|BY_CLASSLOADER|BY_PACKAGE`, `show_dominator_tree <set>`. Children are not printed. A plain CSV export stops at 500 rows (observed); ask with a report that sets `limit` (`mat_reports`).
7. **Acceptance** (observed, `generated-compressed.hprof`, objects / shallow / retained):
   - by class: 110 rows; `java.lang.Class` 825 / 14,304 / 3,825,808; `ClassLoaders$AppClassLoader` 1 / 96 / 851,272; `java.lang.String` 7,824 / 187,776 / 529,856
   - by loader: 4 rows; app loader 13 / 151 / 4,545,399; system loader 9,500 / 279,087 / 1,100,335
   - by package: 26 rows; `DumpSet` 1 / 8 / 3,673,656; `java` 9,050 / 265,328 / 1,052,808
   - `show_dominator_tree java.lang.String`: the first row retains 1,650,040, the second 1,400,040
8. **Better than MAT:** grouping is a visible toolbar choice; rows without children show no arrow.
9. **Source:** `internal/snapshot/inspections/DominatorQuery.java`, `ShowInDominatorQuery.java` (derived).
