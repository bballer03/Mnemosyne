# P4-05 duplicate classes

Labels as in P3-01. Source: `inspections/DuplicatedClassesQuery` (derived); help "duplicate_classes".

1. **Question:** which class names were loaded more than once, and by which loaders?
2. **Input:** the whole heap. 3. **Arguments:** none.
4. **Output:** tree. Columns Class Name, Count, Defined Classes, No. of Instances. A first-level row
   is a class name with 2 or more classes: only Count (totals row), largest first. One child per
   class: the loader (own name `@ address`, else `class @ address`; boot is `<system class loader>`)
   with its number of defined classes and the sum of their objects; no Count. A child also shows the
   class's GC root types after the name.
5. **Rules:** classes are grouped by exact name (arrays too). No duplicates: no rows.
6. **Next actions:** name row: its classes as a set. Child: the loader as an object.
7. **Headless:** `-command=duplicate_classes`, `-format=txt -unzip`. Prints first group expanded.
8. **Acceptance** (observed): generated-compressed, one row `DumpSet$Plugin`, Count 2; children
   `jdk.internal.loader.ClassLoaders$AppClassLoader @ 0xffeed160` 18 / 22,011 and
   `DumpSet$OwnLoader @ 0xf0baa0d0` 1 / 1. component and sun_jdk6_18_x64: no rows.
9. **Better:** JSON; the loader's class and instance counts equal P4-04's.
