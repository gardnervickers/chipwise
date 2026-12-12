//! Reuse a complete set of measured candidates for selection experiments.
use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    part: String,
    step_sha256: String,
    tool: String,
    target_mm: f64,
    geometry: Vec<Frame>,
    outcomes: Vec<Outcome>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Outcome {
    frame: Frame,
    reserve: bool,
    estimate_s: f64,
    machine_s: f64,
    peak_mm: Option<f64>,
    bracket_fraction: Option<f64>,
    sweep_fraction: f64,
    gouge_mm: f64,
    excess_area_mm2: f64,
}

pub(super) fn capture() -> Result<(), Box<dyn Error>> {
    for (name, bytes, coupon) in geometry::fixtures() {
        let part = Part::from_step(bytes)?;
        for target_mm in [0.005, 0.010] {
            for tool in ["bm3", "bm6"] {
                let record =
                    search::evaluate(&part, tool, target_mm, search::Policy::Exhaustive, coupon);
                let mut outcomes = vec![];
                for entry in record["attempts"].as_array().ok_or("missing attempts")? {
                    if let Some(err) = entry.get("error") {
                        return Err(format!("{name}: {err}").into());
                    }
                    let grids = entry["grids"]
                        .as_array()
                        .filter(|g| g.len() == 2)
                        .ok_or("missing measurement grids")?;
                    let worst = |key: &str| -> Result<f64, Box<dyn Error>> {
                        let a = grids[0][key].as_f64().ok_or("missing grid value")?;
                        Ok(a.max(grids[1][key].as_f64().ok_or("missing grid value")?))
                    };
                    outcomes.push(Outcome {
                        frame: serde_json::from_value(entry["frame"].clone())?,
                        reserve: entry["reserve"].as_bool().ok_or("missing spacing")?,
                        estimate_s: entry["estimate_s"].as_f64().ok_or("missing estimate")?,
                        machine_s: entry["machine_s"].as_f64().ok_or("missing machine time")?,
                        peak_mm: entry["peak_mm"].as_f64(),
                        bracket_fraction: entry["bracket_fraction"].as_f64(),
                        sweep_fraction: entry["sweep_fraction"].as_f64().ok_or("missing sweep")?,
                        gouge_mm: worst("max_gouge_mm")?,
                        excess_area_mm2: worst("area_over_50um_mm2")?,
                    });
                }
                let case = Case {
                    part: name.into(),
                    step_sha256: format!("{:x}", Sha256::digest(bytes)),
                    tool: tool.into(),
                    target_mm,
                    geometry: geometry::candidates(&part, coupon)?,
                    outcomes,
                };
                println!("{}", serde_json::to_string(&case)?);
            }
        }
    }
    Ok(())
}

use search::{Policy, Rule};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Study {
    #[serde(default)]
    parts: Vec<String>,
    rules: BTreeMap<String, Rule>,
}

impl Case {
    fn validate(&self) -> Result<(), Box<dyn Error>> {
        let unique = |frames: &[Frame]| {
            frames
                .iter()
                .enumerate()
                .all(|(i, f)| !frames[..i].contains(f))
        };
        if self.geometry.len() != 4 || !unique(&self.geometry) || self.outcomes.len() != 12 {
            return Err("expected four geometry proposals and twelve outcomes".into());
        }
        for reserve in [false, true] {
            let frames: Vec<_> = self
                .outcomes
                .iter()
                .filter(|o| o.reserve == reserve)
                .map(|o| o.frame)
                .collect();
            if frames.len() != 6 || !unique(&frames) {
                return Err("missing or duplicate frame".into());
            }
        }
        for o in &self.outcomes {
            if !(o.estimate_s > 0.
                && o.machine_s > 0.
                && o.gouge_mm >= 0.
                && o.excess_area_mm2 >= 0.
                && o.peak_mm.is_none_or(|x| x >= 0.)
                && o.bracket_fraction.is_none_or(|x| (0.0..=1.).contains(&x))
                && (0.0..=1.).contains(&o.sweep_fraction))
            {
                return Err("invalid candidate measurements".into());
            }
        }
        Ok(())
    }

    fn replay(&self, rule: &Rule) -> Value {
        search::select(
            &self.tool,
            self.target_mm,
            rule,
            self.geometry.clone(),
            false,
            |frame, reserve| {
                let o = self
                    .outcomes
                    .iter()
                    .find(|o| o.frame == frame && o.reserve == reserve)
                    .ok_or("missing outcome")?;
                Ok((o.estimate_s, move || {
                    let pass = direction::passes(
                        o.peak_mm,
                        o.bracket_fraction,
                        Some(o.sweep_fraction),
                        o.gouge_mm == 0. && o.excess_area_mm2 == 0.,
                        self.target_mm,
                    );
                    Ok(json!({"machine_s":o.machine_s,"peak_mm":o.peak_mm,"pass":pass}))
                }))
            },
        )
    }
}

fn cases(text: &str) -> Result<Vec<Case>, Box<dyn Error>> {
    let mut jobs = Vec::new();
    let mut keys = BTreeSet::new();
    for line in text.lines() {
        let c: Case = serde_json::from_str(line)?;
        c.validate()?;
        if !keys.insert((c.part.clone(), c.tool.clone(), c.target_mm.to_bits())) {
            return Err("duplicate recorded job".into());
        }
        jobs.push(c);
    }
    // A truncated capture must not silently improve aggregate results.
    for (name, bytes, _) in geometry::fixtures() {
        let digest = format!("{:x}", Sha256::digest(bytes));
        for h in [0.005_f64, 0.010] {
            for tool in ["bm3", "bm6"] {
                if !keys.remove(&(name.into(), tool.into(), h.to_bits())) {
                    return Err(format!("missing {name} {tool} {h}").into());
                }
            }
        }
        if jobs
            .iter()
            .any(|c| c.part == name && c.step_sha256 != digest)
        {
            return Err(format!("changed fixture {name}").into());
        }
    }
    if !keys.is_empty() {
        return Err("unexpected recorded job".into());
    }
    Ok(jobs)
}

impl Study {
    fn validate(&self) -> Result<(), Box<dyn Error>> {
        if self.rules.is_empty() {
            return Err("no rules".into());
        }
        for (name, rule) in &self.rules {
            if rule
                .frames
                .iter()
                .enumerate()
                .any(|(i, f)| rule.frames[..i].contains(f))
                || (rule.policy != Policy::Custom && !rule.frames.is_empty())
            {
                return Err(format!("invalid or duplicate frames for {name}").into());
            }
            let count = if rule.policy == Policy::Custom {
                rule.frames.len()
            } else if matches!(rule.policy, Policy::Six | Policy::Exhaustive) {
                6
            } else {
                4
            };
            if name.is_empty()
                || !(1..=count).contains(&rule.nominal)
                || rule.reserve > count
                || (rule.policy == Policy::Exhaustive && (rule.nominal != 6 || rule.reserve != 6))
            {
                return Err(format!("invalid check budget for {name}").into());
            }
        }
        if self
            .parts
            .iter()
            .any(|p| !geometry::fixtures().iter().any(|f| f.0 == p))
        {
            return Err("unknown fixture".into());
        }
        Ok(())
    }
}

#[derive(Default)]
struct Totals {
    planned: u64,
    checked: u64,
    eligible: usize,
    matched: usize,
    penalties: Vec<f64>,
}
impl Totals {
    fn add(&mut self, job: &Value, reference: &Value) -> Result<(), Box<dyn Error>> {
        self.planned += job["planned"].as_u64().ok_or("no plan count")?;
        self.checked += job["checked"].as_u64().ok_or("no check count")?;
        let Some(best) = reference["machine_s"].as_f64() else {
            return Ok(());
        };
        self.eligible += 1;
        let actual = &job["winner"];
        if let Some(time) = actual["machine_s"].as_f64() {
            self.penalties.push(100. * (time / best - 1.));
            if actual["frame"] == reference["frame"] && actual["reserve"] == reference["reserve"] {
                self.matched += 1;
            }
        }
        Ok(())
    }
    fn summary(&self) -> Value {
        let n = self.penalties.len();
        json!({"planned":self.planned,"checked":self.checked,"eligible":self.eligible,"found":n,
            "missed":self.eligible-n,"exact":self.matched,
            "mean_penalty_pct":(n>0).then(||self.penalties.iter().sum::<f64>()/n as f64),
            "max_penalty_pct":self.penalties.iter().copied().reduce(f64::max)})
    }
}

pub(super) fn run(live: bool) -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(2);
    let config = args.next().ok_or("expected a study JSON file")?;
    let config = std::fs::read(config)?;
    let study: Study = serde_json::from_slice(&config)?;
    study.validate()?;
    let path = args.next().unwrap_or_else(|| {
        format!(
            "{}/examples/saddle/recording.jsonl",
            env!("CARGO_MANIFEST_DIR")
        )
    });
    if args.next().is_some() {
        return Err("too many arguments".into());
    }
    let text = std::fs::read_to_string(path)?;
    let jobs = cases(&text)?;
    let mut totals = BTreeMap::<String, Totals>::new();
    let mut rows = Vec::new();
    for c in &jobs {
        if !study.parts.is_empty() && !study.parts.contains(&c.part) {
            continue;
        }
        let reference = c.replay(&Rule::baseline(Policy::Exhaustive))["winner"].clone();
        let setup = if live {
            let (_, bytes, coupon) = geometry::fixtures()
                .into_iter()
                .find(|t| t.0 == c.part)
                .ok_or("missing fixture")?;
            Some((Part::from_step(bytes)?, coupon))
        } else {
            None
        };
        for (name, rule) in &study.rules {
            let result = if let Some((part, coupon)) = &setup {
                let live = search::live(part, &c.tool, c.target_mm, rule, *coupon);
                // Refuse a mixed-engine comparison if the observed trace changed.
                let recorded = c.replay(rule);
                ensure_parity(&live, &recorded)
                    .map_err(|e| format!("{} {} {} {name}: {e}", c.part, c.tool, c.target_mm))?;
                live
            } else {
                c.replay(rule)
            };
            totals
                .entry(name.clone())
                .or_default()
                .add(&result, &reference)?;
            rows.push(json!({"part":c.part,"rule":name,"reference":reference,"result":result}));
        }
    }
    let summary: BTreeMap<_, _> = totals.iter().map(|(k, v)| (k, v.summary())).collect();
    eprintln!("{}", serde_json::to_string_pretty(&summary)?);
    println!(
        "{}",
        json!({"mode":if live{"live"}else{"recorded"},
            "configuration":serde_json::from_slice::<Value>(&config)?,
            "recording_sha256":format!("{:x}",Sha256::digest(text.as_bytes())),
            "summary":summary,"jobs":rows})
    );
    Ok(())
}

fn ensure_parity(live: &Value, recorded: &Value) -> Result<(), &'static str> {
    for key in ["frame", "reserve"] {
        if live["winner"][key] != recorded["winner"][key] {
            return Err("winner changed");
        }
    }
    for k in ["proposal", "planned", "checked"] {
        if live[k] != recorded[k] {
            return Err("search changed");
        }
    }
    let a = live["attempts"].as_array().ok_or("live search failed")?;
    let b = recorded["attempts"]
        .as_array()
        .ok_or("recorded search failed")?;
    if a.len() != b.len() {
        return Err("attempt count changed");
    }
    for (x, y) in a.iter().zip(b) {
        for key in ["frame", "reserve", "pass"] {
            if x[key] != y[key] {
                return Err("check changed");
            }
        }
        for key in ["estimate_s", "machine_s", "peak_mm"] {
            match (x[key].as_f64(), y[key].as_f64()) {
                (Some(a), Some(b)) if (a - b).abs() < 1e-8 => {}
                (None, None) if key == "peak_mm" => {}
                _ => return Err("measured outcome changed"),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    const RECORDING: &str = include_str!("recording.jsonl");

    #[test]
    fn recording_rejects_partial_duplicate_and_stale_inputs() {
        let jobs = cases(RECORDING).unwrap();
        assert!(cases(RECORDING.lines().next().unwrap()).is_err());
        let mut c = jobs.into_iter().next().unwrap();
        assert!(cases(&RECORDING.replace(&c.step_sha256, "changed")).is_err());
        c.outcomes[1].frame = c.outcomes[0].frame;
        assert!(c.validate().is_err());
    }

    #[test]
    fn recorded_search_only_returns_checked_candidates_and_preserves_the_oracle() {
        let study: Study = serde_json::from_str(include_str!("budgets.json")).unwrap();
        study.validate().unwrap();
        for case in cases(RECORDING).unwrap() {
            let oracle = case.replay(&Rule::baseline(Policy::Exhaustive));
            assert_eq!(oracle["checked"], 12);
            let fastest = case
                .outcomes
                .iter()
                .filter(|o| {
                    o.peak_mm.is_some_and(|h| h <= case.target_mm)
                        && o.bracket_fraction.is_some_and(|c| c >= 0.5)
                        && o.sweep_fraction == 1.
                        && o.gouge_mm == 0.
                        && o.excess_area_mm2 == 0.
                })
                .map(|o| o.machine_s)
                .min_by(f64::total_cmp);
            assert_eq!(oracle["winner"]["machine_s"].as_f64(), fastest);
            for rule in study.rules.values() {
                let result = case.replay(rule);
                let attempts = result["attempts"].as_array().unwrap();
                assert_eq!(result["checked"], attempts.len());
                assert!(attempts.len() <= rule.nominal + rule.reserve);
                if let Some(time) = result["winner"]["machine_s"].as_f64() {
                    assert!(time >= fastest.unwrap());
                    assert_eq!(result["winner"]["pass"], true);
                    assert!(attempts.contains(&result["winner"]));
                    assert!(
                        oracle["attempts"]
                            .as_array()
                            .unwrap()
                            .contains(&result["winner"])
                    );
                }
            }
        }
    }

    #[test]
    fn a_skipped_check_never_runs_and_best_of_round_spends_its_budget() {
        let mut rule = Rule::baseline(Policy::Six);
        for (compare, expected) in [(false, 1), (true, 2)] {
            rule.best_of_round = compare;
            let checks = AtomicUsize::new(0);
            let result = search::select("test", 0.005, &rule, vec![], false, |_, _| {
                Ok((1., || {
                    let n = checks.fetch_add(1, Ordering::Relaxed);
                    Ok(json!({"pass":true,"machine_s":10-n}))
                }))
            });
            assert_eq!(checks.load(Ordering::Relaxed), expected);
            assert_eq!(result["checked"], expected);
            assert_eq!(result["winner"]["machine_s"], 11 - expected);
        }
    }

    #[test]
    fn live_drift_and_invalid_budgets_are_visible() {
        let case = cases(RECORDING).unwrap().remove(0);
        let recorded = case.replay(&Rule::baseline(Policy::Six));
        let mut changed = recorded.clone();
        changed["attempts"][0]["machine_s"] = json!(0.);
        assert!(ensure_parity(&changed, &recorded).is_err());
        for rule in [
            json!({"policy":"Six","nominal":0,"reserve":2}),
            json!({"policy":"Custom","nominal":1,"reserve":0,"frames":["X","X"]}),
            json!({"policy":"Custom","nominal":2,"reserve":0,"frames":["Y"]}),
        ] {
            let study: Study = serde_json::from_value(json!({"rules":{"bad":rule}})).unwrap();
            assert!(study.validate().is_err());
        }
    }
}
