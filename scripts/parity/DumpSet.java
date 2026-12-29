import com.sun.management.HotSpotDiagnosticMXBean;
import java.io.InputStream;
import java.lang.management.ManagementFactory;
import java.lang.ref.PhantomReference;
import java.lang.ref.ReferenceQueue;
import java.lang.ref.SoftReference;
import java.lang.ref.WeakReference;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedList;
import java.util.List;
import java.util.Map;
import java.util.WeakHashMap;
import java.util.HashSet;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CountDownLatch;

/**
 * Builds a small heap with the shapes the parity harness must get right, then
 * dumps it. Usage: java DumpSet OUT.hprof live|all
 */
public final class DumpSet {
    /** Inheritance: mixed field sizes at every level, and a shadowed name. */
    static class Base {
        long baseLong = 1;
        Object baseRef = new byte[1000];
        byte baseByte = 2;
        String name = "base";
    }

    static class Middle extends Base {
        short middleShort = 3;
        Object middleRef = new int[500];
    }

    static final class Leaf extends Middle {
        boolean flag = true;
        String name = "leaf";
        Object leafRef = new char[250];
        double value = 4;
        char letter = 'x';
    }

    /** No fields of its own: only inherited ones. */
    static final class Empty extends Base {
    }

    static final class Node {
        Node next;
        final int id;

        Node(Node next, int id) {
            this.next = next;
            this.id = id;
        }
    }

    /** Named like a String's array, but not text. */
    static final class ByteValue {
        final byte[] value = {0, 0};
    }

    static final class CharValue {
        final char[] value = "not text".toCharArray();
    }

    /** What is shown as text besides a String, and what only looks like it. */
    static final class Texts {
        final Object byteValue = new ByteValue();
        final Object charValue = new CharValue();
        // Room to spare, so the array is longer than the text.
        final StringBuilder builder = new StringBuilder(64).append("built \u00e9\n\u6f22");
        final StringBuffer buffer = new StringBuffer("buffered");
        final StringBuilder unused = new StringBuilder();
        final char[] chars = "characters \u6f22".toCharArray();
        final char[] longChars = "0123456789".repeat(200).toCharArray();
        final char[] zeros = new char[8];
    }

    static final class Value {
        final byte[] bytes = new byte[64];
    }

    static class StaticParent {
        static final List<Value> INHERITED = values(200);
    }

    static final class StaticHolder extends StaticParent {
        static Node list;
        static final ArrayList<Value> ARRAY_LIST = values(1000);
        static final Map<Integer, Value> HASH_MAP = new HashMap<>();
        static final LinkedList<Value> LINKED = new LinkedList<>(values(100));
        static final Object SHARED = new long[4096];
        static final Object[] SHARERS = {new Sharer(), new Sharer()};
        /** Mostly empty collections, and ones never used. */
        static final Object[] SPARSE = {
            fill(new HashMap<>(2048), 10), sparseList(100, 5), sparseSet(512, 3),
            new HashMap<>(), new ArrayList<>(), contended(),
        };
    }

    static Map<Integer, Integer> fill(Map<Integer, Integer> map, int entries) {
        for (int i = 0; i < entries; i++) {
            map.put(i, i);
        }
        return map;
    }

    static List<Integer> sparseList(int capacity, int size) {
        List<Integer> list = new ArrayList<>(capacity);
        for (int i = 0; i < size; i++) {
            list.add(i);
        }
        return list;
    }

    static Set<Integer> sparseSet(int capacity, int size) {
        Set<Integer> set = new HashSet<>(capacity);
        set.addAll(sparseList(size, size));
        return set;
    }

    /** Written by many threads at once, so part of its size is in counterCells. */
    static Map<Integer, Integer> contended() {
        Map<Integer, Integer> map = new ConcurrentHashMap<>(10000);
        Thread[] threads = new Thread[8];
        for (int t = 0; t < threads.length; t++) {
            int base = t * 100;
            threads[t] = new Thread(() -> {
                for (int i = 0; i < 100_000; i++) {
                    map.put(-1 - base - i % 100, i);
                    map.remove(-1 - base - i % 100);
                }
                for (int i = 0; i < 100; i++) {
                    map.put(base + i, i);
                }
            });
            threads[t].start();
        }
        try {
            for (Thread thread : threads) {
                thread.join();
            }
        } catch (InterruptedException e) {
            throw new IllegalStateException(e);
        }
        return map;
    }

    /** Two owners of one object: neither retains it. */
    static final class Sharer {
        final Object shared = StaticHolder.SHARED;
    }

    /** Loaded a second time by another class loader. */
    public static final class Plugin {
        static final byte[] CACHE = new byte[20_000];
    }

    static final class OwnLoader extends ClassLoader {
        Class<?> define() throws Exception {
            String name = Plugin.class.getName();
            try (InputStream in = DumpSet.class.getResourceAsStream("DumpSet$Plugin.class")) {
                byte[] code = in.readAllBytes();
                return defineClass(name, code, 0, code.length);
            }
        }
    }

    /** Everything that is only reachable through this class's statics. */
    static final List<Object> ROOTS = new ArrayList<>();

    private static ArrayList<Value> values(int count) {
        ArrayList<Value> list = new ArrayList<>();
        for (int i = 0; i < count; i++) {
            list.add(new Value());
        }
        return list;
    }

    private static void shapes() throws Exception {
        for (int i = 0; i < 100; i++) {
            ROOTS.add(new Leaf());
            ROOTS.add(new Empty());
        }
        for (int i = 0; i < 20_000; i++) {
            StaticHolder.list = new Node(StaticHolder.list, i);
        }
        for (int i = 0; i < 500; i++) {
            StaticHolder.HASH_MAP.put(i, new Value());
        }

        ROOTS.add(new Texts());
        ROOTS.add(new boolean[101]);
        ROOTS.add(new byte[102]);
        ROOTS.add(new char[103]);
        ROOTS.add(new short[104]);
        ROOTS.add(new int[105]);
        ROOTS.add(new long[106]);
        ROOTS.add(new float[107]);
        ROOTS.add(new double[108]);
        ROOTS.add(new Object[0]);
        ROOTS.add(new int[10][20]);
        ROOTS.add(new String[][] {{"a", "b"}, {null}});
        ROOTS.add("latin-1 text ".repeat(100));
        ROOTS.add("\u03bb utf-16 text ".repeat(100));
        // Both byte orders differ, a surrogate pair, a line break, no characters.
        ROOTS.add(new String("box-0 \u00e9\u6f22 \ud83d\ude00"));
        ROOTS.add(new String("caf\u00e9\nsecond line"));
        ROOTS.add(new String(""));
        ROOTS.add(new String(new char[0]));
        // Arrays over 1 MiB in both encodings.
        ROOTS.add("long latin ".repeat(150_000));
        ROOTS.add("\u6f22 wide ".repeat(100_000));

        ReferenceQueue<Object> queue = new ReferenceQueue<>();
        Value strong = new Value();
        ROOTS.add(strong);
        ROOTS.add(new WeakReference<>(strong));
        ROOTS.add(new WeakReference<>(new Value()));
        ROOTS.add(new SoftReference<>(new int[30_000]));
        ROOTS.add(new PhantomReference<>(new Value(), queue));
        ROOTS.add(queue);
        WeakHashMap<Object, Value> weakMap = new WeakHashMap<>();
        weakMap.put(strong, new Value());
        ROOTS.add(weakMap);

        Class<?> other = new OwnLoader().define();
        var constructor = other.getDeclaredConstructor();
        constructor.setAccessible(true);
        ROOTS.add(constructor.newInstance());
        ROOTS.add(new Plugin());
        // A loader that nothing keeps: its Plugin is no second copy.
        new OwnLoader().define();

        Runnable lambda = () -> strong.bytes.clone();
        ROOTS.add(lambda);
    }

    /** A thread parked with objects that only its stack holds. */
    private static void worker(CountDownLatch ready) {
        byte[] onStack = new byte[50_000];
        Object lock = new Object();
        synchronized (lock) {
            ready.countDown();
            try {
                Thread.sleep(600_000);
            } catch (InterruptedException e) {
                System.out.println(onStack.length);
            }
        }
    }

    public static void main(String[] args) throws Exception {
        shapes();
        CountDownLatch ready = new CountDownLatch(1);
        Thread thread = new Thread(() -> worker(ready), "parity-worker");
        thread.setDaemon(true);
        thread.start();
        ready.await();
        // Garbage, kept in dumps made with "all".
        values(300);
        ManagementFactory.getPlatformMXBean(HotSpotDiagnosticMXBean.class)
                .dumpHeap(args[0], args[1].equals("live"));
    }
}
