import com.sun.management.HotSpotDiagnosticMXBean;
import java.lang.management.ManagementFactory;
import java.lang.ref.PhantomReference;
import java.lang.ref.ReferenceQueue;
import java.lang.ref.SoftReference;
import java.lang.ref.WeakReference;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.function.IntFunction;

/**
 * Builds components for the component report: each nested holder class is one.
 * MAT samples when a class has over 100 arrays, so no holder keeps as many.
 * Usage: java Component OUT.hprof
 */
public final class Component {
    static class Holder {
        final Object[] held;

        Holder(int count, IntFunction<Object> make) {
            held = new Object[count];
            for (int i = 0; i < count; i++) {
                held[i] = make.apply(i);
            }
        }
    }

    /** Strings of equal text in arrays of their own: 30, 12 and 9 times. */
    static final class Texts extends Holder {
        Texts() {
            super(51, i -> new String((i < 30 ? "a repeated text" : i < 42 ? "twelve" : "nine")
                .getBytes(StandardCharsets.ISO_8859_1), StandardCharsets.ISO_8859_1));
        }
    }

    /** Text of two bytes for each character. */
    static final class WideTexts extends Holder {
        WideTexts() {
            super(20, i -> new String("\u6f22\u5b57 wide".toCharArray()));
        }
    }

    /** Text in builders, whose arrays have room to spare. */
    static final class Builders extends Holder {
        Builders() {
            super(24, i -> i % 2 == 0 ? new StringBuilder("built") : new StringBuffer("built"));
        }
    }

    /** Byte arrays that are no string's. */
    static final class RawBytes extends Holder {
        RawBytes() {
            super(40, i -> "raw bytes".getBytes(StandardCharsets.ISO_8859_1));
        }
    }

    static final class ZeroBytes extends Holder {
        ZeroBytes() {
            super(40, i -> new byte[32]);
        }
    }

    /** Seven values, each ten times or more, of different sizes. */
    static final class Chars extends Holder {
        Chars() {
            super(91, i -> ("" + (char) ('a' + i % 7)).repeat(10 * (i % 7 + 1)).toCharArray());
        }
    }

    /** Duplicates that are a small part of a large component. */
    static final class FewAmongMany extends Holder {
        final long[] large = new long[20_000];

        FewAmongMany() {
            super(10, i -> "few".toCharArray());
        }
    }

    static final class Part {
        final byte[] bytes = new byte[100];
        Object next;
    }

    /** Holds its referent in a field too, so it is never cleared. */
    static final class OwnSoft extends SoftReference<Object> {
        final Object strong;

        OwnSoft(Object referent, Object strong) {
            super(referent);
            this.strong = strong;
        }
    }

    static Object softly(int i) {
        Part part = new Part();
        part.next = new Part();
        if (i % 3 == 0) {
            return new SoftReference<Object>(part);
        }
        Part back = new Part();
        back.next = part;
        return new OwnSoft(part, i % 3 == 1 ? part : back);
    }

    /** Soft references: to objects nothing else holds, and to ones they hold. */
    static final class Softs extends Holder {
        Softs() {
            super(12, Component::softly);
        }
    }

    /** Only some weak referents are alive without the reference. */
    static final class Weaks extends Holder {
        final List<Object> strong = new ArrayList<>();

        Weaks() {
            super(12, i -> new WeakReference<Object>(SHARED[i % SHARED.length]));
            strong.add(new WeakReference<Object>(held));
            strong.add(new PhantomReference<Object>(new Part(), new ReferenceQueue<>()));
        }
    }

    static final Object[] SHARED = {new Part(), new Part(), new Part()};

    static final class Closing {
        final byte[] bytes = new byte[10];

        @Override
        @SuppressWarnings({"deprecation", "removal"})
        protected void finalize() {
            bytes[0] = 1;
        }
    }

    static final class Finalizables extends Holder {
        Finalizables() {
            super(15, i -> new Closing());
        }
    }

    static final Object[] ALL = {
        new Texts(), new WideTexts(), new Builders(), new RawBytes(), new ZeroBytes(), new Chars(),
        new FewAmongMany(), new Softs(), new Weaks(), new Finalizables(),
    };

    public static void main(String[] args) throws Exception {
        ManagementFactory.getPlatformMXBean(HotSpotDiagnosticMXBean.class).dumpHeap(args[0], true);
        if (ALL.length == 0) {
            throw new AssertionError();
        }
    }
}
