"""Preflight finds golden and ratchet tests by scanning sources."""

from scripts.preflight import contract_tests, rust_command
from scripts.preflight import test_names as names_in
from scripts.rust_tests import slow_gate_tests, slow_tests


def test_test_names_skip_ignored_and_read_attributes():
    source = '''
        #[test]
        fn plain() {}
        #[tokio::test]
        async fn served() {}
        #[test]
        #[ignore = "slow"]
        fn skipped() {}
        #[test]
        #[cfg(target_arch = "x86_64")]
        fn gated() {}
    '''
    assert names_in(source) == ["plain", "served", "gated"]


def test_contract_tests_cover_the_known_goldens_and_ratchets():
    tests = set(contract_tests())
    for expected in [
        ("chipwise-cam", "cutting_matches_the_golden"),
        ("chipwise-cam", "operation_catalog_matches_the_golden"),
        ("chipwise-cam", "kind_literals_outside_strategy_specs_stay_within_their_file_allowance"),
        ("chipwise-cam-server", "display_capture_matches_the_golden"),
        ("chipwise-cam-server", "operation_kinds_match_the_workbench_fixture"),
        ("chipwise-cam-server", "server_kind_and_parameter_tables_match_the_golden"),
        ("chipwise-cam-server", "draft_setting_literals_stay_within_their_documented_allowances"),
        ("chipwise-trig", "standard_transcendental_calls_only_shrink"),
    ]:
        assert expected in tests
    assert not tests & set(slow_tests())


def test_nextest_command_builds_the_workspace_and_selects_only_contracts():
    command = rust_command([("chipwise-cam", "a")], True)
    assert "--workspace" in command
    assert command[-2:] == ["-E", "(package(chipwise-cam) & test(/(^|::)a$/))"]


def test_slow_gate_tests_reads_nextest_junit(tmp_path):
    junit = tmp_path / "junit.xml"
    junit.write_text(
        '<testsuites><testsuite name="chipwise-cam::flip">'
        '<testcase classname="chipwise-cam::flip" name="m::slow_one" time="241.5"/>'
        '<testcase classname="chipwise-cam::flip" name="m::fast_one" time="2.0"/>'
        '</testsuite></testsuites>')
    assert slow_gate_tests(junit) == [(241.5, "chipwise-cam", "slow_one")]
    assert slow_gate_tests(tmp_path / "missing.xml") == []
