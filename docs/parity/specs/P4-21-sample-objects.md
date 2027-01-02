# P4-21 sample objects

Labels as in P3-01. Source: `SampleObjectsQuery.java` (derived).

1. **Question:** a few objects of a big set, to look at.
2. **Input:** a set of objects (a class, pattern, address or OQL, as `list_objects` takes them).
3. **Arguments:** `-sample` FIRST, LAST, RANDOM (default), LARGEST_RETAINED, LARGEST_SHALLOW,
   SMALLEST_RETAINED, SMALLEST_SHALLOW; `-number` default 10,000, must be above 0.
4. **Output:** an object list with outgoing references (as `list_objects`).
5. **Rules:** a set no bigger than `number` comes back whole. FIRST and LAST are by object
   order (address order; inferred, as MAT's ids follow the file and HotSpot writes by address).
   Largest/smallest sort by the size; equal sizes keep object order (stable sort). RANDOM is a
   random choice without repeats.
6. **Next:** as any object row.
7. **Headless:** **none. The installed MAT build has no `sample_objects`** ("Command
   sample_objects not found", observed); it is newer than the release. See QB12.
8. **Acceptance:** from MAT's own data: a `diff.py` section takes MAT's `list_objects` of a
   class with sizes, sorts it as rule 5 says, and compares the first N addresses with ours for
   the six ordered samples. RANDOM: checked to be N distinct members of the set, the same on
   a second run.
9. **Better:** RANDOM is seeded, so a run can be repeated (MAT's differs each time).
