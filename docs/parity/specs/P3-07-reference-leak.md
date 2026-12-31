# P3-07 reference leaks

Labels as in P3-01. Source (derived): `inspections/ReferenceLeakQuery`; help "reference_leak".

1. **Question:** is a referent kept alive through its own reference object (so it is never cleared)?
2. **Input:** an object set of references. 3. **Arguments:** referent field `referent`; example
   results 5; paths tried per referent 100; max objects 0 = all (MAT samples at random; we take the
   first n in address order); common-class factor 0.8.
4. **Output:** up to 5 examples, each the paths from a root to the referent and on through the
   reference object; then the merged paths to all leaking referents (one: merged path tree; more: by
   class, with objects, referenced objects, referent shallow). None: say so, with the number checked.
5. **Rules:** for each selected reference with a non-null referent: walk shortest paths from GC
   roots to the referent, ignoring the referent field of the reference's class, at most 100 paths;
   if one goes through the reference object, that referent leaks. Then, over all leaking referents
   (with the same edges ignored), expand the class tree along the largest child while its count is
   > 0.8 × the count of its parent (at the first level, of all paths). Non-references are skipped.
6. **Next actions:** paths to roots, list objects.
7. **Headless:** `-command="reference_leak java.util.WeakHashMap$Entry" -format=txt -unzip`.
8. **Acceptance** (observed): Leaky dump, WeakHashMap$Entry: 20 leaking referents (each value holds
   its key); 5 examples; merged tree class → java.lang.Class → WeakHashMap → Entry[] → Entry (14
   objects, 20 referents) → Value (14 objects, 14) and Entry (5, 6). `java.lang.ref.WeakReference`:
   generated-compressed "no strong paths", 3 checked; sun_jdk6_18_x64, 100 checked.
9. **Better:** JSON; no random sample.
