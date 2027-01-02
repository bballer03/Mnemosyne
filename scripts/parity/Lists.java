import com.sun.management.HotSpotDiagnosticMXBean;
import java.lang.management.ManagementFactory;
import java.util.*;
import java.util.concurrent.*;

/**
 * One or two of each kind of list, queue and set, with its elements not in the
 * order of the backing array where the class allows that.
 *
 * Usage: java -cp DIR Lists OUT.hprof
 */
public class Lists {
    static final List<Object> KEPT = new ArrayList<>();

    enum Color { RED, GREEN, BLUE }

    static <C extends Collection<String>> C fill(C into, String... values) {
        Collections.addAll(into, values);
        KEPT.add(into);
        return into;
    }

    public static void main(String[] args) throws Exception {
        String a = new String("a"), b = new String("b"), c = new String("c"), d = new String("d");
        fill(new ArrayList<>(), a, b, null, a);
        fill(new Vector<>(), c, b);
        fill(new Stack<>(), d, c);
        fill(new PriorityQueue<>(), d, b, c, a);
        KEPT.add(Arrays.asList(b, null, a));
        KEPT.add(fill(new ArrayList<>(), a, b, c, d).subList(1, 3));
        var wide = new ArrayList<String>(40);
        Collections.addAll(wide, a, null, b, null, c);
        KEPT.add(wide.subList(0, 4));
        KEPT.add(wide.subList(2, 2));
        KEPT.add(Arrays.asList(null, null, null, null, a));
        KEPT.add(java.util.stream.Stream.of(a, null, null).toList());
        // Both rings start near the end of their array and go on at its start.
        for (Queue<String> ring : List.<Queue<String>>of(new ArrayDeque<>(4), new ArrayBlockingQueue<>(4))) {
            fill(ring, a, b, c);
            ring.remove();
            ring.remove();
            fill(ring, d, a, b);
            KEPT.remove(KEPT.size() - 1);
        }
        fill(new LinkedList<>(), c, a, b).add(null);
        fill(new CopyOnWriteArrayList<>(), b, a);
        fill(new LinkedBlockingQueue<>(), a, b, c).remove();
        fill(new LinkedBlockingDeque<>(), c, b);
        fill(new ConcurrentLinkedQueue<>(), a, b, c).remove();
        fill(new ConcurrentLinkedDeque<>(), d, c).addFirst(a);
        fill(new LinkedTransferQueue<>(), b, d).remove();
        fill(new PriorityBlockingQueue<>(), c, a, b);
        KEPT.add(new SynchronousQueue<String>());
        KEPT.add(new DelayQueue<Delayed>());
        KEPT.add(List.of(c, a, b));
        KEPT.add(List.of(d));
        KEPT.add(Collections.singletonList(a));
        KEPT.add(Collections.nCopies(3, b));
        KEPT.add(Collections.unmodifiableList(fill(new ArrayList<>(), d, a)));
        KEPT.add(Collections.unmodifiableCollection(fill(new ArrayList<>(), b, c)));
        KEPT.add(Collections.synchronizedList(fill(new LinkedList<>(), b, c)));

        fill(new HashSet<>(), a, b, null);
        fill(new LinkedHashSet<>(), d, c, b);
        fill(new TreeSet<>(), d, a, c);
        fill(new CopyOnWriteArraySet<>(), c, a);
        fill(new ConcurrentSkipListSet<>(), d, b, a);
        Set<String> keys = ConcurrentHashMap.newKeySet();
        fill(keys, a, c);
        var map = new HashMap<String, Integer>(Map.of(a, 1, b, 2));
        KEPT.add(map.keySet());
        KEPT.add(new LinkedHashMap<>(map).keySet());
        KEPT.add(new TreeMap<>(map).keySet());
        KEPT.add(Collections.synchronizedSet(fill(new HashSet<>(), d)));
        KEPT.add(EnumSet.of(Color.RED, Color.BLUE));

        var colors = new EnumMap<Color, String>(Color.class);
        colors.put(Color.GREEN, c);
        for (Map<String, String> of : List.<Map<String, String>>of(new HashMap<>(), new LinkedHashMap<>(),
                new TreeMap<>(), new Hashtable<>(), new ConcurrentHashMap<>(), new WeakHashMap<>(),
                new IdentityHashMap<>(), new ConcurrentSkipListMap<>())) {
            of.put(b, d);
            of.put(a, c);
            KEPT.add(of);
            KEPT.add(of.entrySet());
            KEPT.add(of.values());
        }
        KEPT.add(colors);
        KEPT.add(colors.entrySet());
        KEPT.add(colors.values());
        ManagementFactory.getPlatformMXBean(HotSpotDiagnosticMXBean.class).dumpHeap(args[0], true);
    }
}
