#!/usr/bin/env python3
"""Checks that the parity harness can tell equal from different."""

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "parity"))
import diff  # noqa: E402

MAT_CSV = "Class Name,Objects,Shallow Heap,\nbyte[],2,48,\njava.lang.String,1,24,\n"


def ours(histogram, total=3, dominators=()):
    return {
        "summary": {"total_objects": total},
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

    def test_equal_tables_report_nothing(self):
        report = ours([("byte[]", 2, 48, 48), ("java.lang.String", 1, 24, 72)])
        self.assertEqual(diff.diff_histogram(self.mat, report), [])
        self.assertEqual(diff.diff_totals(self.mat, report), [])

    def test_wrong_missing_and_extra_rows_are_reported(self):
        report = ours([("byte[]", 2, 32, 0), ("<unknown>", 5, 5, 0)], total=9)
        self.assertEqual(
            [row[0] for row in diff.diff_histogram(self.mat, report)],
            ["java.lang.String", "byte[]", "<unknown>"],
        )
        self.assertEqual(len(diff.diff_totals(self.mat, report)), 3)

    def test_unreachable_objects_are_not_counted_as_reachable(self):
        report = ours([("[B", 3, 72, 0), ("java/lang/String", 1, 24, 0)])
        report["unreachable"] = {"by_class": [{"class_name": "[B", "count": 1, "shallow_size": 24}]}
        self.assertEqual(diff.diff_reachable(self.mat, report), [])
        self.assertEqual(diff.diff_histogram(self.mat, report), [])
        report["unreachable"] = None
        self.assertEqual(diff.diff_reachable(self.mat, report), [("byte[]", 2, 3)])

    def test_jvm_internal_names_match_but_are_counted(self):
        report = ours([("[B", 2, 48, 0), ("java/lang/String", 1, 24, 0)])
        self.assertEqual(diff.diff_histogram(self.mat, report), [])
        self.assertEqual(diff.non_java_names(report), 2)

    def test_dominators_match_by_address(self):
        mat = diff.parse_dominators(
            "Class Name,Shallow Heap,Retained Heap,Percentage,\n"
            "java.lang.Thread @ 0x10  main,104,500,0.5,\n"
            "class a.B @ 0x20,24,300,0.3,\n"
        )
        report = ours([], dominators=[
            {"object_id": "0x0000000000000010", "immediate_dominator": None, "retained_size": 500},
        ])
        self.assertEqual(diff.diff_dominators(mat, report), [(0x20, 300, None)])

    def test_report_without_object_graph_has_no_dominators(self):
        report = {"summary": {"total_objects": 3}, "graph": {"dominators": [{"object_id": ""}]}}
        fixed, missing = diff.without_graph(report)
        self.assertTrue(missing)
        self.assertEqual(diff.diff_dominators([(1, 2)], fixed), [(1, 2, None)])
        self.assertEqual(len(diff.diff_histogram(self.mat, fixed)), 2)

    def test_field_values_of_both_tools_take_one_form(self):
        self.assertEqual(diff.field_value("ref.@", "4027585848"),
                         diff.field_value("ref.@", "0x00000000f0101538"))
        self.assertIsNone(diff.field_value("ref.@", "null"))
        self.assertEqual(diff.field_value("toString(name)", '"leaf"'), "leaf")
        self.assertEqual(diff.field_value("value", "4"), diff.field_value("value", "4.0"))


if __name__ == "__main__":
    unittest.main()
