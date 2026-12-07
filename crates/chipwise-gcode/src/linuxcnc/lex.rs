//! Lexical analysis and modal-group validation for a single RS274 block.

use std::collections::{BTreeMap, BTreeSet};

use crate::contract::{MoveSemantic, TcpCodes, Xyz};

#[derive(Debug)]
pub(super) struct Problem {
    pub code: &'static str,
    pub message: String,
    pub location: Option<(usize, Xyz)>,
}

impl Problem {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            location: None,
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid_block", message)
    }

    pub fn at(mut self, line: usize, xyz: Xyz) -> Self {
        self.location = Some((line, xyz));
        self
    }
}

#[derive(Debug, Default)]
pub(super) struct Block {
    words: BTreeMap<u8, f64>,
    g: [Option<u16>; 14],
    m: [Option<u16>; 10],
    pub message: Option<(&'static str, String)>,
    pub semantic: Option<MoveSemantic>,
}

pub(super) const NONMODAL: usize = 0;
pub(super) const MOTION: usize = 1;
pub(super) const PLANE: usize = 2;
pub(super) const DISTANCE: usize = 3;
pub(super) const CENTER_DISTANCE: usize = 4;
pub(super) const FEED_MODE: usize = 5;
pub(super) const UNITS: usize = 6;
pub(super) const CUTTER_COMPENSATION: usize = 7;
pub(super) const TOOL_LENGTH: usize = 8;
pub(super) const DIGITAL_OUTPUT: usize = 5;
pub(super) const RETRACT: usize = 10;
const SPINDLE_MODE: usize = 11;
pub(super) const WORK_OFFSET: usize = 12;
pub(super) const PATH_CONTROL: usize = 13;
pub(super) const STOP: usize = 4;
pub(super) const TOOL_CHANGE: usize = 6;
pub(super) const SPINDLE: usize = 7;
pub(super) const COOLANT: usize = 8;
pub(super) const TCP_SWITCH: usize = 9;

impl Block {
    pub fn word(&self, letter: u8) -> Option<f64> {
        self.words.get(&letter).copied()
    }

    pub fn g(&self, group: usize) -> Option<u16> {
        self.g[group]
    }

    pub fn m(&self, group: usize) -> Option<u16> {
        self.m[group]
    }

    pub fn axes(&self) -> [Option<f64>; 3] {
        (*b"XYZ").map(|letter| self.word(letter))
    }

    pub fn centers(&self) -> [Option<f64>; 3] {
        (*b"IJK").map(|letter| self.word(letter))
    }

    pub fn rotaries(&self) -> [Option<f64>; 3] {
        (*b"ABC").map(|letter| self.word(letter))
    }

    pub fn has_rotaries(&self) -> bool {
        self.rotaries().into_iter().any(|word| word.is_some())
    }

    pub fn is_comment_only(&self) -> bool {
        self.words.is_empty() && self.g.iter().chain(&self.m).all(Option::is_none)
    }

    pub fn wear_compatible(&self) -> bool {
        self.m.iter().all(Option::is_none)
            && self.message.is_none()
            && self.word(b'T').is_none()
            && self.word(b'S').is_none()
            && !self.has_rotaries()
            && [
                NONMODAL,
                TOOL_LENGTH,
                RETRACT,
                SPINDLE_MODE,
                WORK_OFFSET,
                PATH_CONTROL,
            ]
            .into_iter()
            .all(|group| self.g(group).is_none())
    }

    fn insert(
        &mut self,
        letter: u8,
        value: f64,
        tcp: Option<&TcpCodes>,
        tcp_m: Option<[u16; 2]>,
    ) -> Result<(), Problem> {
        let (slot, code) = match letter {
            b'G' => {
                let code = numeric_code(letter, value, 10.0)?;
                let tcp_word =
                    tcp.is_some_and(|codes| codes.on.contains(&code) || codes.off.contains(&code));
                let group = if tcp_word {
                    TOOL_LENGTH
                } else if matches!(code, 411 | 421) {
                    return Err(Problem::new(
                        "unsupported_code",
                        format!("G{value} cutter radius compensation is unsupported"),
                    ));
                } else {
                    g_group(code).ok_or_else(|| unsupported_code(letter, value))?
                };
                (&mut self.g[group], code)
            }
            b'M' => {
                let code = numeric_code(letter, value, 1.0)?;
                let group = match code {
                    0..=2 | 30 => STOP,
                    3..=5 => SPINDLE,
                    6 => TOOL_CHANGE,
                    7..=9 => COOLANT,
                    64 | 65 => DIGITAL_OUTPUT,
                    _ if tcp_m.is_some_and(|pair| pair.contains(&code)) => TCP_SWITCH,
                    _ => return Err(unsupported_code(letter, value)),
                };
                (&mut self.m[group], code)
            }
            _ => {
                if self.words.insert(letter, value).is_some() {
                    return Err(Problem::new(
                        "duplicate_word",
                        format!("{} appears more than once in the block", char::from(letter)),
                    ));
                }
                return Ok(());
            }
        };
        if slot.replace(code).is_some() {
            return Err(Problem::new(
                "modal_group_conflict",
                format!(
                    "{}{value} conflicts with another {} code in the same modal group",
                    char::from(letter),
                    char::from(letter)
                ),
            ));
        }
        Ok(())
    }
}

fn g_group(code: u16) -> Option<usize> {
    Some(match code {
        40 | 280 | 300 | 530 | 921 => NONMODAL,
        0 | 10 | 20 | 30 | 50 | 331 | 730 | 800 | 810 | 820 | 830 | 840 | 850 | 890 => MOTION,
        170 | 180 | 190 => PLANE,
        900 | 910 => DISTANCE,
        901 | 911 => CENTER_DISTANCE,
        930 | 940 | 950 => FEED_MODE,
        200 | 210 => UNITS,
        400 | 410 | 420 => CUTTER_COMPENSATION,
        430 | 490 => TOOL_LENGTH,
        980 | 990 => RETRACT,
        970 => SPINDLE_MODE,
        540 | 550 | 560 | 570 | 580 | 590..=593 => WORK_OFFSET,
        610 | 611 | 640 => PATH_CONTROL,
        _ => return None,
    })
}

pub(super) fn validate_tcp_codes(codes: &TcpCodes) -> bool {
    let mut seen = BTreeSet::new();
    let private = |code| code <= 9999 && g_group(code).is_none() && !matches!(code, 411 | 421);
    !codes.on.is_empty()
        && !codes.off.is_empty()
        && codes
            .on
            .iter()
            .all(|&code| private(code) && seen.insert(code))
        && codes.off.iter().all(|&code| {
            (code == 490 || private(code) && !matches!(code, 434 | 435)) && seen.insert(code)
        })
}

fn unsupported_code(letter: u8, value: f64) -> Problem {
    Problem::new(
        "unsupported_code",
        format!("{}{} is unsupported", char::from(letter), value),
    )
}

fn numeric_code(letter: u8, value: f64, scale: f64) -> Result<u16, Problem> {
    // Three-digit codes: M999, or G999.9 in tenths for words such as a
    // profile's G234 TCP switch.
    let scaled = value * scale;
    let whole = scaled.round();
    if !(0.0..=999.9 * scale).contains(&whole) || (scaled - whole).abs() > 0.001 {
        return Err(unsupported_code(letter, value));
    }
    Ok(whole as u16)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum OCommand {
    Sub,
    EndSub,
    Call,
}

#[derive(Debug)]
pub(super) enum Line {
    Skip,
    Percent,
    OWord { name: String, command: OCommand },
    Block(Block),
}

fn parse_o_word(input: &str) -> Result<Line, Problem> {
    let unsupported = || {
        Problem::new(
            "unsupported_code",
            "O-words support only local sub, endsub, and call without arguments",
        )
    };
    let (name, tail) = if let Some(named) = input.strip_prefix('<') {
        let (name, tail) = named.split_once('>').ok_or_else(unsupported)?;
        if name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return Err(unsupported());
        }
        (format!("<{name}>"), tail)
    } else {
        let digits = input.bytes().take_while(u8::is_ascii_digit).count();
        let (digits, tail) = input.split_at(digits);
        let number: u32 = digits.parse().map_err(|_| unsupported())?;
        (number.to_string(), tail)
    };
    let command = match tail {
        "SUB" => OCommand::Sub,
        "ENDSUB" => OCommand::EndSub,
        "CALL" => OCommand::Call,
        _ => return Err(unsupported()),
    };
    Ok(Line::OWord { name, command })
}

// A separator preserves word boundaries across comments. Horizontal whitespace
// is allowed inside identifiers and numbers, so it is removed independently.
const COMMENT: char = '\n';

#[derive(Default)]
struct Comments<'a> {
    last: Option<&'a str>,
    semantic: Option<MoveSemantic>,
}

impl<'a> Comments<'a> {
    fn record(&mut self, comment: &'a str) {
        self.last = Some(comment);
        if let Some(semantic) = move_semantic(comment) {
            self.semantic = Some(semantic);
        }
    }
}

fn split_comments(input: &str) -> Result<(String, Comments<'_>), Problem> {
    let mut code = String::with_capacity(input.len());
    let mut tail = input;
    let mut comments = Comments::default();
    while let Some(at) = tail.find(['(', ')', ';']) {
        code.extend(
            tail[..at]
                .chars()
                .filter(|c| !c.is_ascii_whitespace())
                .map(|c| c.to_ascii_uppercase()),
        );
        tail = &tail[at..];
        if let Some(body) = tail.strip_prefix(';') {
            comments.record(body);
            tail = "";
            break;
        }
        let body = tail
            .strip_prefix('(')
            .ok_or_else(|| Problem::invalid("Unmatched closing parenthesis"))?;
        let close = body
            .find(['(', ')'])
            .filter(|&index| body.as_bytes()[index] == b')')
            .ok_or_else(|| Problem::invalid("Unclosed or nested parenthesis comment"))?;
        comments.record(&body[..close]);
        code.push(COMMENT);
        tail = &body[close + 1..];
    }
    code.extend(
        tail.chars()
            .filter(|c| !c.is_ascii_whitespace())
            .map(|c| c.to_ascii_uppercase()),
    );
    Ok((code, comments))
}

fn move_semantic(comment: &str) -> Option<MoveSemantic> {
    let comment = comment.trim_ascii();
    let comment = comment
        .split_once(char::is_whitespace)
        .filter(|(prefix, _)| prefix.eq_ignore_ascii_case("cam"))
        .map_or(comment, |(_, body)| body.trim_ascii_start());
    let label = if let Some((prefix, body)) = comment.split_once([':', '=']) {
        if !["move", "move type", "semantic"]
            .iter()
            .any(|known| prefix.trim_ascii().eq_ignore_ascii_case(known))
        {
            return None;
        }
        body.trim_ascii()
    } else {
        comment
            .split_once(char::is_whitespace)
            .filter(|(prefix, _)| prefix.eq_ignore_ascii_case("move"))
            .map_or(comment, |(_, body)| body.trim_ascii_start())
    };
    [
        ("rapid", MoveSemantic::Rapid),
        ("lead", MoveSemantic::Lead),
        ("lead-in", MoveSemantic::Lead),
        ("lead-out", MoveSemantic::Lead),
        ("plunge", MoveSemantic::Plunge),
        ("ramp", MoveSemantic::Ramp),
        ("cut", MoveSemantic::Cut),
        ("link", MoveSemantic::Link),
        ("retract", MoveSemantic::Retract),
    ]
    .into_iter()
    .find_map(|(word, semantic)| label.eq_ignore_ascii_case(word).then_some(semantic))
}

fn take_number(input: &str, letter: u8) -> Result<(f64, &str), Problem> {
    if input.starts_with(['#', '[']) {
        return Err(Problem::new(
            "unsupported_word",
            "Parameters and expressions are unsupported",
        ));
    }
    let digits = input
        .bytes()
        .enumerate()
        .take_while(|&(i, byte)| {
            byte.is_ascii_digit() || byte == b'.' || (i == 0 && matches!(byte, b'+' | b'-'))
        })
        .count();
    let (number, rest) = input.split_at(digits);
    let value: f64 = number.parse().map_err(|_| {
        Problem::invalid(format!("{} requires a decimal number", char::from(letter)))
    })?;
    if !value.is_finite() {
        return Err(Problem::new(
            "numeric_out_of_range",
            format!("{} value is out of range", char::from(letter)),
        ));
    }
    Ok((if value == 0.0 { 0.0 } else { value }, rest))
}

fn last_message(comment: &str) -> Option<(&'static str, String)> {
    let (directive, message) = comment.split_once(',')?;
    let directive: String = directive
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let directive = match directive.as_str() {
        "MSG" => "MSG",
        "DEBUG" => "DEBUG",
        _ => return None,
    };
    Some((directive, message.trim().to_owned()))
}

pub(super) fn parse_with_rotary(
    raw: &str,
    block_delete: bool,
    allow_rotary: [bool; 3],
    tcp: Option<&TcpCodes>,
    tcp_m: Option<[u16; 2]>,
) -> Result<Line, Problem> {
    let raw = raw.trim_ascii();
    if raw == "%" {
        return Ok(Line::Percent);
    }
    let raw = match raw.strip_prefix('/') {
        Some(_) if block_delete => return Ok(Line::Skip),
        Some(raw) => raw,
        None => raw,
    };
    let (code, comments) = split_comments(raw)?;
    if comments.last.is_some_and(|comment| {
        comment
            .split_once(',')
            .is_some_and(|(directive, _)| directive.trim_ascii().eq_ignore_ascii_case("ABORT"))
    }) {
        return Err(Problem::new(
            "unsupported_code",
            "ABORT outside a posted wear guard",
        ));
    }
    let mut body = code.trim_matches(COMMENT);
    if let Some(ndigits) = body.strip_prefix('N') {
        fn after_digits(input: &str) -> Result<&str, Problem> {
            let count = input.bytes().take_while(u8::is_ascii_digit).count();
            if count == 0 {
                return Err(Problem::invalid("N requires an unsigned line number"));
            }
            Ok(&input[count..])
        }
        body = after_digits(ndigits)?;
        if let Some(fraction) = body.strip_prefix('.') {
            body = after_digits(fraction)?;
        }
        body = body.trim_start_matches(COMMENT);
    }
    if let Some(o_word) = body.strip_prefix('O') {
        return parse_o_word(o_word);
    }
    let mut block = Block::default();
    while let Some(letter) = body.bytes().next() {
        if letter == COMMENT as u8 {
            body = &body[1..];
            continue;
        }
        if !(matches!(letter, b'A'..=b'C') && allow_rotary[(letter - b'A') as usize])
            && !matches!(
                letter,
                b'G' | b'M'
                    | b'X'
                    | b'Y'
                    | b'Z'
                    | b'I'
                    | b'J'
                    | b'K'
                    | b'R'
                    | b'P'
                    | b'Q'
                    | b'L'
                    | b'F'
                    | b'S'
                    | b'T'
                    | b'H'
                    | b'D'
            )
        {
            let word = body.chars().next().unwrap_or_default();
            return Err(Problem::new(
                "unsupported_word",
                format!("Unexpected or unsupported word starting with {word:?}"),
            ));
        }
        let (value, rest) = take_number(&body[1..], letter)?;
        block.insert(letter, value, tcp, tcp_m)?;
        body = rest;
    }
    block.message = comments.last.and_then(last_message);
    block.semantic = comments.semantic;
    Ok(Line::Block(block))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &str, block_delete: bool) -> Result<Line, Problem> {
        parse_with_rotary(raw, block_delete, [false; 3], None, None)
    }

    #[test]
    fn words_can_contain_ascii_whitespace() {
        let Line::Block(block) = parse(
            " / n 0 0 0 0 0 0 1 . 2 g 1 x -0. y+. 5 (dropped; comment) z . 1 2",
            false,
        )
        .unwrap() else {
            panic!("expected an executable block");
        };
        assert_eq!(block.g(MOTION), Some(10));
        assert_eq!(block.axes(), [Some(0.0), Some(0.5), Some(0.12)]);
        assert!(matches!(parse("/ invalid 🚧", true).unwrap(), Line::Skip));
    }

    #[test]
    fn messages_follow_active_comment_rules() {
        let Line::Block(block) = parse("G0X2 (MSG, old) ; d e b u g, Keep Case #1", false).unwrap()
        else {
            panic!("expected an executable block");
        };
        assert_eq!(block.message, Some(("DEBUG", "Keep Case #1".into())));
        let Line::Block(block) = parse("(msg, hidden) (plain comment)", false).unwrap() else {
            panic!("expected an executable block");
        };
        assert_eq!(block.message, None);
        assert!(parse("G0 X (invalid word split) 2", false).is_err());
    }

    #[test]
    fn malformed_or_conflicting_words_are_rejected() {
        for (line, code) in [
            ("G0 G1", "modal_group_conflict"),
            ("G90 G91", "modal_group_conflict"),
            ("M7 M8", "modal_group_conflict"),
            ("M0 M30", "modal_group_conflict"),
            ("G0 X1 X2", "duplicate_word"),
            ("G41.1", "unsupported_code"),
            ("G41 G42", "modal_group_conflict"),
            ("G0 A1", "unsupported_word"),
            ("G0 X#1", "unsupported_word"),
            ("G0 X1.2.3", "invalid_block"),
            ("G0 X2 (nested (comment))", "invalid_block"),
        ] {
            assert_eq!(parse(line, false).unwrap_err().code, code, "{line}");
        }
    }
}
