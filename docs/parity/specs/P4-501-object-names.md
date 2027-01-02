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

**P4-502, resolvers `names.rs` lacks** (field names are JDK's):
- `StackTraceElement`: `Class.method() (File:line)`; class, method, file are the names of
  `declaringClass`, `methodName`, `fileName`; without a file no bracket (`...() line`); line
  -2 means compiled, -3 native, -1 and 0 none (no number is shown for any of them). Null
  without class or method.
- `InetAddress`: the name of `holder`; `Inet6Address`: of `holder6`.
  `InetAddress$InetAddressHolder`: `host/1.2.3.4` from `hostName` and int `address`
  (big-endian), the address alone without a host name. `Inet6Address$Inet6AddressHolder`: the
  same from byte[] `ipaddress`, with `%scope_id` when `scope_id_set`; text form as Java's.
- `InetSocketAddress`: name of `holder`. Holder: address name (`host/addr`; an IPv6 part in
  `[]`), else `host/addr` from `host` and the address, then `:port`.
- `sun.nio.ch.SocketChannelImpl`: state word (from the class's `ST_*` statics: uninitialized,
  unconnected, pending, connected, kill pending, killed), then `local=X remoteAddress=Y`.
- `BigInteger`: decimal from `signum` and int[] `mag`. `BigDecimal`: `intVal` name, else
  `intCompact`; apply `scale` and `precision`, plain (not exponent) form.
- `DoubleAdder`: `base` plus the cells, as doubles from their bits.
- `AccessibleObject` and subclasses not covered: modifiers words and the name of `clazz`.
- Class loaders of Eclipse/OSGi, Jetty, Jasper, JBoss, and SWT `RGB`, OSGi `Version`: no
  reference dump has them. Not in this row; add when a dump does.
**Acceptance:** a new dump (a Java program that holds one of each) equal to MAT's
`list_objects` names. BigInteger and InetAddress maths is written by us (no Java calls).
