import com.sun.management.HotSpotDiagnosticMXBean;
import java.lang.management.ManagementFactory;
import java.util.ArrayList;
import java.util.List;

/**
 * Dumps one JVM twice, with different objects alive each time. The second dump
 * appended to the first is a file of two heaps.
 * Usage: java TwoHeaps FIRST.hprof SECOND.hprof
 */
public final class TwoHeaps {
    static final class Early { byte[] data = new byte[4000]; }
    static final class Late { int[] data = new int[3000]; String name; }
    static List<Object> held = new ArrayList<>();

    public static void main(String[] args) throws Exception {
        var bean = ManagementFactory.getPlatformMXBean(HotSpotDiagnosticMXBean.class);
        for (int i = 0; i < 300; i++) held.add(new Early());
        bean.dumpHeap(args[0], true);
        held.subList(0, 200).clear();
        for (int i = 0; i < 700; i++) {
            var late = new Late();
            late.name = "late-" + i;
            held.add(late);
        }
        bean.dumpHeap(args[1], true);
    }
}
