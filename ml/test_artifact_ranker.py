"""Synthetic tests. Run with python -m unittest discover -s ml -p test_artifact_ranker.py."""

import json
import unittest

import artifact_ranker as ranker


def query(repo, features, positive):
    return ranker.parse(json.dumps(dict(repository=repo, features=features, positive=positive)))


class RankerTests(unittest.TestCase):
    def test_masked_schema_for_every_candidate(self):
        rows = [[0, 1, 1], [1, 0, 0.5]]
        for index in (0, 1):
            altered = [row.copy() for row in rows]
            altered[index].append(1)
            with self.assertRaises(ValueError):
                query("r", altered, 0)
        with self.assertRaises(ValueError):
            query("r", rows, -1)
        with self.assertRaises(ValueError):
            query("r", [[0, float("nan"), 1], rows[1]], 1)

    def test_repository_split_and_reproducibility(self):
        rows = [query(str(i), [[0, 0, 1], [1, 0, 1]], 1) for i in range(10)] * 2
        train, test = ranker.split(rows, 42)
        self.assertEqual(len(test), 4)
        self.assertTrue({q.repository for q in train}.isdisjoint(q.repository for q in test))
        self.assertEqual(set(test), set(ranker.split(rows[::-1], 42)[1]))
        with self.assertRaises(ValueError):
            ranker.split(rows[:1], 42)
        report = ranker.evaluate(rows, 42, 50)
        self.assertEqual(report, ranker.evaluate(rows, 42, 50))
        self.assertEqual(report["unseen_features"]["queries"], 0)

    def test_stable_ties_distance_and_evidence(self):
        q = query("a", [[1, 0, 0.5], [0, 2, 1], [0, 2, 1], [0, 0, 1]], 2)
        self.assertEqual(ranker.ranks(q, [1, 1, 1, 1], False), (2, 3))
        hidden = query("b", [[0, 0, 1], [0, 1, 1]], 0)
        self.assertEqual(ranker.ranks(hidden, [1, 0], True), (None, None))

    def test_denominators_and_paired_intervals(self):
        small = query("a", [[0, 0, 1]] * 2, 0)
        large = query("b", [[1, 0, 1]] * 4, 3)
        rows = [(small, [0, 1]), (large, [0, 0, 0, 1])]
        report = ranker.summary(rows, False, 42, 100)
        self.assertEqual(report["top1"]["lexical"], 0.5)
        self.assertEqual(report["mrr"]["lexical"], 0.625)
        self.assertEqual(report["four_plus"]["queries"], 1)
        self.assertEqual(report["four_plus"]["top3"]["gain"], 1)
        self.assertIsNone(report["four_plus"]["top3"]["ci95"])
        self.assertEqual(report["top1"]["ci95"], [-1, 1])
        filtered = ranker.summary(rows, True, 42, 100)
        self.assertEqual(filtered["abstentions"], 1)
        self.assertEqual(filtered["top1"]["lexical"], 0)
        self.assertEqual(filtered["candidate_coverage"], 4 / 6)
        sparse = query("c", [[1, 0, 1], [0, 0, 1], [0, 0, 1], [0, 0, 1]], 0)
        sparse_rows = [(sparse, [1, 0, 0, 0])]
        self.assertEqual(ranker.summary(sparse_rows, True, 42, 100)["four_plus"]["queries"], 0)
