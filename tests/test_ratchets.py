"""The handoff ratchet check finds every allowance ratchet by scanning sources."""

from scripts.ratchets import node_ratchets, rust_command, rust_ratchets


def test_ratchets_cover_every_allowance_file():
    assert set(rust_ratchets()) >= {
        ("chipwise-cam", "operation_kind_literals"),
        ("chipwise-cam", "stock_model_names"),
        ("chipwise-cam-server", "draft_setting_literals"),
        ("chipwise-camcore", "private_stock_models"),
        ("chipwise-trig", "std_trig_calls"),
    }
    assert set(node_ratchets()) >= {
        "cam/web-next/tests/operation-literals.test.mjs",
        "cam/workbench/tests/literals.test.mjs",
    }


def test_only_the_ratchet_binaries_are_built():
    command = rust_command([("a", "one"), ("b", "two"), ("a", "three")], nextest=True)
    assert command[:3] == ["cargo", "nextest", "run"]
    assert command[-10:] == ["-p", "a", "-p", "b", "--test", "one", "--test", "two", "--test", "three"]
    assert "--workspace" not in command
