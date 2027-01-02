# P4-19 reference statistics

Labels as in P3-01. Source: `inspections/{Reference,Soft..,Weak..,Phantom..,FinalizerReference..}`
`*Query`, parser `SnapshotImpl.getRetainedSet` (derived); help reference/inspections/reference_stats.

1. **Question:** what do the soft (weak, phantom, finalizer) references keep alive?
2. **Input:** `references_statistics`: objects. The other four: none; they take the
   instances of `java.lang.ref.SoftReference` (`WeakReference`, `PhantomReference`) **and of
   subclasses**, and of `java.lang.ref.Finalizer`.
3. **Arguments:** `references_statistics`: `referent_attribute` "referent".
4. **Output:** three class histograms (Objects, Shallow Heap): (a) the referents, each
   once; (b) what is retained only through the referent fields; (c) referents that the
   references themselves retain by some other path (a leak: never cleared).
5. **Rules:** (b) = the objects not reached from the GC roots when the referent field of the
   given references is not followed. A target that the same reference also holds in
   another field is still followed. (c) = referents inside (retained set of the references,
   as usual) minus (b). A null referent counts nothing; a referent not in the dump is a
   warning with a count. No field of that name on a `java.lang.ref.*Reference` or
   `Finalizer` (some agent dumps): take the outgoing object that is not its class, a
   Reference or a ReferenceQueue. A heap without the class gives three empty
   histograms (observed on shared-chars.hprof). The plain
   `references_statistics java.lang.ref.WeakReference` takes that class only (observed:
   2 referents, against 112 with subclasses).
6. **Next actions:** a class row is its set of objects.
7. **Headless:** `-command="soft_references_statistics"` (and the others). The report
   has three pages, one per histogram.
8. **Acceptance** (observed; objects/shallow for a, b, c):
   generated-compressed soft 35/121,664, 97/123,248, 0; weak 112/4,312, 2/80, 0; phantom
   1/16, 0, 0; finalizer 0, 0, 0. sun_jdk6_18_x64 soft 97/12,656, 4,815/290,200, 0; weak
   247/10,936, 0, 0; finalizer 20/2,168, 0, 0. No reference dump here has a row in (c):
   BUILD adds one to a fixture (a reference whose other field holds its referent).
9. **Better:** one result with three named parts; `reference_leak` (P3-07) explains (c).
