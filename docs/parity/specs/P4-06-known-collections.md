# P4-06 known collections (table used by P4-07 to P4-14)

Labels as in P3-01. Source: `internal/collectionextract/KnownCollectionInfo` and its extractors
(derived). Facts about JDK class layouts only; write our own table. Proof of this row is through
the queries that use it (P4-07, P4-08, P4-11, P4-12).

**Match:** an object array is a collection by itself. Otherwise the first row below whose class the
object's class is or extends, so put subclasses first. HotSpot/OpenJDK layouts only (IBM and MAT's own
classes are left out, QB5). Choose layouts by which fields exist, not by JDK version.

**Readings.** size: as named. capacity: length of the backing array. used: non-null slots.
fill = size / capacity, 1.0 when both are 0. "-" means it has no such reading.

**Observed in MAT's answers** (the reference dumps of Java 5 and 6 show them):
- A slot that names an object the dump does not hold is used, unless no slot of the array
  names one it holds: then used = 0, and the size of an `Arrays$ArrayList` is 0 too.
- A null backing array: a hash map (`table`) has capacity 0; a list (`elementData`) has no
  capacity and is left out of fill ratios (an unreachable ArrayList of Java 6 and 7).
- The size of an `Arrays$ArrayList` and of an `ImmutableCollections$ListN` is its set slots, not
  the length of the array (lists.hprof).
- An `ArrayList$SubList` counts as full: fill 1.0, nothing wasted.
- The old ConcurrentHashMap has fill 1.0 whatever its segments hold (they are counted
  themselves).
- A skip list map is counted from `head.node.next`: its first node holds no entry. A null
  `head` is an empty map.
- `java.lang.ProcessEnvironment$StringEnvironment` reads through `m`, `$StringValues`
  through `c`, `$StringKeySet` and `$StringEntrySet` through `s`.
- Java 9 names its two-element sets and lists `ImmutableCollections$Set2` and `$List2`.

| Class (`java.util.` unless full) | size | backing | notes |
|---|---|---|---|
| object arrays | used | itself | not a map |
| Collections$Empty{List,Set,Map}, ImmutableCollections$Set0/List0, concurrent.SynchronousQueue | 0 | - (cap 0, no fill) | |
| ArrayList; Vector; PriorityQueue; concurrent.PriorityBlockingQueue; DelayQueue; Arrays$ArrayList | size; elementCount; size; size; q.size; used | elementData; elementData; queue; queue; q.queue; a | |
| ArrayList$SubList | size | root.elementData | |
| concurrent.ArrayBlockingQueue; ArrayDeque | count; (tail-head, + capacity if negative) | items; elements | |
| concurrent.CopyOnWriteArrayList / ArraySet | used | array / al.array | |
| ImmutableCollections$ListN; SetN | used; size | elements | SetN's table has twice the slots (MAT: fill 0.5) |
| ImmutableCollections$List1/Set1; List12/Set12 | 1; 1 or 2 (e1 is not the EMPTY marker) | - (cap 1 / 2) | e0, e1; fill = non-null fields / cap (so 1.0 for a 12 with one element) |
| Collections$SingletonList/Set; SingletonMap; CopiesList | 1; 1; n | - (cap 1, 1, n) | fill = 1 if the element is non-null, else 0; copies 1.0 |
| LinkedList; concurrent.Linked{Blocking}{Queue,Deque}, LinkedTransferQueue | size or count, else walk the chain | - | no capacity: not in fill queries |
| IdentityHashMap, ImmutableCollections$MapN | size | table (capacity = length/2; keys and values alternate) | map |
| Properties (has `map`) | map.baseCount | map.table | map |
| HashMap (and LinkedHashMap); Hashtable; WeakHashMap; ThreadLocal$ThreadLocalMap | size; count; size; size | table | map |
| concurrent.ConcurrentHashMap (has `baseCount`) | baseCount, as MAT (counter cells are not added) | table | map |
| concurrent.ConcurrentHashMap$Segment; old ConcurrentHashMap (has `segments`) | count; sum over segments | table; segments | old map: capacity = sum of segment sizes, as MAT |
| HashSet (and LinkedHashSet) | map.size | map.table | map (key = element) |
| jar.Attributes; sun.awt.WeakIdentityHashMap | map.size | map.table | map |
| TreeMap; TreeSet | size; m.size | - (tree) | map; no fill, collision 0 |
| concurrent.ConcurrentSkipListMap | walk from head.node | - | map; value field `val` or `value` |
| EnumMap | size | vals (keys in keyUniverse) | map, collision 0 |
| RegularEnumSet | bits set in `elements` | Universe | map, collision 0 |

**Views** read through to one field and take all readings from it: KeySet, Values and EntrySet of
HashMap, LinkedHashMap, Hashtable (ValueCollection), WeakHashMap, IdentityHashMap, EnumMap
(`this$0`), TreeMap (`m` for KeySet, else `this$0`), ConcurrentHashMap views (`map`),
ConcurrentSkipListMap views and Set (`m`); Collections$Unmodifiable/Synchronized/Checked*
(`c`, or `m` for maps; CheckedMap$CheckedEntrySet `s`); SetFromMap (`m`); Properties$EntrySet
(`entrySet`); javax.script.SimpleBindings (`map`); management.openmbean.TabularDataSupport
(`dataMap`); java.awt.RenderingHints (`hintmap`); BeanContextSupport (`children`);
ParallelListResourceBundle (`lookup`). AbstractList/Set/Map/Collection otherwise: known to be a
collection but nothing can be read (skipped).

**Map entries:** table slots in order, each chain by the first `next` field (a
ConcurrentHashMap TreeBin by `first`); WeakHashMap keys are `referent`, ThreadLocalMap too; value
field `value` (`val` in ConcurrentHashMap). Trees: in key order.
**Unreadable** (backing field holds something else): skip that object and count it in a note; never guess.
