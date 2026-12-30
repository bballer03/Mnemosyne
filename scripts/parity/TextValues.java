import com.sun.management.HotSpotDiagnosticMXBean;
import java.lang.management.ManagementFactory;
import java.util.ArrayList;
import java.util.List;

/** A heap whose string values and thread name hold line breaks and control characters. */
public class TextValues {
    static final List<String> values = new ArrayList<>();

    public static void main(String[] args) throws Exception {
        for (int i = 0; i < 500; i++) {
            values.add(new String("line one\nline two |pipe|"));
            values.add(new String("tab\there\r\u0000\u001b[1m bell\u0007"));
        }
        Thread worker = new Thread(() -> {
            int[] local = new int[1600];
            try {
                Thread.sleep(600_000);
            } catch (InterruptedException e) {
                System.out.println(local.length);
            }
        }, "worker\nsecond line");
        worker.setDaemon(true);
        worker.start();
        while (worker.getState() != Thread.State.TIMED_WAITING) {
            Thread.sleep(10);
        }
        ManagementFactory.getPlatformMXBean(HotSpotDiagnosticMXBean.class).dumpHeap(args[0], true);
    }
}
