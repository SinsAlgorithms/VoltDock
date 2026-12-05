use std::collections::HashSet;

use anyhow::{Result, bail};
use serde::Deserialize;

use crate::battery_curve::{
    BatteryChemistry, VoltageUnit, infer_chemistry, normalize_to_mv, voltage_mv_to_percent,
};
use crate::config::LanguagePreference;
use crate::plugins::schema::{HidProtocolMode, LevelMode, ValueFormat, parse_hex_bytes};

#[derive(Debug, Clone)]
pub struct DiffSample {
    pub bytes: Vec<u8>,
    pub is_charging: bool,
    pub known_percent: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldCandidateKind {
    Percent,
    Voltage,
    Charging,
}

#[derive(Debug, Clone)]
pub struct FieldCandidate {
    pub kind: FieldCandidateKind,
    pub offset: usize,
    pub format: ValueFormat,
    pub scale_max: u16,
    pub chemistry: BatteryChemistry,
    pub score: i32,
    pub preview: String,
    #[allow(dead_code)]
    pub reason: String,
}

#[derive(Debug, Clone, Default)]
pub struct DiffAnalysisResult {
    #[allow(dead_code)]
    pub sample_count: usize,
    #[allow(dead_code)]
    pub min_len: usize,
    #[allow(dead_code)]
    pub constant_offsets: Vec<usize>,
    pub candidates: Vec<FieldCandidate>,
}

fn read_value(bytes: &[u8], offset: usize, fmt: ValueFormat) -> Option<u16> {
    match fmt {
        ValueFormat::U8 => bytes.get(offset).map(|&b| b as u16),
        ValueFormat::U16Le => Some(u16::from_le_bytes([
            *bytes.get(offset)?,
            *bytes.get(offset + 1)?,
        ])),
        ValueFormat::U16Be => Some(u16::from_be_bytes([
            *bytes.get(offset)?,
            *bytes.get(offset + 1)?,
        ])),
    }
}

pub fn analyze_diff_samples(samples: &[DiffSample], lang: LanguagePreference) -> DiffAnalysisResult {
    if samples.is_empty() {
        return DiffAnalysisResult::default();
    }
    let min_len = samples.iter().map(|s| s.bytes.len()).min().unwrap_or(0);
    if min_len <= 1 {
        return DiffAnalysisResult {
            sample_count: samples.len(),
            min_len,
            ..Default::default()
        };
    }

    let has_charging = samples.iter().any(|s| s.is_charging);
    let has_discharging = samples.iter().any(|s| !s.is_charging);
    let has_both_power_states = has_charging && has_discharging;

    let mut constant_offsets = Vec::new();
    for off in 0..min_len {
        let first = samples[0].bytes[off];
        if samples.iter().all(|s| s.bytes[off] == first) {
            constant_offsets.push(off);
        }
    }
    let const_set: HashSet<usize> = constant_offsets.iter().copied().collect();
    let mut candidates = Vec::new();

    // 1. Detect Charging flag bytes (strictly correlates with wireless vs charging snapshots)
    if has_both_power_states {
        for off in 1..min_len {
            if const_set.contains(&off) {
                continue;
            }
            let dis_vals: Vec<u8> = samples
                .iter()
                .filter(|s| !s.is_charging)
                .map(|s| s.bytes[off])
                .collect();
            let chg_vals: Vec<u8> = samples
                .iter()
                .filter(|s| s.is_charging)
                .map(|s| s.bytes[off])
                .collect();
            let dis_zero = dis_vals.iter().all(|&v| v == 0);
            let chg_nonzero = chg_vals.iter().all(|&v| v != 0 && v <= 4);
            let dis_same = dis_vals.windows(2).all(|w| w[0] == w[1]);
            let chg_same = chg_vals.windows(2).all(|w| w[0] == w[1]);
            if dis_zero && chg_nonzero {
                let cv = chg_vals[0];
                candidates.push(FieldCandidate {
                    kind: FieldCandidateKind::Charging,
                    offset: off,
                    format: ValueFormat::U8,
                    scale_max: 1,
                    chemistry: BatteryChemistry::Auto,
                    score: if chg_same { 120 } else { 95 },
                    preview: format!("0→{cv}"),
                    reason: lang
                        .pick("插电翻转标志 (0→非0)", "Flips 0→nonzero on charge")
                        .to_string(),
                });
            } else if dis_same && chg_same && dis_vals[0] != chg_vals[0] {
                candidates.push(FieldCandidate {
                    kind: FieldCandidateKind::Charging,
                    offset: off,
                    format: ValueFormat::U8,
                    scale_max: 1,
                    chemistry: BatteryChemistry::Auto,
                    score: 75,
                    preview: format!("{}→{}", dis_vals[0], chg_vals[0]),
                    reason: lang
                        .pick("随充放电切换的字节", "Changes with power state")
                        .to_string(),
                });
            }
        }
    }

    // 2. Detect Percentage candidates (exact known_percent match or stable 1..=100)
    let known_samples: Vec<&DiffSample> = samples
        .iter()
        .filter(|s| s.known_percent.is_some())
        .collect();
    if !known_samples.is_empty() {
        for off in 1..min_len {
            // u8 0..100, 0..255, 0..10
            for &(scale_max, tol, label) in &[
                (100u16, 2i32, "0-100%"),
                (255u16, 4i32, "0-255"),
                (10u16, 10i32, "0-10"),
            ] {
                let ok = known_samples.iter().all(|s| {
                    let v = s.bytes[off] as u16;
                    if v > scale_max {
                        return false;
                    }
                    let scaled = ((v as f64 / scale_max as f64) * 100.0).round() as i32;
                    let target = s.known_percent.unwrap() as i32;
                    (scaled - target).abs() <= tol
                });
                if ok {
                    let latest = samples.last().unwrap().bytes[off];
                    let pct = ((latest as f64 / scale_max as f64) * 100.0).round() as u8;
                    candidates.push(FieldCandidate {
                        kind: FieldCandidateKind::Percent,
                        offset: off,
                        format: ValueFormat::U8,
                        scale_max,
                        chemistry: BatteryChemistry::Auto,
                        score: if scale_max == 100 { 130 } else { 105 },
                        preview: format!("{pct}%"),
                        reason: format!(
                            "{} ({label})",
                            lang.pick("匹配参考电量", "Matches known %")
                        ),
                    });
                }
            }
            // u16 per-mille (0..1000)
            if off + 1 < min_len {
                for fmt in [ValueFormat::U16Be, ValueFormat::U16Le] {
                    let ok = known_samples.iter().all(|s| {
                        let Some(v) = read_value(&s.bytes, off, fmt) else {
                            return false;
                        };
                        if v > 1000 {
                            return false;
                        }
                        let scaled = ((v as f64 / 1000.0) * 100.0).round() as i32;
                        let target = s.known_percent.unwrap() as i32;
                        (scaled - target).abs() <= 2
                    });
                    if ok {
                        let latest = read_value(&samples.last().unwrap().bytes, off, fmt).unwrap();
                        let pct = ((latest as f64 / 1000.0) * 100.0).round() as u8;
                        let tag = if fmt == ValueFormat::U16Be { "BE" } else { "LE" };
                        candidates.push(FieldCandidate {
                            kind: FieldCandidateKind::Percent,
                            offset: off,
                            format: fmt,
                            scale_max: 1000,
                            chemistry: BatteryChemistry::Auto,
                            score: 110,
                            preview: format!("{pct}%"),
                            reason: format!(
                                "{} (0-1000 {tag})",
                                lang.pick("匹配参考千分比", "Matches 0-1000")
                            ),
                        });
                    }
                }
            }
        }
    } else {
        for off in 1..min_len {
            let vals: Vec<u8> = samples.iter().map(|s| s.bytes[off]).collect();
            if vals.iter().all(|&v| (1..=100).contains(&v)) {
                let dis_vals: Vec<u8> = samples
                    .iter()
                    .filter(|s| !s.is_charging)
                    .map(|s| s.bytes[off])
                    .collect();
                let jitter = if dis_vals.len() >= 2 {
                    let min_v = *dis_vals.iter().min().unwrap() as i32;
                    let max_v = *dis_vals.iter().max().unwrap() as i32;
                    max_v - min_v
                } else {
                    0
                };
                if jitter <= 5 {
                    let latest = *vals.last().unwrap();
                    let score = if has_both_power_states { 58 } else { 52 } - jitter * 4;
                    candidates.push(FieldCandidate {
                        kind: FieldCandidateKind::Percent,
                        offset: off,
                        format: ValueFormat::U8,
                        scale_max: 100,
                        chemistry: BatteryChemistry::Auto,
                        score,
                        preview: format!("{latest}%"),
                        reason: lang
                            .pick("稳定 1-100 字节", "Stable 1-100 byte")
                            .to_string(),
                    });
                }
            }
        }
    }

    let charging_offsets: HashSet<usize> = candidates
        .iter()
        .filter(|c| c.kind == FieldCandidateKind::Charging && c.score >= 90)
        .map(|c| c.offset)
        .collect();

    // 3. Detect Voltage candidates (U16Be, U16Le, and U8 decivolts/centivolts)
    for off in 1..min_len {
        let mut formats = vec![ValueFormat::U8];
        if off + 1 < min_len {
            formats.push(ValueFormat::U16Be);
            formats.push(ValueFormat::U16Le);
        }
        for fmt in formats {
            let mut mvs = Vec::with_capacity(samples.len());
            let mut chems = Vec::with_capacity(samples.len());
            let mut valid = true;
            for s in samples {
                let Some(raw) = read_value(&s.bytes, off, fmt) else {
                    valid = false;
                    break;
                };
                // Avoid classifying trivial small integers (< 25) as voltage unless > 25 (2.5V+) or AA (9..16)
                if fmt == ValueFormat::U8 && !(28..=45).contains(&raw) {
                    valid = false;
                    break;
                }
                let Some(mv) = normalize_to_mv(raw as u32, VoltageUnit::Auto) else {
                    valid = false;
                    break;
                };
                let Some(chem) = infer_chemistry(mv, s.is_charging, None) else {
                    valid = false;
                    break;
                };
                mvs.push((mv, s.is_charging));
                chems.push(chem);
            }
            if !valid || mvs.is_empty() {
                continue;
            }

            // Require chemistry consistency across samples
            let base_chem = chems[0];
            if !chems.iter().all(|&c| {
                c == base_chem
                    || matches!(
                        (c, base_chem),
                        (BatteryChemistry::LiPo1S, BatteryChemistry::LiPo1SHv)
                            | (BatteryChemistry::LiPo1SHv, BatteryChemistry::LiPo1S)
                    )
            }) {
                continue;
            }

            let dis_mvs: Vec<u16> = mvs
                .iter()
                .filter(|&&(_, chg)| !chg)
                .map(|&(mv, _)| mv)
                .collect();
            let chg_mvs: Vec<u16> = mvs
                .iter()
                .filter(|&&(_, chg)| chg)
                .map(|&(mv, _)| mv)
                .collect();

            // Same-state jitter must be realistic (< 250mV)
            if dis_mvs.len() >= 2 {
                let spread = *dis_mvs.iter().max().unwrap() - *dis_mvs.iter().min().unwrap();
                if spread > 250 {
                    continue;
                }
            }

            let mut score = match fmt {
                ValueFormat::U16Be | ValueFormat::U16Le => 78,
                ValueFormat::U8 => 48,
            };

            let overlaps_charging_byte = charging_offsets.contains(&off)
                || (fmt != ValueFormat::U8 && charging_offsets.contains(&(off + 1)));
            if overlaps_charging_byte {
                score -= 35;
            }

            // Strong physical signal: voltage rises +20..+400mV when plugged in
            if !dis_mvs.is_empty() && !chg_mvs.is_empty() {
                let avg_dis = dis_mvs.iter().map(|&v| v as i32).sum::<i32>() / dis_mvs.len() as i32;
                let avg_chg = chg_mvs.iter().map(|&v| v as i32).sum::<i32>() / chg_mvs.len() as i32;
                let delta = avg_chg - avg_dis;
                if (20..=420).contains(&delta) {
                    score += 45;
                } else if delta < -50 {
                    score -= 35;
                }
            }

            if !known_samples.is_empty() {
                let avg_err: i32 = samples
                    .iter()
                    .zip(mvs.iter())
                    .filter_map(|(s, &(mv, chg))| {
                        let k = s.known_percent? as i32;
                        let (est, _) = voltage_mv_to_percent(mv, base_chem, chg, None, None)?;
                        Some((est as i32 - k).abs())
                    })
                    .sum::<i32>();
                if avg_err <= 20 * known_samples.len() as i32 {
                    score += 25;
                }
            }

            let (latest_mv, latest_chg) = *mvs.last().unwrap();
            let est_pct = voltage_mv_to_percent(latest_mv, base_chem, latest_chg, None, None)
                .map(|(p, _)| p)
                .unwrap_or(50);
            let fmt_tag = match fmt {
                ValueFormat::U16Be => "BE",
                ValueFormat::U16Le => "LE",
                ValueFormat::U8 => "0.1V",
            };
            candidates.push(FieldCandidate {
                kind: FieldCandidateKind::Voltage,
                offset: off,
                format: fmt,
                scale_max: 100,
                chemistry: base_chem,
                score,
                preview: format!("{:.2}V (~{}%)", latest_mv as f32 / 1000.0, est_pct),
                reason: format!(
                    "{} ({fmt_tag} · {})",
                    lang.pick("物理电压区间", "Voltage range"),
                    base_chem.label(lang)
                ),
            });
        }
    }

    candidates.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.offset.cmp(&b.offset)));
    candidates.truncate(14);

    DiffAnalysisResult {
        sample_count: samples.len(),
        min_len,
        constant_offsets,
        candidates,
    }
}

pub fn candidate_level_mode(c: &FieldCandidate) -> LevelMode {
    match c.kind {
        FieldCandidateKind::Voltage => LevelMode::Voltage,
        FieldCandidateKind::Percent | FieldCandidateKind::Charging => LevelMode::Percent,
    }
}

pub const WEBHID_SNIFFER_JS: &str = r#"(()=>{const d=HIDDevice.prototype,oS=d.sendReport,oF=d.sendFeatureReport,r={mode:"output_input",request_hex:"",responses:[]};d.sendReport=function(id,b){const u=[id,...new Uint8Array(b)];if(!r.request_hex)r.request_hex=u.map(x=>x.toString(16).padStart(2,"0")).join(" ");this.addEventListener("inputreport",e=>{const a=[e.reportId,...new Uint8Array(e.data.buffer)];const h=a.map(x=>x.toString(16).padStart(2,"0")).join(" ");if(!r.responses.includes(h))r.responses.push(h);console.log("VOLTDOCK_CAPTURE:"+JSON.stringify(r));},{once:false});return oS.apply(this,arguments);};d.sendFeatureReport=function(id,b){const u=[id,...new Uint8Array(b)];r.mode="feature_report";r.request_hex=u.map(x=>x.toString(16).padStart(2,"0")).join(" ");console.log("VOLTDOCK_CAPTURE:"+JSON.stringify(r));return oF.apply(this,arguments);};console.log("VoltDock WebHID sniffer armed! Trigger battery refresh on page.");})();"#;

#[derive(Debug, Clone)]
pub struct WebHidCapture {
    pub mode: HidProtocolMode,
    pub request_hex: String,
    pub responses: Vec<Vec<u8>>,
}

#[derive(Deserialize)]
struct RawWebHidJson {
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    request_hex: Option<String>,
    #[serde(default)]
    responses: Vec<String>,
}

pub fn parse_webhid_capture(raw_text: &str) -> Result<WebHidCapture> {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        bail!("剪贴板为空 / Clipboard is empty");
    }

    let json_slice = if let Some(idx) = trimmed.find("VOLTDOCK_CAPTURE:") {
        &trimmed[idx + "VOLTDOCK_CAPTURE:".len()..]
    } else {
        trimmed
    };

    if let Ok(parsed) = serde_json::from_str::<RawWebHidJson>(json_slice.trim()) {
        let mode = match parsed.mode.as_deref() {
            Some("feature_report") => HidProtocolMode::FeatureReport,
            Some("passive_input") => HidProtocolMode::PassiveInput,
            _ => HidProtocolMode::OutputInput,
        };
        let mut responses = Vec::new();
        for r in &parsed.responses {
            if let Ok(bytes) = parse_hex_bytes(r)
                && !bytes.is_empty()
            {
                responses.push(bytes);
            }
        }
        return Ok(WebHidCapture {
            mode,
            request_hex: parsed.request_hex.unwrap_or_default().trim().to_string(),
            responses,
        });
    }

    // Fallback plain text format: TX: ... / RX: ... or raw hex lines
    let mut request_hex = String::new();
    let mut responses = Vec::new();
    for line in trimmed.lines() {
        let l = line.trim();
        if l.is_empty() {
            continue;
        }
        if let Some(rest) = l.strip_prefix("TX:").or_else(|| l.strip_prefix("tx:")) {
            request_hex = rest.trim().to_string();
        } else if let Some(rest) = l.strip_prefix("RX:").or_else(|| l.strip_prefix("rx:")) {
            if let Ok(b) = parse_hex_bytes(rest)
                && !b.is_empty()
            {
                responses.push(b);
            }
        } else if let Ok(b) = parse_hex_bytes(l)
            && b.len() >= 2
        {
            if request_hex.is_empty() {
                request_hex = l.to_string();
            } else {
                responses.push(b);
            }
        }
    }

    if request_hex.is_empty() && responses.is_empty() {
        bail!("未能解析 WebHID 抓包内容或 TX/RX 十六进制行");
    }

    Ok(WebHidCapture {
        mode: HidProtocolMode::OutputInput,
        request_hex,
        responses,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolates_voltage_and_charging_from_noisy_packet() {
        let mut p_dis = vec![0xAAu8; 32];
        p_dis[0] = 0x08;
        p_dis[1] = 0x04;
        p_dis[3] = 42; // constant noise in 1..100
        p_dis[7] = 0x00; // discharging
        p_dis[8] = 0x0E;
        p_dis[9] = 0xDF; // 3807 mV BE

        let mut p_chg = p_dis.clone();
        p_chg[7] = 0x01; // charging
        p_chg[8] = 0x0F;
        p_chg[9] = 0x5A; // 3930 mV BE (+123 mV IR rise)

        let res = analyze_diff_samples(
            &[
                DiffSample {
                    bytes: p_dis,
                    is_charging: false,
                    known_percent: None,
                },
                DiffSample {
                    bytes: p_chg,
                    is_charging: true,
                    known_percent: None,
                },
            ],
            LanguagePreference::En,
        );

        let top_chg = res
            .candidates
            .iter()
            .find(|c| c.kind == FieldCandidateKind::Charging)
            .unwrap();
        assert_eq!(top_chg.offset, 7);

        let top_volt = res
            .candidates
            .iter()
            .find(|c| c.kind == FieldCandidateKind::Voltage)
            .unwrap();
        assert_eq!(top_volt.offset, 8);
        assert_eq!(top_volt.format, ValueFormat::U16Be);
        assert_eq!(top_volt.chemistry, BatteryChemistry::LiPo1S);
    }

    #[test]
    fn known_percent_finds_direct_and_scaled_255() {
        let mut s1 = vec![0u8; 16];
        s1[0] = 0x11;
        s1[4] = 80; // direct 0..100
        s1[10] = 204; // 204/255 = 80%

        let res = analyze_diff_samples(
            &[DiffSample {
                bytes: s1,
                is_charging: false,
                known_percent: Some(80),
            }],
            LanguagePreference::En,
        );

        assert!(
            res.candidates
                .iter()
                .any(|c| c.kind == FieldCandidateKind::Percent && c.offset == 4 && c.scale_max == 100)
        );
        assert!(
            res.candidates
                .iter()
                .any(|c| c.kind == FieldCandidateKind::Percent && c.offset == 10 && c.scale_max == 255)
        );
    }

    #[test]
    fn parses_webhid_json_and_text_captures() {
        let json_txt = r#"VOLTDOCK_CAPTURE:{"mode":"output_input","request_hex":"08 04 00","responses":["08 04 00 00 00 00 52 00"]}"#;
        let cap = parse_webhid_capture(json_txt).unwrap();
        assert_eq!(cap.mode, HidProtocolMode::OutputInput);
        assert_eq!(cap.request_hex, "08 04 00");
        assert_eq!(cap.responses.len(), 1);
        assert_eq!(cap.responses[0][6], 0x52);

        let plain = "TX: 11 06\nRX: 11 06 53 52 4A\n";
        let cap2 = parse_webhid_capture(plain).unwrap();
        assert_eq!(cap2.request_hex, "11 06");
        assert_eq!(cap2.responses.len(), 1);
    }
}
