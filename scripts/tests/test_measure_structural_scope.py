"""Regression checks for the #437 evidence script."""

import importlib.util
from pathlib import Path
import sys
import unittest
from unittest import mock

SCRIPT = Path(__file__).resolve().parents[1] / "measure-structural-scope.py"
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("measure_structural_scope", SCRIPT)
scope = importlib.util.module_from_spec(spec)
spec.loader.exec_module(scope)


class StructuralScope(unittest.TestCase):
    def test_production_paths(self):
        settlement = Path("crates/brokkr-runtime/src/engine/broker/settlement")
        self.assertTrue(scope.is_production(settlement / "attestation.rs"))
        for path in ("tests/case.rs", "tests.rs", "broker_tests.rs", "broker_test.rs",
                     "test_support.rs", "test_support/data.rs", "contention_tests/stderr.rs",
                     "benches/time.rs", "examples/demo.rs"):
            with self.subTest(path=path):
                self.assertFalse(scope.is_production(settlement / path))

    def test_only_selected_revisions(self):
        for args, before, after in [
            ([], "3b1f7053d637398f2cddb4a61c4d6452c2d5d2ae", "HEAD"),
            (["--baseline", "old", "--target", "new"], "old", "new"),
        ]:
            git = mock.Mock(side_effect=["a", "b", "crates/demo/src/lib.rs"])
            measure = mock.Mock()
            footprint = mock.Mock()
            with self.subTest(args=args), mock.patch.multiple(
                scope, git=git, measure=measure, footprint=footprint
            ):
                scope.main(args)
                self.assertEqual(git.call_args_list, [
                    mock.call("rev-parse", "--verify", "--end-of-options", rev + "^{commit}")
                    for rev in (before, after)
                ] + [mock.call("diff", "--name-only", "a", "b", "--", "crates")])
                self.assertEqual(measure.call_args_list, [mock.call("a"), mock.call("b")])
                footprint.assert_called_once_with("a..b", ["crates/demo/src/lib.rs"])


if __name__ == "__main__":
    unittest.main()
