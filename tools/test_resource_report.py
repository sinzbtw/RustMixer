"""Explicit synthetic counter tests. No audio or timing measurements."""
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from resource_report import BYTES_PER_MIB, main, read

HEADER = "Time,Process,CPU,WS,PrivateWS,PrivateBytes,IOBytesSec\n"


def pair(time, cpu=1, ws=10, private_ws=2, private_bytes=3):
    data = f"{cpu},{ws},{private_ws},{private_bytes},0\n"
    return f"{time},engine,{data}{time},TOTAL,{data}"


class BudgetTests(unittest.TestCase):
    def test_cpu_weighted_by_interval_and_not_double_counted(self):
        sample = read(StringIO(HEADER + pair(1, 50) + pair(300, 0)))
        self.assertAlmostEqual(sample.metrics("CPU")[0], 50 / 300)
        self.assertEqual(sample.violations("background"), ["sample_count"])

    def test_cpu_mode_at_memory_maxima(self):
        rows = ''.join(pair(t, 3.3, 64_000_000 / BYTES_PER_MIB, 32_000_000 / BYTES_PER_MIB)
                       for t in range(3, 301, 3))
        sample = read(StringIO(HEADER + rows))
        self.assertEqual(sample.violations("background"), ["CPU"])
        self.assertEqual(sample.violations("window"), [])

    def test_independent_decimal_byte_boundaries(self):
        for field, target, maximum in (("WS", 48_000_000, 64_000_000), ("PrivateWS", 24_000_000, 32_000_000)):
            for peak, status in ((target, "on target"), (target + 1, "above target"),
                                 (maximum, "above target"), (maximum + 1, "above maximum")):
                with self.subTest(field=field, peak=peak):
                    ws = peak / BYTES_PER_MIB if field == "WS" else 40
                    private_ws = peak / BYTES_PER_MIB if field == "PrivateWS" else 5
                    sample = read(StringIO(HEADER + pair(299, 0, ws, private_ws, 180)))
                    self.assertEqual(sample.memory_status(field), status)
                    issues = ["duration", "sample_count"]
                    if peak > maximum:
                        issues.append(field)
                    self.assertEqual(sample.violations("window"), issues)

    def test_peak_of_concurrent_sums(self):
        rows = ("1,host,0,40,20,32,0\n1,ui,0,5,2,3,0\n1,TOTAL,0,45,22,35,0\n"
                "2,host,0,5,2,3,0\n2,ui,0,40,20,32,0\n2,TOTAL,0,45,22,35,0\n")
        sample = read(StringIO(HEADER + rows))
        self.assertEqual(sample.peak_bytes("WS"), 45 * BYTES_PER_MIB)
        self.assertEqual(sample.memory_status("PrivateWS"), "on target")

    def test_check_warns_on_targets_and_enforces_each_run(self):
        with TemporaryDirectory() as folder:
            files = [Path(folder) / f"{i}.csv" for i in range(3)]
            rows = "".join(pair(t, 1, 50, 25, 180) for t in range(3, 301, 3))
            for file in files:
                file.write_text(HEADER + rows, encoding="utf-8")
            args = ["resource_report.py", "--check", "window", *map(str, files)]
            with patch("sys.argv", args), redirect_stdout(StringIO()) as report:
                self.assertEqual(main(), 0)
                self.assertEqual(report.getvalue().count("status=above target"), 6)
                self.assertIn("above_target_bytes=4428800", report.getvalue())
                self.assertIn("above_target_bytes=2214400", report.getvalue())
                self.assertIn("PrivateBytes peak_bytes=188743680", report.getvalue())
                files[-1].write_text(HEADER + rows + pair(303, 1, 62, 31), encoding="utf-8")
                self.assertEqual(main(), 1)
                self.assertIn("Outside process budget: WS, PrivateWS", report.getvalue())

    def test_multiple_processes_and_comma_decimal(self):
        rows = ('1,host,"0,25",5,1,2,0\n1,ui,"0,125",4,2,3,1\n'
                '1,TOTAL,"0,375",9,3,5,1\n')
        total = read(StringIO(HEADER + rows))
        self.assertEqual(total.metrics("CPU"), (0.375,) * 5)
        self.assertEqual(total.metrics("WS"), (9.0,) * 5)

    def test_reject_tampering_and_incomplete_records(self):
        for body in ("", pair(0), pair(1, "NaN"), pair(1, -1), pair(1, "inf"),
                     pair(1, 0, 1), pair(1) + pair(1),
                     pair(1).replace("TOTAL,1", "TOTAL,0"),
                     pair(1) + pair(2).replace("engine", "ui"),
                     "1,engine,0,10,7,8,0\n", "1,TOTAL,0,10,7,8,0\n"):
            with self.subTest(body=body), self.assertRaises(ValueError):
                read(StringIO(HEADER + body))


if __name__ == "__main__":
    unittest.main()
