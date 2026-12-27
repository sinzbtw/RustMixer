"""Explicit synthetic counter tests. No audio or timing measurements."""
from io import StringIO
import unittest

from resource_report import MEMORY_LIMIT, BYTES_PER_MIB, read

HEADER = "Time,Process,CPU,WS,PrivateWS,PrivateBytes,IOBytesSec\n"


def pair(time, cpu=1, ws=10):
    data = f"{cpu},{ws},2,3,0\n"
    return f"{time},engine,{data}{time},TOTAL,{data}"


class BudgetTests(unittest.TestCase):
    def test_cpu_weighted_by_interval_and_not_double_counted(self):
        sample = read(StringIO(HEADER + pair(1, 50) + pair(300, 0)))
        self.assertAlmostEqual(sample.metrics("CPU")[0], 50 / 300)
        self.assertEqual(sample.violations("background"), ["sample_count"])

    def test_mode_and_exact_decimal_megabytes(self):
        limit = MEMORY_LIMIT / BYTES_PER_MIB
        sample = read(StringIO(HEADER + ''.join(pair(t, 3.3, limit) for t in range(3,301,3))))
        self.assertEqual(sample.violations("background"), ["CPU"])
        self.assertEqual(sample.violations("window"), [])
        self.assertEqual(read(StringIO(HEADER + pair(299, 0, limit + 1 / BYTES_PER_MIB))).violations("window"),
                         ["duration", "sample_count", "WS"])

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
