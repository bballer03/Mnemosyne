# P1-06: every row stands for a set of objects

Labels: **observed**, **derived**, **inferred**.

1. **Question:** "do that analysis on *these*".
2. **Input accepted by a query** (derived, `HeapObjectParamArgument`): any mix of class name regexes, addresses `0x…` and OQL selects (ended with `;`); or the selected rows of another result. The union is used.
3. **Flags** (derived): `-include_subclasses`, `-include_class_instance` (the class objects themselves), `-include_loaded_instances` (for class loaders), `-retained` (replace the set by its retained set), `-verbose`. They follow the values.
4. **What a row gives** (derived, `IContextObject`, `IContextObjectSet`): an object row gives one id; a group row (histogram class, package, loader, dominator group) gives all its ids, computed only when asked, plus an OQL text that selects the same set where one exists. A row with no objects (a text line) gives nothing.
5. **Edge cases:** a pattern that matches nothing gives an empty result, not an error (observed: `list_objects no.such.Class` → no rows). A class name is a regex that must match the whole name, with `$` and `[]` taken literally (derived).
6. **Headless:** `-command="histogram <objects>"`, `-command="list_objects <objects>"`.
7. **Acceptance** (observed, `generated-compressed.hprof`):
   - `histogram 0xf041c5a0 DumpSet$Node` → `DumpSet$Node` 20,000 / 480,000 and `DumpSet$Leaf` 1 / 64
   - `histogram DumpSet$Base` → empty; with `-include_subclasses` → `DumpSet$Leaf` 100 / 6,400, `DumpSet$Empty` 100 / 3,200
   - `list_objects DumpSet -include_class_instance` → `class DumpSet @ 0xf0400000`, 8 / 3,673,656
8. **Better than MAT:** the selection keeps where it came from ("instances of X, from histogram"), shows its count before running, and the same value works from CLI, MCP and UI.
