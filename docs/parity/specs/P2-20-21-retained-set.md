# P2-20, P2-21: retained set, plain and customized

Labels: **observed**, **derived** (`RetainedSetQuery`, `CustomizedRetainedSetQuery`, `SnapshotImpl`). We already have `show_retained_set` (P1-07) without `-f`, and no `customized_retained_set`.

1. **Question:** what would be freed if these objects went away (P2-20), or if these references did not count (P2-21)?
2. **Input:** an object set. **Arguments:**
   - `show_retained_set`: `-f name...`: the objects stay; only what hangs from these fields of them would go
   - `customized_retained_set`: `-x spec...` and `-xfile path` (one spec per line). A spec is `class[:field,field]` or `0xaddress[:field,field]`; no field list means all references of those objects are ignored
3. **Output:** a class histogram of the set (class, objects, shallow), with totals; minimum retained on request, as in P2-08. The tab title names the input and the exclusions.
4. **Rules** (derived):
   - plain: the union of what the set dominates together: all that is reachable only through it, not the sum of single retained sets
   - `-f`: walk from all roots; at a set object skip a reference only if all its names are in the list; the result is what was not reached
   - `-x`: (a) walk from the roots, ignoring the excluded references, and stop at set objects; (b) walk from the set objects over all references, never entering what (a) reached; the result is what (b) reaches (**observed**: 717 and 726 objects for the two cases below; walking through (a)'s objects gives thousands, by way of classes only an excluded reference keeps)
   - the class in a spec means every instance of every class of that name and its subclasses, wherever it is in the heap, not only in the set
   - with neither `-x` nor `-xfile` it is the plain set
5. **Next:** each row stands for its objects.
6. **Headless:** `show_retained_set <set> [-f field]`, `customized_retained_set <set> -x class:field`.
7. **Acceptance** (observed, `generated-compressed.hprof`; 46 classes each for `0xf0823250`, the ArrayList):
   - plain: `byte[]` 213 / 3,277,952, `java.lang.String` 9 / 216, `Object[]` 3 / 1,064
   - `-x java.util.ArrayList:elementData`: `byte[]` 220 / 3,298,152, `String` 15 / 360, `Object[]` 8 / 1,192
   - `-x java.lang.Object[]`: `byte[]` 225 / 3,298,296, `String` 18 / 432
   - `show_retained_set DumpSet$Node -f next`: `DumpSet$Node` 19,999 / 479,976
   - `show_retained_set DumpSet$Value`: `byte[]` 1,802 / 144,160, `DumpSet$Value` 1,802 / 28,832
8. **Better than MAT:** field names offered from the set's classes, not typed; an exclusion that matches no class is an error, not silently ignored.
9. **Source:** the two queries in `inspections/`, `parser/internal/SnapshotImpl.java` (derived).
