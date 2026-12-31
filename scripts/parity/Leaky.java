import com.sun.management.HotSpotDiagnosticMXBean;
import java.lang.management.ManagementFactory;
import java.util.*;

public final class Leaky {
    static final class Key { final int id; Key(int id) { this.id = id; } }
    static final class Value { final Key key; final byte[] data = new byte[2000]; Value(Key k) { key = k; } }
    static final class Session { final byte[] data = new byte[5000]; }
    static final class Cache { final List<byte[]> items = new ArrayList<>(); }

    static final Map<Key, Value> weak = new WeakHashMap<>();
    static final List<Key> strongKeys = new ArrayList<>();
    static final Cache cache = new Cache();
    static final List<Session> byId = new ArrayList<>();
    static final List<Session> byTime = new ArrayList<>();

    public static void main(String[] args) throws Exception {
        for (int i = 0; i < 20; i++) { Key k = new Key(i); weak.put(k, new Value(k)); }
        for (int i = 0; i < 3000; i++) cache.items.add(new byte[1000]);
        for (int i = 0; i < 400; i++) { Session s = new Session(); byId.add(s); byTime.add(s); }
        ManagementFactory.getPlatformMXBean(HotSpotDiagnosticMXBean.class).dumpHeap(args[0], true);
    }
}
