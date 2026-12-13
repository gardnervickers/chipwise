"""bench_compare pairs qualified observations and refuses comparisons it cannot stand behind."""
import json

from scripts.bench_compare import main

ROUGH = "part,method,machine,stepdown_mm,fine_mm,pitch_mm,status,released,gouge,collisions,excess,machine_s"
ROUGH_ARGS = ["--key", "part,machine,stepdown_mm,fine_mm,pitch_mm", "--metric", "machine_s",
              "--base", "method=adaptive", "--cand", "method=trochoid",
              "--require", "status=ok|complete", "--require", "released=True",
              "--require", "gouge=0", "--require", "collisions=0", "--require", "excess<=0"]
FINISH = "region,style,degrees,pitch_mm,qualified,missed,material,cuts,nc_prefix_sha256,peak_um,total_s"
FINISH_ARGS = ["--key", "region,degrees,pitch_mm", "--metric", "total_s",
               "--require", "qualified=True", "--require", "missed=0",
               "--same", "material,cuts,nc_prefix_sha256", "--no-increase", "peak_um"]
EDIT = "part,edit,engine,focus_ms,plan_ms,verify_ms,post_ms,files,round,position"
EDIT_ARGS = ["--key", "part,edit", "--round", "round", "--metric", "through=plan_ms+verify_ms+post_ms",
             "--same", "files"]


def write(path, header, rows):
    path.write_text("\n".join([header, *rows]) + "\n")
    return str(path)


def run(capsys, *argv):
    code = main([str(a) for a in argv])
    out = capsys.readouterr()
    return code, out.out, out.err


def test_roughing_long_csv_claims_a_speedup_only_with_equal_setup(tmp_path, capsys):
    path = write(tmp_path / "rough.csv", ROUGH, [
        "pocket,adaptive,mill,1.0,0.5,2,ok,True,0,0,0,100",
        "pocket,trochoid,mill,1,0.50,2,complete,true,0,0,0.0,80",
        "boss,adaptive,mill,2,0.5,2,ok,True,0,0,0,50",
        "boss,trochoid,mill,2,0.5,2,ok,True,0,0,0,40",
    ])
    code, out, _ = run(capsys, path, *ROUGH_ARGS)
    assert code == 0
    assert "faster 2, same 0, slower 0" in out and "verdict OK: 2 faster" in out
    assert "pocket/mill/1.0/0.5/2: 100 -> 80 delta -20 (-20.0%) n=1" in out


def test_roughing_failure_on_either_side_is_reported_and_blocks_the_claim(tmp_path, capsys):
    path = write(tmp_path / "rough.csv", ROUGH, [
        "pocket,adaptive,mill,1,0.5,2,ok,True,0,0,0,100",
        "pocket,trochoid,mill,1,0.5,2,ok,True,1,0,0,10",
        "boss,adaptive,mill,2,0.5,2,failed,False,0,0,0,",
        "boss,trochoid,mill,2,0.5,2,ok,True,0,0,0,40",
    ])
    code, out, _ = run(capsys, path, *ROUGH_ARGS)
    assert code == 1
    assert "FAILED pocket/mill/1/0.5/2: cand: gouge=0 (gouge='1')" in out
    assert "FAILED boss/mill/2/0.5/2: base: status=ok|complete (status='failed') (+1 more)" in out
    assert "failed 2" in out and "no speedup claimed" in out


def test_different_setup_is_unmatched_not_compared(tmp_path, capsys):
    path = write(tmp_path / "rough.csv", ROUGH, [
        "pocket,adaptive,mill,1,0.5,2,ok,True,0,0,0,100",
        "pocket,trochoid,mill,1.5,0.5,2,ok,True,0,0,0,10",
    ])
    code, out, _ = run(capsys, path, *ROUGH_ARGS)
    assert code == 2
    assert "UNMATCHED pocket/mill/1/0.5/2: no cand row" in out
    assert "UNMATCHED pocket/mill/1.5/0.5/2: no base row" in out and "verdict BROKEN" in out


def test_finishing_files_need_equal_evidence_and_no_worse_quality(tmp_path, capsys):
    base = write(tmp_path / "prepared.csv", FINISH, [
        "floor,Blend,0,0.2,True,0,12.5,40,abc,3,10",
        "wall,Blend,45,0.2,True,0,8,30,def,3,10",
        "rim,Blend,90,0.1,True,0,1,9,aaa,3,10",
    ])
    cand = write(tmp_path / "walk.csv", FINISH, [
        "floor,WalkBlend,0,0.2,True,0,12.5,41,abc,3,5",
        "wall,WalkBlend,45,0.2,True,0,8,30,def,4,5",
        "rim,WalkBlend,90,0.1,True,0,1,9,aaa,2,9.9",
    ])
    code, out, _ = run(capsys, base, cand, *FINISH_ARGS)
    assert code == 1
    assert "DIFFERS floor/0/0.2: cuts '40' vs '41'" in out
    assert "WORSE wall/45/0.2: peak_um 3 -> 4" in out
    assert "same   rim/90/0.1" in out and "faster 0, same 1, slower 0" in out


def test_interactive_rounds_pair_by_round_ignoring_position(tmp_path, capsys):
    rows = []
    for rnd, (fresh, session) in enumerate([((10, 1, 1), (20, 1, 1)), ((12, 1, 1), (13, 1, 1)),
                                            ((11, 1, 1), (30, 1, 1))]):
        first, second = (("fresh", fresh), ("session", session))[::1 if rnd % 2 else -1]
        for position, (engine, (plan, verify, post)) in enumerate((first, second)):
            rows.append(f"tall,angle,{engine},1,{plan},{verify},{post},2,{rnd},{position}")
    path = write(tmp_path / "edit.csv", EDIT, rows)
    code, out, _ = run(capsys, path, *EDIT_ARGS, "--base", "engine=fresh", "--cand", "engine=session",
                       "--json", tmp_path / "e.json")
    assert code == 1
    # Medians 13 -> 22, median of paired deltas (10, 1, 19) is 10.
    assert "slower tall/angle: 13 -> 22 delta +10 (+76.9%) n=3" in out
    evidence = json.loads((tmp_path / "e.json").read_text())
    assert [p["round"] for p in evidence["cases"][0]["pairs"]] == ["0", "1", "2"]


def test_interactive_two_files_report_a_missing_round(tmp_path, capsys):
    base = write(tmp_path / "main.csv", EDIT, ["a,noop,session,1,5,1,1,2,0,0", "a,noop,session,1,5,1,1,2,1,0"])
    cand = write(tmp_path / "cand.csv", EDIT, ["a,noop,session,1,4,1,1,2,0,0"])
    code, out, _ = run(capsys, base, cand, *EDIT_ARGS, "--where", "engine=session")
    assert code == 2 and "UNMATCHED a/noop/1: no cand row" in out


def test_repeats_without_round_are_ambiguous(tmp_path, capsys):
    base = write(tmp_path / "main.csv", EDIT, ["a,noop,session,1,5,1,1,2,0,0", "a,noop,session,1,6,1,1,2,1,0"])
    cand = write(tmp_path / "cand.csv", EDIT, ["a,noop,session,1,4,1,1,2,0,0"])
    code, out, _ = run(capsys, base, cand, "--key", "part,edit", "--metric", "plan_ms")
    assert code == 2 and "AMBIGUOUS" in out and "--round" in out


def test_nonfinite_and_blank_phases_are_invalid(tmp_path, capsys):
    base = write(tmp_path / "main.csv", EDIT, ["a,noop,session,1,5,1,1,2,0,0", "b,noop,session,1,5,1,1,2,0,0"])
    cand = write(tmp_path / "cand.csv", EDIT, ["a,noop,session,1,nan,1,1,2,0,0", "b,noop,session,1,5,,1,2,0,0"])
    code, out, _ = run(capsys, base, cand, *EDIT_ARGS)
    assert code == 2 and "invalid 2" in out and "plan_ms='nan'" in out


def test_zero_baseline_is_judged_by_absolute_change(tmp_path, capsys):
    base = write(tmp_path / "main.csv", "case,t", ["a,0", "b,0"])
    cand = write(tmp_path / "cand.csv", "case,t", ["a,0", "b,0.5"])
    code, out, _ = run(capsys, base, cand, "--key", "case", "--metric", "t")
    assert code == 1 and "slower b: 0 -> 0.5 delta +0.5 (base 0)" in out and "same   a" in out
    code, out, _ = run(capsys, base, cand, "--key", "case", "--metric", "t", "--floor", "1")
    assert code == 0


def test_broken_inputs_are_refused(tmp_path, capsys):
    path = write(tmp_path / "one.csv", "case,v,t", ["a,x,1", "a,y,2"])
    assert run(capsys, path, "--key", "case", "--metric", "t")[0] == 2  # one file, no selectors
    code, _, err = run(capsys, path, "--key", "case", "--metric", "t", "--base", "v!=z", "--cand", "v=y")
    assert code == 2 and "both sides" in err
    code, _, err = run(capsys, path, "--key", "case", "--metric", "missing", "--base", "v=x", "--cand", "v=y")
    assert code == 2 and "missing columns missing" in err
    code, _, err = run(capsys, path, "--key", "case", "--metric", "t", "--base", "__import__('os')")
    assert code == 2 and "bad predicate" in err
    truncated = write(tmp_path / "cut.csv", "case,v,t", ["a,x,1", "a,y,2", "b,x,1", "b,y"])
    code, out, _ = run(capsys, truncated, "--key", "case", "--metric", "t", "--base", "v=x", "--cand", "v=y")
    assert code == 2 and "cut.csv:5: 3 columns expected" in out and "UNMATCHED b: no cand row" in out


def strict_json(text):
    def refuse(constant):
        raise ValueError(f"nonfinite {constant} in JSON")
    return json.loads(text, parse_constant=refuse)


def test_blank_or_nonfinite_key_or_round_never_qualifies(tmp_path, capsys):
    header = "case,round,t"
    base = write(tmp_path / "main.csv", header, ["a,0,10", "a,,10", "b,0,10", "nan,0,10", " ,0,10"])
    cand = write(tmp_path / "cand.csv", header, ["a,0,1", "a,,1", "b,0,1", "nan,0,1", " ,0,1"])
    code, out, _ = run(capsys, base, cand, "--key", "case", "--round", "round", "--metric", "t", "--json", "-")
    evidence = strict_json(out)
    assert code == 2 and {c["case"]: c["status"] for c in evidence["cases"]} == {"a": "invalid", "b": "faster"}
    assert len(evidence["problems"]["invalid"]) == 6 and evidence["problems"]["unmatched"] == []


def test_same_is_literal_text_and_blank_or_nonfinite_evidence_is_invalid(tmp_path, capsys):
    header = "case,digest,t"
    base = write(tmp_path / "main.csv", header, ["a,00123,10", "b,1e2,10", "c,,10", "d,nan,10", "e,0042,10"])
    cand = write(tmp_path / "cand.csv", header, ["a,123,1", "b,100,1", "c,,1", "d,nan,1", "e,0042,1"])
    code, out, _ = run(capsys, base, cand, "--key", "case", "--metric", "t", "--same", "digest", "--json", "-")
    status = {c["case"]: c["status"] for c in strict_json(out)["cases"]}
    assert code == 2 and status == {"a": "differs", "b": "differs", "c": "invalid", "d": "invalid", "e": "faster"}


def test_numeric_keys_match_exactly_beyond_float_precision(tmp_path, capsys):
    base = write(tmp_path / "main.csv", "seed,pitch,t", ["9007199254740993,0.5,10", "7,1E+2,10"])
    cand = write(tmp_path / "cand.csv", "seed,pitch,t", ["9007199254740992,0.50,1", "7,100.0,1"])
    code, out, _ = run(capsys, base, cand, "--key", "seed,pitch", "--metric", "t")
    assert code == 2 and "faster 1" in out
    assert "UNMATCHED 9007199254740993/0.5: no cand row" in out
    assert "UNMATCHED 9007199254740992/0.50: no base row" in out


def test_malformed_and_overflowing_metrics_fail_closed(tmp_path, capsys):
    header = "case,a,b"
    base = write(tmp_path / "main.csv", header, ["x,1e308,1e308", "y,1e999,0", "z,1.5e308,0",
                                                 "w,0x10,0", "v,1_0,0", "ok,2,0"])
    cand = write(tmp_path / "cand.csv", header, ["x,1,0", "y,1,0", "z,-1.5e308,0", "w,1,0", "v,1,0", "ok,1,0"])
    code, out, _ = run(capsys, base, cand, "--key", "case", "--metric", "s=a+b", "--json", "-")
    evidence = strict_json(out)
    status = {c["case"]: c["status"] for c in evidence["cases"]}
    assert code == 2 and status == {"x": "invalid", "y": "invalid", "z": "invalid", "w": "invalid",
                                    "v": "invalid", "ok": "faster"}
    assert any("sum overflows" in p for p in evidence["problems"]["invalid"])
    assert any("overflow" in p and p.startswith("z:") for p in evidence["problems"]["invalid"])


def test_a_bad_round_blocks_the_speedup_of_the_whole_case(tmp_path, capsys):
    header = "case,round,t"
    base = write(tmp_path / "main.csv", header, ["a,0,10", "a,1,10", "b,0,10", "b,0,11", "c,0,10", "c,1,10"])
    cand = write(tmp_path / "cand.csv", header, ["a,0,1", "b,0,1", "c,0,1", "c,1,x"])
    code, out, _ = run(capsys, base, cand, "--key", "case", "--round", "round", "--metric", "t", "--json", "-")
    status = {c["case"]: c["status"] for c in strict_json(out)["cases"]}
    assert code == 2 and status == {"a": "unmatched", "b": "ambiguous", "c": "invalid"}


def test_repeats_catch_a_round_missing_from_both_sides(tmp_path, capsys):
    header = "case,round,t"
    base = write(tmp_path / "main.csv", header, ["a,0,10", "a,2,10", "b,0,10", "b,1,10", "b,2,10"])
    cand = write(tmp_path / "cand.csv", header, ["a,0,1", "a,2,1", "b,0,1", "b,1,1", "b,2,1"])
    argv = [base, cand, "--key", "case", "--round", "round", "--metric", "t"]
    assert run(capsys, *argv)[0] == 0
    code, out, _ = run(capsys, *argv, "--repeats", "3")
    assert code == 2 and "REPEATS a: base 2, cand 2 rounds, 3 expected" in out and "faster 1" in out
    code, _, err = run(capsys, base, cand, "--key", "case", "--metric", "t", "--repeats", "3")
    assert code == 2 and "--repeats needs --round" in err


def test_default_output_stays_short_and_json_keeps_everything(tmp_path, capsys):
    header = "case,t"
    base = write(tmp_path / "main.csv", header, [f"c{i},{100 + i}" for i in range(60)])
    cand = write(tmp_path / "cand.csv", header, [f"c{i},{100 + i * (1 if i % 7 else 1.5)}" for i in range(60)])
    code, out, _ = run(capsys, base, cand, "--key", "case", "--metric", "t")
    assert code == 1 and len(out.encode()) < 1024
    assert "worst 3 and best 3 of 60" in out and out.index("slower c56") < out.index("same   c")
    code, out, _ = run(capsys, base, cand, "--key", "case", "--metric", "t", "--json", "-")
    evidence = json.loads(out)
    assert len(evidence["cases"]) == 60 and evidence["exit"] == 1
    assert all({"base_row", "cand_row", "base", "cand"} <= set(p) for c in evidence["cases"] for p in c["pairs"])
