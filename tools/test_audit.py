import unittest

from audit import check


def fixture(*ids):
    findings = [
        {"package": {"name": "zbus", "version": "5.19.0"}, "advisory": {"id": advisory}}
        for advisory in (ids or ("RUSTSEC-2026-0724",))
    ]
    return {
        "lockfile": {"dependency-count": 1},
        "vulnerabilities": {"count": len(findings), "list": findings},
        "warnings": {},
    }


class AuditTests(unittest.TestCase):
    def test_unsupported_backend_is_reported(self):
        check(fixture(), 1, {"windows", "slint"})

    def test_reviewed_ids_do_not_cover_other_findings(self):
        ids = ("RUSTSEC-2026-0724", "RUSTSEC-2026-0740")
        check(fixture(*ids), 1, {"windows", "slint"})
        with self.assertRaisesRegex(RuntimeError, "Unreviewed"):
            check(fixture(*ids, "UNKNOWN"), 1, {"windows"})
        for key, value in [("name", "slint"), ("version", "5.19.1")]:
            data = fixture(*ids)
            data["vulnerabilities"]["list"][1]["package"][key] = value
            with self.assertRaisesRegex(RuntimeError, "Unreviewed"):
                check(data, 1, {"windows"})

    def test_build_dependency_becomes_active(self):
        for advisory in ("RUSTSEC-2026-0724", "RUSTSEC-2026-0740"):
            with self.subTest(advisory=advisory), self.assertRaisesRegex(RuntimeError, "Windows build"):
                check(fixture(advisory), 1, {"windows", "zbus"})

    def test_unknown_or_broken_audit_blocks(self):
        for status in [0,2,101]:
            with self.assertRaises(RuntimeError):
                check(fixture(), status, {"windows"})
        for field,value in [("name", "slint"), ("version","6.0.0")]:
            data = fixture()
            data["vulnerabilities"]["list"][0]["package"][field] = value
            with self.assertRaises(RuntimeError):
                check(data,1,{"windows"})
        unknown = fixture()
        unknown["vulnerabilities"]["list"][0]["advisory"]["id"] = "UNKNOWN"
        with self.assertRaises(RuntimeError):
            check(unknown,1,{"windows"})
        with self.assertRaises(RuntimeError):
            check(fixture(),1,set())

    def test_affected_zvariant_is_blocked_even_outside_windows(self):
        data = fixture("RUSTSEC-2026-0741")
        data["vulnerabilities"]["list"][0]["package"] = {"name": "zvariant", "version": "5.15.1"}
        with self.assertRaisesRegex(RuntimeError, "Unreviewed"):
            check(data, 1, {"windows"})

    def test_clean_lockfile(self):
        data = fixture()
        data["vulnerabilities"] = {"count":0,"list":[]}
        check(data,0,{"windows"})


if __name__=="__main__":
    unittest.main()
