# P5-05 compare tables and trees

Labels as in P3-01. Source: `CompareTablesQuery.java`, `SimpleComparison.java` (derived).

1. **Question:** how does the same result differ between dumps?
2. **Input:** one query run on two (or more) dumps. 3. **Arguments:** `-query "..."`,
   `-baseline PATH`; `-mode` ABSOLUTE (MAT's default), DIFF_TO_FIRST, DIFF_TO_PREVIOUS,
   DIFF_RATIO_TO_FIRST, DIFF_RATIO_TO_PREVIOUS; `-setop` NONE, ALL, INTERSECTION, UNION,
   SYMMETRIC_DIFFERENCE, DIFFERENCE, REVERSE_DIFFERENCE; `-keyColumn` 1; `-mask REGEX`,
   `-replace`; `-prefix`, `-suffix`; `-x Class:field ...`.
4. **Output:** the key column, then per other column `#1`, `#2` or `#2-#1` (and `%`). A tree
   stays a tree, children matched under matched parents.
5. **Rules:** key = the key column's text, plus the `-x` fields' values, mask replaced, plus
   prefix/suffix if asked. Masks offered by MAT: addresses (`\s@ 0x[0-9a-f]+`), lists of
   array places, and digits inside `[...]` of a class name. Columns match by label. Rows of
   one key in one table are paired with the other's by closest values, the rest stay alone
   (ours: pair in order of the values, largest first; explain any difference). Set operations
   work on the key sets.
6. **Next:** as a row of the query in the dump that has it.
7. **Headless:** `-command="simplecomparison -query histogram -options \"-mode ...\"
   -baseline OTHER.hprof"`, also `-query "dominator_tree -groupby NONE"`.
8. **Acceptance:** P5-04's numbers through this query, and
   `-mode DIFF_RATIO_TO_FIRST -setop ALL` (`byte[]` +13% objects, +41% bytes).
9. **Better:** one dump file argument and one query, no basket to fill by hand (the basket
   screen is P5-502).
