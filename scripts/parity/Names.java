import com.sun.management.HotSpotDiagnosticMXBean;
import java.lang.management.ManagementFactory;
import java.lang.reflect.AccessibleObject;
import java.math.BigDecimal;
import java.math.BigInteger;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.Inet6Address;
import java.nio.channels.SocketChannel;
import java.nio.channels.ServerSocketChannel;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.atomic.DoubleAdder;

/** A heap with one of each object MAT names by what it holds, beyond the boxes and texts. */
public class Names {
    static final List<Object> kept = new ArrayList<>();

    static class Own extends AccessibleObject {}

    public static void main(String[] args) throws Exception {
        for (int line : new int[] {42, 0, -1, -2, -3}) {
            kept.add(new StackTraceElement("a.b.Worker", "run", "Worker.java", line));
            kept.add(new StackTraceElement("a.b.Worker", "stop", null, line));
        }
        kept.add(new StackTraceElement("loader", "module", "9", "a.Mod", "go", "Mod.java", 7));
        kept.add(new Throwable().getStackTrace());

        byte[] four = {10, 1, (byte) 200, (byte) 255};
        kept.add(InetAddress.getByAddress(four));
        kept.add(InetAddress.getByAddress("four.example", four));
        kept.add(InetAddress.getByAddress("", four));
        for (String six : new String[] {
                "20010db8000000000000000000000001", "00000000000000000000000000000000",
                "00000000000000000000000000000001", "fe80000000000000abcd000000000000",
                "00010000000200030000000400000000"}) {
            byte[] bytes = new BigInteger("01" + six, 16).toByteArray();
            bytes = java.util.Arrays.copyOfRange(bytes, bytes.length - 16, bytes.length);
            kept.add(Inet6Address.getByAddress(null, bytes, -1));
            kept.add(Inet6Address.getByAddress("six.example", bytes, 3));
            kept.add(Inet6Address.getByAddress(null, bytes, 0));
        }
        for (Object address : new ArrayList<>(kept)) {
            if (address instanceof InetAddress) {
                kept.add(new InetSocketAddress((InetAddress) address, 8080));
            }
        }
        kept.add(InetSocketAddress.createUnresolved("nowhere.example", 65535));
        kept.add(new InetSocketAddress(0));

        ServerSocketChannel server = ServerSocketChannel.open();
        server.bind(new InetSocketAddress(InetAddress.getByAddress(new byte[] {127, 0, 0, 1}), 0));
        SocketChannel connected = SocketChannel.open(server.getLocalAddress());
        SocketChannel closed = SocketChannel.open(server.getLocalAddress());
        closed.close();
        SocketChannel bound = SocketChannel.open();
        bound.bind(new InetSocketAddress(InetAddress.getByAddress(new byte[] {127, 0, 0, 1}), 0));
        SocketChannel pending = SocketChannel.open();
        pending.configureBlocking(false);
        pending.connect(server.getLocalAddress());
        kept.add(List.of(server, connected, server.accept(), closed, bound, pending, SocketChannel.open()));

        for (String number : new String[] {
                "0", "1", "-1", "2147483648", "-4294967296", "9223372036854775807",
                "123456789012345678901234567890123456789", "-1000000000000000000000000000",
                "1" + "0".repeat(2000)}) {
            kept.add(new BigInteger(number));
        }
        for (String number : new String[] {
                "0", "1.50", "-0.000001", "1E+5", "-12E-12", "0E-3", "0E+3", "100",
                "123456789012345678901234567890.123456789", "-0.00000000000000000000123456789012345678901",
                "9223372036854775807", "-9223372036854775808", "1E-2000"}) {
            kept.add(new BigDecimal(number));
        }
        BigDecimal asked = new BigDecimal("31.25");
        asked.toString();
        asked.precision();
        kept.add(asked);

        DoubleAdder plain = new DoubleAdder();
        plain.add(2.5);
        kept.add(plain);
        DoubleAdder crowded = new DoubleAdder();
        Thread[] adders = new Thread[8];
        for (int i = 0; i < adders.length; i++) {
            adders[i] = new Thread(() -> {
                for (int n = 0; n < 1_000_000; n++) {
                    crowded.add(0.25);
                }
            });
            adders[i].start();
        }
        for (Thread adder : adders) {
            adder.join();
        }
        kept.add(crowded);
        kept.add(new DoubleAdder());

        for (double value : new double[] {0, -0.0, 1e-3, 9.99e-4, 1e-4, -1.25e-7, 9999999, 1e7,
                1.5e16, 1e21, 4.9e-324, Double.MAX_VALUE, Double.NaN, Double.NEGATIVE_INFINITY}) {
            kept.add(Double.valueOf(value));
            kept.add(Float.valueOf((float) value));
            DoubleAdder adder = new DoubleAdder();
            adder.add(value);
            kept.add(adder);
        }
        kept.add(new Own());
        kept.add(Names.class.getDeclaredFields());
        kept.add(Names.class.getDeclaredMethods());
        ManagementFactory.getPlatformMXBean(HotSpotDiagnosticMXBean.class).dumpHeap(args[0], true);
    }
}
