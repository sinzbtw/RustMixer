"""Audit the full lockfile and compare platform-specific findings with actual Cargo resolution."""
import json
import os
import subprocess
import sys


# Exact lockfile findings reviewed in SECURITY.md. Any Windows path still fails.
REVIEWED_OUTSIDE_WINDOWS = {
    ("RUSTSEC-2026-0724", "zbus", "5.19.0"),
    ("RUSTSEC-2026-0740", "zbus", "5.19.0"),
}


def check(result, status, graph):
    count = result["vulnerabilities"]["count"]
    entries = result["vulnerabilities"]["list"]
    if status not in (0, 1) or count != len(entries) or bool(status) != bool(count):
        raise RuntimeError("cargo-audit status disagrees with the report")
    if result["lockfile"]["dependency-count"] < 1 or not graph:
        raise RuntimeError("empty lockfile or build graph")
    for item in entries:
        advisory = item["advisory"]["id"]
        package = item["package"]["name"]
        version = item["package"]["version"]
        print(f"{advisory}: {package} {version}")
        if (advisory, package, version) not in REVIEWED_OUTSIDE_WINDOWS:
            raise RuntimeError("Unreviewed vulnerability in Cargo.lock")
        if package in graph:
            raise RuntimeError("D-Bus dependency entered the Windows build")
        print(f"::warning::{advisory} affects {package} {version}, outside the Windows dependency tree. See SECURITY.md.")
    for category, warnings in result["warnings"].items():
        for warning in warnings:
            print(f"{category}: {warning['package']['name']} {warning['package']['version']}")


def main():
    # Audit rustmixer itself and its build, dev and optional dependencies. Check both
    # the production platform and the host where build scripts actually execute.
    host = next(line.split()[1] for line in subprocess.check_output(
        ["rustc", "-vV"], text=True).splitlines() if line.startswith("host:"))
    target = os.environ.get("CARGO_BUILD_TARGET", "x86_64-pc-windows-msvc")
    if host != "x86_64-pc-windows-msvc" or host != target:
        raise RuntimeError("Audit host must match the supported Windows build, including build scripts")
    names = set()
    for features in ("--all-features", "--no-default-features"):
        packages = subprocess.check_output([
            "cargo", "tree", "--locked", "--workspace", "--target", target,
            "--edges", "normal,build,dev", "--prefix", "none", "--format", "{p}", features
        ], text=True, encoding="utf-8")
        group = {line.split()[0] for line in packages.splitlines() if line.strip()}
        if "windows" not in group or "windows-sys" not in group or (features == "--all-features" and "slint" not in group):
            raise RuntimeError("Incomplete target graph")
        names.update(group)
    print(f"{host}, {len(names)} distinct crate names, including build and test dependencies")
    audit = subprocess.run(["cargo","audit","--file","Cargo.lock","--json"],capture_output=True,check=False)
    if audit.stderr:
        sys.stderr.buffer.write(audit.stderr)
    report = json.loads(audit.stdout)
    check(report, audit.returncode, names)
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as output:
            output.write(f"RustSec checked the complete lock file. Host and target: {host}.\n\n")
            for item in report["vulnerabilities"]["list"]:
                output.write(f"- {item['advisory']['id']} in {item['package']['name']} {item['package']['version']}: outside Windows graph, tracked in SECURITY.md.\n")


if __name__ == "__main__":
    main()
