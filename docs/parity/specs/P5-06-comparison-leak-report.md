# P5-06 leak report between two snapshots

Labels as in P3-01. Source: `LeakHunterQuery2.java`, `FindLeaksQuery2.java` (derived).
Builds on P3-01 (leak suspects) and P5-05.

1. **Question:** what kept growing since the earlier dump?
2. **Input:** the open dump and a baseline. 3. **Arguments:** `-baseline PATH`;
   `-threshold_percent 2` (of the **baseline's** used heap); `-max_paths 10000`; `-excludes`
   (weak referent, `Finalizer.unfinalized`, unfinalized roots); `-mask` as P5-05 (all three);
   `-x HashMap$Node:key Hashtable$Entry:key WeakHashMap$Entry:referent
   ConcurrentHashMap$Node:key`.
4. **Output:** the suspects table `suspect | objects | retained delta | % | accumulation
   point | its delta | %`, then the leak report of P3-01 for those suspects, then the
   compared dominator tree (closed).
5. **Rules:** compare the two dominator trees (ungrouped) as P5-05 with ratio mode and
   `-prefix`, sorted by retained delta. A top-level object with delta over the threshold is a
   suspect. The others are added up per class; a class with delta over it is a group suspect.
   Accumulation point: from the suspect go to the child with the largest delta while it is at
   least 0.7 of its parent's delta; the last such object (at most 1000 steps). Percent is of
   the sum of deltas (91% = 5,124,256 of the total; inferred, take from MAT when building).
   Group suspects share paths as in P3-01, with at most `max_paths` objects chosen at random.
6. **Next:** as P3-01.
7. **Headless:** `-command="leakhunter2 -baseline OTHER.hprof"`, or `find_leaks2` (the
   table alone; both observed to work).
8. **Acceptance** (observed; leaky.hprof, baseline generated-compressed.hprof): one suspect,
   `class Leaky @ 0xf566d3e0`, 1 object, delta 5,124,256 (91%), accumulation point itself.
9. **Better:** no random sample where all objects can be walked in time.
