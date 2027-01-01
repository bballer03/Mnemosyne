import com.sun.management.HotSpotDiagnosticMXBean;
import java.io.InputStream;
import java.lang.management.ManagementFactory;
import java.util.ArrayList;
import java.util.List;

/**
 * Class names with more than one class: one of our own in two loaders, and one
 * of the JVM's that two more loaders define too, so that a duplicated class is a
 * GC root (the bootstrap loader's is a system class).
 *
 * Usage: java -cp DIR Duplicates OUT.hprof
 */
public class Duplicates {
    static final List<Object> KEPT = new ArrayList<>();

    public static final class Twin {}

    static final class OwnLoader extends ClassLoader {
        Class<?> define(String name) throws Exception {
            String file = name.replace('.', '/') + ".class";
            try (InputStream in = ClassLoader.getSystemResourceAsStream(file)) {
                byte[] code = in.readAllBytes();
                return defineClass(name, code, 0, code.length);
            }
        }
    }

    public static void main(String[] args) throws Exception {
        KEPT.add(new Twin());
        var kept = new OwnLoader().define(Twin.class.getName()).getDeclaredConstructor();
        kept.setAccessible(true);
        KEPT.add(kept.newInstance());
        // Three of them, so that MAT's page, which opens one name, opens this.
        KEPT.add(new OwnLoader().define("sun.net.www.ParseUtil"));
        KEPT.add(new OwnLoader().define("sun.net.www.ParseUtil"));
        Class.forName("sun.net.www.ParseUtil", true, null);
        ManagementFactory.getPlatformMXBean(HotSpotDiagnosticMXBean.class).dumpHeap(args[0], true);
    }
}
