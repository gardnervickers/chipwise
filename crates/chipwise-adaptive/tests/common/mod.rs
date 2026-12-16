use chipwise_adaptive::{Input, Output, P, plan_continuous};
use std::ops::Range;

pub fn time(path: &[P], travel: Range<usize>) -> f64 {
    assert!(travel.end < path.len());
    path.windows(2)
        .enumerate()
        .map(|(i, p)| {
            let d = (p[0][0] - p[1][0]).hypot(p[0][1] - p[1][1]);
            d / if travel.contains(&i) { 80. } else { 10. }
        })
        .sum()
}

pub fn plan(input: &Input) -> Output {
    plan_continuous(input, &|| false, &time).unwrap()
}
