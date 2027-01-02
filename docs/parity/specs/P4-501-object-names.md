# P4-501 object names in every table (P4-502: the names still missing)

Labels as in P3-01. Source: `CommonNameResolver.java` and the resolvers beside it (derived).

1. **Question:** which object is this? 2.-3. No input or arguments.
4. **Output:** MAT writes `class @ 0xaddr  name` in object lists, trees, paths, the inspector
   and OQL `toString`. The name is `names::object_name` (P4-12).
5. **Rules (P4-501):** every place that shows an object row takes the name from `names.rs`, in
   one function, as a separate field from class and address (so sorting by class is not broken
   and CSV stays clean); long names are cut for display only, as `names.rs` does. A class
   object keeps its class name. OQL `toString(x)` gives the name, null when there is none.
   `find_strings` may then become an object list again (QB11).
6. **Proof:** `diff.py` compares name as well as address in the list, path and tree sections.
7. **Headless:** `-command="list_objects java.net.URL"` and the like.

**P4-502, resolvers added** (`names_jdk.rs`; field names are the JDK's; observed on
names.hprof):
- `StackTraceElement`: `Class.method() (File:line)`; without a line (0, -1, -2 compiled, -3
  native) `(File)`; without a file ` line` after `()`, or nothing.
- `InetAddress`: by `holder`; `Inet6Address`: by `holder6`. `InetAddressHolder`:
  `host/1.2.3.4` from `hostName` and int `address`; the address alone without a host name
  (an empty name gives `/1.2.3.4`). `Inet6AddressHolder`: eight hex groups from `ipaddress`,
  no `::`. MAT shows no scope id (QB14).
- `InetSocketAddress` and its holder: the address's name (an IPv6 one in `[]`), `:port`. MAT
  shows only `:port` for an unresolved address, not its host name (QB14).
- `sun.nio.ch.SocketChannelImpl`: `[state ]local=X remoteAddress=Y`. The word comes from the
  class's `ST_*` statics, and only for the older JDKs' names (uninitialized, unconnected,
  pending, connected, kill pending, killed): JDK 17's pending and closed states have none.
- `BigInteger`: decimal from `signum` and int[] `mag`. `BigDecimal`: `intVal`, else
  `intCompact`, with `scale`, in plain form.
- `DoubleAdder`: `base` plus the cells, as doubles from their bits.
- `float` and `double`, here and as field values: Java's form (`1.0E7`, `9.99E-4`).
- Our limits: no name for a `BigInteger` over 4096 words or a `BigDecimal` scale beyond
  10,000 either way (MAT has no such limit); a name over 1024 characters is cut.
- `AccessibleObject` itself, without `clazz` and `modifiers`: no name. Class loaders of
  Eclipse/OSGi, Jetty, Jasper, JBoss, SWT `RGB`, OSGi `Version`: no reference dump has them.

**Acceptance:** names.hprof (scripts/parity/Names.java) equal to MAT's `toString` of every
object (`diff_names` in diff.py).
