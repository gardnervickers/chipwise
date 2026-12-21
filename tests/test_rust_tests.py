"""Exercise Rust test tier selection without calling Cargo."""

from scripts.rust_tests import commands, inventory_problems, release_oracles, slow_filter, slow_tests
from scripts.rust_tests import test_declarations as declarations_in


def test_the_slow_list_and_release_oracles_name_registered_tests():
    assert slow_tests() and release_oracles()
    assert inventory_problems() == []


def test_declarations_read_async_pub_and_stacked_attributes():
    source = '''
        #[test]
        fn plain() {}
        #[tokio::test(flavor = "multi_thread")]
        #[ignore = "release oracle: a [bracketed] note"]
        async fn served() {}
        #[ignore]
        #[test]
        // Comments can sit between attributes.
        #[cfg(target_arch = "x86_64")]
        /* Comments can also sit before the declaration. */
        pub(crate) async fn gated() {}
        // #[test] fn commented_line() {}
        /*
        #[test]
        fn commented_block() {}
        */
        fn helper() {}
    '''
    assert [(name, ignored) for name, ignored, _ in declarations_in(source)] == [
        ("plain", None), ("served", "release oracle: a [bracketed] note"), ("gated", "")]


def write_crate(root, package, files):
    for name, source in files.items():
        path = root / "crates" / package / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(source)


def test_inventory_problems_name_each_way_an_entry_goes_stale(tmp_path):
    write_crate(tmp_path, "chipwise-demo", {
        "src/lib.rs": '''
            #[tokio::test]
            #[ignore = "release oracle: whole part"]
            async fn full_part() {}
            #[test]
            #[ignore = "slow"]
            fn parked() {}
            #[test]
            fn coupon() {}
            fn not_a_test() {}
        ''',
        "tests/twice.rs": "#[test]\nfn coupon() {}\n",
        "target/debug/build/stale.rs": "#[test]\nfn renamed_away() {}\n",
    })
    assert inventory_problems(tmp_path, slow=[], oracles=[("chipwise-demo", "full_part")]) == []
    problems = inventory_problems(tmp_path, slow=[
        ("chipwise-demo", "parked"), ("chipwise-demo", "coupon"), ("chipwise-demo", "not_a_test"),
        ("chipwise-demo", "full_part"),
    ], oracles=[
        ("chipwise-demo", "full_part"), ("chipwise-demo", "parked"), ("chipwise-demo", "renamed_away"),
        ("chipwise-demo", "renamed_away"),
    ])
    assert problems == [
        "slow-tests.txt: chipwise-demo parked is #[ignore]d in crates/chipwise-demo/src/lib.rs, so no tier runs it",
        "slow-tests.txt: chipwise-demo coupon names crates/chipwise-demo/src/lib.rs, "
        "crates/chipwise-demo/tests/twice.rs, not one test",
        "slow-tests.txt: chipwise-demo not_a_test names no test function, not one test",
        "slow-tests.txt: chipwise-demo full_part is #[ignore]d in crates/chipwise-demo/src/lib.rs, so no tier runs it",
        "release-oracles.txt: chipwise-demo renamed_away is listed twice",
        'release-oracles.txt: chipwise-demo parked in crates/chipwise-demo/src/lib.rs '
        'lacks #[ignore = "release oracle: ..."]',
        "release-oracles.txt: chipwise-demo renamed_away names no test function, not one test",
        "release-oracles.txt: chipwise-demo renamed_away names no test function, not one test",
        "release-oracles.txt: chipwise-demo full_part is also a slow test",
        "release-oracles.txt: chipwise-demo parked is also a slow test",
    ]


def test_gate_excludes_and_slow_selects_the_same_filterset(monkeypatch):
    monkeypatch.delenv("CHIPWISE_TEST_JOBS", raising=False)
    monkeypatch.setenv("RUST_TEST_THREADS", "8")
    tests = [("chipwise-cam", "a"), ("chipwise-gate", "b")]
    expression = slow_filter(tests)
    assert expression == "(package(chipwise-cam) & test(/(^|::)a$/)) | (package(chipwise-gate) & test(/(^|::)b$/))"
    gate = commands(["--workspace"], "gate", True, tests)
    slow = commands(["--workspace"], "slow", True, tests)
    assert gate[0][-2:] == ("-E", f"not ({expression})")
    assert slow[0][-3:] == ("-E", expression, "--no-tests=pass")
    assert slow[0][slow[0].index("--profile") + 1] == "slow"
    assert slow[0][slow[0].index("--test-threads") + 1] == "4"
    assert gate[1] == ("cargo", "test", "--locked", "--profile", "ci", "--doc", "--workspace")
    assert len(slow) == 1


def test_explicit_nextest_jobs_and_prebuilt_gate_keep_the_same_filter(monkeypatch, tmp_path):
    monkeypatch.setenv("RUST_TEST_THREADS", "2")
    monkeypatch.setenv("CHIPWISE_TEST_JOBS", "8")
    tests = [("chipwise-cam-server", "authored_mold")]
    gate, doctests = commands(["--workspace"], "gate", True, tests)
    reused, reused_doctests = commands(["--workspace"], "gate", True, tests,
                                       build_metadata=tmp_path)
    assert gate[:7] == reused[:7] == (
        "cargo", "nextest", "run", "--profile", "ci", "--test-threads", "8")
    assert reused[7:-2] == (
        "--cargo-metadata", str(tmp_path / "cargo.json"),
        "--binaries-metadata", str(tmp_path / "binaries.json"))
    assert gate[-2:] == reused[-2:]
    assert doctests == reused_doctests


def test_gate_without_nextest_skips_slow_tests_by_name():
    assert commands(["-p", "chipwise-cam"], "gate", False, [("chipwise-cam", "a")]) == [
        ("cargo", "test", "--locked", "--profile", "ci", "-p", "chipwise-cam", "--", "--skip", "a")]


def test_the_slow_tier_also_runs_the_release_oracles_and_the_gate_does_not():
    tests = [("chipwise-cam", "a")]
    oracles = [("chipwise-contact", "full_count")]
    slow = commands(["--workspace"], "slow", True, tests, oracles)
    assert len(slow) == 2
    assert slow[1][-5:] == ("--run-ignored", "ignored-only", "-E", slow_filter(oracles), "--no-tests=pass")
    assert slow[1][slow[1].index("--profile") + 1] == "slow"
    everything = commands(["--workspace"], "all", True, tests, oracles)
    assert everything[1][-5:] == slow[1][-5:]
    gate = commands(["--workspace"], "gate", True, tests, oracles)
    assert all("--run-ignored" not in command for command in gate)
