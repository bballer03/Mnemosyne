# P2-13: inspector

Labels: **observed**, **derived** (`InspectorView`, `LazyFields`), **inferred**. Look: `design/Main.png` (right panel).

1. **Question:** what exactly is the thing I selected?
2. **Input:** the selected row, when it stands for one object or one class. **Arguments:** none.
3. **Output:**
   - header: address, simple class name, package, class object, superclass, class loader, shallow and retained bytes, GC root kinds (or "not a GC root")
   - tabs: **Statics**, **Attributes**, **Class hierarchy**, **Value**; fields as type, name, value
4. **Rules** (derived):
   - attributes: an instance lists its own and inherited fields; an array lists its elements by index; a class lists what the class object itself holds
   - statics: a class lists its own statics; an instance lists those of its class and of every superclass
   - hierarchy: superclasses down to this class, then its subclasses, a few levels (inferred)
   - value: the text the object stands for (a String's text, for example); empty when it has none
   - the Statics tab opens for a class, Attributes for anything else, until the user picks another tab
   - 25 fields, then "Show more of N"
   - a row standing for several objects shows how many; nothing selected shows nothing
   - a fact that cannot be read says "not available"
5. **Next:** a reference value, the class, superclass and loader are links: they can be selected and take the row menu.
6. **Headless:** no command prints the view. Check fields and sizes with `oql "SELECT s.id, s.next.@objectAddress, s.@usedHeapSize, s.@retainedHeapSize FROM OBJECTS <address> s"`.
7. **Acceptance** (observed, `generated-compressed.hprof`): node `0xf0b012c0`: `id` = 1, `next` = `0xf0800170`, shallow 24, retained 48, superclass `java.lang.Object`; its class object `0xf08074c0`: class `java.lang.Class`, 20,000 instances, shallow 0.
8. **Better than MAT:** every value can be copied; the inspector can be collapsed and resized (design).
9. **Source:** `ui/snapshot/views/inspector/InspectorView.java`, `LazyFields.java` (derived). Image and colour previews are left out.
