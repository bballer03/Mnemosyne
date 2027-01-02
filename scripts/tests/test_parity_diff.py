#!/usr/bin/env python3
"""Checks that the parity harness can tell equal from different."""

import struct
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "parity"))
import collection_queries  # noqa: E402
import diff  # noqa: E402

MAT_CSV = "Class Name,Objects,Shallow Heap,\nbyte[],2,48,\njava.lang.String,1,24,\n"


def ours(histogram, total=3, dominators=(), used=72):
    return {
        "summary": {"total_objects": total, "total_size_bytes": used},
        "histogram": {
            "entries": [
                {"key": k, "instance_count": n, "shallow_size": s, "retained_size": r}
                for k, n, s, r in histogram
            ]
        },
        "graph": {"node_count": total, "dominators": list(dominators)},
    }


class ParityDiffTest(unittest.TestCase):
    def setUp(self):
        self.mat = diff.parse_histogram(MAT_CSV)

    def test_mat_starts_with_a_java_that_is_new_enough(self):
        with tempfile.TemporaryDirectory() as folder:
            for name, version in [("old", "17.0.15"), ("new", "21.0.1")]:
                java = Path(folder, name, "bin/java")
                java.parent.mkdir(parents=True)
                java.write_text(f"#!/bin/sh\necho 'openjdk version \"{version}\"' >&2\n")
                java.chmod(0o755)
            for first, added in [("old", f"{folder}/new/bin:"), ("new", None)]:
                path = f"{folder}/{first}/bin:/usr/bin:/bin"
                diff.mat_env.cache_clear()
                with mock.patch.object(diff, "JVMS", Path(folder)), \
                        mock.patch.dict("os.environ", PATH=path):
                    env = diff.mat_env()
                self.assertEqual(env and env["PATH"], added and added + path)
            diff.mat_env.cache_clear()

    def test_equal_tables_report_nothing(self):
        report = ours([("byte[]", 2, 48, 48), ("java.lang.String", 1, 24, 72)])
        self.assertEqual(diff.diff_histogram(self.mat, report), [])
        self.assertEqual(diff.diff_totals(self.mat, report), [])

    def test_wrong_missing_and_extra_rows_are_reported(self):
        report = ours([("byte[]", 2, 32, 0), ("<unknown>", 5, 5, 0)], total=9, used=37)
        self.assertEqual(
            [row[0] for row in diff.diff_histogram(self.mat, report)],
            ["java.lang.String", "byte[]", "<unknown>"],
        )
        self.assertEqual(len(diff.diff_totals(self.mat, report)), 4)

    def test_jvm_internal_names_match_but_are_counted(self):
        report = ours([("[B", 2, 48, 0), ("java/lang/String", 1, 24, 0)])
        self.assertEqual(diff.diff_histogram(self.mat, report), [])
        self.assertEqual(diff.non_java_names(report), 2)

    def test_loaders_match_by_address_and_duplicates_by_name(self):
        tables = {
            "ClassLoaderExplorerQuery": "Class Name,Defined Classes,No. of Instances,\n"
                                        "<system class loader>,5,9,\na.Loader @ 0x10,1,2,\n",
            "duplicate_classes": "Class Name,Count,Defined Classes,No. of Instances,\na.B,2,,,\na.C,3,,,\n",
        }
        loader = lambda address, classes, instances: {
            "object_id": address, "loaded_class_count": classes, "instance_count": instances}
        report = {"classloader_report": {
            "loaders": [loader(0, 5, 9), loader(16, 1, 2)],
            "duplicate_classes": [{"class_name": "a.B", "class_count": 2}],
            "same_loader_duplicates": [{"class_name": "a.C", "class_count": 3}]}}
        with mock.patch.object(diff, "mat_query", lambda dump, query: tables[query]):
            self.assertEqual(diff.diff_loaders(None, report), [])
            report["classloader_report"] = {
                "loaders": [loader(0, 5, 9), loader(32, 1, 0)], "duplicate_classes": [],
                "same_loader_duplicates": []}
            self.assertEqual(diff.diff_loaders(None, report), [
                ("0x10", (1, 2), None), ("0x20", None, (1, 0)), ("a.B", 2, None), ("a.C", 3, None)])

    def test_dominators_match_by_address(self):
        mat = diff.parse_dominators(
            "Class Name,Shallow Heap,Retained Heap,Percentage,\n"
            "java.lang.Thread @ 0x10  main,104,500,0.5,\n"
            "class a.B @ 0x20,24,300,0.3,\n"
        )
        report = ours([], dominators=[
            {"object_id": "0x0000000000000010", "immediate_dominator": None, "retained_size": 500},
        ])
        self.assertEqual(diff.diff_dominators(mat, report), [("0x20", 300, None)])

    def test_only_the_objects_mat_counts_twice_are_taken_off(self):
        objects = diff.parse_objects(
            'Label,Shallow Heap,Retained Heap,\n'
            '"java.lang.String @ 0x20  a\nb",32,64,\n'
            'char[200] @ 0x30  xx,416,416,\n'
            'class java.lang.String @ 0x40,8,8,\n')
        self.assertEqual(objects, {0x20: ("java.lang.String", 32, 64),
                                   0x30: ("char[]", 416, 416),
                                   0x40: ("class java.lang.String", 8, 8)})
        table = {"java.lang.String": (20, 640), "char[]": (1, 416)}
        self.assertEqual(diff.count_once(table, "java.lang.String", objects),
                         {"java.lang.String": (19, 608), "char[]": (1, 416)})
        del objects[0x20]
        self.assertEqual(diff.count_once(table, "java.lang.String", objects), table)

    def test_a_fault_of_any_length_is_shown(self):
        self.assertEqual(diff.fault_text(("a", 1, 2)), "a: MAT 1 / Mnemosyne 2")
        self.assertEqual(diff.fault_text(("a", "b", 3, [4])), "a / b / 3 / [4]")

    def test_a_list_mat_stops_on_must_be_empty_by_its_fields(self):
        def faults(short, fields, rows):
            with (mock.patch.object(diff, "mat_query", return_value=f"size,data,\n{fields},\n"),
                  mock.patch.object(diff, "our_rows", return_value=rows)):
                return collection_queries.null_array_faults(
                    diff, None, "extract_list_values", "0x1", short)
        self.assertEqual(faults("ArrayList", "0,", []), [])
        self.assertTrue(faults("ArrayList", "0,", ["0x2 | A | 8 | 8 | "]))
        self.assertTrue(faults("ArrayList", "3,", []))
        self.assertTrue(faults("ArrayList", "0,java.lang.Object[1] @ 0x3", []))
        self.assertTrue(faults("Vector", "0,", []))

    def test_report_without_object_graph_has_no_dominators(self):
        report = {"summary": {"total_objects": 3}, "graph": {"dominators": [{"object_id": ""}]}}
        fixed, missing = diff.without_graph(report)
        self.assertTrue(missing)
        self.assertEqual(diff.diff_dominators([(1, 2)], fixed), [("0x1", 2, None)])
        self.assertEqual(len(diff.diff_histogram(self.mat, fixed)), 2)

    def test_field_values_of_both_tools_take_one_form(self):
        self.assertEqual(diff.field_value("ref.@", "4027585848"),
                         diff.field_value("ref.@", "0x00000000f0101538"))
        self.assertIsNone(diff.field_value("ref.@", "null"))
        self.assertEqual(diff.field_value("toString(name)", '"leaf"'), "leaf")
        self.assertEqual(diff.field_value("value", "4"), diff.field_value("value", "4.0"))


FAKE_MAT = """#!/bin/sh
home=$(dirname "$1")
echo x >> "$home/calls"
case "$*" in
  *several*snapshot_identifier*) ;;
  *several*) echo "Multiple heap dump snapshots"; exit 0 ;;
  *empty*) echo 'OQLQuery$OQLTextResult'; exit 0 ;;
  *broken*) echo "no table"; exit 0 ;;
  *crash*) exit 3 ;;
esac
mkdir -p "$home/dump_Query/pages"
case "$*" in
  *gc_roots*) echo 'System Class |   1,204 | 9 |' > "$home/dump_Query/pages/x.txt"; exit 0 ;;
esac
printf 'a,b,\\n1,2,\\n' > "$home/dump_Query/pages/x.csv"
"""


class MatAnswersTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        (self.root / "app/plugins").mkdir(parents=True)
        self.plugin = self.root / "app/plugins/org.eclipse.mat.api_1.jar"
        self.plugin.touch()
        mat = self.root / "app/ParseHeapDump.sh"
        mat.write_text(FAKE_MAT)
        mat.chmod(0o755)
        for name, value in {"MAT": mat, "MAT_CACHE": self.root / "cache"}.items():
            patch = mock.patch.object(diff, name, value)
            patch.start()
            self.addCleanup(patch.stop)
        self.source = self.root / "source.hprof"
        self.source.write_text("one")

    def open(self, fresh=False, finished=True):
        """A working copy as `compare` makes it."""
        work = Path(tempfile.mkdtemp(dir=self.root))
        home, lock = diff.open_mat_home(self.source, fresh)
        (work / "mat").symlink_to(home)
        if finished:
            (home / "indexed").touch()
        lock.close()
        return work / "dump.hprof"

    def calls(self, dump):
        calls = dump.parent / "mat/calls"
        return len(calls.read_text().split()) if calls.exists() else 0

    def test_mat_runs_once_for_the_same_question(self):
        for _ in range(2):
            dump = self.open()
            self.assertEqual(diff.mat_query(dump, "histogram"), "a,b,\n1,2,\n")
        self.assertEqual(self.calls(dump), 1)
        diff.mat_query(dump, "histogram", limit=5)
        diff.mat_query(dump, "other")
        self.assertEqual(self.calls(dump), 3)

    def test_a_letter_mat_splits_gets_its_real_name(self):
        def record(tag, body):
            return struct.pack(">BII", tag, 0, len(body)) + body

        def split(text):  # As the JVM writes it: each surrogate on its own.
            units = text.encode("utf-16-le")
            return record(1, bytes(8) + b"".join(
                chr(units[i] | units[i + 1] << 8).encode("utf-8", "surrogatepass")
                for i in range(0, len(units), 2)))

        self.source.write_bytes(
            b"JAVA PROFILE 1.0.2\0" + struct.pack(">IQ", 8, 0) + record(12, bytes(50))
            + split("a/Gr\u00f6\U0001d518X") + split("[La/B\U0001d518;") + split("a/Plain")
            # MAT shows these two alike, so neither can be told.
            + split("a/C\U0001d518") + split("a/C\U0001d519"))
        dump = self.open()
        home = dump.parent / "mat"
        bad = "\ufffd\ufffd"
        self.assertEqual(
            diff.real_names(home, f"a.Gr\u00f6{bad}X,1\na.B{bad}[],2\na.C{bad},3\nb.D{bad},4\na.Plain,5\n"),
            f"a.Gr\u00f6\U0001d518X,1\na.B\U0001d518[],2\na.C{bad},3\nb.D{bad},4\na.Plain,5\n")
        self.assertEqual(diff.shown_names(home, "histogram a.Gr\u00f6\U0001d518X"),
                         f"histogram a.Gr\u00f6{bad}X")

    def test_a_text_page_is_kept_too(self):
        for _ in range(2):
            dump = self.open()
            self.assertEqual(diff.mat_root_kinds(dump), {"stickyclass"})
        self.assertEqual(self.calls(dump), 1)

    def test_another_dump_mat_or_option_starts_over(self):
        homes = {self.open().parent.joinpath("mat").resolve()}
        with mock.patch.object(diff, "KEEP_MAT", ["-keep_unreachable_objects"]):
            homes.add(self.open().parent.joinpath("mat").resolve())
        self.plugin.rename(self.plugin.with_name("org.eclipse.mat.api_2.jar"))
        homes.add(self.open().parent.joinpath("mat").resolve())
        self.source.write_text("two")
        homes.add(self.open().parent.joinpath("mat").resolve())
        self.assertEqual(len(homes), 4)

    def test_fresh_or_interrupted_work_is_dropped(self):
        diff.mat_query(self.open(finished=False), "histogram")
        self.assertEqual(self.calls(self.open()), 0)
        diff.mat_query(self.open(), "histogram")
        self.assertEqual(self.calls(self.open(fresh=True)), 0)

    def test_empty_results_are_kept_and_failures_are_not(self):
        dump = self.open()
        for _ in range(2):
            self.assertEqual(diff.mat_query(dump, "empty"), "")
        self.assertEqual(self.calls(dump), 1)
        for command in ("broken", "crash"):
            for _ in range(2):
                self.assertRaises(diff.ToolError, diff.mat_query, dump, command)
        self.assertEqual(self.calls(dump), 5)

    def test_a_file_with_several_dumps_is_asked_for_the_first(self):
        dump = self.open()
        self.assertEqual(diff.mat_query(dump, "several"), "a,b,\n1,2,\n")
        self.assertEqual(self.calls(dump), 2)
        diff.mat_query(dump, "several again")
        self.assertEqual(self.calls(dump), 3)


if __name__ == "__main__":
    unittest.main()
