import json
import unittest
from unittest.mock import patch

from partial import pack, unpack


class CheckpointTests(unittest.TestCase):
    base = "def a():\n    return 0\n\ndef b():\n    return 0\n"
    issue = {"a":"first", "b":"second"}
    initial = {"one":["a","AssertionError"], "two":["b","AssertionError"]}

    def test_rejected_edits_and_unrelated_text_do_not_cross(self):
        bad = self.base.replace("0","999") + "# not task state"
        data = pack(self.base,bad,self.issue,self.initial,self.initial)
        self.assertEqual(unpack(self.base,data),(self.base,self.issue))
        self.assertNotIn(b"999",data)

    def test_accepted_edit_only(self):
        report = dict(self.initial, one=["a","pass"])
        with patch("partial.checks",return_value=report):
            data = pack(self.base,self.base.replace("0","1"),self.issue,self.initial,report)
        self.assertEqual(unpack(self.base,data),(self.base.replace("0","1",1),{"b":"second"}))
        self.assertNotIn(b"first",data)
        with self.assertRaises(ValueError):
            unpack(self.base+" ",data)

    def test_incomplete_report_and_invalid_range(self):
        with self.assertRaises(ValueError):
            pack(self.base,self.base,self.issue,self.initial,{})
        state = json.loads(pack(self.base,self.base,self.issue,self.initial,self.initial))
        state["changes"] = [[-1,2,"x"]]
        with self.assertRaises(ValueError):
            unpack(self.base,json.dumps(state))


if __name__ == "__main__":
    unittest.main()
