use std::collections::BTreeMap;

use chrono::Local;

use crate::battery_curve::{BatteryChemistry, VoltageUnit, normalize_to_mv, voltage_mv_to_percent};
use crate::model::{ConnectionType, DeviceKind, DeviceReading, PowerState};
use crate::providers::{BatteryProvider, ProviderContext};
use crate::transport::hid::{HidDeviceInfo, HidHandle};

const VID_LOGITECH: u16 = 0x046D;
const VID_RAZER: u16 = 0x1532;
const VID_STEELSERIES: u16 = 0x1038;
const VID_HYPERX_HP: u16 = 0x03F0;
const VID_HYPERX_KINGSTON: u16 = 0x0951;
const VID_CORSAIR: u16 = 0x1B1C;

pub struct Brands24GProvider;

// ============================================================================
// 1. Logitech HID++ 2.0 (Lightspeed / Unifying / Bolt / Wired / Headsets)
// ============================================================================

const HIDPP_LONG_REPORT: u8 = 0x11;
const HIDPP_SWID: u8 = 0x0A;

pub fn build_hidpp_request(slot: u8, feat_idx: u8, func: u8, params: &[u8]) -> [u8; 20] {
    let mut pkt = [0u8; 20];
    pkt[0] = HIDPP_LONG_REPORT;
    pkt[1] = slot;
    pkt[2] = feat_idx;
    pkt[3] = ((func & 0x0F) << 4) | (HIDPP_SWID & 0x0F);
    let copy_len = params.len().min(16);
    pkt[4..4 + copy_len].copy_from_slice(&params[..copy_len]);
    pkt
}

pub fn hidpp_voltage_to_percent(mv: u16) -> u8 {
    voltage_mv_to_percent(mv, BatteryChemistry::LiPo1S, false, None, None)
        .map(|(p, _)| p)
        .unwrap_or(50)
}

pub fn parse_hidpp_1004_or_1000(params: &[u8]) -> Option<(u8, PowerState)> {
    if params.len() < 3 {
        return None;
    }
    let pct = params[0];
    if pct > 100 {
        return None;
    }
    let state = match params[2] {
        1 | 4 => PowerState::Charging,
        2 | 3 => PowerState::Full,
        _ => PowerState::Discharging,
    };
    Some((pct, state))
}

fn hidpp_exchange(
    handle: &HidHandle,
    slot: u8,
    feat_idx: u8,
    func: u8,
    params: &[u8],
) -> Option<Vec<u8>> {
    let req = build_hidpp_request(slot, feat_idx, func, params);
    let expected_sub = ((func & 0x0F) << 4) | (HIDPP_SWID & 0x0F);
    handle
        .write_and_read_queued(&req, 20, 260, 4, |pkt| {
            if pkt.len() < 7 || pkt[1] != slot {
                return false;
            }
            if matches!(pkt[0], 0x10 | 0x11) && (pkt[2] == 0x8F || pkt[2] == 0xFF) {
                return true; // HID++ error reply
            }
            pkt[0] == HIDPP_LONG_REPORT && pkt[2] == feat_idx && pkt[3] == expected_sub
        })
        .ok()
        .flatten()
}

fn is_hidpp_error(pkt: &[u8]) -> bool {
    pkt.len() >= 6 && (pkt[2] == 0x8F || pkt[2] == 0xFF)
}

fn hidpp_find_feature(handle: &HidHandle, slot: u8, feature_id: u16) -> Option<u8> {
    let hi = (feature_id >> 8) as u8;
    let lo = (feature_id & 0xFF) as u8;
    let resp = hidpp_exchange(handle, slot, 0x00, 0x00, &[hi, lo])?;
    if is_hidpp_error(&resp) || resp.len() < 5 || resp[4] == 0 {
        return None;
    }
    Some(resp[4])
}

fn hidpp10_exchange(handle: &HidHandle, slot: u8, reg: u8) -> Option<Vec<u8>> {
    let req = [0x10u8, slot, 0x81, reg, 0x00, 0x00, 0x00];
    handle
        .write_and_read_queued(&req, 7, 220, 4, |pkt| {
            pkt.len() >= 7 && pkt[0] == 0x10 && pkt[1] == slot && pkt[3] == reg
        })
        .ok()
        .flatten()
}

fn parse_hidpp10_battery(reg: u8, pkt: &[u8]) -> Option<(u8, PowerState, bool)> {
    if pkt.len() < 7 {
        return None;
    }
    if reg == 0x0D {
        // Battery Mileage register: pkt[4] = pct 0..=100, pkt[6] = charge status
        let pct = pkt[4];
        if pct > 100 {
            return None;
        }
        let state = match pkt[6] {
            0x01..=0x04 => PowerState::Charging,
            _ if pct == 100 => PowerState::Full,
            _ => PowerState::Discharging,
        };
        return Some((pct, state, false));
    }
    if reg == 0x07 {
        // Legacy Battery Status register: pkt[4] = discrete bar (1/3/5/7) or 0..100
        let lvl = pkt[4];
        let chg = pkt[5];
        let state = match chg {
            0x21..=0x26 => PowerState::Charging,
            0x20 => PowerState::Full,
            _ => PowerState::Discharging,
        };
        let (pct, approx) = match lvl {
            1 => (5, true),
            3 => (20, true),
            5 => (55, true),
            7 => (90, true),
            v if v <= 100 => (v, false),
            _ => return None,
        };
        return Some((pct, state, approx));
    }
    None
}

fn poll_logitech(hid_devices: &[HidDeviceInfo], diag: &mut Vec<String>) -> Vec<DeviceReading> {
    let mut out = Vec::new();
    let mut seen_paths = Vec::new();

    for d in hid_devices {
        if d.vendor_id != VID_LOGITECH {
            continue;
        }
        let is_long_hidpp = (d.usage_page == 0xFF00 && d.usage == 0x0002)
            || (d.usage_page == 0xFF43 && d.usage == 0x0202)
            || (d.usage_page == 0x000C && d.product_id == 0x0AA8); // G535
        if !is_long_hidpp || d.output_report_len < 20 {
            continue;
        }
        if seen_paths.contains(&d.path) {
            continue;
        }
        seen_paths.push(d.path.clone());

        let Ok(handle) = HidHandle::open(&d.path, true) else {
            continue;
        };

        let is_receiver = d.usage_page == 0xFF00
            && (d.product.to_ascii_lowercase().contains("receiver")
                || d.product.to_ascii_lowercase().contains("lightspeed")
                || d.product.to_ascii_lowercase().contains("bolt")
                || d.product.to_ascii_lowercase().contains("unifying"));

        let slots: &[u8] = if is_receiver { &[1, 2, 3, 4, 5, 6] } else { &[0xFF] };

        for &slot in slots {
            // Ping via Root feature 0x0000 fn 1
            let Some(ping) = hidpp_exchange(&handle, slot, 0x00, 0x01, &[0, 0, 0x5A]) else {
                continue;
            };
            let mut battery: Option<(u8, PowerState, Option<u16>, bool)> = None;
            if is_hidpp_error(&ping) {
                // HID++ 1.0 fallback (short 0x10 register 0x0D mileage -> 0x07 status)
                if ping.len() >= 3 && ping[2] == 0x8F {
                    if let Some(resp) = hidpp10_exchange(&handle, slot, 0x0D)
                        && let Some((p, st, approx)) = parse_hidpp10_battery(0x0D, &resp)
                    {
                        battery = Some((p, st, None, approx));
                    } else if let Some(resp) = hidpp10_exchange(&handle, slot, 0x07)
                        && let Some((p, st, approx)) = parse_hidpp10_battery(0x07, &resp)
                    {
                        battery = Some((p, st, None, approx));
                    }
                }
                if battery.is_none() {
                    continue;
                }
            }
            // Try 0x1004 (Unified Battery) -> 0x1000 (Battery Status) -> 0x1001 (Voltage) -> 0x1F20 (ADC)
            if let Some(idx) = hidpp_find_feature(&handle, slot, 0x1004)
                && let Some(resp) = hidpp_exchange(&handle, slot, idx, 0x01, &[])
                && !is_hidpp_error(&resp)
                && let Some((p, st)) = parse_hidpp_1004_or_1000(&resp[4..])
            {
                battery = Some((p, st, None, false));
            }
            if battery.is_none()
                && let Some(idx) = hidpp_find_feature(&handle, slot, 0x1000)
                && let Some(resp) = hidpp_exchange(&handle, slot, idx, 0x00, &[])
                && !is_hidpp_error(&resp)
                && let Some((p, st)) = parse_hidpp_1004_or_1000(&resp[4..])
            {
                battery = Some((p, st, None, false));
            }
            if battery.is_none()
                && let Some(idx) = hidpp_find_feature(&handle, slot, 0x1001)
                && let Some(resp) = hidpp_exchange(&handle, slot, idx, 0x00, &[])
                && !is_hidpp_error(&resp)
                && resp.len() >= 7
            {
                let mv = u16::from_be_bytes([resp[4], resp[5]]);
                let chg = (resp[6] & 0x80) != 0;
                let pct = hidpp_voltage_to_percent(mv);
                battery = Some((
                    pct,
                    if chg {
                        PowerState::Charging
                    } else {
                        PowerState::Discharging
                    },
                    Some(mv),
                    true,
                ));
            }
            if battery.is_none()
                && let Some(idx) = hidpp_find_feature(&handle, slot, 0x1F20)
                && let Some(resp) = hidpp_exchange(&handle, slot, idx, 0x00, &[])
                && !is_hidpp_error(&resp)
                && resp.len() >= 7
            {
                let mv = u16::from_be_bytes([resp[4], resp[5]]);
                let chg = (resp[6] & 0x80) != 0;
                battery = Some((
                    hidpp_voltage_to_percent(mv),
                    if chg {
                        PowerState::Charging
                    } else {
                        PowerState::Discharging
                    },
                    Some(mv),
                    true,
                ));
            }

            let Some((pct, st, voltage_mv, approximate)) = battery else {
                continue;
            };

            let mut dev_name = d.product.trim().to_string();
            // Try reading real device name via feature 0x0005 (GetDeviceNameType)
            if let Some(name_idx) = hidpp_find_feature(&handle, slot, 0x0005)
                && let Some(len_resp) = hidpp_exchange(&handle, slot, name_idx, 0x00, &[])
                && !is_hidpp_error(&len_resp)
                && len_resp.len() >= 5
            {
                let total_len = (len_resp[4] as usize).min(48);
                let mut raw_name = Vec::new();
                while raw_name.len() < total_len {
                    if let Some(chunk) =
                        hidpp_exchange(&handle, slot, name_idx, 0x01, &[raw_name.len() as u8])
                        && !is_hidpp_error(&chunk)
                        && chunk.len() > 4
                    {
                        raw_name.extend_from_slice(&chunk[4..]);
                    } else {
                        break;
                    }
                }
                raw_name.truncate(total_len);
                let s = String::from_utf8_lossy(&raw_name).trim_matches('\0').trim().to_string();
                if !s.is_empty() {
                    dev_name = s;
                }
            }
            if dev_name.is_empty() {
                dev_name = "Logitech 无线设备".to_string();
            }

            let lower = dev_name.to_ascii_lowercase();
            let kind = if d.usage_page == 0xFF43
                || lower.contains("headset")
                || lower.contains("g733")
                || lower.contains("g535")
                || lower.contains("g pro x")
            {
                DeviceKind::Headset
            } else if lower.contains("keyboard") || lower.starts_with("g915") || lower.contains("mx keys") {
                DeviceKind::Keyboard
            } else {
                DeviceKind::Mouse
            };

            diag.push(format!(
                "[logitech] {:04X} slot={slot} '{dev_name}' -> {pct}% st={st:?}",
                d.product_id
            ));
            out.push(DeviceReading {
                id: format!("logi:{:04x}:slot{slot}", d.product_id),
                name: dev_name,
                brand: Some("Logitech".to_string()),
                kind,
                connection: if slot == 0xFF && st == PowerState::Charging {
                    ConnectionType::Wired
                } else {
                    ConnectionType::Dongle24G
                },
                battery_percent: Some(pct),
                power_state: st,
                provider: "logitech_hidpp".to_string(),
                vid_pid: Some((VID_LOGITECH, d.product_id)),
                mac_address: None,
                last_seen: Local::now(),
                approximate,
                detail: None,
                voltage_mv,
            });
        }
    }
    out
}

// ============================================================================
// 2. Razer Wireless 90-byte Feature Report Protocol
// ============================================================================

pub fn build_razer_feature(tx_id: u8, cmd_class: u8, cmd_id: u8) -> [u8; 91] {
    // Index 0 is Report ID 0x00 for HidD_SetFeature; bytes 1..91 are the 90-byte Razer report
    let mut buf = [0u8; 91];
    buf[1] = 0x00; // status = new command
    buf[2] = tx_id;
    buf[6] = 0x02; // data size
    buf[7] = cmd_class;
    buf[8] = cmd_id;
    let mut crc = 0u8;
    for &b in &buf[3..89] {
        crc ^= b;
    }
    buf[89] = crc;
    buf
}

pub fn parse_razer_battery(resp: &[u8]) -> Option<u8> {
    // HidD_GetFeature returns 91 bytes with report ID 0x00 at index 0 -> payload starts at 1
    let off = if resp.len() >= 91 && resp[0] == 0x00 {
        1
    } else if resp.len() >= 90 {
        0
    } else {
        return None;
    };
    let status = resp[off];
    if status != 0x02 {
        return None;
    }
    let raw = resp[off + 9]; // args[1]
    Some(((raw as f64 / 255.0) * 100.0).round().clamp(0.0, 100.0) as u8)
}

fn poll_razer(hid_devices: &[HidDeviceInfo], diag: &mut Vec<String>) -> Vec<DeviceReading> {
    let mut grouped: BTreeMap<u16, Vec<&HidDeviceInfo>> = BTreeMap::new();
    for d in hid_devices {
        if d.vendor_id == VID_RAZER && d.feature_report_len >= 90 {
            grouped.entry(d.product_id).or_default().push(d);
        }
    }
    let mut out = Vec::new();
    for (pid, cols) in grouped {
        for col in cols {
            let Ok(handle) = HidHandle::open(&col.path, false) else {
                continue;
            };
            let mut got_pct = None;
            let mut used_tx = 0x1F;
            for tx in [0x1F, 0x3F, 0xFF] {
                let req = build_razer_feature(tx, 0x07, 0x80);
                if handle.set_feature(&req).is_ok() {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                    if let Ok(resp) = handle.get_feature(0x00, 91)
                        && let Some(pct) = parse_razer_battery(&resp)
                    {
                        got_pct = Some(pct);
                        used_tx = tx;
                        break;
                    }
                }
            }
            if let Some(pct) = got_pct {
                let mut charging = false;
                let req_chg = build_razer_feature(used_tx, 0x07, 0x84);
                if handle.set_feature(&req_chg).is_ok() {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    if let Ok(resp) = handle.get_feature(0x00, 91) {
                        let off = if resp.len() >= 91 && resp[0] == 0x00 { 1 } else { 0 };
                        if resp[off] == 0x02 {
                            charging = resp[off + 9] != 0;
                        }
                    }
                }
                let name = if col.product.trim().is_empty() {
                    format!("Razer 无线设备 (0x{pid:04X})")
                } else {
                    col.product.trim().to_string()
                };
                let lower = name.to_ascii_lowercase();
                let kind = if lower.contains("blackshark")
                    || lower.contains("barracuda")
                    || lower.contains("kraken")
                    || lower.contains("nari")
                {
                    DeviceKind::Headset
                } else if lower.contains("keyboard") || lower.contains("blackwidow") || lower.contains("deathstalker") {
                    DeviceKind::Keyboard
                } else {
                    DeviceKind::Mouse
                };
                diag.push(format!("[razer] 1532:{pid:04X} '{name}' -> {pct}% charging={charging}"));
                out.push(DeviceReading {
                    id: format!("razer:{pid:04x}"),
                    name,
                    brand: Some("Razer".to_string()),
                    kind,
                    connection: ConnectionType::Dongle24G,
                    battery_percent: Some(pct),
                    power_state: if charging {
                        PowerState::Charging
                    } else {
                        PowerState::Discharging
                    },
                    provider: "razer_hid".to_string(),
                    vid_pid: Some((VID_RAZER, pid)),
                    mac_address: None,
                    last_seen: Local::now(),
                    approximate: false,
                    detail: None,
                    voltage_mv: None,
                });
                break;
            }
        }
    }
    out
}

// ============================================================================
// 3. SteelSeries, HyperX, Corsair, CompX ODM Mice (VGN / ATK / Ajazz / Lamzu)
// ============================================================================

pub fn parse_steelseries_b0(resp: &[u8]) -> Option<(u8, PowerState)> {
    let off = if resp.len() >= 5 && resp[0] == 0xB0 {
        0
    } else if resp.len() >= 6 && resp[1] == 0xB0 {
        1
    } else {
        return None;
    };
    let b1 = resp[off + 1];
    let b2 = resp[off + 2];
    let b3 = resp[off + 3];
    // Nova 7 style: b1 = link (03 connected, 02 disconnected), b2 = level, b3 = status
    if b1 == 0x03 && b2 <= 100 && matches!(b3, 1..=3) {
        let state = if b3 == 1 || b3 == 2 {
            PowerState::Charging
        } else {
            PowerState::Discharging
        };
        return Some((b2, state));
    }
    // Nova 5 / Nova 3P style: b3 = level (0..=100), b4 = charging
    if resp.len() >= off + 5 && b1 != 0x02 && b3 <= 100 {
        let chg = resp[off + 4] == 1;
        return Some((
            b3,
            if chg {
                PowerState::Charging
            } else {
                PowerState::Discharging
            },
        ));
    }
    None
}

pub fn build_compx_power_request() -> [u8; 17] {
    let mut pkt = [0u8; 17];
    pkt[0] = 0x08;
    pkt[1] = 0x04; // CMD_POWER
    let sum: u8 = pkt[..16].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    pkt[16] = 0x55u8.wrapping_sub(sum);
    pkt
}

pub fn parse_compx_power_reply_with_voltage(
    resp: &[u8],
) -> Option<(u8, bool, Option<u16>, bool)> {
    if resp.len() < 10 || resp[0] != 0x08 || resp[1] != 0x04 {
        return None;
    }
    let chg = resp[7] != 0;
    let raw_mv = u16::from_be_bytes([resp[8], resp[9]]);
    let voltage_mv = (2800..=4500).contains(&raw_mv).then_some(raw_mv);
    let level = resp[6];
    if (1..=100).contains(&level) {
        return Some((level, chg, voltage_mv, false));
    }
    if let Some(mv) = voltage_mv
        && let Some((pct, _)) =
            voltage_mv_to_percent(mv, BatteryChemistry::LiPo1S, chg, None, None)
    {
        return Some((pct, chg, Some(mv), true));
    }
    if level == 0 {
        return Some((0, chg, voltage_mv, false));
    }
    None
}

fn poll_steelseries(hid_devices: &[HidDeviceInfo], diag: &mut Vec<String>) -> Vec<DeviceReading> {
    let mut out = Vec::new();
    for d in hid_devices {
        if d.vendor_id != VID_STEELSERIES || d.usage_page != 0xFFC0 {
            continue;
        }
        let Ok(handle) = HidHandle::open(&d.path, true) else {
            continue;
        };
        let mut req = vec![0u8; (d.output_report_len as usize).max(64)];
        req[0] = 0x00;
        req[1] = 0xB0;
        if let Ok(Some(pkt)) = handle.write_and_read_queued(
            &req,
            (d.input_report_len as usize).max(64),
            400,
            4,
            |p| parse_steelseries_b0(p).is_some(),
        ) && let Some((pct, st)) = parse_steelseries_b0(&pkt)
        {
            let name = if d.product.trim().is_empty() {
                "SteelSeries 无线耳机".to_string()
            } else {
                d.product.trim().to_string()
            };
            diag.push(format!("[steelseries] {:04X} '{name}' -> {pct}%", d.product_id));
            out.push(DeviceReading {
                id: format!("steelseries:{:04x}", d.product_id),
                name,
                brand: Some("SteelSeries".to_string()),
                kind: DeviceKind::Headset,
                connection: ConnectionType::Dongle24G,
                battery_percent: Some(pct),
                power_state: st,
                provider: "steelseries_hid".to_string(),
                vid_pid: Some((VID_STEELSERIES, d.product_id)),
                mac_address: None,
                last_seen: Local::now(),
                approximate: false,
                detail: None,
                voltage_mv: None,
            });
        }
    }
    out
}

fn poll_hyperx(hid_devices: &[HidDeviceInfo], diag: &mut Vec<String>) -> Vec<DeviceReading> {
    let mut out = Vec::new();
    for d in hid_devices {
        if !matches!(d.vendor_id, VID_HYPERX_HP | VID_HYPERX_KINGSTON) || d.usage_page != 0xFF13 {
            continue;
        }
        let Ok(handle) = HidHandle::open(&d.path, true) else {
            continue;
        };
        let mut req = [0u8; 62];
        req[0] = 0x66;
        req[1] = 0x89;
        let pkt_opt = handle
            .write_and_read_queued(&req, (d.input_report_len as usize).max(62), 350, 3, |p| {
                p.len() >= 5 && p[0] == 0x66 && matches!(p[1], 0x89 | 0x0D) && (p[2] != 0 || p[3] != 0)
            })
            .ok()
            .flatten();
        if let Some(pkt) = pkt_opt
            && pkt[4] <= 100
        {
            let pct = pkt[4];
            let mut chg_req = [0u8; 62];
            chg_req[0] = 0x66;
            chg_req[1] = 0x8A;
            let charging = handle
                .write_and_read_queued(
                    &chg_req,
                    (d.input_report_len as usize).max(62),
                    300,
                    3,
                    |p| p.len() >= 3 && p[0] == 0x66 && matches!(p[1], 0x8A | 0x0C),
                )
                .ok()
                .flatten()
                .is_some_and(|p| p[2] == 1 || p[2] == 2);
            let name = if d.product.trim().is_empty() {
                "HyperX 无线耳机".to_string()
            } else {
                d.product.trim().to_string()
            };
            diag.push(format!("[hyperx] {:04X} '{name}' -> {pct}%", d.product_id));
            out.push(DeviceReading {
                id: format!("hyperx:{:04x}", d.product_id),
                name,
                brand: Some("HyperX".to_string()),
                kind: DeviceKind::Headset,
                connection: ConnectionType::Dongle24G,
                battery_percent: Some(pct),
                power_state: if charging {
                    PowerState::Charging
                } else {
                    PowerState::Discharging
                },
                provider: "hyperx_hid".to_string(),
                vid_pid: Some((d.vendor_id, d.product_id)),
                mac_address: None,
                last_seen: Local::now(),
                approximate: false,
                detail: None,
                voltage_mv: None,
            });
        }
    }
    out
}

fn poll_corsair(hid_devices: &[HidDeviceInfo], diag: &mut Vec<String>) -> Vec<DeviceReading> {
    let mut out = Vec::new();
    for d in hid_devices {
        if d.vendor_id != VID_CORSAIR {
            continue;
        }
        if d.usage_page == 0xFFC5 && d.output_report_len >= 2 {
            // Void Elite Wireless
            let Ok(handle) = HidHandle::open(&d.path, true) else {
                continue;
            };
            let req = [0xC9u8, 0x64];
            if let Ok(Some(pkt)) = handle.write_and_read_queued(&req, 5, 350, 3, |p| {
                p.len() >= 5 && p[0] == 0x64 && p[3] == 0xB1
            }) {
                let status = pkt[4];
                if status != 0 {
                    let pct = (pkt[2] & 0x7F).min(100);
                    let chg = status == 4 || status == 5;
                    let name = if d.product.trim().is_empty() {
                        "Corsair 无线耳机".to_string()
                    } else {
                        d.product.trim().to_string()
                    };
                    diag.push(format!("[corsair] Void '{name}' -> {pct}%"));
                    out.push(DeviceReading {
                        id: format!("corsair:{:04x}", d.product_id),
                        name,
                        brand: Some("Corsair".to_string()),
                        kind: DeviceKind::Headset,
                        connection: ConnectionType::Dongle24G,
                        battery_percent: Some(pct),
                        power_state: if chg {
                            PowerState::Charging
                        } else {
                            PowerState::Discharging
                        },
                        provider: "corsair_hid".to_string(),
                        vid_pid: Some((VID_CORSAIR, d.product_id)),
                        mac_address: None,
                        last_seen: Local::now(),
                        approximate: false,
                        detail: None,
                        voltage_mv: None,
                    });
                }
            }
        } else if d.usage_page == 0xFF42 && d.output_report_len >= 64 {
            // Slipstream / HS80 / Virtuoso
            let Ok(handle) = HidHandle::open(&d.path, true) else {
                continue;
            };
            let mut req = [0u8; 64];
            req[0] = 0x02;
            req[1] = 0x09; // headset behind receiver
            req[2] = 0x02;
            req[3] = 0x0F; // battery tenths of %
            if let Ok(Some(pkt)) = handle.write_and_read_queued(&req, 64, 350, 4, |p| {
                p.len() >= 6 && p[0] == 0x01 && p[2] == 0x02 && p[3] == 0x00
            }) {
                let tenths = u16::from_le_bytes([pkt[4], pkt[5]]);
                if tenths <= 1000 {
                    let pct = ((tenths + 5) / 10).min(100) as u8;
                    let name = if d.product.trim().is_empty() {
                        "Corsair 无线耳机".to_string()
                    } else {
                        d.product.trim().to_string()
                    };
                    diag.push(format!("[corsair] Slipstream '{name}' -> {pct}%"));
                    out.push(DeviceReading {
                        id: format!("corsair:{:04x}", d.product_id),
                        name,
                        brand: Some("Corsair".to_string()),
                        kind: DeviceKind::Headset,
                        connection: ConnectionType::Dongle24G,
                        battery_percent: Some(pct),
                        power_state: PowerState::Discharging,
                        provider: "corsair_hid".to_string(),
                        vid_pid: Some((VID_CORSAIR, d.product_id)),
                        mac_address: None,
                        last_seen: Local::now(),
                        approximate: false,
                        detail: None,
                        voltage_mv: None,
                    });
                }
            }
        }
    }
    out
}

fn poll_compx_mice(hid_devices: &[HidDeviceInfo], diag: &mut Vec<String>) -> Vec<DeviceReading> {
    let mut out = Vec::new();
    for d in hid_devices {
        // CompX ODM 2.4GHz mice (VGN, ATK, Darmoshark, Ajazz, Lamzu, Incott, etc.)
        // Note: exclude MCHOSE / GameSir / Holtek keyboard already handled elsewhere
        if d.usage_page != 0xFF02 || d.usage != 0x0002 || d.output_report_len < 17 {
            continue;
        }
        if matches!(d.vendor_id, 0x5253 | 0x3837 | 0x3537 | 0x260D) {
            continue;
        }
        let Ok(handle) = HidHandle::open(&d.path, true) else {
            continue;
        };
        let req = build_compx_power_request();
        let in_len = (d.input_report_len as usize).max(17);
        if let Ok(Some(pkt)) =
            handle.write_and_read_queued(&req, in_len, 300, 4, |p| parse_compx_power_reply_with_voltage(p).is_some())
            && let Some((pct, chg, voltage_mv, approximate)) = parse_compx_power_reply_with_voltage(&pkt)
        {
            let name = if d.product.trim().is_empty() {
                format!("CompX 无线鼠标 ({:04X}:{:04X})", d.vendor_id, d.product_id)
            } else {
                d.product.trim().to_string()
            };
            diag.push(format!("[compx] {:04X}:{:04X} '{name}' -> {pct}% chg={chg} mv={voltage_mv:?}", d.vendor_id, d.product_id));
            out.push(DeviceReading {
                id: format!("compx:{:04x}:{:04x}", d.vendor_id, d.product_id),
                name,
                brand: if d.manufacturer.trim().is_empty() {
                    None
                } else {
                    Some(d.manufacturer.trim().to_string())
                },
                kind: DeviceKind::Mouse,
                connection: if chg {
                    ConnectionType::Wired
                } else {
                    ConnectionType::Dongle24G
                },
                battery_percent: Some(pct),
                power_state: if chg {
                    PowerState::Charging
                } else {
                    PowerState::Discharging
                },
                provider: "compx_hid".to_string(),
                vid_pid: Some((d.vendor_id, d.product_id)),
                mac_address: None,
                last_seen: Local::now(),
                approximate,
                detail: None,
                voltage_mv,
            });
        }
    }
    out
}

fn poll_rongyuan_mice(hid_devices: &[HidDeviceInfo], diag: &mut Vec<String>) -> Vec<DeviceReading> {
    let mut grouped: BTreeMap<(u16, u16), Vec<&HidDeviceInfo>> = BTreeMap::new();
    for d in hid_devices {
        if !matches!(d.usage_page, 0xFF01 | 0xFFFF) || d.output_report_len < 16 {
            continue;
        }
        if matches!(
            d.vendor_id,
            VID_LOGITECH
                | VID_RAZER
                | VID_STEELSERIES
                | VID_HYPERX_HP
                | VID_HYPERX_KINGSTON
                | VID_CORSAIR
                | 0x5253
                | 0x3837
                | 0x291D
                | 0xA8A5
                | 0x2023
                | 0x3537
                | 0x260D
                | 0x37D7
        ) {
            continue;
        }
        let prod_lower = d.product.to_ascii_lowercase();
        let is_known_rongyuan_vid = matches!(
            d.vendor_id,
            0x3554 | 0x1EA7 | 0x248A | 0x25A7 | 0x1D57 | 0x3151 | 0x3367
        );
        let is_known_brand_name = [
            "attack shark",
            "ajazz",
            "delux",
            "eweadn",
            "fantech",
            "dareu",
            "rawm",
            "rongyuan",
        ]
        .iter()
        .any(|k| prod_lower.contains(k));
        if !is_known_rongyuan_vid && !is_known_brand_name {
            continue;
        }
        grouped.entry((d.vendor_id, d.product_id)).or_default().push(d);
    }

    let mut out = Vec::new();
    for ((vid, pid), cols) in grouped {
        for col in cols {
            let Ok(handle) = HidHandle::open(&col.path, true) else {
                continue;
            };
            let out_len = (col.output_report_len as usize).max(16);
            let in_len = (col.input_report_len as usize).max(out_len);
            let mut req = vec![0u8; out_len];
            req[0] = 0x07;
            req[1] = 0x03;
            if let Ok(Some(pkt)) = handle.write_and_read_queued(&req, in_len, 280, 4, |p| {
                p.len() >= 6 && p[0] == 0x07 && p[1] == 0x03 && (1..=100).contains(&p[4])
            }) {
                let pct = pkt[4];
                let chg = pkt[5] != 0;
                let name = if col.product.trim().is_empty() {
                    format!("无线鼠标 ({vid:04X}:{pid:04X})")
                } else {
                    col.product.trim().to_string()
                };
                diag.push(format!("[rongyuan] {vid:04X}:{pid:04X} '{name}' -> {pct}% chg={chg}"));
                out.push(DeviceReading {
                    id: format!("rongyuan:{vid:04x}:{pid:04x}"),
                    name,
                    brand: (!col.manufacturer.trim().is_empty())
                        .then(|| col.manufacturer.trim().to_string()),
                    kind: DeviceKind::Mouse,
                    connection: if chg {
                        ConnectionType::Wired
                    } else {
                        ConnectionType::Dongle24G
                    },
                    battery_percent: Some(pct),
                    power_state: if chg {
                        PowerState::Charging
                    } else {
                        PowerState::Discharging
                    },
                    provider: "rongyuan_hid".to_string(),
                    vid_pid: Some((vid, pid)),
                    mac_address: None,
                    last_seen: Local::now(),
                    approximate: false,
                    detail: None,
                    voltage_mv: None,
                });
                break;
            }
        }
    }
    out
}

fn poll_qmk_via_keyboards(hid_devices: &[HidDeviceInfo], diag: &mut Vec<String>) -> Vec<DeviceReading> {
    let mut out = Vec::new();
    for d in hid_devices {
        if d.usage_page != 0xFF60
            || d.usage != 0x0061
            || d.output_report_len < 32
            || d.input_report_len < 32
        {
            continue;
        }
        let Ok(handle) = HidHandle::open(&d.path, true) else {
            continue;
        };
        let out_len = d.output_report_len as usize;
        let in_len = d.input_report_len as usize;
        let p_off = usize::from(out_len > 32);

        let mut ver_req = vec![0u8; out_len];
        ver_req[p_off] = 0x01;
        let Ok(Some(ver_resp)) = handle.write_and_read_queued(&ver_req, in_len, 220, 3, |p| {
            p.len() >= p_off + 3 && p[p_off] == 0x01
        }) else {
            continue;
        };
        let via_ver = u16::from_be_bytes([ver_resp[p_off + 1], ver_resp[p_off + 2]]);
        if via_ver == 0 {
            continue;
        }

        let mut bat_req = vec![0u8; out_len];
        bat_req[p_off] = 0x08;
        bat_req[p_off + 1] = 0x00;
        bat_req[p_off + 2] = 0x00;
        if let Ok(Some(resp)) = handle.write_and_read_queued(&bat_req, in_len, 240, 3, |p| {
            p.len() >= p_off + 4 && p[p_off] == 0x08 && p[p_off + 1] == 0x00
        }) {
            let val = resp[p_off + 3];
            if (1..=100).contains(&val) {
                let name = if d.product.trim().is_empty() {
                    format!("QMK/VIA 无线键盘 ({:04X}:{:04X})", d.vendor_id, d.product_id)
                } else {
                    d.product.trim().to_string()
                };
                diag.push(format!(
                    "[qmk-via] {:04X}:{:04X} via=v{via_ver} '{name}' -> {val}%",
                    d.vendor_id, d.product_id
                ));
                out.push(DeviceReading {
                    id: format!("qmk:{:04x}:{:04x}", d.vendor_id, d.product_id),
                    name,
                    brand: (!d.manufacturer.trim().is_empty())
                        .then(|| d.manufacturer.trim().to_string()),
                    kind: DeviceKind::Keyboard,
                    connection: ConnectionType::Dongle24G,
                    battery_percent: Some(val),
                    power_state: if val == 100 {
                        PowerState::Full
                    } else {
                        PowerState::Discharging
                    },
                    provider: "qmk_via_hid".to_string(),
                    vid_pid: Some((d.vendor_id, d.product_id)),
                    mac_address: None,
                    last_seen: Local::now(),
                    approximate: false,
                    detail: None,
                    voltage_mv: None,
                });
            }
        }
    }
    out
}

#[cfg(target_os = "windows")]
fn poll_generic_hid_battery(
    hid_devices: &[HidDeviceInfo],
    diag: &mut Vec<String>,
) -> Vec<DeviceReading> {
    use windows::Win32::Devices::HumanInterfaceDevice::{
        HIDP_VALUE_CAPS, HidD_FreePreparsedData, HidD_GetPreparsedData, HidP_Feature,
        HidP_GetUsageValue, HidP_GetValueCaps, HidP_Input, PHIDP_PREPARSED_DATA,
    };
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::core::PCWSTR;

    #[derive(Clone, Copy)]
    enum CapTarget {
        Percent { rid: u8, up: u16, u: u16, lmax: i32, is_input: bool },
        Voltage { rid: u8, up: u16, u: u16, is_input: bool },
    }

    let mut out = Vec::new();
    for d in hid_devices {
        // Usage Page 0x0084 (Power Device) or 0x0085 (Battery System)
        if !matches!(d.usage_page, 0x0084 | 0x0085)
            || (d.feature_report_len == 0 && d.input_report_len == 0)
        {
            continue;
        }
        let mut wide: Vec<u16> = d.path.encode_utf16().collect();
        wide.push(0);
        let raw_h = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        };
        let Ok(h): Result<HANDLE, _> = raw_h else {
            continue;
        };
        let mut ppd = PHIDP_PREPARSED_DATA::default();
        let mut found_cap: Option<CapTarget> = None;
        unsafe {
            if HidD_GetPreparsedData(h, &mut ppd) {
                for (rep_type, is_input) in [(HidP_Feature, false), (HidP_Input, true)] {
                    if found_cap.is_some() {
                        break;
                    }
                    let mut count = 32u16;
                    let mut caps = vec![HIDP_VALUE_CAPS::default(); count as usize];
                    if HidP_GetValueCaps(rep_type, caps.as_mut_ptr(), &mut count, ppd).0 >= 0 {
                        caps.truncate(count as usize);
                        for c in &caps {
                            if c.UsagePage == 0x0085
                                && matches!(c.Anonymous.NotRange.Usage, 0x0065 | 0x0066)
                            {
                                found_cap = Some(CapTarget::Percent {
                                    rid: c.ReportID,
                                    up: c.UsagePage,
                                    u: c.Anonymous.NotRange.Usage,
                                    lmax: c.LogicalMax,
                                    is_input,
                                });
                                break;
                            }
                        }
                        if found_cap.is_none() {
                            for c in &caps {
                                if c.UsagePage == 0x0084 && c.Anonymous.NotRange.Usage == 0x0030 {
                                    found_cap = Some(CapTarget::Voltage {
                                        rid: c.ReportID,
                                        up: c.UsagePage,
                                        u: c.Anonymous.NotRange.Usage,
                                        is_input,
                                    });
                                    break;
                                }
                            }
                        }
                    }
                }
                if let Some(target) = found_cap {
                    let (rid, up, u, is_input) = match target {
                        CapTarget::Percent { rid, up, u, is_input, .. }
                        | CapTarget::Voltage { rid, up, u, is_input } => (rid, up, u, is_input),
                    };
                    let report_opt = if is_input {
                        HidHandle::open_read_only(&d.path, true)
                            .ok()
                            .and_then(|io_h| {
                                io_h.read_overlapped((d.input_report_len as usize).max(8), 160)
                                    .ok()
                                    .flatten()
                            })
                    } else if d.feature_report_len > 0 {
                        HidHandle::open(&d.path, false)
                            .ok()
                            .and_then(|io_h| io_h.get_feature(rid, d.feature_report_len as usize).ok())
                    } else {
                        None
                    };
                    if let Some(report) = report_opt {
                        let rep_type = if is_input { HidP_Input } else { HidP_Feature };
                        let mut val = 0u32;
                        if HidP_GetUsageValue(rep_type, up, None, u, &mut val, ppd, &report).0 >= 0
                        {
                            let (pct_opt, voltage_mv, approx) = match target {
                                CapTarget::Percent { lmax, .. } => {
                                    let pct = if lmax > 0 && lmax != 100 {
                                        ((val as f64 / lmax as f64) * 100.0)
                                            .round()
                                            .clamp(0.0, 100.0) as u8
                                    } else {
                                        (val as u8).min(100)
                                    };
                                    (Some(pct), None, false)
                                }
                                CapTarget::Voltage { .. } => {
                                    if let Some(mv) = normalize_to_mv(val, VoltageUnit::Auto)
                                        && let Some((pct, _)) = voltage_mv_to_percent(
                                            mv,
                                            BatteryChemistry::Auto,
                                            false,
                                            None,
                                            None,
                                        )
                                    {
                                        (Some(pct), Some(mv), true)
                                    } else {
                                        (None, None, false)
                                    }
                                }
                            };
                            if let Some(pct) = pct_opt {
                                let name = if d.product.trim().is_empty() {
                                    format!("HID 电池设备 ({:04X}:{:04X})", d.vendor_id, d.product_id)
                                } else {
                                    d.product.trim().to_string()
                                };
                                diag.push(format!(
                                    "[hid-battery] {:04X}:{:04X} '{name}' -> {pct}% mv={voltage_mv:?}",
                                    d.vendor_id, d.product_id
                                ));
                                out.push(DeviceReading {
                                    id: format!("hidbat:{:04x}:{:04x}", d.vendor_id, d.product_id),
                                    name,
                                    brand: None,
                                    kind: DeviceKind::Other,
                                    connection: ConnectionType::Dongle24G,
                                    battery_percent: Some(pct),
                                    power_state: PowerState::Discharging,
                                    provider: "hid_battery".to_string(),
                                    vid_pid: Some((d.vendor_id, d.product_id)),
                                    mac_address: None,
                                    last_seen: Local::now(),
                                    approximate: approx,
                                    detail: None,
                                    voltage_mv,
                                });
                            }
                        }
                    }
                }
                let _ = HidD_FreePreparsedData(ppd);
            }
            let _ = windows::Win32::Foundation::CloseHandle(h);
        }
    }
    out
}

#[cfg(not(target_os = "windows"))]
fn poll_generic_hid_battery(_: &[HidDeviceInfo], _: &mut Vec<String>) -> Vec<DeviceReading> {
    Vec::new()
}

impl BatteryProvider for Brands24GProvider {
    fn name(&self) -> &'static str {
        "brands_24g"
    }

    fn poll(&self, ctx: &ProviderContext<'_>, diag: &mut Vec<String>) -> Vec<DeviceReading> {
        let mut out = Vec::new();
        out.extend(poll_logitech(ctx.hid_devices, diag));
        out.extend(poll_razer(ctx.hid_devices, diag));
        out.extend(poll_steelseries(ctx.hid_devices, diag));
        out.extend(poll_hyperx(ctx.hid_devices, diag));
        out.extend(poll_corsair(ctx.hid_devices, diag));
        out.extend(poll_compx_mice(ctx.hid_devices, diag));
        out.extend(poll_rongyuan_mice(ctx.hid_devices, diag));
        out.extend(poll_qmk_via_keyboards(ctx.hid_devices, diag));
        out.extend(poll_generic_hid_battery(ctx.hid_devices, diag));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidpp_voltage_and_unified_battery() {
        assert_eq!(hidpp_voltage_to_percent(4200), 100);
        assert_eq!(hidpp_voltage_to_percent(3500), 0);
        assert!(hidpp_voltage_to_percent(3807) == 50);
        assert_eq!(
            parse_hidpp_1004_or_1000(&[82, 0x04, 0x00]),
            Some((82, PowerState::Discharging))
        );
        assert_eq!(
            parse_hidpp_1004_or_1000(&[64, 0x02, 0x01]),
            Some((64, PowerState::Charging))
        );
    }

    #[test]
    fn razer_crc_and_compx_checksum() {
        let req = build_razer_feature(0x1F, 0x07, 0x80);
        assert_eq!(req[2], 0x1F);
        assert_eq!(req[7], 0x07);
        assert_eq!(req[8], 0x80);

        let mut resp = [0u8; 91];
        resp[1] = 0x02; // OK
        resp[10] = 0x80; // ~50% (128/255 = 50.19%)
        assert_eq!(parse_razer_battery(&resp), Some(50));

        let cx = build_compx_power_request();
        let sum: u8 = cx.iter().fold(0u8, |a, &b| a.wrapping_add(b));
        assert_eq!(sum, 0x55);

        let cx_reply = [0x08, 0x04, 0, 0, 0, 0, 73, 1, 0, 0];
        assert_eq!(
            parse_compx_power_reply_with_voltage(&cx_reply),
            Some((73, true, None, false))
        );
        let mut cx_volt_reply = [0x08, 0x04, 0, 0, 0, 0, 0, 0, 0x0E, 0xDF];
        let v_res = parse_compx_power_reply_with_voltage(&cx_volt_reply).unwrap();
        assert_eq!(v_res.0, 50);
        assert_eq!(v_res.2, Some(3807));
        assert!(v_res.3);
        cx_volt_reply[7] = 1;
        assert!(parse_compx_power_reply_with_voltage(&cx_volt_reply).unwrap().1);
    }
}
