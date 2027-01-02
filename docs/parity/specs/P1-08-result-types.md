# P1-08: result types

Labels: **observed**, **derived** (`IResultTable`, `IResultTree`, `Column`, `refined/`, `results/`), **inferred**.

1. **Question:** how does any answer reach the screen, a file or an agent?
2. **Kinds** (derived): table (rows), tree (roots, has-children, children on demand), text, list of named properties, composite (named sections, each a result), chart. We need the first five.
3. **Columns** (derived): label, value type, alignment, default sort (numbers descending, text ascending), display format, whether it is totalled. Values stay typed until shown.
4. **Rows** carry their object context (P1-06). Retained size can be a column added later, marked as a lower bound or exact.
5. **Paging and totals:** a view shows the first N rows (UI default 25 per level, derived, `QueryPart`) and says how many more there are with their sum (inferred from `TotalsCalculator`). Sorting and filtering run over all rows before the cut.
6. **Headless:** `-format=csv|txt|html -limit=N -sort_column=Objects -filter=<column>=<criteria>` (column by name or `#index`; observed). Numeric criteria: `>n`, `<=n`, `!=n`, `lo..hi`, `lo..`, `..hi`, inverted with `!` or `U\`; text is a regex matching the whole cell (derived, `Filter`). Filtering itself is P1-09.
7. **Acceptance** (observed, `generated-compressed.hprof`): `histogram -limit=3 -sort_column=Objects` → `DumpSet$Node` 20,000, `byte[]` 10,325, `java.lang.String` 8,238. With `-filter=Objects=1000..20000`: `byte[]`, `DumpSet$Node`, `String`, `Object[]`. Histogram and dominator tree as typed results give today's numbers on every dump; a paged read of all pages equals the unpaged result.
8. **Better than MAT:** stable order for ties; every cut list says its full length (the phase 0 rule); JSON carries raw numbers and a schema.
