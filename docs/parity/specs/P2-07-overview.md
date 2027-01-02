# P2-07: heap overview

Labels: **observed**, **derived** (`HeapDumpInfoQuery`, `BiggestObjectsPieQuery`, `OverviewPane`), **inferred**. Look: `design/Overview.png`.

1. **Question:** what is this dump, and what holds most of it?
2. **Input:** the whole heap. **Arguments:** none.
3. **Output:** facts: used heap, objects, classes, class loaders, GC roots, unreachable objects removed, JVM version, time taken, identifier size, compressed references, file path and size, heap number when the file has several. Biggest objects: bars with retained size and share, and "everything else". Links to histogram, dominator tree and later screens.
4. **Rules:**
   - biggest objects are the top of the dominator tree, largest first: take one after another while fewer than 3 are taken, or their sum is under a quarter of the heap and fewer than 10; stop after one smaller than 1% of the heap. The rest is one remainder (derived)
   - a fact the dump does not carry reads "not available" (JVM version comes from the system properties; time from the file header; compressed references only for 64-bit)
   - a click on a bar selects that object: menu and inspector work on it
   - the design's "leak" sentence and "Other things found" are phase 3 rows: leave them out until then, never filled with sample text
5. **Next:** any bar or link opens a tab.
6. **Headless:** `-command=heap_dump_overview -format=csv` and `-command=pie_biggest_objects -format=html` (slice texts are in the `alt` attributes); MAT needs Java 21.
7. **Acceptance** (observed, `generated-compressed.hprof`): used heap 5.4 MB, 54,059 objects, 863 classes, 5 class loaders, 832 GC roots, 64-bit, compressed references yes, file 8,787,177 bytes, JVM `21.0.13.1`. Three bars: `class DumpSet @ 0xf0800000` 3.5 MB, `ClassLoaders$AppClassLoader @ 0xffeed160` 831.3 KB, `Object[2285] @ 0xf060a490` 105.1 KB; remainder 997.2 KB.
8. **Better than MAT:** bars are real rows with a menu, not a picture; values can be copied.
9. **Source:** `inspections/HeapDumpInfoQuery.java`, `BiggestObjectsPieQuery.java` (derived).
