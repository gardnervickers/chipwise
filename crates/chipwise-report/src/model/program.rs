use std::{collections::BTreeSet, sync::LazyLock};

use regex::Regex;

// LinuxCNC's default 0.010-inch peck re-entry distance.
const PECK_BACKOFF_MM: f64 = 0.254;

#[derive(Default)]
pub(super) struct SectionZ {
    pub bottom: Option<f64>,
    pub bottom_decimals: usize,
    pub rapid: Option<f64>,
}

#[derive(Default)]
struct Line {
    bottom: Option<(f64, usize)>,
    rapid: Option<f64>,
}

#[derive(Default, PartialEq)]
enum Motion {
    #[default]
    Off,
    Rapid,
    Feed,
    Tap,
    Cycle(u16),
}

#[derive(Default)]
pub(super) struct ProgramZ {
    lines: Vec<Line>,
    op_headers: Vec<usize>,
    pub tools: BTreeSet<u32>,
    pub first_approach: Option<f64>,
}

impl ProgramZ {
    pub(super) fn scan(text: &str) -> Self {
        // Match literal words, including compact blocks such as N20G00Z5.
        // Consume comments before looking for words inside them.
        static WORD: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r";.*|\([^)]*\)|([A-Za-z])[ \t]*([+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+))")
                .unwrap()
        });
        let mut absolute = false;
        let mut motion = Motion::Off;
        let mut mm_per_unit = 1.0;
        let mut program = Self::default();
        let mut position = [None; 3];
        let mut cycle_axis = 2;
        let mut return_to_initial = true;
        let mut entry_pending = false;
        for (index, line) in text.lines().enumerate() {
            if line
                .trim_start()
                .strip_prefix("(OP ")
                .and_then(|header| header.split_once(':'))
                .is_some_and(|(number, _)| number.parse::<usize>().is_ok())
            {
                program.op_headers.push(index);
            }
            let mut z = None;
            let mut xyz = [None; 3];
            let mut r = None;
            let mut q = None;
            let mut rotary = false;
            let mut skip = false;
            for word in WORD.captures_iter(line) {
                let Some((letter, value)) = word.get(1).zip(word.get(2)) else {
                    continue;
                };
                let text = value.as_str();
                let Ok(value) = text.parse::<f64>() else {
                    continue;
                };
                match letter.as_str().as_bytes()[0].to_ascii_uppercase() {
                    b'Z' => {
                        let decimals = text.split_once('.').map_or(0, |(_, digits)| digits.len());
                        z = Some((value, decimals));
                        xyz[2] = Some(value);
                    }
                    b'X' => xyz[0] = Some(value),
                    b'Y' => xyz[1] = Some(value),
                    b'R' => r = Some(value),
                    b'Q' => q = Some(value),
                    b'A' | b'B' | b'C' => rotary = true,
                    b'T' if value.fract() == 0.0
                        && (0.0..=f64::from(u32::MAX)).contains(&value) =>
                    {
                        program.tools.insert(value as u32);
                    }
                    b'M' if value == 6.0 => {
                        position = [None; 3];
                        entry_pending = true;
                    }
                    b'G' => match value {
                        90.0 => absolute = true,
                        91.0 => absolute = false,
                        20.0 => mm_per_unit = 25.4,
                        21.0 => mm_per_unit = 1.0,
                        17.0 => cycle_axis = 2,
                        18.0 => cycle_axis = 1,
                        19.0 => cycle_axis = 0,
                        98.0 => return_to_initial = true,
                        99.0 => return_to_initial = false,
                        0.0 => motion = Motion::Rapid,
                        33.1 => motion = Motion::Tap,
                        1.0 | 2.0 | 3.0 | 5.0 | 5.1 | 5.2 | 33.0 | 38.2 | 38.3 | 38.4 | 38.5
                        | 76.0 => motion = Motion::Feed,
                        73.0 | 81.0 | 82.0 | 83.0 | 84.0 | 85.0 | 86.0 | 87.0 | 88.0 | 89.0 => {
                            motion = Motion::Cycle(value as u16)
                        }
                        80.0 => motion = Motion::Off,
                        // Home moves, offsets, and machine-coordinate positions
                        // do not supply Z values in the setup work coordinates.
                        10.0 | 28.0 | 28.1 | 30.0 | 30.1 | 43.0 | 43.1 | 43.2 | 52.0 | 53.0
                        | 92.0 => {
                            skip = true;
                            position = [None; 3];
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            let bottom = z
                .filter(|(v, _)| v.is_finite() && absolute && motion != Motion::Off && !skip)
                // Multiplying inch words by 25.4 can add one decimal place.
                .map(|(z, decimals)| (z * mm_per_unit, decimals + usize::from(mm_per_unit != 1.0)))
                .filter(|(z, _)| z.is_finite());
            let mut rapid = None;
            if !skip && motion != Motion::Off && (rotary || xyz.iter().any(Option::is_some)) {
                let target = std::array::from_fn(|i| match xyz[i] {
                    Some(word) if absolute => Some(word * mm_per_unit),
                    Some(word) => position[i].map(|p| p + word * mm_per_unit),
                    None => position[i],
                });
                if entry_pending {
                    if motion == Motion::Rapid {
                        if let Some(z) = target[2].filter(|z| z.is_finite()) {
                            if xyz[..2].iter().any(Option::is_some) {
                                program.first_approach.get_or_insert(z);
                                entry_pending = false;
                            }
                        }
                    } else {
                        entry_pending = false;
                    }
                }
                if let Motion::Cycle(code) = motion {
                    // The native post emits an explicit absolute cycle per hole.
                    if let Some(plane) = r.filter(|_| absolute).map(|r| r * mm_per_unit) {
                        let depth = position[cycle_axis];
                        let traverse = depth.map_or(plane, |p: f64| p.max(plane));
                        let clear = if return_to_initial { traverse } else { plane };
                        let lateral = (0..3).any(|i| {
                            i != cycle_axis && xyz[i].is_some() && target[i] != position[i]
                        });
                        // These cycles feed out of the hole. G85 may then rapid
                        // from R to the initial plane when G98 is active.
                        let rapid_return = match code {
                            84 | 89 => false,
                            85 => clear > plane,
                            _ => true,
                        };
                        let peck_backoff = q
                            .filter(|_| cycle_axis == 2 && matches!(code, 73 | 83))
                            .map(|q| q * mm_per_unit)
                            .filter(|&q| q > 0.0 && target[2].is_some_and(|z| plane - q > z + 1e-9))
                            .map(|q| plane - q + PECK_BACKOFF_MM);
                        let candidates = if cycle_axis == 2 {
                            [
                                depth.filter(|&z| z != plane).map(|_| plane),
                                lateral.then_some(traverse),
                                rapid_return.then_some(clear),
                            ]
                        } else {
                            [
                                position[2].filter(|_| depth.is_some_and(|p| p < plane)),
                                target[2].filter(|_| lateral || depth.is_some_and(|p| p > plane)),
                                target[2].filter(|_| rapid_return),
                            ]
                        };
                        rapid = candidates
                            .into_iter()
                            .flatten()
                            .chain(peck_backoff)
                            .reduce(f64::max);
                        position = target;
                        position[cycle_axis] = Some(clear);
                    }
                } else if motion != Motion::Tap {
                    if motion == Motion::Rapid && (target != position || rotary) {
                        rapid = target[2];
                    }
                    position = target;
                }
            }
            program.lines.push(Line {
                bottom,
                rapid: rapid.filter(|z| z.is_finite()),
            });
        }
        program
    }

    pub(super) fn section(&self, start: u64, end: u64) -> SectionZ {
        let range = start
            .checked_sub(1)
            .and_then(|zero_based| usize::try_from(zero_based).ok())
            .zip(usize::try_from(end).ok());
        let Some((start, end)) = range else {
            return SectionZ::default();
        };
        let Some(lines) = self.lines.get(start..end) else {
            return SectionZ::default();
        };
        let mut limits = SectionZ::default();
        for (z, decimals) in lines.iter().filter_map(|line| line.bottom) {
            if limits.bottom.is_none_or(|bottom| z < bottom) {
                limits.bottom = Some(z);
                limits.bottom_decimals = decimals;
            }
        }
        let after_header = self.op_headers.partition_point(|&header| header < start);
        let op_lines = after_header.checked_sub(1).and_then(|i| {
            let next = self
                .op_headers
                .get(after_header)
                .copied()
                .unwrap_or(self.lines.len());
            (end <= next).then(|| &self.lines[self.op_headers[i] + 1..next])
        });
        limits.rapid = op_lines
            .unwrap_or(lines)
            .iter()
            .filter_map(|line| line.rapid)
            .reduce(f64::max);
        limits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_requires_absolute_motion_and_converts_inch_words() {
        let program = ProgramZ::scan(concat!(
            "G0 Z100\n",
            "G90 G20 G0 Z.5\n",
            "G91 Z100\n",
            "G90 G83 Z-.25 R.1\n",
            "G80\n",
            "Z-200\n"
        ));
        assert!(program.section(1, 1).bottom.is_none());
        let section = program.section(2, 6);
        assert_eq!(section.bottom, Some(-6.35));
        assert_eq!(section.bottom_decimals, 3);
        assert_eq!(program.section(2, 2).bottom, Some(12.7));
        assert!(program.section(0, 6).bottom.is_none());
        assert!(program.section(3, 7).bottom.is_none());
    }

    #[test]
    fn op_rapid_max_includes_entry_and_cycle_rapids_and_ignores_machine_moves() {
        let program = ProgramZ::scan(concat!(
            "G90 G21 G17\n",
            "(OP 1: Drill T99)\n",
            "N30t7m6 ; T98\n",
            "G0 Z12\n",
            "X10 Y20\n",
            "G98 G81 X30 Z-5 R16 F100\n",
            "G80\n",
            "G53 G0 Z600\n",
            "(OP 2: Finish)\n",
            "G0 X30 Y20 Z4\n",
            "G1 Z-3\n",
            "G0 Z5\n",
        ));
        assert_eq!(program.tools, BTreeSet::from([7]));
        assert_eq!(program.first_approach, Some(12.0));
        assert_eq!(program.section(6, 7).rapid, Some(16.0));
        assert_eq!(program.section(6, 7).bottom, Some(-5.0));
        assert_eq!(program.section(10, 12).rapid, Some(5.0));
    }

    #[test]
    fn a_cycle_feed_return_is_not_a_rapid() {
        let program = ProgramZ::scan(concat!(
            "G90 G21 G17 G0 X10 Y20 Z3\n",
            "(OP 1: Bore)\n",
            "G99 G85 X10 Y20 Z-5 R3 F100\n",
            "G80\n",
            "(OP 2: Index)\n",
            "G0 A90\n",
        ));
        assert_eq!(program.section(3, 4).rapid, None);
        assert_eq!(program.section(6, 6).rapid, Some(3.0));
    }
}
