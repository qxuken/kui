"""Run with python3 -m unittest test_quiet from tools/ui-comparison."""
import csv
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import quiet


class QuietTests(unittest.TestCase):
    def test_cached_cpu_counters_fail_the_quiet_check(self):
        self.assertEqual(quiet.busy_percent([1]*4, [1]*4), 100)

    def test_times_across_cpu_counter_rollover(self):
        self.assertAlmostEqual(quiet.busy_percent((2**32-5, 1, 0, 0), (5, 1, 90, 0)), 10)

    def test_expensive_probe_is_not_mistaken_for_background_load(self):
        monitor = quiet.Monitor()
        with patch("quiet.os.cpu_count", return_value=12):
            monitor.finish_interval([0]*4, (36, 0, 84, 0), 1800, 1)
        self.assertAlmostEqual(monitor.measured[0], 30)
        self.assertAlmostEqual(monitor.measured[1], 15)

    def test_default_path_runs_once_without_sampling(self):
        with patch.dict("quiet.os.environ", {"KUI_QUIET_LOG": ""}):
            self.assertIsNone(quiet.guarded("plain", lambda m: m))

    def test_strict_run_retries_above_fifteen_percent(self):
        with tempfile.TemporaryDirectory() as folder:
            log = Path(folder, "audit.csv")
            loads = iter([16, 15])

            def measure(monitor):
                monitor.measured = (19, next(loads))

            with (patch.dict("quiet.os.environ", {"KUI_QUIET_LOG": str(log), "KUI_STRICT_LOAD": "1"}),
                  patch("quiet.wait_for_idle", return_value=(10, .5)) as wait,
                  patch("quiet.compilers", return_value=0),
                  patch("quiet.cpu_ticks", return_value=(1, 2, 3, 4))):
                quiet.guarded("test", measure)
            wait.assert_called_with(15)
            with log.open() as audit:
                self.assertEqual([r["accepted"] for r in csv.DictReader(audit)], ["0", "1"])

    def test_retries_compiler_overlap_and_busy_background_in_order(self):
        with tempfile.TemporaryDirectory() as folder:
            log = Path(folder, "audit.csv")
            results = iter([5, 40, 9])
            def measure(monitor):
                busy = next(results)
                monitor.measured = (busy, busy)
                return busy
            with (patch.dict("quiet.os.environ", {"KUI_QUIET_LOG": str(log)}),
                  patch("quiet.wait_for_idle", return_value=(10, .5)),
                  patch("quiet.compilers", side_effect=[1, 0, 0]),
                  patch("quiet.cpu_ticks", return_value=(1, 2, 3, 4))):
                self.assertEqual(quiet.guarded("test", measure), 9)
            with log.open() as audit:
                self.assertEqual([r["accepted"] for r in csv.DictReader(audit)], ["0", "0", "1"])
