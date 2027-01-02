import com.sun.management.HotSpotDiagnosticMXBean;
import java.lang.management.ManagementFactory;
import java.util.concurrent.CountDownLatch;

/**
 * A finalizer queue that is not empty: the first `finalize` sets a thread local
 * and never returns, so that the other dead objects wait.
 *
 * Usage: java -cp DIR Finalizers OUT.hprof
 */
@SuppressWarnings({"deprecation", "removal"})
public class Finalizers {
    static final CountDownLatch STUCK = new CountDownLatch(1);
    static final ThreadLocal<int[]> LOCAL = new ThreadLocal<>();
    static final long[] SHARED = new long[32];

    static void block() {
        LOCAL.set(new int[16]);
        STUCK.countDown();
        try {
            Thread.sleep(Long.MAX_VALUE);
        } catch (InterruptedException e) {
            throw new IllegalStateException(e);
        }
    }

    static class Slow {
        final byte[] own = new byte[100];
        final long[] shared = SHARED;

        @Override
        protected void finalize() {
            block();
        }
    }

    static final class Bigger extends Slow {
        final byte[] more = new byte[1000];
    }

    /** Two of these share an array that only they keep. */
    static final class Pair {
        final char[] both;

        Pair(char[] both) {
            this.both = both;
        }

        @Override
        protected void finalize() {
            block();
        }
    }

    static void make() {
        for (int i = 0; i < 20; i++) {
            new Slow();
        }
        for (int i = 0; i < 5; i++) {
            new Bigger();
        }
        char[] both = new char[500];
        new Pair(both);
        new Pair(both);
    }

    public static void main(String[] args) throws Exception {
        make();
        while (STUCK.getCount() > 0) {
            System.gc();
            Thread.sleep(50);
        }
        System.gc();
        Thread.sleep(200);
        ManagementFactory.getPlatformMXBean(HotSpotDiagnosticMXBean.class)
                .dumpHeap(args[0], true);
        System.exit(0);
    }
}
