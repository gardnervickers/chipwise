"""Preflight finds golden, ratchet and kind-list tests by scanning sources."""

from scripts.preflight import BUILD_OUTPUT, contract_tests, path_includes, rust_command, scope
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
        ("chipwise-cam", "kind_literals_outside_strategy_specs_stay_within_their_file_allowance"),
        ("chipwise-cam-server", "display_capture_matches_the_golden"),
        ("chipwise-cam-server", "operation_kinds_match_the_workbench_fixture"),
        ("chipwise-cam-server", "every_client_kind_resolves_to_its_strategy_and_display_id"),
        ("chipwise-cam-server", "every_strategy_setting_maps_to_its_native_key_and_accepts_its_default"),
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


def test_scoped_command_builds_only_the_named_crates():
    tests = [("chipwise-cam", "a"), ("chipwise-post", "b")]
    command = rust_command(tests, True, ["chipwise-cam", "chipwise-geom"])
    assert "--workspace" not in command
    assert command[command.index("-p"):command.index("-p") + 4] == ["-p", "chipwise-cam", "-p", "chipwise-geom"]
    assert command[-2:] == ["-E", "(package(chipwise-cam) & test(/(^|::)a$/))"]
    # A crate without a contract test is still built.
    assert rust_command(tests, True, ["chipwise-geom"])[-3:] == ["-p", "chipwise-geom", "--no-run"]
    assert rust_command(tests, False, ["chipwise-geom"])[-4:] == ["-p", "chipwise-geom", "--tests", "--no-run"]


def test_scope_follows_the_kind_of_file_that_changed():
    workspace = lambda changed, **more: scope(changed, **more)[0] is None  # noqa: E731
    # Nothing a Rust test reads or a Rust build compiles.
    assert scope({"AGENTS.md", "docs/research/note.md", "tests/test_preflight.py", "scripts/preflight.py",
                  "scripts/slow-tests.allow.json", "scripts/release-oracles.txt"})[0] == []
    # Test sources reach their own crate.
    assert scope({"crates/chipwise-post/tests/tcp/timing.rs", "README.md"})[0] == ["chipwise-post"]
    # A product change can move a golden it never touches.
    assert workspace({"crates/chipwise-cam/src/job.rs"})
    assert workspace({"crates/chipwise-cam/src/job/tests.rs"})
    # Fixtures and goldens are read across crates; build files and the web sources reach everything.
    assert workspace({"crates/chipwise-report/tests/fixtures/real-mold/mold.ngc"})
    assert workspace({"cam/fixtures/coupons/pocket.step"})
    assert workspace({"Cargo.lock"})
    assert workspace({"cam/lab/lib/viewport.js"})
    assert workspace({"crates/chipwise-gcode/CONTRACT.md"})
    assert workspace({"tests/fixtures/native-face-apply-normalization.json"})
    # Unknown changes take the whole workspace.
    assert workspace(None)


def test_target_directories_left_in_a_build_tree_are_not_part_of_the_change():
    assert BUILD_OUTPUT.match("target-m4prof/.rustc_info.json")
    assert BUILD_OUTPUT.match("target/ci/deps/api.d")
    assert not BUILD_OUTPUT.match("crates/chipwise-cam/tests/target/case.rs")
    assert not BUILD_OUTPUT.match("targets.md")


def test_scope_adds_the_crates_named_on_changed_slow_list_lines():
    packages, _ = scope({"scripts/slow-tests.txt", "crates/chipwise-cam/tests/flip.rs"},
                        slow_packages={"chipwise-cam-server"})
    assert packages == ["chipwise-cam", "chipwise-cam-server"]
    assert scope({"scripts/slow-tests.txt"})[0] == []


def test_scope_follows_path_includes_into_other_crates(tmp_path):
    def write(path, text):
        file = tmp_path / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text)

    write("crates/chipwise-a/tests/support/shared.rs", "pub fn helper() {}")
    write("crates/chipwise-a/tests/other.rs", "#[test] fn t() {}")
    write("crates/chipwise-b/tests/uses.rs", '#[path = "../../chipwise-a/tests/support/shared.rs"]\nmod shared;')
    write("crates/chipwise-c/src/lib.rs",
          '#[cfg(test)]\n#[allow(dead_code)]\n#[path = "../tests/unit/cases.rs"]\nmod cases;')
    write("crates/chipwise-d/src/lib.rs",
          '#[cfg(test)]\nuse std::fmt;\n#[path = "../tests/replay/mod.rs"]\nmod replay;')
    includes = path_includes(tmp_path)
    assert sorted(includes, key=str) == [
        ("crates/chipwise-a/tests/support", "chipwise-b"),
        ("crates/chipwise-c/tests/unit", "chipwise-c"),
        ("crates/chipwise-d/tests/replay", None),
    ]
    # The shared file, and the child modules beside it, reach the including crate.
    assert scope({"crates/chipwise-a/tests/support/shared.rs"}, includes=includes)[0] == ["chipwise-a", "chipwise-b"]
    assert scope({"crates/chipwise-a/tests/support/shared/more.rs"}, includes=includes)[0] == ["chipwise-a", "chipwise-b"]
    assert scope({"crates/chipwise-a/tests/other.rs"}, includes=includes)[0] == ["chipwise-a"]
    assert scope({"crates/chipwise-c/tests/unit/cases.rs"}, includes=includes)[0] == ["chipwise-c"]
    # Included from src/ without a test guard: it may be product code.
    assert scope({"crates/chipwise-d/tests/replay/mod.rs"}, includes=includes)[0] is None


def test_slow_gate_tests_reads_nextest_junit(tmp_path):
    junit = tmp_path / "junit.xml"
    junit.write_text(
        '<testsuites><testsuite name="chipwise-cam::flip">'
        '<testcase classname="chipwise-cam::flip" name="m::slow_one" time="241.5"/>'
        '<testcase classname="chipwise-cam::flip" name="m::fast_one" time="2.0"/>'
        '</testsuite></testsuites>')
    assert slow_gate_tests(junit) == [(241.5, "chipwise-cam", "slow_one")]
    assert slow_gate_tests(tmp_path / "missing.xml") == []
