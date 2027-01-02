# P2-02: virtual table and tree

Labels: **observed**, **derived** (`IResultTable`, `IResultTree`, `QueryResultPane`, `refined/`), **inferred**. Rules for filters, sort and totals: `P1-09-column-operations.md`; columns: `P1-08-result-types.md`. Look: `design/README.md` "Table and tree".

1. **Question:** how do I read a result of a million rows?
2. **Input:** any table or tree result. **Arguments:** sort column and direction, one filter per column, page offset and limit.
3. **Output:** header, a filter row, rows, a "Show 50 more of N" row in trees, a totals row, the status line "rows shown of rows total".
4. **Rules:**
   - sorting, filtering and totals are done by the engine over all rows, never by the browser over a loaded page (ours; the registry has `arrange` and `page`)
   - tables scroll virtually and fetch pages as needed; trees fetch children only when opened, 25 at first and 50 more on request (design; MAT shows 25 a level, derived)
   - numbers right with tabular figures; class names with dim package, shortened in the middle, full name in a tooltip; long values never widen the window
   - totals cover all rows that passed the filter and say how many; retained size has no total (P1-09)
   - a bad filter is shown at its box and changes nothing
   - columns can be resized by drag and by keyboard; widths last for the session
   - selection: click, Shift for a range, Ctrl click to add; it survives sort and filter by row identity, not by position (inferred)
   - empty result and "no rows match the filter" are said in words
5. **Next:** menu (P2-03), keys (P2-06), inspector (P2-13).
6. **Headless:** `-sort_column=`, `-filter=`, `-limit=` as in P1-09.
7. **Acceptance** (observed, P1-09 section 7, `generated-compressed.hprof`): histogram with filter Objects `>1000`, sorted by class name, gives those 8 rows with their numbers; class filter `java\.util\..*` starts with `ConcurrentHashMap$Node[]` 37 / 91,792; fewer than 100 row elements are in the page for a result of over 800 rows; on `mat/sun_jdk6_18_x64.hprof` scrolling to the end shows the last row.
8. **Better than MAT:** filter and totals say what they cover; no hidden rows without a count.
9. **Source:** help `reference/workbench.dita`; `Filter`, `TotalsCalculator` (derived).
