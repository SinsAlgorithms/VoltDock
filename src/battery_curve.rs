use serde::{Deserialize, Serialize};

use crate::config::LanguagePreference;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BatteryChemistry {
    #[default]
    Auto,
    #[serde(rename = "li_po_1s")]
    LiPo1S,
    #[serde(rename = "li_po_1s_hv")]
    LiPo1SHv,
    #[serde(rename = "alkaline_1x_aa")]
    Alkaline1xAA,
    #[serde(rename = "nimh_1x_aa")]
    NiMH1xAA,
    #[serde(rename = "alkaline_2x_aa")]
    Alkaline2xAA,
    #[serde(rename = "li_po_2s")]
    LiPo2S,
}

impl BatteryChemistry {
    pub fn label(self, lang: LanguagePreference) -> &'static str {
        match (self, lang) {
            (BatteryChemistry::Auto, LanguagePreference::Zh) => "自动识别",
            (BatteryChemistry::Auto, LanguagePreference::En) => "Auto",
            (BatteryChemistry::LiPo1S, LanguagePreference::Zh) => "锂电 1S (3.7V)",
            (BatteryChemistry::LiPo1S, LanguagePreference::En) => "1S LiPo (3.7V)",
            (BatteryChemistry::LiPo1SHv, LanguagePreference::Zh) => "高压锂电 (3.85V)",
            (BatteryChemistry::LiPo1SHv, LanguagePreference::En) => "1S HV LiPo",
            (BatteryChemistry::Alkaline1xAA, LanguagePreference::Zh) => "单节 AA/AAA",
            (BatteryChemistry::Alkaline1xAA, LanguagePreference::En) => "1x AA/AAA",
            (BatteryChemistry::NiMH1xAA, LanguagePreference::Zh) => "单节 NiMH",
            (BatteryChemistry::NiMH1xAA, LanguagePreference::En) => "1x NiMH",
            (BatteryChemistry::Alkaline2xAA, LanguagePreference::Zh) => "双节 AA/AAA",
            (BatteryChemistry::Alkaline2xAA, LanguagePreference::En) => "2x AA/AAA",
            (BatteryChemistry::LiPo2S, LanguagePreference::Zh) => "双串锂电 2S",
            (BatteryChemistry::LiPo2S, LanguagePreference::En) => "2S LiPo",
        }
    }

    pub fn next_user_choice(self) -> Self {
        match self {
            BatteryChemistry::Auto => BatteryChemistry::LiPo1S,
            BatteryChemistry::LiPo1S => BatteryChemistry::Alkaline1xAA,
            BatteryChemistry::Alkaline1xAA => BatteryChemistry::Alkaline2xAA,
            BatteryChemistry::Alkaline2xAA => BatteryChemistry::LiPo2S,
            BatteryChemistry::LiPo2S | BatteryChemistry::LiPo1SHv | BatteryChemistry::NiMH1xAA => {
                BatteryChemistry::Auto
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VoltageUnit {
    #[default]
    Auto,
    Millivolts,
    Centivolts,
    Decivolts,
    Microvolts100,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct VoltageCalibration {
    pub chemistry: BatteryChemistry,
    pub offset_mv: i32,
    pub observed_max_mv: Option<u16>,
    pub observed_min_mv: Option<u16>,
}

const CURVE_LIPO_1S: &[(u16, u8)] = &[
    (4186, 100),
    (4067, 90),
    (3989, 80),
    (3922, 70),
    (3859, 60),
    (3807, 50),
    (3761, 40),
    (3722, 30),
    (3682, 20),
    (3620, 10),
    (3500, 0),
];

const CURVE_LIPO_1S_HV: &[(u16, u8)] = &[
    (4320, 100),
    (4200, 90),
    (4100, 80),
    (4010, 70),
    (3920, 60),
    (3850, 50),
    (3790, 40),
    (3740, 30),
    (3690, 20),
    (3630, 10),
    (3450, 0),
];

const CURVE_ALKALINE_1XAA: &[(u16, u8)] = &[
    (1550, 100),
    (1460, 90),
    (1390, 80),
    (1340, 70),
    (1290, 60),
    (1250, 50),
    (1210, 40),
    (1170, 30),
    (1120, 20),
    (1060, 10),
    (950, 0),
];

const CURVE_NIMH_1XAA: &[(u16, u8)] = &[
    (1380, 100),
    (1310, 90),
    (1280, 80),
    (1260, 70),
    (1245, 60),
    (1230, 50),
    (1215, 40),
    (1200, 30),
    (1175, 20),
    (1130, 10),
    (1050, 0),
];

const CURVE_ALKALINE_2XAA: &[(u16, u8)] = &[
    (3100, 100),
    (2920, 90),
    (2780, 80),
    (2680, 70),
    (2580, 60),
    (2500, 50),
    (2420, 40),
    (2340, 30),
    (2240, 20),
    (2120, 10),
    (1900, 0),
];

const CURVE_LIPO_2S: &[(u16, u8)] = &[
    (8372, 100),
    (8134, 90),
    (7978, 80),
    (7844, 70),
    (7718, 60),
    (7614, 50),
    (7522, 40),
    (7444, 30),
    (7364, 20),
    (7240, 10),
    (7000, 0),
];

/// Normalizes a raw integer voltage reading into millivolts (mV).
pub fn normalize_to_mv(raw: u32, unit: VoltageUnit) -> Option<u16> {
    match unit {
        VoltageUnit::Millivolts => (700..=9500).contains(&raw).then_some(raw as u16),
        VoltageUnit::Centivolts => (70..=950).contains(&raw).then_some((raw * 10) as u16),
        VoltageUnit::Decivolts => (7..=95).contains(&raw).then_some((raw * 100) as u16),
        VoltageUnit::Microvolts100 => (7000..=95000).contains(&raw).then_some((raw / 10) as u16),
        VoltageUnit::Auto => match raw {
            0 => None,
            8..=45 => Some((raw * 100) as u16),
            80..=450 => Some((raw * 10) as u16),
            750..=9000 => Some(raw as u16),
            9001..=45000 => Some((raw / 10) as u16),
            _ => None,
        },
    }
}

/// Infers battery chemistry from millivolt magnitude and charging state.
pub fn infer_chemistry(
    mv: u16,
    is_charging: bool,
    observed_max_mv: Option<u16>,
) -> Option<BatteryChemistry> {
    if (6200..=8800).contains(&mv) {
        Some(BatteryChemistry::LiPo2S)
    } else if (3150..=4550).contains(&mv) || (is_charging && (2850..3150).contains(&mv)) {
        if observed_max_mv.is_some_and(|m| m >= 4280) || (!is_charging && mv >= 4280) {
            Some(BatteryChemistry::LiPo1SHv)
        } else {
            Some(BatteryChemistry::LiPo1S)
        }
    } else if !is_charging && (1750..3150).contains(&mv) {
        Some(BatteryChemistry::Alkaline2xAA)
    } else if (800..1750).contains(&mv) {
        Some(if is_charging {
            BatteryChemistry::NiMH1xAA
        } else {
            BatteryChemistry::Alkaline1xAA
        })
    } else {
        None
    }
}

pub fn default_curve_for_chemistry(chem: BatteryChemistry) -> &'static [(u16, u8)] {
    match chem {
        BatteryChemistry::Auto | BatteryChemistry::LiPo1S => CURVE_LIPO_1S,
        BatteryChemistry::LiPo1SHv => CURVE_LIPO_1S_HV,
        BatteryChemistry::Alkaline1xAA => CURVE_ALKALINE_1XAA,
        BatteryChemistry::NiMH1xAA => CURVE_NIMH_1XAA,
        BatteryChemistry::Alkaline2xAA => CURVE_ALKALINE_2XAA,
        BatteryChemistry::LiPo2S => CURVE_LIPO_2S,
    }
}

fn charging_compensation_mv(chem: BatteryChemistry) -> i32 {
    match chem {
        BatteryChemistry::LiPo1S | BatteryChemistry::LiPo1SHv | BatteryChemistry::Auto => 110,
        BatteryChemistry::LiPo2S => 220,
        BatteryChemistry::NiMH1xAA => 60,
        BatteryChemistry::Alkaline1xAA | BatteryChemistry::Alkaline2xAA => 0,
    }
}

/// Piecewise linear interpolation over a voltage->percent curve (handles unsorted input).
pub fn interpolate_curve(mv: u16, curve: &[(u16, u8)]) -> u8 {
    if curve.is_empty() {
        return 50;
    }
    if curve.len() == 1 {
        return curve[0].1.min(100);
    }
    let mut sorted: Vec<(u16, u8)> = curve.to_vec();
    sorted.sort_by_key(|a| std::cmp::Reverse(a.0));

    if mv >= sorted[0].0 {
        return sorted[0].1.min(100);
    }
    if mv <= sorted[sorted.len() - 1].0 {
        return sorted[sorted.len() - 1].1.min(100);
    }
    for w in sorted.windows(2) {
        let (v_hi, p_hi) = w[0];
        let (v_lo, p_lo) = w[1];
        if mv <= v_hi && mv >= v_lo {
            if v_hi == v_lo {
                return p_hi.min(100);
            }
            let num = (mv - v_lo) as i32 * (p_hi as i32 - p_lo as i32);
            let den = (v_hi - v_lo) as i32;
            return (p_lo as i32 + num / den).clamp(0, 100) as u8;
        }
    }
    50
}

pub fn resolve_chemistry(
    mv: u16,
    requested: BatteryChemistry,
    is_charging: bool,
    cal: Option<&VoltageCalibration>,
) -> Option<BatteryChemistry> {
    let preferred = match cal {
        Some(c) if c.chemistry != BatteryChemistry::Auto => c.chemistry,
        _ => requested,
    };
    if preferred != BatteryChemistry::Auto {
        Some(preferred)
    } else {
        infer_chemistry(mv, is_charging, cal.and_then(|c| c.observed_max_mv))
    }
}

/// Converts a millivolt reading to `(percent, resolved_chemistry)` applying optional
/// user/observed calibration, charging IR compensation, and custom or built-in curves.
pub fn voltage_mv_to_percent(
    mv: u16,
    chemistry: BatteryChemistry,
    is_charging: bool,
    cal: Option<&VoltageCalibration>,
    custom_curve: Option<&[(u16, u8)]>,
) -> Option<(u8, BatteryChemistry)> {
    let resolved = resolve_chemistry(mv, chemistry, is_charging, cal)?;
    let offset = cal.map(|c| c.offset_mv).unwrap_or(0);
    let comp = if is_charging {
        charging_compensation_mv(resolved)
    } else {
        0
    };
    let effective_mv = (mv as i32 + offset - comp).clamp(0, 20_000) as u16;

    if let Some(custom) = custom_curve
        && !custom.is_empty()
    {
        return Some((interpolate_curve(effective_mv, custom), resolved));
    }

    let base = default_curve_for_chemistry(resolved);
    // If no explicit user offset is set and we observed a slightly lower full-charge voltage
    // due to ADC resistor tolerance (e.g., 4050mV full), adapt upper anchor within safe margin.
    if offset == 0
        && let Some(c) = cal
        && let Some(obs_max) = c.observed_max_mv
    {
        let nominal_max = base[0].0;
        let nominal_min = base[base.len() - 1].0;
        if obs_max >= nominal_min + 250 && obs_max + 40 < nominal_max && nominal_max - obs_max <= 300
        {
            let shift = (nominal_max - obs_max) as i32;
            let shifted_mv = (effective_mv as i32 + shift).clamp(0, 20_000) as u16;
            return Some((interpolate_curve(shifted_mv, base), resolved));
        }
    }

    Some((interpolate_curve(effective_mv, base), resolved))
}

/// Computes `offset_mv` so `current_mv` maps to the 100% anchor of `chemistry`.
pub fn compute_full_calibration_offset(
    current_mv: u16,
    chemistry: BatteryChemistry,
    is_charging: bool,
) -> i32 {
    compute_target_percent_offset(current_mv, 100, chemistry, is_charging)
}

/// Computes `offset_mv` so `current_mv` maps to `target_pct` on `chemistry`'s curve.
pub fn compute_target_percent_offset(
    current_mv: u16,
    target_pct: u8,
    chemistry: BatteryChemistry,
    is_charging: bool,
) -> i32 {
    let resolved = resolve_chemistry(current_mv, chemistry, is_charging, None)
        .unwrap_or(BatteryChemistry::LiPo1S);
    let curve = default_curve_for_chemistry(resolved);
    let target_mv = percent_to_curve_mv(target_pct.min(100), curve) as i32;
    let comp = if is_charging {
        charging_compensation_mv(resolved)
    } else {
        0
    };
    // effective_mv = current_mv + offset - comp == target_mv
    (target_mv + comp - current_mv as i32).clamp(-1500, 1500)
}

fn percent_to_curve_mv(target_pct: u8, curve: &[(u16, u8)]) -> u16 {
    if curve.is_empty() {
        return 4186;
    }
    if target_pct >= curve[0].1 {
        return curve[0].0;
    }
    if target_pct <= curve[curve.len() - 1].1 {
        return curve[curve.len() - 1].0;
    }
    for w in curve.windows(2) {
        let (v_hi, p_hi) = w[0];
        let (v_lo, p_lo) = w[1];
        if target_pct <= p_hi && target_pct >= p_lo {
            if p_hi == p_lo {
                return v_hi;
            }
            let num = (target_pct - p_lo) as i32 * (v_hi as i32 - v_lo as i32);
            let den = (p_hi - p_lo) as i32;
            return (v_lo as i32 + num / den).clamp(0, 20_000) as u16;
        }
    }
    curve[0].0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_voltage_units_automatically() {
        assert_eq!(normalize_to_mv(0, VoltageUnit::Auto), None);
        assert_eq!(normalize_to_mv(38, VoltageUnit::Auto), Some(3800));
        assert_eq!(normalize_to_mv(385, VoltageUnit::Auto), Some(3850));
        assert_eq!(normalize_to_mv(3842, VoltageUnit::Auto), Some(3842));
        assert_eq!(normalize_to_mv(38420, VoltageUnit::Auto), Some(3842));
        assert_eq!(normalize_to_mv(15, VoltageUnit::Auto), Some(1500));
        assert_eq!(normalize_to_mv(385, VoltageUnit::Centivolts), Some(3850));
        assert_eq!(normalize_to_mv(41, VoltageUnit::Decivolts), Some(4100));
    }

    #[test]
    fn infers_chemistries_and_evaluates_nonlinear_curves() {
        assert_eq!(
            infer_chemistry(3820, false, None),
            Some(BatteryChemistry::LiPo1S)
        );
        assert_eq!(
            infer_chemistry(4320, false, None),
            Some(BatteryChemistry::LiPo1SHv)
        );
        assert_eq!(
            infer_chemistry(1350, false, None),
            Some(BatteryChemistry::Alkaline1xAA)
        );
        assert_eq!(
            infer_chemistry(2600, false, None),
            Some(BatteryChemistry::Alkaline2xAA)
        );
        assert_eq!(
            infer_chemistry(7600, false, None),
            Some(BatteryChemistry::LiPo2S)
        );

        let (p50, chem) =
            voltage_mv_to_percent(3807, BatteryChemistry::Auto, false, None, None).unwrap();
        assert_eq!(chem, BatteryChemistry::LiPo1S);
        assert_eq!(p50, 50);

        let (p_aa, chem_aa) =
            voltage_mv_to_percent(1250, BatteryChemistry::Auto, false, None, None).unwrap();
        assert_eq!(chem_aa, BatteryChemistry::Alkaline1xAA);
        assert_eq!(p_aa, 50);
    }

    #[test]
    fn charging_compensation_and_full_calibration() {
        let (p_dis, _) =
            voltage_mv_to_percent(3922, BatteryChemistry::LiPo1S, false, None, None).unwrap();
        let (p_chg, _) =
            voltage_mv_to_percent(3922, BatteryChemistry::LiPo1S, true, None, None).unwrap();
        assert_eq!(p_dis, 70);
        assert!(p_chg < p_dis);

        // Device whose ADC reads 4050mV when full
        let off = compute_full_calibration_offset(4050, BatteryChemistry::LiPo1S, false);
        let cal = VoltageCalibration {
            chemistry: BatteryChemistry::LiPo1S,
            offset_mv: off,
            observed_max_mv: None,
            observed_min_mv: None,
        };
        let (p_cal, _) =
            voltage_mv_to_percent(4050, BatteryChemistry::Auto, false, Some(&cal), None).unwrap();
        assert_eq!(p_cal, 100);

        let off_50 = compute_target_percent_offset(3720, 50, BatteryChemistry::LiPo1S, false);
        let cal_50 = VoltageCalibration {
            chemistry: BatteryChemistry::LiPo1S,
            offset_mv: off_50,
            ..Default::default()
        };
        let (p_mid, _) =
            voltage_mv_to_percent(3720, BatteryChemistry::Auto, false, Some(&cal_50), None)
                .unwrap();
        assert_eq!(p_mid, 50);
    }
}
