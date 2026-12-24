import unittest

from qualify import PINS, eligible, passed, task_id


class QualificationTests(unittest.TestCase):
    def test_exact_task_and_model(self):
        record = dict(model=PINS["qwen"],task=task_id(),qualified=True)
        self.assertTrue(eligible(record,"qwen"))
        self.assertFalse(eligible(record,"gemma"))
        self.assertFalse(eligible(record,"unknown"))
        self.assertFalse(eligible(dict(record,task="old"),"qwen"))
        self.assertFalse(eligible(dict(record,qualified=False),"qwen"))
        self.assertFalse(eligible({},"qwen"))

    def test_empty_or_failed_checks(self):
        self.assertFalse(passed({}))
        self.assertFalse(passed({"one":"pass","two":"AssertionError"}))


if __name__=="__main__":
    unittest.main()
