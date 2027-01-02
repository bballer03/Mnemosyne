# P4-15 primitive arrays with a constant value

Labels as in P3-01. Source: `inspections/collections/PrimitiveArraysWithAConstantValueQuery`
(derived).

1. **Question:** which arrays hold one value only (mostly unused buffers)?
2. **Input:** objects; only primitive arrays are looked at. MAT requires them;
   Mnemosyne takes every primitive array of the heap when none are given.
3. **Arguments:** none.
4. **Output:** Length, Value, # Objects, Shallow Heap, Retained Heap (lower bound of the
   group's retained set, as in `arrays_grouped_by_size`), one row per (class, length,
   value); Shallow descending; totals of the count and shallow columns. A row opens to its
   arrays.
5. **Rules:** only arrays of length over 1. All elements must have the same bits.
   The class is part of the group, though MAT's columns do not show it; Mnemosyne adds it.
6. **Next actions:** list the arrays, paths to GC roots, merged paths.
7. **Headless:** `-command="primitive_arrays_with_a_constant_value int\[\]|byte\[\]"`.
8. **Acceptance:** **this MAT build finds nothing** (observed: 0 entries on
   generated-compressed and sun_jdk6_18_x64). Cause (derived): it takes the value to compare
   with from the list of object numbers, not from the array, so no element ever equals it
   but by chance in an `int[]`. The dumps do hold such arrays. Check instead with an
   independent reader, `target/spec34/constarr.py DUMP` (copy it into `scripts/parity/`),
   whole file, so compare with unreachable objects kept: generated-compressed 2,279 of
   12,550 arrays (55 groups; byte[64] of 0: 1,802; byte[1000] of 0: 200; int[500] of 0:
   100); sun_jdk6_18_x64 63 of 9,105 (19 groups). diff.py also records that MAT is empty.
9. **Better:** it answers (QB8).
