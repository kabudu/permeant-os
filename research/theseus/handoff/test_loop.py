import unittest
from unittest.mock import patch

from loop import proposals, retain


class RepairTests(unittest.TestCase):
    work = "def f(x):\n    a = x\n    return x\n"
    report = {"f:a":"wrong", "f:b":"wrong", "g:c":""}
    edits = [{"old":"return x","new":"return a"}]

    def test_strict_progress(self):
        for result in (self.report, {"f:a":""}, {"f:a":"", "f:b":"", "g:c":"regression"}):
            with patch("loop.development",return_value=result):
                code, report, _ = retain(self.work,self.report,"f",self.edits)
                self.assertEqual((code, report),(self.work,self.report))

    def test_repeated_anchor_preserves_signature(self):
        edits = [{"old":"x","new":"y"}]
        options = list(proposals(self.work,"f",edits))
        self.assertEqual(len(options),2)
        self.assertTrue(all(c.startswith("def f(x)") for c in options))
        with patch("loop.development",side_effect=[self.report,dict(self.report,**{"f:b":""})]):
            code, _, reason = retain(self.work,self.report,"f",edits)
            self.assertEqual(reason,"accepted")
            self.assertIn("return y",code)

    def test_multiline_relative_indent_and_top_level_rejection(self):
        edits = [{"old":"return x","new":"a += 1\nreturn a"}]
        self.assertEqual(list(proposals(self.work,"f",edits)),
                         [self.work.replace("return x","a += 1\n    return a")])
        nested = list(proposals(self.work,"f",[{"old":"return x","new":"pass\ndef g(): pass"}]))
        self.assertTrue(all("\ndef g" not in candidate for candidate in nested))


if __name__=="__main__":
    unittest.main()
