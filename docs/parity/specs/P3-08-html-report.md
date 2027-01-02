# P3-08 shareable HTML report

Labels as in P3-01. Source (derived): `org.eclipse.mat.api/META-INF/reports/{suspects,overview,
top_components}.xml`.

1. **Question:** how do I send what I found to someone without the dump or the tool?
2. **Input:** whole heap. 3. **Arguments:** which report (`suspects`, `overview`,
   `top_components`); output file.
4. **Output:** one self-contained HTML file (no network requests, no separate images): contents
   list, collapsible sections, tables; all dump strings escaped.
5. **Contents:** `suspects` = overview, then P3-01. `overview` = heap summary (size, objects,
   classes, loaders, GC roots), system properties (P3-10), threads (phase 4), top consumers
   (P3-04), class histogram. `top_components` = P3-06 with t = 1. A section whose query does not
   exist yet, or fails, says "not available" with the reason. Long tables say how many rows are cut.
6. **Next actions:** none (static). 
7. **Headless in MAT:** `ParseHeapDump.sh dump org.eclipse.mat.api:suspects` (also `:overview`,
   `:top_components`): a zip of HTML pages.
8. **Acceptance:** numbers in the file equal those of the queries it holds (which diff.py proves);
   the file opens with no external references; a name containing `<script>` is shown as text.
9. **Better:** one file, not a zip; the same data available as JSON.
