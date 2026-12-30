"""Offline resource checks for RustMixer process CSVs. No endpoint access."""
import argparse
import csv
from dataclasses import dataclass
from math import ceil, fsum, isclose, isfinite
from pathlib import Path
import sys


COLUMNS = ("CPU", "WS", "PrivateWS", "PrivateBytes", "IOBytesSec")
CPU_LIMITS = {"background": 1.0, "window": 3.3}
BYTES_PER_MIB = 1 << 20
# Decimal byte budgets. CSV counters are expressed in MiB.
MEMORY_BUDGETS = {
    "WS": (48_000_000, 64_000_000),
    "PrivateWS": (24_000_000, 32_000_000),
}
MIN_SECONDS = 300
MIN_RUNS = 3


def number(value):
    result = float(value.replace(",", "."))
    if not isfinite(result) or result < 0:
        raise ValueError("Expected a finite non-negative counter")
    return result


@dataclass
class Series:
    times: list[float]
    totals: dict[str, list[float]]

    def metrics(self, column):
        data = self.totals[column]
        elapsed = self.times[-1]
        intervals = (b - a for a, b in zip([0.0] + self.times, self.times))
        mean = fsum(value * dt for value, dt in zip(data, intervals)) / elapsed
        ordered = sorted(data)
        return (mean, *(ordered[ceil(q * len(data) / 100) - 1] for q in (50, 95, 99)), ordered[-1])

    def peak_bytes(self, column):
        return max(self.totals[column]) * BYTES_PER_MIB

    def memory_status(self, column):
        target, maximum = MEMORY_BUDGETS[column]
        peak = self.peak_bytes(column)
        if peak > maximum:
            return "above maximum"
        if peak > target:
            return "above target"
        return "on target"

    def violations(self, scenario):
        failures = []
        if self.times[-1] < MIN_SECONDS:
            failures.append("duration")
        if len(self.times) < MIN_SECONDS // 3:
            failures.append("sample_count")
        if self.metrics("CPU")[0] > CPU_LIMITS[scenario]:
            failures.append("CPU")
        for field in MEMORY_BUDGETS:
            if self.memory_status(field) == "above maximum":
                failures.append(field)
        return failures


def read(stream):
    csv_rows = csv.DictReader(stream)
    if csv_rows.fieldnames != ["Time", "Process", *COLUMNS]:
        raise ValueError("Unexpected measurement schema")
    series = Series([], {k: [] for k in COLUMNS})
    group = []
    reference = None
    now = 0
    for row in csv_rows:
        if None in row or None in row.values() or not row["Process"].strip():
            raise ValueError("Malformed row")
        stamp = number(row["Time"])
        if not group:
            if stamp <= now:
                raise ValueError("Time must increase across intervals")
            now = stamp
        if stamp != now:
            raise ValueError("Missing process total or inconsistent timestamp")
        values = {col: number(row[col]) for col in COLUMNS}
        if values["PrivateWS"] > values["WS"]:
            raise ValueError("Private WS exceeds WS")
        if row["Process"] != "TOTAL":
            group.append((row["Process"], values))
            continue
        if not group:
            raise ValueError("Process rows required")
        names = sorted(name for name, _ in group)
        if reference is None:
            reference = names
        if names != reference:
            raise ValueError("Process set changed within the run")
        for column, actual in values.items():
            expected = fsum(point[column] for _, point in group)
            if not isclose(actual, expected, rel_tol=1e-8, abs_tol=1e-8):
                raise ValueError(f"Inconsistent {column} total")
            # Compare simultaneous sums even when the exported total was rounded.
            if column in MEMORY_BUDGETS or column == "PrivateBytes":
                actual = expected
            series.totals[column].append(actual)
        series.times.append(now)
        group.clear()
    if group or not series.times:
        raise ValueError("Incomplete run")
    return series


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scenario", choices=CPU_LIMITS)
    parser.add_argument("reports", type=Path, nargs="+")
    parser.add_argument("--check", action="store_true", help="Enforce CPU, memory maxima and sampling requirements")
    args = parser.parse_args()
    if len({p.resolve() for p in args.reports}) != len(args.reports):
        parser.error("Provide distinct runs")
    failed = False
    for index, file in enumerate(args.reports, 1):
        try:
            with file.open(encoding="utf-8-sig", newline="") as stream:
                series = read(stream)
        except (ValueError, OSError, csv.Error) as e:
            print(f"Run {index} invalid ({type(e).__name__})", file=sys.stderr)
            return 2
        issues = series.violations(args.scenario)
        print(f"Run {index} samples={len(series.times)} seconds={series.times[-1]:.2f}")
        print("metric mean_weighted p50 p95 p99 max")
        for column in COLUMNS:
            print(column, *(f"{v:.5f}" for v in series.metrics(column)))
        for field, (target, maximum) in MEMORY_BUDGETS.items():
            peak = series.peak_bytes(field)
            excess = max(0, peak - target)
            print(f"{field} peak_bytes={peak:.0f} target={target} maximum={maximum} "
                  f"above_target_bytes={excess:.0f} status={series.memory_status(field)}")
        print(f"PrivateBytes peak_bytes={series.peak_bytes('PrivateBytes'):.0f}")
        print("Outside process budget:", ", ".join(issues) or "none")
        failed |= bool(issues)
    if len(args.reports) < MIN_RUNS:
        print("Incomplete series: need at least three runs.")
        failed = True
    print("Process subset only. Driver, audio service, GPU, ETW and latency require separate evidence.")
    return int(failed and args.check)


if __name__ == "__main__":
    sys.exit(main())
