# P4-13 extract list values, P4-14 extract hash set values

Labels as in P3-01. Source: `inspections/collections/{ExtractListValues,HashSetValues}Query`,
`collectionextract/` (derived). Help: tasks/analyzingjavacollectionusage.

1. **Question:** what is in this list / this set?
2. **Input:** one object. The list kinds and set kinds are those of the P4-06 table.
3. **Arguments:** list: none. Set: custom `collection`, `array_attribute`, `key_attribute`
   (both attributes are required with `collection`).
4. **Output:** an object list, each row openable along outgoing references (Class Name with
   the object's text, Shallow, Retained). List: elements in list order. Set: table or key order.
5. **Rules:** null elements are left out (inferred), the same object twice is listed twice
   (inferred). An empty set gives an empty list. An object that is not a list (set), or
   whose contents cannot be read, is an error that names it. MAT does not check the class
   list of the menu headless: `extract_list_values` of a HashSet lists its keys (observed).
6. **Next actions:** as for any object row.
7. **Headless:** `-command="extract_list_values 0xf082e7f0"`, `"hash_set_values 0xf082e750"`.
8. **Acceptance** (observed, generated-compressed): ArrayList 0xf082e7f0: Integers 0..4.
   ArrayList 0xffed0a98: 21, 0, 13, 1 in that order. LinkedList 0xf0827778: 100
   `DumpSet$Value`, first 0xf08277b0. HashSet 0xf082e750: 0, 1, 2; HashSet 0xffef5c60: 11
   `java.lang.Module`. More addresses: every list and set that `hash_entries` and
   `collection_fill_ratio` already find; compare many per dump, not only these.
9. **Better:** a JSON result; also runs on a selected row.

The collection readers (`core/src/query/collections.rs`, `collections/entries.rs`) already
read maps and sets; lists and queues need their elements read here.
