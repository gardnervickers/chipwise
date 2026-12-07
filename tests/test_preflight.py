"""Preflight finds golden, ratchet and kind-list tests by scanning sources."""

from scripts.preflight import contract_tests, rust_command
from scripts.preflight import test_bodies as bodies_in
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


def test_test_bodies_stop_at_the_closing_brace_and_at_the_next_test():
    source = '''
        #[test]
        fn nested() { if a { b() } }
        fn helper() { specs() }
        #[test]
        fn open_brace_in_a_string() { say("{"); }
        #[test]
        #[ignore]
        fn skipped() { specs() }
        #[test]
        fn last() { c() }
    '''
    bodies = dict(bodies_in(source))
    assert list(bodies) == ["nested", "open_brace_in_a_string", "last"]
    assert bodies["nested"].strip() == ") { if a { b() } }"
    assert "specs()" not in bodies["nested"] + bodies["open_brace_in_a_string"]
    assert bodies["last"].strip() == ") { c() }"


def test_contract_tests_cover_the_tests_that_list_the_toolpath_kinds():
    tests = set(contract_tests())
    for expected in [
        ("chipwise-cam", "native_and_ui_kinds_are_unique"),
        ("chipwise-cam", "production_registry_preserves_kind_order_and_planner_families"),
        ("chipwise-cam", "specs_match_their_library_rows"),
        ("chipwise-cam-server", "every_toolpath_kind_has_picker_info"),
        ("chipwise-cam-server", "unsupported_kind_is_named_and_engine_routes_are_gone"),
    ]:
        assert expected in tests


def test_kind_lists_are_matched_per_test_not_per_file(tmp_path):
    source = tmp_path / "crates/chipwise-demo/src/lib.rs"
    source.parent.mkdir(parents=True)
    source.write_text('''
        #[test]
        fn lists_the_kinds() { assert_eq!(specs().len(), 2); }
        #[tokio::test]
        async fn reads_the_manifest() { get("/api/workbench")["toolpathKinds"]; }
        #[test]
        fn plans_a_job() { plan(sample()); }
        #[tokio::test]
        async fn reads_the_manifest_then_plans() { get("/api/manifest")["toolpathKinds"]; job.plan(1).await; }
    ''')
    assert contract_tests(tmp_path) == [("chipwise-demo", "lists_the_kinds"), ("chipwise-demo", "reads_the_manifest")]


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
