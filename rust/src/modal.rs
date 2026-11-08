//! Independent whole-program modal readback for the deliberately small dialect
//! emitted by this post. This is not a parser for arbitrary LinuxCNC programs.
use crate::post::Machine;
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct CheckReport {
    pub motion_readback: &'static str,
    pub restricted_linuxcnc_modal_readback: &'static str,
    pub general_whole_program_intent: &'static str,
    pub controller_execution: &'static str,
    pub lines_checked: usize,
}

/// Return the controller-visible non-motion commands as a separate trace. The
/// caller compares this with source event intent, including tool and H numbers.
pub fn check(nc: &str, machine: &Machine) -> Result<(CheckReport, Vec<String>), String> {
    machine.validate()?;
    let mut header = [false; 10];
    let mut selected = None;
    let mut tool = None;
    let mut length = None;
    let mut offset = None;
    let mut spindle = 0.;
    let mut coolant = "off";
    let mut ended = false;
    let mut trace = vec![];
    let mut lines = 0;
    for (line_index, text) in nc.lines().enumerate() {
        let line = line_index + 1;
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.is_empty() { continue; }
        if ended { return Err(format!("line {line}: commands after M2")); }
        lines += 1;
        let number = |address: char| -> Result<Option<f64>, String> {
            let matching: Vec<_> = words.iter().filter(|w|w.starts_with(address)).collect();
            if matching.len() > 1 { return Err(format!("line {line}: repeated {address} word")); }
            matching.first().map(|w|w[1..].parse::<f64>().ok().filter(|v|v.is_finite()).ok_or_else(||format!("line {line}: invalid {address} word"))).transpose()
        };
        let integer = |address: char| -> Result<u32, String> {
            let value = number(address)?.ok_or_else(||format!("line {line}: missing {address} word"))?;
            if value < 1. || value > u32::MAX as f64 || value.fract() != 0. { return Err(format!("line {line}: invalid {address} register")); }
            Ok(value as u32)
        };
        match words[0] {
            "G21" => header[0] = true,
            "G90" => header[1] = true,
            "G91.1" => header[2] = true,
            "G17"|"G18"|"G19" => { header[3] = true; trace.push(format!("plane:{}",match words[0]{"G17"=>"xy","G18"=>"xz",_=>"yz"})); },
            "G94" => header[4] = true,
            "G97" => header[5] = true,
            "G40" => header[6] = true,
            "G80" => header[7] = true,
            "G92.1" => header[8] = true,
            "G61.1" => header[9] = true,
            "G49" => { length = None; trace.push("length:off".into()); },
            "G43" => {
                let register = integer('H')?;
                if tool.is_none() || machine.max_length_register.is_some_and(|limit|register>limit) { return Err(format!("line {line}: length compensation without a valid tool/register")); }
                length = Some(register);
                trace.push(format!("length:{register}"));
            }
            "G54"|"G55"|"G56"|"G57"|"G58"|"G59" => {
                let value: u8 = words[0][1..].parse().map_err(|_|format!("line {line}: bad work offset"))?;
                offset = Some(value-53);
                trace.push(format!("offset:{}",value-53));
            }
            "M6" => {
                if !machine.tool_changes || spindle != 0. || coolant != "off" { return Err(format!("line {line}: tool change requires supported changes, stopped spindle and coolant")); }
                tool = selected;
                let number = tool.ok_or_else(||format!("line {line}: M6 without T selection"))?;
                length = None;
                trace.push(format!("tool:{number}"));
            }
            "M3"|"M4" => {
                spindle = number('S')?.ok_or_else(||format!("line {line}: spindle start without S"))?;
                if spindle <= 0. || spindle > machine.max_spindle_rpm { return Err(format!("line {line}: invalid spindle speed")); }
                trace.push(format!("spindle:{}:{spindle}",if words[0]=="M3"{"cw"}else{"ccw"}));
            }
            "M5" => { spindle = 0.; trace.push("spindle:off".into()); },
            "M7" => {
                if !machine.mist { return Err(format!("line {line}: mist is unsupported")); }
                coolant = "mist"; trace.push("coolant:mist".into());
            }
            "M8" => {
                if !machine.flood { return Err(format!("line {line}: flood is unsupported")); }
                coolant = "flood"; trace.push("coolant:flood".into());
            }
            "M9" => { coolant = "off"; trace.push("coolant:off".into()); },
            "M2" => {
                if !header.iter().all(|v|*v) || spindle != 0. || coolant != "off" || length.is_some() { return Err(format!("line {line}: program end is missing safe modal shutdown")); }
                ended = true;
            }
            "G0"|"G1"|"G2"|"G3" => {
                if !header.iter().all(|v|*v) || tool.is_none() || length.is_none() || offset.is_none() { return Err(format!("line {line}: motion before units, modes, tool length and work offset are established")); }
                for axis in ['X','Y','Z','I','J','K'] { number(axis)?; }
                if words[0] != "G0" {
                    let feed = number('F')?.ok_or_else(||format!("line {line}: feed motion without explicit F"))?;
                    if feed <= 0. || feed > machine.max_feed_mm_min || spindle <= 0. { return Err(format!("line {line}: cutting motion without valid feed/spindle")); }
                }
            }
            token if token.starts_with('T') => {
                let number = integer('T')?;
                if machine.max_tool_number.is_some_and(|limit|number>limit) { return Err(format!("line {line}: tool number exceeds limit")); }
                selected = Some(number);
            }
            token => return Err(format!("line {line}: unsupported modal command {token}")),
        }
        // Every emitted block has a single command. Unknown trailing words must
        // not silently introduce a second modal command or unsupported address.
        for word in words.iter().skip(1) {
            let allowed = match words[0] { "G43" => "H", "M3"|"M4" => "S", "G0"|"G1"|"G2"|"G3" => "XYZIJKF", _ => "" };
            if !word.chars().next().is_some_and(|c|allowed.contains(c)) { return Err(format!("line {line}: unsupported word {word}")); }
        }
    }
    if !ended { return Err("program has no M2 end".into()); }
    Ok((CheckReport { motion_readback:"passed", restricted_linuxcnc_modal_readback:"passed", general_whole_program_intent:"unavailable_python_decoder", controller_execution:"not_checked", lines_checked:lines },trace))
}

/// Compare independently parsed controller-visible modal commands with the
/// intent recorded from camlib source events before the program was read back.
pub fn check_against_intent(nc:&str,machine:&Machine,expected:&[String])->Result<CheckReport,String> {
    let (report,actual)=check(nc,machine)?;
    if actual!=expected {return Err("whole-program modal trace differs from source event intent".into());}
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn machine() -> Machine { serde_json::from_value(json!({"decimals":3,"max_feed_mm_min":1000.,"max_spindle_rpm":10000.})).unwrap() }
    #[test]
    fn rejects_motion_without_explicit_modal_setup() { assert!(check("G1 X1 Y0 Z0 F100\nM2\n",&machine()).is_err()); }
    #[test]
    fn rejects_unknown_modal_commands() { assert!(check("G20\nM2\n",&machine()).is_err()); }
    #[test]
    fn rejects_commands_after_program_end() {
        let text = "G21\nG90\nG91.1\nG17\nG94\nG97\nG40\nG49\nG80\nG92.1\nG61.1\nM5\nM9\nM2\nM3 S1000\n";
        assert!(check(text,&machine()).is_err());
    }
    #[test]
    fn valid_but_wrong_tool_length_spindle_offset_and_plane_are_detected_by_source_intent() {
        let text="G21\nG90\nG91.1\nG17\nG94\nG97\nG40\nG49\nG80\nG92.1\nG61.1\nM5\nM9\nG54\nT1\nM6\nG43 H1\nM3 S1000\nM8\nG1 X1 Y0 Z0 F100\nM5\nM9\nG49\nM2\n";
        let (_,expected)=check(text,&machine()).unwrap();
        for (from,to) in [("T1","T2"),("G43 H1","G43 H2"),("M3 S1000","M3 S2000"),("G54","G55"),("G17","G18")] {
            let changed=text.replacen(from,to,1);
            assert!(check(&changed,&machine()).is_ok(),"mutation should be syntactically valid: {to}");
            assert!(check_against_intent(&changed,&machine(),&expected).is_err(),"{from} -> {to}");
        }
    }
}
