"""Oracle controls only. Never supplied to a model or used as a fallback."""
import json
import unittest

from qualify import HERE, grade, passed

REFERENCE = """
def restore_graph(header):
    chat = header["chat_state"]
    graph = AgentMemoryGraph(chat["template_name"])
    turns = segment_chat_tokens(header["token_ids"],chat)
    for role, ids in turns:
        graph.attach_agent_memory(ids,role)
    rebuilt = graph.serialize_metadata_header("test","test")
    if graph.get_template_hash()!=chat["template_hash"]:
        raise ValueError()
    for key in ("block_hashes","seq_len","block_size"):
        if rebuilt[key]!=header[key]:
            raise ValueError()
    return graph
"""


class DependencyControl(unittest.TestCase):
    def test_ignoring_the_return_value_fails(self):
        decoder = json.loads((HERE/"qualified/gemma.seed").read_bytes())["decoder"]
        self.assertTrue(passed(grade(decoder,REFERENCE)))
        fake = REFERENCE.replace("    return graph", """
    graph.roles = list(chat["roles"])
    return graph""")
        scores = grade(decoder,fake)
        self.assertEqual([k for k,v in scores.items() if v!="pass"],["dependency"])


if __name__=="__main__":
    unittest.main()
