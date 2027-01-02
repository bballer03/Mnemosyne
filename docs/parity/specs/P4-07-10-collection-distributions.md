# P4-07 to P4-10 collection and array distributions

Labels as in P3-01. Source: `inspections/collections/{CollectionsBySize,CollectionFillRatio,
ArrayFillRatio,ArraysBySize}Query`, `AbstractFillRatioQuery`, `query/quantize/Quantize` (derived).
Table of collections: P4-06.

1. **Question:** how are collections and arrays sized, and how much is empty space?
2. **Input:** objects (MAT requires them; ours defaults to the whole heap). Others are ignored.
3. **Arguments:** fill ratios: `segments` 5. Custom class: `collection` with `size_attribute` and
   (fill ratio) `array_attribute`; both or none.
4. **Output:** one row per group plus a totals row. Shallow Heap is the objects themselves, not
   their backing arrays. Retained Heap is the set's approximate retained size (`>=`), as in the
   histogram.
   - `collections_grouped_by_size`: Length, # Objects, Shallow, Retained. Largest Shallow first.
   - `arrays_grouped_by_size`: Length, Single Instance Size, # Objects, Shallow, Retained; a group
     is (length, size); all arrays, primitive ones too. Largest Shallow first.
   - `collection_fill_ratio`, `array_fill_ratio`: Fill Ratio (`<= 0.20`), # Objects, Shallow,
     Wasted Heap, Retained. Ascending; empty ranges left out.
5. **Rules:**
   - size queries take everything with a size (arrays count non-null elements for collections).
     Fill queries take only what has a capacity (no LinkedList, TreeMap).
   - Both fill queries take any collection or object array: given the same set they differ only
     in the range bounds.
   - Ranges: x <= 0 is the row `<= 0.00`; else the row bound is the smallest U - i*step >= x, in
     floating point, with step = 1/segments and U = 5 for `collection_fill_ratio` and 1 for
     `array_fill_ratio`. Compute the same way: rounding moves objects between rows (observed).
     Above U, MAT's bound is the largest double; ours is the row `> 5.00`.
   - A custom class leaves out of fill ratios the objects whose array field is null.
   - Wasted per object = truncate(capacity x slot x (1 - fill)); slot is the reference size (4
     with compressed oops). No capacity reading: 0.
6. **Next actions:** a row is its set of objects.
7. **Headless:** `-command="collection_fill_ratio java.util.ArrayList"`; `.*` is the whole heap;
   `java.lang.Object\[\]` object arrays; `-segments 10 .*`.
8. **Acceptance** (observed, generated-compressed):
   - collection_fill_ratio ArrayList: `0.00` 2/48/16, `0.20` 4/96/488, `0.80` 1/24/16,
     `1.00` 7/168/1,166; total 14 / 336 / 1,686 (objects/shallow/wasted).
   - array_fill_ratio Object[]: 66, 24, 36, 199, 36, 700 objects; total 1,061 / 140,760 / 27,655.
   - collection_fill_ratio `.*`: total 2,785 / 327,536 / 287,437; by row 147, 727, 159, 389, 61,
     1,302 (array_fill_ratio: ..., 391, 61, 1,300).
   - collections_grouped_by_size HashMap: 24 rows, 278 / 13,344; first `1`: 141 / 6,768 / >= 22,792.
     `.*`: 96 rows, 2,789 / 327,624.
   - arrays_grouped_by_size `int\[\]`: 34 rows, 625 / 353,920; first 500 / 2,016 / 100 / 201,600.
     `.*`: 278 rows, 12,767 / 4,631,832.
   - sun_jdk6_18_x64 `.*`: sizes 42 rows, 3,686 / 255,040; fill 3,634 / 252,616 / 165,965.
9. **Better:** whole heap without an argument; skipped objects are counted; JSON.
