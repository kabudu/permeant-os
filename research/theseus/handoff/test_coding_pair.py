"""Controls for the coding comparison, never passed to either candidate."""
import json
import unittest
from unittest.mock import patch

from coding_pair import BASE, LAST, main, probe, restore
from drill import HERE, encode, sha
from test_dependency import REFERENCE


class CodingPairTests(unittest.TestCase):
    def setUp(self):
        self.raw = (HERE/"qualified/gemma.seed").read_bytes()
        self.decoder = json.loads(self.raw)["decoder"]

    def test_digest_and_state_shape(self):
        self.assertEqual(self.decoder, restore(self.raw,sha(self.raw)))
        with self.assertRaises(ValueError):
            restore(self.raw+b" ",sha(self.raw))
        for extra in (dict(base="wrong"),dict(issue="changed"),dict(solution=REFERENCE)):
            state = dict(base=sha(BASE.encode()), decoder=self.decoder, issue=LAST)
            state.update(extra)
            raw = encode(state)
            with self.assertRaises(ValueError):
                restore(raw,sha(raw))

    def test_incomplete_qualification_blocks_both(self):
        with patch("coding_pair.native",return_value={}), patch("coding_pair.subprocess.run") as run:
            self.assertFalse(main(HERE,True))
            run.assert_not_called()

    def test_substitute_detects_token_bypass(self):
        # Deliberately omit post-restore hash verification in this probe-only control.
        control = REFERENCE.replace('("block_hashes","seq_len","block_size")','("seq_len","block_size")')
        results = probe(self.decoder,control)
        self.assertTrue(all(v=="pass" for v in results.values()))
        fake = control.replace("    return graph", """
    graph.token_ids = list(header["token_ids"])
    return graph""")
        results = probe(self.decoder,fake)
        self.assertEqual(["decoder_tokens"],[k for k,v in results.items() if v!="pass"])


if __name__=="__main__":
    unittest.main()
