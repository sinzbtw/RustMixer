import unittest

from audit import check


def fixture():
    item = {"package": {"name": "zbus","version": "5.19.0"}, "advisory":{"id":"RUSTSEC-2026-0724"}}
    return {"lockfile":{"dependency-count": 1}, "vulnerabilities":{"count": 1, "list":[item]}, "warnings": {}}


class AuditTests(unittest.TestCase):
    def test_unsupported_backend_is_reported(self):
        check(fixture(), 1, {"windows", "slint"})

    def test_build_dependency_becomes_active(self):
        with self.assertRaises(RuntimeError):
            check(fixture(), 1, {"windows", "zbus"})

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

    def test_clean_lockfile(self):
        data = fixture()
        data["vulnerabilities"] = {"count":0,"list":[]}
        check(data,0,{"windows"})


if __name__=="__main__":
    unittest.main()
