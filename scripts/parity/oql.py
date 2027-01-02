"""OQL (P5-01, P5-500, P5-501): the same SELECT in MAT and in Mnemosyne's
query_heap tool. MAT and Mnemosyne list rows in their own orders, so rows are
compared sorted."""
import csv
import io
import json
import re
import subprocess

import leaks

# What gives an object list.
OBJECTS = [
    "SELECT * FROM java.util.ArrayList s WHERE s.size > 100 or s.size = 4 and s.size = 0",
    "SELECT * FROM java.util.ArrayList s WHERE s.size + 2 * 100 > 1100 - 1",
    "SELECT * FROM java.util.ArrayList s WHERE s.size > 10 = false",
    "SELECT * FROM java.util.ArrayList s WHERE s.nofield = null",
    "SELECT * FROM java.util.ArrayList s WHERE s.elementData != null and s.size >= 10L",
    "SELECT * FROM char[] s WHERE s.@length = 3 and s[0] = 'j'",
    'SELECT * FROM java.lang.String s WHERE toString(s) NOT LIKE ".*z.*" and s.value != null and s.value.@length < 3',
    "SELECT * FROM INSTANCEOF java.lang.ClassLoader c WHERE c implements org.eclipse.mat.snapshot.model.IClassLoader",
    "SELECT * FROM INSTANCEOF java.util.AbstractCollection c WHERE c implements org.eclipse.mat.snapshot.model.IInstance",
    "SELECT * FROM java.util.ArrayList UNION (SELECT * FROM java.util.ArrayList) UNION (SELECT * FROM java.util.LinkedList)",
    "SELECT DISTINCT OBJECTS classof(s) FROM java.util.ArrayList s",
    "SELECT OBJECTS s.elementData FROM java.util.ArrayList s",
    "SELECT OBJECTS s.elementData[0:3] FROM java.util.ArrayList s WHERE s.elementData.@length > 3",
    "SELECT * FROM OBJECTS (SELECT OBJECTS s.elementData FROM java.util.ArrayList s) t WHERE t.@length > 10",
    "SELECT AS RETAINED SET * FROM java.util.HashMap",
    "SELECT * FROM java.util.ArrayList s WHERE s IN (SELECT * FROM java.util.ArrayList t WHERE t.size > 10)",
    # P5-02: functions.
    "SELECT OBJECTS dominators(m) FROM java.util.HashMap m",
    "SELECT OBJECTS outbounds(s) FROM java.util.ArrayList s",
    "SELECT OBJECTS inbounds(s) FROM java.util.ArrayList s",
    "SELECT OBJECTS dominatorof(s) FROM java.util.ArrayList s",
    "SELECT OBJECTS outbounds(classof(s)) FROM java.util.ArrayList s",
    "SELECT OBJECTS inbounds(classof(s)) FROM java.util.ArrayList s",
    "SELECT OBJECTS dominators(classof(s)) FROM java.util.ArrayList s",
    "SELECT OBJECTS outbounds(t) FROM INSTANCEOF java.lang.Thread t",
    "SELECT OBJECTS s.@definedClasses FROM INSTANCEOF java.lang.ClassLoader s",
    "SELECT OBJECTS eval(s) FROM java.util.ArrayList s",
    # P5-503: a quoted class name is a regular expression, but for `[]` and a
    # `$` before the end.
    'SELECT * FROM "java\\.util\\.(Array|Linked)List"',
    'SELECT * FROM INSTANCEOF "java.util.*List"',
    'SELECT * FROM "java.util.HashMap$"',
    'SELECT * FROM "java.util.HashMap.*"',
    'SELECT * FROM "java.util.HashMap.Node"',
    'SELECT * FROM "java\\.util\\.HashMap\\$Node"',
    'SELECT * FROM "java.util.HashMap$Node[]"',
    'SELECT * FROM ".*$(Node|Entry)"',
    'SELECT * FROM ".*List$|.*Set$"',
    'SELECT * FROM ".*\\[\\]"',
    'SELECT * FROM "int[]|char[]"',
    'SELECT * FROM "byte\\[\\]"',
    'SELECT * FROM INSTANCEOF "java.util.Abstrac.Map"',
]

# What gives a table.
TABLES = [
    "SELECT s, s.value.@length, s.@retainedHeapSize FROM java.lang.String s"
    " WHERE s.value != null AND s.value.@length > 100 AND (s.@usedHeapSize = 24 OR s.hash != 0)",
    'SELECT toString(s) AS text, classof(s), toHex(s.@objectAddress) FROM java.lang.String s'
    ' WHERE toString(s) LIKE "java\\\\..*"',
    "SELECT toHex(s.@objectAddress), s.size, s.elementData.@length FROM java.util.ArrayList s",
    "SELECT s.elementData[0].@objectAddress, s.elementData[0:2] FROM java.util.ArrayList s"
    " WHERE s.size > 2",
    "SELECT s.size, s.size + 1, s.size - 1, s.size * 2, s.size / 7, s.size + 1.5 FROM java.util.ArrayList s",
    "SELECT s.size AS n, s.table.@length FROM java.util.HashMap s WHERE s.table != null",
    "SELECT classof(s).@name, s.@usedHeapSize, s.@retainedHeapSize, s.@objectAddress"
    " FROM INSTANCEOF java.util.AbstractList s",
    "SELECT s.@length, s[0], s[-1], s[1:2], s[3], s[-2:-1], s[0:-1], s[2:1], s[1:5]"
    " FROM byte[] s WHERE s.@length = 3",
    "SELECT s.@length, s[0], s[1:2] FROM char[] s WHERE s.@length = 3",
    "SELECT DISTINCT s.size FROM java.util.ArrayList s",
    "SELECT s.size FROM java.util.ArrayList s UNION (SELECT x.size FROM java.util.LinkedList x)",
    "SELECT classof(s).serialVersionUID FROM java.util.ArrayList s",
    "SELECT toHex(s.this$0.@objectAddress), s.this$0.size AS n FROM java.util.HashMap$KeySet s",
    # P5-02: functions, attributes and methods.
    "SELECT dominatorof(m), outbounds(m).@length, inbounds(m).@length, dominators(m).@length"
    " FROM java.util.HashMap m",
    "SELECT outbounds(t).@length, inbounds(t).@length, dominatorof(classof(t)) FROM INSTANCEOF java.lang.Thread t",
    "SELECT eval(s.size), eval(s), s.@clazz, classof(s).@clazz FROM java.util.ArrayList s",
    "SELECT s.@technicalName, s.@classSpecificName, s.@displayName FROM java.lang.String s"
    " WHERE s.value != null AND s.value.@length > 100",
    "SELECT s.@technicalName, s.@classSpecificName, s.@displayName FROM java.lang.Object[] s"
    " WHERE s.@length = 3",
    "SELECT classof(s).@name, classof(s).hasSuperClass(), classof(s).isArrayType(),"
    " classof(s).@technicalName, classof(s).@displayName, classof(s).@classLoaderId"
    " FROM java.util.ArrayList s",
    "SELECT s.@referenceArray[0:3], s.@referenceArray.@length FROM java.lang.Object[] s"
    " WHERE s.@length = 3",
    "SELECT s.getValueAt(0), s.getValueAt(2), s.@valueArray[0:1], s.@valueArray.@length"
    " FROM byte[] s WHERE s.@length = 3",
    "SELECT s.@outboundReferences, s.@outboundReferences[1].@name,"
    " s.@outboundReferences.get(1).@objectAddress, s.@outboundReferences[1].@object,"
    " toString(s.@outboundReferences[1]) FROM java.util.ArrayList s",
    "SELECT classof(s).@outboundReferences, classof(s).@outboundReferences[1].@name,"
    " classof(s).@outboundReferences[3].@name FROM java.util.ArrayList s",
    "SELECT s.@outboundReferences, s.@outboundReferences[1].@name FROM java.lang.Object[] s"
    " WHERE s.@length = 3",
    # MAT's order of a thread's locals is its own.
    "SELECT s.@outboundReferences[0].@name, s.@outboundReferences[0].@objectAddress"
    " FROM INSTANCEOF java.lang.Thread s",
]


def command(query):
    return 'oql "%s"' % query.replace('"', '\\"')


def mat_cell(text):
    if text in ("", "null"):
        return ""
    if text.startswith("[") and text.endswith("]"):
        ids = re.findall(r"id=0x([0-9a-f]+)", text)
        if ids:
            return tuple(int(i, 16) for i in ids)
        # MAT leaves a null element out of a list it writes; ours writes it.
        return tuple(mat_cell(item) for item in text[1:-1].split(", ") if item not in ("", "null"))
    object_ = re.match(r"[\w.$\[\]]+ \[id=0x([0-9a-f]+)", text)
    if object_:
        return int(object_.group(1), 16)
    if re.fullmatch(r"-?\d+", text):
        return int(text)
    if re.fullmatch(r"0x[0-9a-fA-F]+", text):
        return int(text, 16)
    # MAT shows five decimals of a fraction.
    if re.fullmatch(r"-?\d+\.\d+", text):
        return round(float(text), 5)
    return text


def our_cell(cell):
    if cell == "Null":
        return ""
    ((kind, value),) = cell.items()
    if kind == "Str":
        return mat_cell(value)
    if kind == "Bool":
        return "true" if value else "false"
    return value


def ask(diff, dump, query):
    """MAT's CSV, "" for no rows. None where MAT itself fails at an array element
    the dump does not hold. It writes no table for an error either, so any other
    error stops the check."""
    try:
        page = diff.mat_query(dump, command(query))
        if page:
            return page
        text = "".join(x for _, _, x in leaks.mat_pages(diff, dump, command(query)))
    except diff.ToolError as error:
        text = str(error)
    if "did not yield any result" in text:
        return ""
    if re.search(r"SnapshotException: Object 0x[0-9a-f]+ not found", text):
        print(f"  OQL: MAT cannot answer {query!r}: an element is not in the dump")
        return None
    raise diff.ToolError(f"MAT failed at {query!r}:\n{text[:2000]}")


def ours(diff, dump, queries):
    """{query: its rows, or the error}, from one server."""
    requests = [{"id": at, "method": "query_heap",
                 "params": {"heap_path": str(dump), "query": query, "limit": 10 ** 7,
                            "keep_unreachable": bool(diff.KEEP_OURS)}}
                for at, query in enumerate(queries)]
    reply = subprocess.run([str(diff.BIN), "serve"], capture_output=True, text=True, check=True,
                           input="".join(json.dumps(r) + "\n" for r in requests))
    # A string of a reply may hold U+2028, which ends no line of it.
    answers = [json.loads(line) for line in reply.stdout.rstrip("\n").split("\n")]
    rows, columns = {}, {}
    for answer in answers:
        if "rows" in (answer.get("result") or {}):
            result = answer["result"]
            assert result["total_matched"] == len(result["rows"]), "rows were cut"
            rows[queries[answer["id"]]] = result["rows"]
            columns[queries[answer["id"]]] = result["columns"]
        elif answer.get("error"):
            rows[queries[answer["id"]]] = str(answer["error"])
    return rows, columns


def diff(diff, dump):
    """[(query, MAT, Mnemosyne)] for each query the two answer differently."""
    theirs = {}
    for query in OBJECTS:
        page = ask(diff, dump, query)
        if page is not None:
            theirs[query] = [int(re.search(r"@ (0x[0-9a-f]+)", row[0]).group(1), 16)
                             for row in diff.csv_rows(page)]
    headings = {}
    for query in TABLES:
        page = ask(diff, dump, query)
        if page is not None:
            theirs[query] = [[mat_cell(cell) for cell in row[:-1]] for row in diff.csv_rows(page)]
        if page:
            headings[query] = [re.sub(r"^\((.*)\)$", r"\1", h) for h in next(csv.reader(io.StringIO(page)))[:-1]]
    # One object named by its address.
    first = diff.csv_rows(diff.mat_query(dump, command("SELECT * FROM java.util.ArrayList")))
    extra = []
    if first:
        address = re.search(r"@ (0x[0-9a-f]+)", first[0][0]).group(1)
        query = f"SELECT s.size FROM OBJECTS {address} s"
        extra = [query]
        theirs[query] = [[mat_cell(cell) for cell in row[:-1]]
                         for row in diff.csv_rows(diff.mat_query(dump, command(query)))]
    mine, columns = ours(diff, dump, OBJECTS + TABLES + extra)
    faults = [(query, f"columns {expected}", f"{columns.get(query)}")
              for query, expected in headings.items() if columns.get(query) != expected]
    for query, expected in theirs.items():
        found = mine.get(query, "no answer")
        if not isinstance(found, str):
            if query in OBJECTS:
                found = [row[0]["Id"] for row in found]
            else:
                found = [[our_cell(cell) for cell in row] for row in found]
            if "@classSpecificName" in query:
                # MAT writes some letters of a name as an escape (QB15). Its
                # rows that hold one are left out on both sides, by address.
                escaped = {row[0].lower() for row in expected if "\\u" in str(row[1:])}
                expected = [row for row in expected if row[0].lower() not in escaped]
                found = [row for row in found if row[0].lower() not in escaped]
                assert expected or not escaped, "no name left to compare"
            expected = sorted(expected, key=repr)
            found = sorted(found, key=repr)
        if expected != found:
            only_mat = [row for row in expected if row not in found][:2]
            only_ours = [row for row in found if row not in expected][:2]
            what = found[:400] if isinstance(found, str) else f"{len(found)} rows {only_ours}"
            faults.append((query, f"{len(expected)} rows {only_mat}", what))
    return faults
