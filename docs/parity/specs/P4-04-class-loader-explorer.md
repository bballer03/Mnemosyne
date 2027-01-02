# P4-04 class loader explorer

Labels as in P3-01. Source: `inspections/ClassLoaderExplorerQuery` (derived); help
"analyzingclassloader".

1. **Question:** which class loaders exist, what did each define, and how are they related?
2. **Input:** the whole heap, or a set of objects: a loader stands for itself, a class for its
   loader, another object for its class's loader.
3. **Arguments:** `-tree` (off): nest loaders under their parents.
4. **Output:** tree. Columns Class Name, Defined Classes, No. of Instances; largest Defined
   Classes first; totals on the first level. A loader row is `class @ address` (or its own name
   if it has one); the boot loader is `<system class loader>`. Under a loader: first its parent
   loader marked "parent" (without `-tree`; it expands the same way), or with `-tree` its child
   loaders; then its defined classes (name, objects), most objects first, then by name.
5. **Rules:** loaders are all instances of `java.lang.ClassLoader` and subclasses, their
   `parent` chain, and every loader some class names. Defined Classes counts classes, No. of
   Instances sums their objects. A parent link comes from field `parent`. Without `-tree`
   every loader is on the first level; with `-tree` only those without a listed parent. With an
   object set the first level is only the loaders of the set.
6. **Next actions:** loader: as an object. Row's defined classes as a set. Class: its
   instances.
7. **Headless:** `-command=ClassLoaderExplorerQuery` or `"ClassLoaderExplorerQuery -tree"`
   (the class name is the command), `-format=txt -unzip`. Only first-level rows are printed;
   compare children with the class histogram grouped by loader and the parent fields.
8. **Acceptance** (observed), generated-compressed, 5 rows, totals 863 / 54,059: boot 844 /
   32,047; AppClassLoader @ 0xffeed160 18 / 22,011; `DumpSet$OwnLoader` 1 / 1; Platform and
   BootClassLoader 0 / 0. With `-tree`: 3 rows, 844 / 32,047.
9. **Better:** JSON; no confusion with the leak heuristics of today's `analyze_classloaders`
   (phase 0 gate 2): this query reports counts only, and retained size only if it is the
   retained size of the set of the loader's objects.
