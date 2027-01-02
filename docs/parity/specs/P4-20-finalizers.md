# P4-20 finalizer overview

Labels as in P3-01. Source: `inspections/finalizer/*` (derived); help
tasks/analyzingfinalizer.

1. **Question:** is finalization stuck or falling behind?
2. **Input:** the whole heap. 3. **Arguments:** none (MAT's hidden `finalizer_queue` has
   `-mode LIST|HISTOGRAM|BOTH`).
4. **Output:** four parts: **in processing** (object list), **ready for finalizer** (object
   list, and a class histogram with retained size, sorted by it), **finalizer threads** (the
   rows of `thread_overview`, P4-01), **thread locals** (object list).
5. **Rules:** finalizer threads: all instances of `java.lang.ref.Finalizer$FinalizerThread`,
   plus Threads named "Secondary finalizer"; without that class, Threads named "Finalizer
   thread" (IBM). In processing: for each such thread take the objects its frames hold; if
   any is a `java.lang.ref.Finalizer`, the referents of those; else all of them but the
   thread itself and objects of exactly `java.lang.ref.ReferenceQueue` or its `$Lock` (so
   subclasses of these do appear, observed). Ready: follow static `Finalizer.queue` →
   `head` → `next` until null or itself, taking referents, each once; add GC roots of type
   finalizable. Stop on a cycle. Thread locals: the object in each thread's `threadLocals`
   field. No `Finalizer` class or no thread: that part says "not available".
6. **Next actions:** as for any object, class or thread row.
7. **Headless:** `-command="finalizer_overview"` (pages in that order).
8. **Acceptance** (observed): generated-compressed: in processing 3
   (`NativeReferenceQueue` 0xf0806ff8, `NativeReferenceQueue$Lock` 0xf0806fe8,
   `System$2` 0xf0807020); thread `FinalizerThread` 0xf0806f70, 112 / 208; no locals,
   queue empty. sun_jdk6_18_x64: thread 0xa410438, 168 / 280, the rest empty. jdk11:
   in processing 1 (`System$2` 0xe0c2b138). Every dump here has an empty queue: BUILD
   needs a new dump (a Java program whose `finalize` sleeps, with many dead objects).
9. **Better:** one screen result; an empty part is said to be empty.
