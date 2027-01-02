# P3-05 component report, P3-06 top components

Labels as in P3-01. Source (derived): `inspections/component/ComponentReportQuery`,
`TopComponentsReportQuery`; help "component_report".

1. **Question:** what does this component (classes, loader, any object set) keep, and does it waste it?
2. **Input:** an object set. CLI form in MAT: a class pattern or OQL query. 3. **Arguments:**
   MAT has `aggressive` (off), which we leave out: it changed nothing on 22 dumps (observed
   2027-01-01; QB2). P3-06: threshold `t` = 1 %.
4. **Output:** sections. Overview (total size, classes, objects, loaders), top consumers of the
   retained set (P3-04 on a set), retained set by class (objects, shallow), then possible waste and
   miscellaneous sections, each a short finding plus a table.
5. **Rules:**
   - The component: what is reached from the input, and not from the roots without it, where the
     walk from the roots does not follow `referent` of weak, soft and phantom references and of
     Finalizer, nor start at finalizer roots. What the input holds weakly counts (observed).
   - A waste finding is flagged at more than 5 % of the component's size, but duplicate strings
     always (observed: 240 bytes of 160,336).
   - Duplicate strings: group by content every `char[]` (blank ones are alike) and the `byte[]` of
     `java.lang.String` only, not of builders or others (observed, component.hprof); list values
     seen ≥ 10 times (top 5; MAT samples 100 random arrays per class — we count all). Reference statistics (soft, weak): the
     referents kept, those strongly held by the component, and P3-07 (max 10 paths, factor 0.6).
     Finalizer statistics.
   - Collections (P3-500, needs P4-06 to P4-09): empty collections and zero-length arrays by size,
     constant primitive arrays, collection and array fill ratio below 20 %, map collision ratio
     above 80 %. Until then these sections say "not available".
   - P3-06: group the top-level dominators by class loader (class → its loader, loader → itself,
     instance → its class's loader); sort by retained sum (ties: name, then address); for each
     loader with sum ≥ used heap / 100 × t, run the component report on its group, titled with name
     and share.
6. **Next actions:** every table row is an object set.
7. **Headless:** `-command="component_report DumpSet.*"`, `-command=component_report_top`, with
   `-format=txt -unzip` (many pages; titles are in `toc.html`).
8. **Acceptance** (observed, generated-compressed, `DumpSet.*`): size 1.1 MB, 32 classes, 24.2k
   objects, 3 loaders; 2 top objects (DumpSet$Node 480,000; DumpSet$Plugin 20,896); retained set
   begins DumpSet$Node 20,000 / 480,000, byte[] 2,008 / 367,664, int[] 100 / 201,600; top classes
   Node 480,000, Leaf 100 / 361,600, Value 1,802 / 172,992; duplicate char[] 98 copies, 50,472
   bytes. component_report_top: generated-compressed starts with AppClassLoader (80 %);
   sun_jdk6_18_x64 with the system loader (99 %).
9. **Better:** JSON; deterministic duplicate counts; any selection in any view can be the input.
10. **Where MAT's numbers are off** (observed, checked exactly by `scripts/parity/components.py`): the
   retained heap of references by class is a lower bound shown without `>=` (we give the whole);
   in some dumps the biggest classes count each class object of the bootstrap loader twice, more
   than the retained set has.
