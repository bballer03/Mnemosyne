# P2-10, P2-11, P2-12: reference trees, by object and by class

Labels: **observed**, **derived** (`ObjectListQuery`, `ObjectListResult`, `ClassReferrersQuery`), **inferred**. References: `P1-16-references.md`. Table: `P2-02-table.md`. Look: `design/References.png`.

1. **Question:** what do these objects point to (outgoing), or what points to them (incoming)?
2. **Input:** an object set. **Arguments:** direction; by object (P2-10, P2-11) or by class (P2-12).
3. **Output by object:** a tree. Columns: object (class, address, text value if it has one), shallow, retained. No totals for shallow or retained. The top level is the set itself; children are the referenced or referring objects, without end.
4. **Rules by object** (derived):
   - a child row starts with the field names that make the link. Outgoing: fields of the parent that hold the child. Incoming: fields of the child that hold the parent. Several names are joined with commas; arrays give `[i]`, cut with `...` when the text passes about 150 characters; only the first 2^20 array slots are searched
   - top rows have no field name
   - a row that is a GC root ends with its root kinds
   - the same object may appear again deeper down (cycles); it is not stopped
   - `<class>` is one of the outgoing references (P1-16)
   - 25 children, then "Show 50 more of N" (design)
5. **Output by class:** a tree of rows: class, objects, shallow; largest shallow first. The top level groups the set by class. A row's children group, by class, the distinct objects referenced by (or referring to) all objects of the row. A row whose objects all appeared in an ancestor row of the same class is marked "seen above"; partly seen is marked "partly" (derived).
6. **Next:** every row stands for its object or objects, so any query runs on it.
7. **Headless:** `list_objects <set> [-inbound]` and `class_references <set> [-inbound]`. MAT prints the top level only; for children use `oql "SELECT OBJECTS outbounds(s) FROM OBJECTS <address> s"` (or `inbounds`), and for classes `histogram SELECT DISTINCT OBJECTS outbounds(s) FROM <class> s`.
8. **Acceptance** (observed, `generated-compressed.hprof`): the node at `0xf0800170` has one outgoing child, `class DumpSet$Node @ 0xf08074c0`, and one incoming child, the node at `0xf0b012c0` (24 / 48), field `next`. By class from all `java.lang.String`: outgoing `byte[]` 8,230 / 3,413,800 and `java.lang.Class` 1 / 32; incoming has 81 classes, among them `java.lang.Object[]` 792 / 109,944 and `ConcurrentHashMap$Node` 1,092 / 34,944.
9. **Better than MAT:** a leaf shows no open arrow (MAT offers one on every row); field names are a column of their own colour; the counts of children are shown before opening.
10. **Source:** `snapshot/query/ObjectListResult.java`, `inspections/ClassReferrersQuery.java` (derived).
