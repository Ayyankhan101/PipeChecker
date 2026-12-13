import json
import tempfile
import unittest
from collections import Counter
from pathlib import Path
from unittest.mock import patch

import numpy as np
from collect_runs import fetch
from timing_evaluate import alerts, change, histories, report, tune, windows


class TimingTests(unittest.TestCase):
    def test_past_only_and_inclusive_thresholds(self):
        self.assertEqual(change(180, 150), 1)
        self.assertLess(change(179, 150), 1)
        self.assertLess(change(130, 110), 1)
        self.assertLess(change(230, 200), 1)
        past = [150] * 20 + [180] * 5
        self.assertFalse(list(windows(past + [150] * 4)))
        stable, spike, slow = [
            next(windows(past + future)) for future in ([150] * 5, [150] * 4 + [900], [180] * 5)
        ]
        self.assertEqual(stable, spike)
        self.assertEqual(stable[0], slow[0])
        self.assertEqual((stable[0][0], stable[1], slow[1]), (1, -1, 0))

    def test_overlap_and_cooldown_reset(self):
        offsets = np.array([v for _, v in windows([100] * 25 + [150] * 12)])
        self.assertEqual(offsets.tolist(), list(range(8)))
        bounds = [("r", "push", 0, 8), ("r", "schedule", 8, 16)]
        scores = np.ones(16)
        self.assertEqual(list(alerts(scores, 1, bounds)), [0, 6, 8, 14])
        stats, detected = report(scores, 1, np.tile(offsets, 2), bounds)
        self.assertEqual((stats["detected"], detected.tolist()), (2, [2]))
        self.assertFalse(stats["within_cap"])
        self.assertGreater(tune(scores, bounds, 3), 1)

    def test_order_filter_duplicate_ids_and_short_event(self):
        def row(i):
            return ["success", "push", 1, 30 + i, None, i, f"2026-01-01T00:00:{i // 2:02}Z"]

        runs = [row(i) for i in range(35, 0, -1)] + [row(35)]
        runs[1][0] = "failure"
        runs[2][1] = "schedule"
        runs[3][2] = 2
        runs[4][3] = 29
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "runs.jsonl"
            path.write_text(json.dumps({"file": "o__r__a.yml", "status": "ok", "runs": runs}))
            self.assertEqual(list(histories(path, Counter())), [("o/r", "push", list(range(31, 61)))])

    @patch("collect_runs.subprocess.run")
    def test_collector_legacy_and_opt_in(self, run):
        created, updated = "2026-01-01T00:00:00Z", "2026-01-01T00:00:45Z"
        run.return_value.returncode = 0
        run.return_value.stdout = json.dumps(["success", "push", 1, created, updated, created, 42])
        legacy = ["success", "push", 1, 45, created]
        self.assertEqual(fetch("o__r__a.yml")["runs"], [legacy])
        self.assertEqual(fetch("o__r__a.yml", timing=True)["runs"], [legacy + [42, updated]])
