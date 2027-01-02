# P2-16: immediate dominators

Labels: **observed**, **derived** (`ImmediateDominatorsQuery`, `SnapshotImpl`), **inferred**.

1. **Question:** who is responsible for keeping these objects, seen by class?
2. **Input:** an object set. **Arguments:** skip pattern, a regex on class names. Default `java\..*|javax\..*|com\.sun\..*|sun\..*|jdk\..*`; empty skips nothing.
3. **Output:** a table: class of the dominator, objects (distinct dominators), dominated objects (members of the set), shallow of the dominators, shallow of the dominated. Sorted by dominated shallow, largest first.
4. **Rules** (derived):
   - for each member take its immediate dominator; while that dominator's class matches the whole pattern, move to the dominator's dominator
   - members that reach the virtual root are counted in a row `<ROOT>`, with shallow 0
   - rows are per class (two classes of one name stay two rows); a dominator is counted once however many members it has
5. **Next:** a row offers two sets: its dominators and its dominated objects. `<ROOT>` offers only the dominated. The class itself can also be selected.
6. **Headless:** `immediate_dominators <set> [-skip <regex>]`.
7. **Acceptance** (observed, `generated-compressed.hprof`, objects / dominated / shallow / dominated shallow):
   - `java.lang.String`: `<ROOT>` 1 / 8,237 / 0 / 197,688; `DumpSet$OwnLoader` 1 / 1 / 72 / 24
   - `byte[]`: 8 rows; `<ROOT>` 1 / 8,317 / 0 / 3,489,496; `DumpSet$Value` 1,802 / 1,802 / 28,832 / 144,160; `DumpSet$Leaf` 100 / 100 / 6,400 / 101,600
   - `byte[]` with `-skip ""`: 18 rows; `java.lang.String` 8,222 / 8,222 / 197,328 / 3,413,464
8. **Better than MAT:** the two sets are two named menu groups on the row.
9. **Source:** `inspections/ImmediateDominatorsQuery.java`, `SnapshotImpl.getDominatorsOf` (derived).
