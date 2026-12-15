"""Small motion and removal controls for the offline trial utility."""
import math

import pytest

np = pytest.importorskip("numpy", reason="Motion reviews use nix develop .#trials")
from motion_review import assess_setup  # noqa: E402


def move(points, start=0., duration=None, *, role="cut", tool=4, op=0,
         density=1., line=23):
    points = np.asarray(points, dtype=float)
    if points.ndim == 1:
        points = np.column_stack([points, points * 0, points * 0])
    lengths = np.linalg.norm(np.diff(points, axis=0), axis=1)
    volume = lengths * density
    times = lengths.cumsum() if duration is None else np.linspace(
        0., duration, len(points))[1:]
    return {"op": op, "line": line, "role": role, "tool": tool,
            "rapid": role == "rapid", "diameter": 2.,
            "start": [start, *points[0]],
            "spans": [[start + t, *p, v/3, v/3, v/3] for t, p, v in
                      zip(times, points[1:], volume)]}


def report(*moves, pitch=.1, seconds=None, turn=60.):
    result = assess_setup({
        "program": "test", "pitch": [pitch] * 3, "id": "setup",
        "ops": [{"id": "a", "name": "A"}, {"id": "b", "name": "B"}],
        "seconds": seconds or moves[-1]["spans"][-1][0],
        "moves": moves, "timing": "test"
    }, turn)
    assert sum(result[k] for k in ("rapid_s", "link_s", "removing_s",
               "no_removal_s", "unresolved_s", "other_s")) == pytest.approx(result["seconds"])
    return result


def test_two_ribs_in_one_block_and_time_outside_the_programmed_moves():
    # Two isolated strips of stock on an otherwise empty traverse. Only the
    # second is slow. There is a pause before and after the decoded motion.
    m = move(np.linspace(0, 4, 81), start=2., density=[1.] * 20 + [0.] * 40 + [1.] * 20)
    for row in m["spans"]:
        row[0] += max(0., (row[0] - 5.) * 3.)
    r = report(m, seconds=10.)
    assert r["mm3"] == pytest.approx(2.)
    assert r["runs"] == r["strict_runs"] == 2
    assert r["removing_pct"] == pytest.approx(50.)
    assert r["operations"][0]["removing_pct"] == pytest.approx(500/7)
    assert r["other_s"] == pytest.approx(3.)
    assert r["time_weighted_median_s"] == pytest.approx(4.)
    assert r["no_removal_s"] == pytest.approx(2.)


def test_bridge_only_one_empty_window_and_never_count_gap_seconds():
    x = np.linspace(0, 4, 81)
    densities = np.ones(80)
    densities[20:22] = 0.
    densities[42:46] = 0.
    r = report(move(x, density=densities))
    assert (r["runs"], r["strict_runs"]) == (2, 3)
    assert r["removing_s"] == pytest.approx(3.7)
    assert r["longest_run_s"] == pytest.approx(2.)
    assert r["no_removal_s"] == pytest.approx(.3)


def test_block_boundaries_and_line_numbers_are_irrelevant():
    x = np.linspace(0, 5, 101)
    one = report(move(x))
    many = report(*(move(x[i:i+11], start=x[i], line=i % 3) for i in range(0, 100, 10)))
    for key in ("removing_s", "mm3", "runs", "strict_runs", "corners", "reversals"):
        assert one[key] == pytest.approx(many[key])
    assert many["runs"] == 1


@pytest.mark.parametrize("turn", [90, 180])
def test_sharp_feed_changes_split_when_both_sides_remove_stock(turn):
    # Equal NC line numbers include both strokes. Rotate the exercise away
    # from part XY and translate it without changing the answer.
    unit = np.array([1., 2., -2.]) / 3.
    heading = -unit if turn == 180 else np.array([0., 1., 1.])/math.sqrt(2)
    v = np.array([-2., 19., 7.])
    for speed in (1., 5.):
        r = report(move(np.linspace(v - 2*unit, v, 61), duration=2/speed),
                   move(np.linspace(v, v + heading*2, 83), start=2/speed, duration=2/speed))
        assert r["runs"] == r["strict_runs"] == 2
        assert r["retraces"] == 0
        event, = r["operations"][0]["turns"]
        assert event["xyz"] == pytest.approx(v)
        assert event["kind"] == ("reversal" if turn == 180 else "corner")
        assert event["degrees"] == pytest.approx(turn)
        assert event["turn_s"] == pytest.approx(.5/speed)


@pytest.mark.parametrize("n", [48, 193])
def test_tight_smooth_hook_remains_one_path(n):
    # 225 degrees in less than half the diameter. The heading turns more
    # than 60 degrees over one D/8 chord on this smooth curve.
    a = np.linspace(0., math.radians(225), n)
    p = .2 * np.column_stack([np.cos(a), np.sin(a), a * 0])
    r = report(move(p), pitch=.05)
    assert r["runs"] == r["rounded_bends"] == 1
    assert r["reversals"] == r["corners"] == r["retraces"] == 0


def test_inbound_reach_with_a_dry_return_never_borrows_its_own_evidence():
    # The reversal deliberately falls in the middle of a stock window.
    r = report(move(np.linspace(0, 2.05, 42)),
               move(np.linspace(2.05, 0, 42), start=2.05, density=0.))
    assert r["runs"] == 1
    assert r["reversals"] == r["retraces"] == 0
    event, = r["operations"][0]["turns"]
    assert not event["in_cut"]
    assert event["inbound_mm3"] == pytest.approx(1.)
    assert event["outbound_mm3"] == 0
    assert not event["review_retrace"]


@pytest.mark.parametrize("role", ["cut", "ramp", "lead", None])
def test_dry_hook_needs_two_cut_legs_to_nominate_for_review(role):
    r = report(move(np.linspace(0, 2, 41), role=role, density=0.),
               move(np.linspace(2, 0, 41), start=2., density=0.))
    assert r["runs"] == r["reversals"] == 0
    assert r["retraces"] == (1 if role == "cut" else 0)
    if role == "cut":
        event, = r["operations"][0]["turns"]
        assert event["context"] == "dry return"
        assert event["both_legs_s"] == pytest.approx(2.)


def test_ramp_reversal_counts_as_a_break_but_keeps_its_purpose():
    r = report(move(np.linspace(0, 3, 61), role="ramp"),
               move(np.linspace(3, 0, 61), start=3.))
    event, = r["operations"][0]["turns"]
    assert event["context"] == "entry or exit"
    assert r["reversals"] == r["entry_exit_turns"] == 1
    assert r["runs"] == 2
    assert r["retraces"] == 0


def test_turn_threshold_changes_continuity_without_altering_duty_cycle():
    a = move(np.linspace([-1.05, 0., 0.], [0., 0., 0.], 22))
    b = move(np.linspace([0., 0., 0.], [0., 1.05, 0.], 22), start=1.05)
    sharp = report(a, b)
    tolerant = report(a, b, turn=115.)
    assert sharp["runs"] == 2 and tolerant["runs"] == 1
    assert sharp["removing_s"] == tolerant["removing_s"]
    for row in b["spans"]:
        row[4:] = [0.] * 3
    assert report(a, b)["removing_s"] == report(a, b, turn=115.)["removing_s"]


@pytest.mark.parametrize("change", [{"tool": 5}, {"op": 1}, {"op": None}])
def test_a_new_tool_or_operation_starts_a_fresh_run(change):
    r = report(move(np.linspace(0, 1, 21)), move(np.linspace(1, 2, 21), start=1., **change))
    assert r["runs"] == r["strict_runs"] == 2
    assert r["longest_run_s"] == pytest.approx(1.)


@pytest.mark.parametrize("role", ["rapid", "link", "retract"])
def test_explicit_noncut_move_breaks_even_a_very_short_gap(role):
    r = report(move(np.linspace(0, 1, 21)),
               move([1., 1.01], start=1., role=role, density=0.),
               move(np.linspace(1.01, 2, 21), start=1.01))
    assert r["runs"] == 2
    with pytest.raises(ValueError, match="non-cutting"):
        report(move([0., .05], role=role))


def test_missing_tool_and_stationary_tip_are_unresolved():
    a = move(np.linspace(0, 1, 21))
    b = move([1., 1.], start=1., duration=.2)
    c = move(np.linspace(1, 2, 21), start=1.2, tool=None, density=0.)
    d = move(np.linspace(2, 3, 21), start=2.2)
    r = report(a, b, c, d)
    assert r["unresolved_s"] == pytest.approx(1.2)
    assert r["runs"] == 2
    assert r["removing_s"] == pytest.approx(2.)


def test_invalid_time_and_incomplete_replay():
    assert assess_setup({"id": "a", "skip": "incomplete"}, 60.) == {"id": "a", "skip": "incomplete"}
    m = move([0, .02, .04, .06])
    m["spans"][0][0] = .05
    with pytest.raises(ValueError, match="clock"):
        report(m)
