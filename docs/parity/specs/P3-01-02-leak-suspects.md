# P3-01 leak suspects report, P3-02 find leaks

Labels: **derived** = read in MAT source, **observed** = MAT 1.17 run headless, **inferred**.
Sources: `inspections/FindLeaksQuery`, `inspections/LeakHunterQuery`; help page "findingmemoryleak".

1. **Question:** what holds most of the heap, where does it pile up, and why is it alive?
2. **Input:** the whole heap.
3. **Arguments** (derived): suspect threshold % (report `leakhunter`: 10; table `find_leaks`: 20);
   max paths 10000; skip pattern `java\..*|javax\..*|com\.sun\..*|sun\..*|jdk\..*`; top consumers 3;
   excluded edges `java.lang.ref.Reference:referent`, `java.lang.ref.Finalizer:unfinalized`,
   `java.lang.Runtime:<unfinalized>` (roots of that type).
4. **Table (P3-02), one row per suspect**, biggest first: suspect | objects | suspect retained |
   % of heap | accumulation point | its retained | %. Total row. "%" is of used heap, whole percent.
5. **Rules** (derived):
   - T = percent × used heap / 100 (integer). *Single* suspects: top-level dominators with retained > T.
   - *Group* suspects: the other top-level dominators grouped by class (class objects count as
     `java.lang.Class`); a group's retained is the sum over its members; suspects are groups > T.
   - Single accumulation point: from the suspect, step to its largest dominator-tree child while
     child/parent ≥ 0.7; stop at the first object whose largest child is below that. A leaf is its
     own point. More than 1000 steps: none.
   - Group accumulation point: shortest paths from GC roots to the members, excluded edges not
     followed (if no path at all, follow all edges). Merge the paths into a tree from the roots. A
     node's size is the sum of the retained sizes of the members reached through it. Start at the
     root node with most members. While its member count > int(0.8 × members): if it has no
     children, it is the point; if the child with most members has size/parent size < 0.7, the
     parent is the point; else go to that child. If the count test fails first: no point.
   - MAT samples members at random above max paths. We use all of them.
   - No suspects: say so plainly.
   **Report (P3-01), per suspect** (derived, sections observed):
   - Description: kind (thread / class loader / class / instance; group: count and class), loader,
     retained and %, then the 3 classes with most shallow bytes in the suspects' minimum retained
     set (everything they dominate, themselves included), with instance counts.
   - Single instance whose class matches the skip pattern and is not a thread: name the first
     referrer (breadth first over inbound edges) that is a thread or whose class does not match.
     If it is a thread, describe that thread too. Thread = has a thread-object GC root.
   - Group: list members with retained ≥ 1 % of heap.
   - Accumulation point: what it is and its retained size. Keywords: the class and loader names
     named above.
   - Detail: shortest paths from roots to the accumulation point; dominator path root → point with
     its first 20 children; those children by class, top 20 by minimum retained size; all objects
     it retains by class. A group also gets the reference pattern (merged paths by class).
   - Thread suspects: thread properties and stack with locals (uses the thread data of phase 4;
     until then "not available").
   - Hint: when 2 or more accumulation points are reached from one common GC root, name the
     suspect numbers that share it.
6. **Next actions:** on suspect or point: list objects, dominator tree, paths to GC roots, inspect.
7. **Headless:** `ParseHeapDump.sh dump -command=leakhunter -format=txt -unzip
   org.eclipse.mat.api:query` (folder `*_Query/pages/*.txt`, several pages; `diff.py`'s `mat_page`
   takes one only). Same with `-command=find_leaks`.
8. **Acceptance** (observed):

   | dump | query | suspects (retained) → accumulation point (retained) |
   |---|---|---|
   | generated-compressed | find_leaks | class DumpSet 3,673,656 (65 %) → Object[244] 3,672,176 |
   | generated-compressed | leakhunter | the same, and AppClassLoader 851,272 (15.06 %) with a thread hint |
   | sun_jdk6_18_x64 | find_leaks | 1,137 java.lang.Class 474,088 (40 %) → not found |
   | sun_jdk6_18_x64 | leakhunter | 4 suspects: Class 319,784; TimeZoneNames 157,624; ObjectStreamClass$Caches 154,304; 12 Thread 128,496 |
   | Leaky (`scripts/parity/Leaky.java`, JDK 21, `-XX:+UseSerialGC`) | find_leaks | class Leaky 5,124,256 (83 %) → itself |

   Note the jdk6 report's Class suspect (319,784 at 10 %) differs from the table's (474,088 at 20 %):
   at 10 % the two other big class objects are single suspects and leave the group.
9. **Better than MAT:** JSON and MCP output; deterministic (no sampling); severity is the retained
   share, not a guess; a suspect's chain of nested objects is one suspect, never one per link.
10. **Today:** `leaks` / `detect_leaks` use our own heuristic (see the P3-01 row notes); the rules
    above replace it. Keep the command and tool names.
