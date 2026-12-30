# P1-09: sort, filter, totals, group

Labels: **observed** (MAT was run), **derived** (read in MAT source), **inferred**.

1. **Question:** which of these rows matter, and how much do they add up to?
2. **Input:** any table or tree result (P1-08). **Arguments:** sort column and direction; one filter per column; row limit; for histograms, group by class (default), superclass, class loader or package (derived, `HistogramQuery`).
3. **Output:** the same columns, fewer or reordered rows, plus a totals row. Groups are a tree: group → classes, with summed counts and sizes.
4. **Rules** (derived, `Filter`, `TotalsCalculator`):
   - number column: `n`, `>n`, `>=n`, `<n`, `<=n`, `!=n` or `<>n`, `lo..hi`, `lo..`, `..hi` (ends included). `!lo..hi` inverts and keeps empty cells; `U\lo..hi` inverts and drops them. A percentage column takes a fraction, or a number ending in `%` (observed: `>0.05` and `>5%` give the same rows, `>5` none)
   - text column: a case-sensitive regular expression found anywhere in the cell (observed: `util` matches `java.util.HashMap`)
   - headless MAT keeps only the last `-filter` option; several filters are one option joined by commas (observed)
   - a bad filter is reported and changes nothing
   - totals sum the numeric columns over all rows that passed, not only the rows shown (inferred). A retained size column is not additive: objects overlap, so its total is left empty unless computed for the whole set (inferred)
   - in the package tree, a class without a package sits at the top level beside packages (observed)
5. **Next:** every group row yields its objects (P1-06).
6. **Headless:** `ParseHeapDump.sh <dump> "-command=histogram -groupBy BY_PACKAGE" '-filter=Objects=>1000' -sort_column=Objects -limit=5 -format=csv -unzip org.eclipse.mat.api:query`. `BY_SUPERCLASS`, `BY_CLASSLOADER` likewise. The options go after the dump; CSV holds no totals row and only the top level of a tree (observed).
7. **Acceptance** (observed, `generated-compressed.hprof`, columns objects / shallow):
   - `-filter=Objects=>1000 -sort_column=#0`: 8 rows in this order: `byte[]` 10325/3857160, `DumpSet$Node` 20000/480000, `DumpSet$Value` 1802/28832, `java.lang.Integer` 1306/20896, `java.lang.Object[]` 1061/140760, `java.lang.String` 8238/197712, `ConcurrentHashMap$Node` 2107/67424, `HashMap$Node` 1556/49792 (names sort ignoring case)
   - `-filter=#0=java\.util\..*`: first rows `ConcurrentHashMap$Node[]` 37/91792, `ConcurrentHashMap$Node` 2107/67424
   - by package, sorted by objects: `DumpSet$Node` 20000, `java` 19967/764392, `byte[]` 10325, `DumpSet$Value` 1802, `jdk` 933/30072
   - by superclass: one top group `java.lang.Object` 54059/5653648. By class loader: bootstrap 32047/5134968, app loader 22011/518664, `DumpSet$OwnLoader` 1/16
8. **Better than MAT:** filters and totals are in JSON and MCP too, totals say how many rows they cover, and grouped trees can be exported whole.
