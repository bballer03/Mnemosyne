# P5-04 compare histograms

Labels as in P3-01. Source: `DeltaHistogram.java`, `Histogram.diffWithBaseline`,
`CompareTablesQuery.java` (derived).

1. **Question:** what grew between two dumps?
2. **Input:** the open dump and a `baseline` dump. 3. **Arguments:** `-baseline PATH`
   (required); `-mode` ABSOLUTE, DIFF_TO_FIRST (default here), DIFF_RATIO_TO_FIRST.
4. **Output:** MAT's `delta_histogram`: `class_name | objects | shallow_heap`, signed
   differences (`+1,331`), sorted by shallow difference, largest first. Compare tables:
   `objects #1 (baseline) | objects #2-#1 | %`, the same for shallow heap.
   Ours: `class_name | objects_before | objects_after | objects_delta | shallow_before |
   shallow_after | shallow_delta` (a ratio column with the ratio mode).
5. **Rules:** classes match by class loader label and name, then rows of one name are added
   up. A class in one dump only has no value on the other side (MAT leaves it empty; a
   delta histogram counts it as 0). Ratio = delta / baseline, none when baseline is 0.
6. **Next:** objects of a class in either dump.
7. **Headless:** `-command="delta_histogram -baseline OTHER.hprof"`;
   `-command="simplecomparison -query histogram -options \"-mode DIFF_TO_FIRST\" -baseline
   OTHER.hprof"` (both observed to work; pages stop at 500 rows).
8. **Acceptance** (observed; leaky.hprof with baseline generated-compressed.hprof):
   `byte[]` 10,325 → +1,331 objects, 3,857,160 → +1,599,680 bytes; `int[]` -112, -323,016;
   `java.lang.String` -82, -1,968; `DumpSet$Node` 20,000 / 480,000 in the baseline only.
9. **Better:** both absolute values and differences at once, and no 500 row stop.
