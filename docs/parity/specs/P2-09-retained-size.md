# P2-09: retained size for selected rows

Labels: **observed**, **derived** (`RetainedSizeDerivedData`, `HistogramPane`, `SnapshotImpl`), **inferred**. Set retained size: `P1-14-retained-pattern.md`. Look: `design/Main.png`.

1. **Question:** how much memory do the objects behind this row keep alive?
2. **Input:** the selected rows of any table that stand for objects (histogram, class list, groups). **Arguments:** quick estimate or precise.
3. **Output:** a retained column in bytes. An estimate reads `≥ n`; a precise value has no sign. No total for the column.
4. **Rules** (derived):
   - estimate: take the set's members that no other member dominates and add their retained sizes. It is a lower bound
   - precise: the size of the retained set (P1-14)
   - one object: its own retained size, exact, so no `≥`
   - each row is computed on its own; only the asked rows are computed; progress and cancel as P1-13
   - a value already computed is kept for the tab; precise replaces an estimate, never the reverse
   - rows not computed show the Calculate button, never 0
   - sorting by the column uses the number without the sign; rows without a value sort as smallest
   - MAT shows estimates for class histograms by default only as stored values; we compute on request
5. **Next:** sort or filter by the column; show the retained set (P2-20).
6. **Headless:** a report with `<param key="derived_data_column" value="_default_=APPROXIMATE"/>` (or `=PRECISE`) around `<query name="c"><command>histogram ...</command></query>`, run with `-unzip report.xml` (`mat_reports` in `scripts/parity/diff.py`).
7. **Acceptance** (observed, `generated-compressed.hprof`, estimate / precise): `byte[]` 3,857,160 / 3,857,160; `java.lang.String` 3,611,176 / 3,611,248 (they differ); `DumpSet$Value` 172,992 / 172,992; `DumpSet$Leaf` 361,600 / 361,600. The engine has both (`-min_retained_size`, `show_retained_set`); diff.py covers them.
8. **Better than MAT:** one button per cell and one for all visible rows; the sign says what kind of number it is.
9. **Source:** `snapshot/query/RetainedSizeDerivedData.java`, `parser/internal/SnapshotImpl.java` `getMinRetainedSize` (derived).
