# P3-04 top consumers

Labels as in P3-01. Source (derived): `inspections/TopConsumers2Query` (`top_consumers_html`),
`TopConsumersQuery` (same numbers as text); help "top_consumers".

1. **Question:** which objects, classes, loaders and packages keep the most memory?
2. **Input:** whole heap, or an object set (P3-05 uses this). 3. **Argument:** threshold `t` = 1 %.
4. **Output,** four parts, each biggest first by retained:
   - objects: name | shallow | retained;
   - classes, and class loaders: label | objects | shallow | retained | retained %;
   - package tree: package | retained | % | # top dominators, root `<all>`, split at `.`.
5. **Rules:** the base is the set's *top dominators* (whole heap: the children of the virtual root,
   total = used heap; a set: the dominators of its members not dominated by another member, total =
   sum of their retained). T = t × total / 100, whole bytes; a row is listed only if retained > T, in the package
   tree if retained ≥ T (observed: `HashSet`, 200 of 20,040, sun_jdk6_31_hprofagent).
   Classes and loaders group the top dominators by class and by the class's loader and add up their
   retained. A class object counts under `java.lang.Class` in the class part, and in the package
   tree under its own name (observed: `DumpSet`), an instance under its class's name. An empty part
   says nothing is bigger than t %. An empty set is a message, not an error.
6. **Next actions:** list objects, dominator tree (by class or loader), paths to roots.
7. **Headless:** `-command=top_consumers_html -format=txt` (7 pages).
8. **Acceptance** (observed, generated-compressed): 3 objects (class DumpSet 3,673,656,
   AppClassLoader 851,272, Object[2285] 107,600); 5 classes, first java.lang.Class 825 objects
   3,825,808 (67.67 %); 2 loaders (app 4,545,400, system 1,100,336); `<all>` 5,653,648 with 9,515
   top dominators. sun_jdk6_18_x64: 18 objects, first TimeZoneNames 157,624; first class
   java.lang.Class 1,137 objects 474,088 (40.48 %); `<all>` 1,171,064 / 2,463.
9. **Better:** JSON; packages and loaders are drill-down rows, not pie charts only.
