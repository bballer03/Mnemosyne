# P3-03 big drops in the dominator tree

Labels as in P3-01. Source (derived): `inspections/BigDropsQuery`; help "findingmemoryleak", big drops.

1. **Question:** where does a large structure split into many small parts?
2. **Input:** whole heap. 3. **Arguments:** skip pattern (as P3-01, flag `skip`); threshold 1 % (fixed
   in MAT; ours may expose it).
4. **Output:** tree of drops. Columns: accumulation point | its retained | # immediate children |
   dominator | dominator's retained. Total row. A drop's children are the drops found below it.
5. **Rules:** T = 1 × used heap / 100. Walk the dominator tree from the virtual root, children
   biggest first. At node p, c = its largest child. If p − c > T (retained), p is a drop: list it,
   then walk each child with retained > T. Otherwise replace p by c and go on. A leaf with
   retained > T is listed. The root is never listed; nor is a node that replaced the root.
   *Dominator* = the node itself if its display name does not match the skip pattern, else its
   first ancestor that does not; `<ROOT>` (size = used heap) if none. The match is on the whole
   name, so "class java.…" does not match `java\..*`.
6. **Next actions:** both the point and the dominator are selectable objects.
7. **Headless:** `-command=big_drops_in_dominator_tree -format=txt`.
8. **Acceptance** (observed, point size / children / dominator size):
   generated-compressed: Object[244] 3,672,176 / 227 / class DumpSet 3,673,656; class
   DumpSet$StaticHolder 813,552 / 7 / itself; Object[2285] 107,600 / 334 / ROOT 5,653,648.
   sun_jdk6_18_x64: 9 rows, first LinkedHashMap 157,552 / 665 / ROOT 1,171,064, second class
   ObjectStreamClass$Caches 154,304 / 160 / itself. Leaky: class Leaky 5,124,256 / 405 / itself.
9. **Better:** JSON; adjustable threshold.
