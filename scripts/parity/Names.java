// Objects that MAT names beside their class and address, each in the shapes
// that give a different name.
import com.sun.management.HotSpotDiagnosticMXBean;
import java.lang.management.ManagementFactory;
import java.util.*;

public class Names {
    static final List<Object> KEEP = new ArrayList<>();
    static class Loader extends ClassLoader { Loader(String n) { super(n, null); } }
    static class MyThread extends Thread { MyThread() { super("mine"); } }
    public static void main(String[] args) throws Exception {
        java.math.BigInteger big = new java.math.BigInteger("-123456789012345678901234567890123456789");
        byte[] v6 = new byte[16]; v6[0] = (byte) 0xfe; v6[1] = (byte) 0x80; v6[15] = 1;
        Object[] k = {
            new StackTraceElement("a.B", "m", null, -1), new StackTraceElement("a.B", "m", "B.java", -1),
            new StackTraceElement("a.B", "m", "B.java", 0), new StackTraceElement("a.B", "m", "B.java", 7),
            new StackTraceElement("a.B", "m", null, 5), new StackTraceElement("a.B", "m", null, -2),
            new StackTraceElement("a.B", "m", "B.java", -2), new StackTraceElement("a.B", "<init>", "", -3),
            new StackTraceElement("app", "my.mod", "9", "a.B", "m", "B.java", 3),
            new Loader("named"), new Loader(null), new MyThread(), new ThreadGroup("grp"),
            new StringBuilder("sb"), new StringBuffer("sbf"), Names.class.getPackage(),
            String.class.getMethod("substring", int.class, int.class), String.class.getConstructor(char[].class),
            Integer.class.getField("MAX_VALUE"), new Locale("fr", "CA", "x"),
            big, java.math.BigInteger.ZERO, java.math.BigInteger.valueOf(-4294967296L), java.math.BigInteger.ONE.shiftLeft(4000),
            new java.math.BigDecimal("1.50"), new java.math.BigDecimal("-0.00001234"), new java.math.BigDecimal("1E+10"),
            new java.math.BigDecimal("-1.23E-20"), new java.math.BigDecimal(big, 5), new java.math.BigDecimal(big, -3),
            new java.math.BigDecimal(big, 60), java.math.BigDecimal.valueOf(Long.MIN_VALUE), java.math.BigDecimal.valueOf(Long.MAX_VALUE, 2),
            java.net.InetAddress.getByAddress(new byte[] {10, 0, 0, (byte) 200}), java.net.InetAddress.getByAddress("h.example", new byte[] {1, 2, 3, 4}),
            java.net.InetAddress.getByAddress(v6), java.net.InetAddress.getByAddress("six", v6),
            java.net.Inet6Address.getByAddress("scoped", v6, 3),
            java.net.InetSocketAddress.createUnresolved("no.such.host", 8080), new java.net.InetSocketAddress(0),
            new java.net.InetSocketAddress(java.net.InetAddress.getByAddress(new byte[] {9, 9, 9, 9}), 53),
        };
        KEEP.addAll(Arrays.asList(k));
        ManagementFactory.getPlatformMXBean(HotSpotDiagnosticMXBean.class).dumpHeap(args[0], false);
        System.exit(0);
    }
}
