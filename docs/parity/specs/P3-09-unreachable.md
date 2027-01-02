# P3-09 unreachable objects histogram

Labels as in P3-01. Source: `inspections/UnreachableObjectsQuery`, parser `GarbageCleaner`
(derived); help "unreachable_objects".

1. **Question:** what is in the dump that no GC root reaches (what a GC would free)?
2. **Input:** the whole heap. 3. **Arguments:** none.
4. **Output:** columns Class Name, Objects, Shallow Heap; sorted by shallow heap, largest first;
   a totals row. No retained sizes.
5. **Rules:** the parser records this while it removes unreachable objects, so the table is the
   same whatever is asked later. One row per class (two classes with one name: two rows). Class
   objects that are unreachable count under `java.lang.Class` with the size of that class object.
   If the parser was told to keep unreachable objects (they become roots) there is nothing to
   list: say "no unreachable objects removed (kept)", not an empty heap. No unreachable objects:
   an empty table.
6. **Next actions:** on a class row, open the class, if it is still in the dump. The removed
   objects themselves cannot be listed or inspected.
7. **Headless:** `-command=unreachable_objects -format=csv -unzip` (`diff.mat_query`).
8. **Acceptance** (observed, totals rows/objects/bytes): generated-compressed 24 / 1,713 /
   33,920 (first `int[]` 1,371 / 21,952); openjdk_jdk11_04_x64 76 / 8,740 / 373,816;
   oracle_jdk8_05_x64 117 / 9,147 / 613,952 (first `char[]` 2,781 / 265,888); sun_jdk6_18_x64
   52 / 10,097 / 788,440. diff.py compares every row on every reference dump.
9. **Better:** JSON; the same answer from the CLI, MCP and UI. Our `UnreachableSet` already
   groups by class name: check its numbers against MAT per class, not only the total.
