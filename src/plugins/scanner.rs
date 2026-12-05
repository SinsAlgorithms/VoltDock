use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use anyhow::{Result, bail};
use chrono::Local;

use crate::config::{AppConfig, LanguagePreference};
use crate::model::{ConnectionType, DeviceKind};
use crate::plugins::runner::{LoadedPlugin, matches_bt_rule, matches_hid_rule};
use crate::plugins::schema::{
    BluetoothPluginOptions, ByteCondition, ChecksumKind, HidProtocolMode, HidProtocolSpec,
    LevelExtractSpec, ChargingExtractSpec, PluginMatchRule, PluginSpec, PluginTransport,
    format_hex_bytes, parse_hex_bytes,
};
use crate::providers::bluetooth::scan_bluetooth_devices;
use crate::transport::hid::{HidDeviceInfo, HidHandle, enumerate_hid_devices};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SupportStatus {
    BuiltIn(&'static str),
    Plugin(String),
    Unmatched,
}

impl SupportStatus {
    pub fn label_lang(&self, lang: LanguagePreference) -> String {
        match (self, lang) {
            (SupportStatus::BuiltIn(s), LanguagePreference::Zh) => format!("内置: {s}"),
            (SupportStatus::BuiltIn(s), LanguagePreference::En) => format!("Built-in: {s}"),
            (SupportStatus::Plugin(id), LanguagePreference::Zh) => format!("插件: {id}"),
            (SupportStatus::Plugin(id), LanguagePreference::En) => format!("Plugin: {id}"),
            (SupportStatus::Unmatched, LanguagePreference::Zh) => "未适配".to_string(),
            (SupportStatus::Unmatched, LanguagePreference::En) => "Unsupported".to_string(),
        }
    }

    pub fn label(&self) -> String {
        self.label_lang(LanguagePreference::Zh)
    }
}

#[derive(Debug, Clone)]
pub struct ScannedHidCollection {
    pub path: String,
    pub vid: u16,
    pub pid: u16,
    pub usage_page: u16,
    pub usage: u16,
    pub input_len: u16,
    pub output_len: u16,
    pub feature_len: u16,
    pub interface_number: Option<u8>,
    pub manufacturer: String,
    pub product: String,
    pub is_vendor_channel: bool,
    pub support: SupportStatus,
}

#[derive(Debug, Clone)]
pub struct ScannedHidGroup {
    pub vid: u16,
    pub pid: u16,
    pub display_name: String,
    pub manufacturer: String,
    pub has_vendor_channel: bool,
    pub support: SupportStatus,
    pub collections: Vec<ScannedHidCollection>,
}

#[derive(Debug, Clone)]
pub struct ScannedBtDevice {
    pub mac: String,
    pub name: String,
    pub is_le: bool,
    pub has_classic: bool,
    pub connected: bool,
    pub kind: DeviceKind,
    pub connection: ConnectionType,
    pub battery_percent: Option<u8>,
    pub support: SupportStatus,
}

#[derive(Debug, Clone, Default)]
pub struct ScanSnapshot {
    pub hid_groups: Vec<ScannedHidGroup>,
    pub bt_devices: Vec<ScannedBtDevice>,
    pub scanned_at: String,
}

#[derive(Debug, Clone)]
pub struct ProbeRequest {
    pub collection: ScannedHidCollection,
    pub mode: HidProtocolMode,
    pub request_hex: String,
    pub xor_ff: bool,
    pub timeout_ms: u32,
    pub language: LanguagePreference,
}

#[derive(Debug, Clone)]
pub struct ProbeResult {
    pub ok: bool,
    pub raw_hex: String,
    pub decoded_hex: String,
    pub decoded_bytes: Vec<u8>,
    pub candidate_offsets: Vec<(usize, u8)>,
    pub message: String,
}

pub fn classify_builtin_hid(d: &HidDeviceInfo) -> Option<&'static str> {
    match d.vendor_id {
        0x5253 | 0x3837 | 0x291D | 0xA8A5 | 0x2023 => Some("MCHOSE"),
        0x3537 => Some("GameSir"),
        0x046D => Some("Logitech"),
        0x1532 => Some("Razer"),
        0x1038 => Some("SteelSeries"),
        0x03F0 | 0x0951 => Some("HyperX"),
        0x1B1C => Some("Corsair"),
        0x054C => Some("Sony"),
        0x057E => Some("Nintendo"),
        0x2DC8 => Some("8BitDo"),
        0x37D7 => Some("FlyDigi"),
        _ => {
            if d.usage_page == 0xFF02 && d.usage == 0x0002 {
                Some("CompX")
            } else if d.usage_page == 0xFF60 && d.usage == 0x0061 {
                Some("QMK/VIA")
            } else if matches!(d.usage_page, 0x0084 | 0x0085) {
                Some("HID Battery")
            } else {
                None
            }
        }
    }
}

pub fn run_device_scan(plugins: &[LoadedPlugin]) -> ScanSnapshot {
    let raw_hid = enumerate_hid_devices();
    let mut by_vp: BTreeMap<(u16, u16), Vec<ScannedHidCollection>> = BTreeMap::new();

    for d in raw_hid {
        let plugin_hit = plugins
            .iter()
            .find(|p| p.spec.enabled && p.spec.transport == PluginTransport::Hid && matches_hid_rule(&d, &p.spec.matcher))
            .map(|p| SupportStatus::Plugin(p.spec.id.clone()));
        let support = plugin_hit
            .or_else(|| classify_builtin_hid(&d).map(SupportStatus::BuiltIn))
            .unwrap_or(SupportStatus::Unmatched);
        let is_vendor_channel =
            d.usage_page >= 0xFF00 || matches!(d.usage_page, 0x0084 | 0x0085);

        by_vp
            .entry((d.vendor_id, d.product_id))
            .or_default()
            .push(ScannedHidCollection {
                path: d.path,
                vid: d.vendor_id,
                pid: d.product_id,
                usage_page: d.usage_page,
                usage: d.usage,
                input_len: d.input_report_len,
                output_len: d.output_report_len,
                feature_len: d.feature_report_len,
                interface_number: d.interface_number,
                manufacturer: d.manufacturer,
                product: d.product,
                is_vendor_channel,
                support,
            });
    }

    let mut hid_groups = Vec::with_capacity(by_vp.len());
    for ((vid, pid), mut cols) in by_vp {
        cols.sort_by_key(|c| {
            (
                !c.is_vendor_channel,
                std::cmp::Reverse(c.usage_page),
                c.interface_number.unwrap_or(0xFF),
                c.usage,
            )
        });

        let has_vendor_channel = cols.iter().any(|c| c.is_vendor_channel);
        let display_name = cols
            .iter()
            .map(|c| c.product.trim())
            .find(|s| !s.is_empty() && !s.eq_ignore_ascii_case("USB Input Device"))
            .or_else(|| cols.iter().map(|c| c.product.trim()).find(|s| !s.is_empty()))
            .map(str::to_string)
            .unwrap_or_else(|| format!("HID 设备 {vid:04X}:{pid:04X}"));
        let manufacturer = cols
            .iter()
            .map(|c| c.manufacturer.trim())
            .find(|s| !s.is_empty())
            .unwrap_or("")
            .to_string();

        let group_support = cols
            .iter()
            .find_map(|c| match &c.support {
                SupportStatus::Plugin(id) => Some(SupportStatus::Plugin(id.clone())),
                _ => None,
            })
            .or_else(|| {
                cols.iter().find_map(|c| match &c.support {
                    SupportStatus::BuiltIn(b) => Some(SupportStatus::BuiltIn(b)),
                    _ => None,
                })
            })
            .unwrap_or(SupportStatus::Unmatched);

        hid_groups.push(ScannedHidGroup {
            vid,
            pid,
            display_name,
            manufacturer,
            has_vendor_channel,
            support: group_support,
            collections: cols,
        });
    }

    hid_groups.sort_by(|a, b| {
        b.has_vendor_channel
            .cmp(&a.has_vendor_channel)
            .then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))
            .then_with(|| a.vid.cmp(&b.vid))
            .then_with(|| a.pid.cmp(&b.pid))
    });

    let raw_bt = scan_bluetooth_devices();
    let mut bt_devices: Vec<ScannedBtDevice> = raw_bt
        .into_iter()
        .map(|b| {
            let plugin_hit = plugins
                .iter()
                .find(|p| {
                    p.spec.enabled
                        && p.spec.transport == PluginTransport::Bluetooth
                        && matches_bt_rule(&b.name, &b.mac, &p.spec.matcher)
                })
                .map(|p| SupportStatus::Plugin(p.spec.id.clone()));
            let support = plugin_hit.unwrap_or_else(|| {
                if b.battery_percent.is_some() {
                    SupportStatus::BuiltIn("Windows BT")
                } else {
                    SupportStatus::Unmatched
                }
            });
            ScannedBtDevice {
                mac: b.mac,
                name: b.name,
                is_le: b.is_le,
                has_classic: b.has_classic,
                connected: b.connected,
                kind: b.kind,
                connection: b.connection,
                battery_percent: b.battery_percent,
                support,
            }
        })
        .collect();
    bt_devices.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    ScanSnapshot {
        hid_groups,
        bt_devices,
        scanned_at: Local::now().format("%H:%M:%S").to_string(),
    }
}

pub fn extract_candidate_battery_offsets(bytes: &[u8]) -> Vec<(usize, u8)> {
    bytes
        .iter()
        .copied()
        .enumerate()
        .filter(|&(idx, b)| idx >= 1 && (1..=100).contains(&b))
        .take(18)
        .collect()
}

pub fn run_hid_probe(req: &ProbeRequest) -> ProbeResult {
    let fail = |msg: String| ProbeResult {
        ok: false,
        raw_hex: String::new(),
        decoded_hex: String::new(),
        decoded_bytes: Vec::new(),
        candidate_offsets: Vec::new(),
        message: msg,
    };

    let lang = req.language;
    let col = &req.collection;
    let raw_pkt = match req.mode {
        HidProtocolMode::PassiveInput => {
            let Ok(h) = HidHandle::open_read_only(&col.path, true) else {
                return fail(if lang.is_en() {
                    format!(
                        "Failed to open {:04X}:{:04X} (UP={:04X}) read-only",
                        col.vid, col.pid, col.usage_page
                    )
                } else {
                    format!(
                        "无法以只读打开 {:04X}:{:04X} (UP={:04X})",
                        col.vid, col.pid, col.usage_page
                    )
                });
            };
            let len = (col.input_len as usize).max(64);
            let mut got = None;
            for _ in 0..4 {
                if let Ok(Some(pkt)) = h.read_overlapped(len, 180) {
                    got = Some(pkt);
                    break;
                }
            }
            got
        }
        HidProtocolMode::FeatureReport => {
            let mut bytes = match parse_hex_bytes(&req.request_hex) {
                Ok(b) if !b.is_empty() => b,
                Ok(_) => {
                    return fail(
                        lang.pick(
                            "Feature 模式请输入至少 1 个字节的 Report ID（如 11 06）",
                            "Feature mode requires at least 1 Report ID byte (e.g. 11 06)",
                        )
                        .into(),
                    );
                }
                Err(e) => {
                    return fail(if lang.is_en() {
                        format!("Invalid command hex: {e}")
                    } else {
                        format!("指令格式错误: {e}")
                    });
                }
            };
            let rid = bytes[0];
            let target_len = (col.feature_len as usize).max(bytes.len()).max(2);
            bytes.resize(target_len, 0);
            if req.xor_ff && bytes.len() > 1 {
                for b in &mut bytes[1..] {
                    *b ^= 0xFF;
                }
            }
            let Ok(h) = HidHandle::open(&col.path, false) else {
                return fail(
                    lang.pick(
                        "打开 HID 设备失败（可能被驱动独占）",
                        "Failed to open HID interface (may be exclusive to driver)",
                    )
                    .into(),
                );
            };
            if let Err(e) = h.set_feature(&bytes) {
                return fail(format!("HidD_SetFeature failed: {e}"));
            }
            thread::sleep(Duration::from_millis(55));
            match h.get_feature(rid, target_len) {
                Ok(resp) => Some(resp),
                Err(e) => return fail(format!("HidD_GetFeature failed: {e}")),
            }
        }
        HidProtocolMode::OutputInput | HidProtocolMode::OutputWithFeatureFallback => {
            let mut bytes = match parse_hex_bytes(&req.request_hex) {
                Ok(b) if !b.is_empty() => b,
                Ok(_) => {
                    return fail(
                        lang.pick(
                            "请输入测试指令字节（如 55 65 01 或 00 01 01）",
                            "Enter test command bytes (e.g. 55 65 01 or 00 01 01)",
                        )
                        .into(),
                    );
                }
                Err(e) => {
                    return fail(if lang.is_en() {
                        format!("Invalid command hex: {e}")
                    } else {
                        format!("指令格式错误: {e}")
                    });
                }
            };
            let target_len = (col.output_len as usize).max(bytes.len()).max(2);
            bytes.resize(target_len, 0);
            if req.xor_ff && bytes.len() > 1 {
                for b in &mut bytes[1..] {
                    *b ^= 0xFF;
                }
            }
            let Ok(h) = HidHandle::open(&col.path, true) else {
                return fail(
                    lang.pick(
                        "打开 HID 设备失败（系统独占接口或无权限）",
                        "Failed to open HID interface (system exclusive or access denied)",
                    )
                    .into(),
                );
            };
            let in_len = (col.input_len as usize).max(bytes.len()).max(64);
            match h.write_and_read_queued(&bytes, in_len, req.timeout_ms.clamp(150, 2000), 6, |pkt| {
                pkt.iter().any(|&b| b != 0)
            }) {
                Ok(Some(pkt)) => Some(pkt),
                Ok(None) => None,
                Err(e) => {
                    if req.mode == HidProtocolMode::OutputWithFeatureFallback
                        && h.set_feature(&bytes).is_ok()
                    {
                        h.read_overlapped(in_len, 350).ok().flatten()
                    } else {
                        return fail(if lang.is_en() {
                            format!("HID I/O error: {e}")
                        } else {
                            format!("HID 读写失败: {e}")
                        });
                    }
                }
            }
        }
    };

    let Some(raw) = raw_pkt else {
        return fail(
            lang.pick(
                "设备无应答（可能处于休眠、未开机，或需要更换通道/指令）",
                "No response (device sleeping/powered off, or try another channel/command)",
            )
            .into(),
        );
    };

    let mut decoded = raw.clone();
    if req.xor_ff && decoded.len() > 1 {
        for b in &mut decoded[1..] {
            *b ^= 0xFF;
        }
    }
    let candidates = extract_candidate_battery_offsets(&decoded);
    ProbeResult {
        ok: true,
        raw_hex: format_hex_bytes(&raw),
        decoded_hex: format_hex_bytes(&decoded),
        candidate_offsets: candidates,
        decoded_bytes: decoded,
        message: if lang.is_en() {
            format!(
                "Received {} bytes; click a candidate offset below to fill Battery",
                raw.len()
            )
        } else {
            format!(
                "收到 {} 字节响应，点击下方高亮候选字节即可填入电量偏移",
                raw.len()
            )
        },
    }
}

pub fn sanitize_plugin_id(raw: &str) -> String {
    let slug: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else if c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        format!("custom-{}", Local::now().format("%H%M%S"))
    } else {
        trimmed.to_string()
    }
}

#[allow(clippy::too_many_arguments)]
pub fn build_hid_plugin_from_scan(
    col: &ScannedHidCollection,
    name: String,
    kind: DeviceKind,
    mode: HidProtocolMode,
    request_hex: String,
    xor_ff: bool,
    checksum: ChecksumKind,
    level: LevelExtractSpec,
    charging_offset: Option<usize>,
    sample_decoded: &[u8],
) -> PluginSpec {
    let base_id = format!("user-{:04x}-{:04x}", col.vid, col.pid);
    let clean_name = if name.trim().is_empty() {
        if col.product.trim().is_empty() {
            format!("自定义设备 {:04X}:{:04X}", col.vid, col.pid)
        } else {
            col.product.trim().to_string()
        }
    } else {
        name.trim().to_string()
    };

    let mut response_match = Vec::new();
    if let Some(&b0) = sample_decoded.first()
        && b0 != 0
    {
        response_match.push(ByteCondition {
            offset: 0,
            equals: b0,
            mask: None,
        });
    }
    if let Some(&b1) = sample_decoded.get(1)
        && b1 != 0
    {
        response_match.push(ByteCondition {
            offset: 1,
            equals: b1,
            mask: None,
        });
    }

    let report_len = match mode {
        HidProtocolMode::FeatureReport => (col.feature_len as usize).max(2),
        HidProtocolMode::PassiveInput => (col.input_len as usize).max(2),
        HidProtocolMode::OutputInput | HidProtocolMode::OutputWithFeatureFallback => {
            (col.output_len as usize).max(col.input_len as usize).max(2)
        }
    };
    let report_id = parse_hex_bytes(&request_hex)
        .ok()
        .and_then(|v| v.first().copied());

    let min_level_bytes = match level.format {
        crate::plugins::schema::ValueFormat::U8 => level.offset + 1,
        crate::plugins::schema::ValueFormat::U16Le | crate::plugins::schema::ValueFormat::U16Be => {
            level.offset + 2
        }
    };
    let min_chg_bytes = charging_offset.map(|c| c + 1).unwrap_or(0);

    PluginSpec {
        schema_version: 1,
        id: base_id,
        name: clean_name,
        brand: (!col.manufacturer.trim().is_empty()).then(|| col.manufacturer.trim().to_string()),
        kind,
        connection: ConnectionType::Dongle24G,
        enabled: true,
        priority: 150,
        transport: PluginTransport::Hid,
        matcher: PluginMatchRule {
            vid: Some(col.vid),
            pids: vec![col.pid],
            usage_page: Some(col.usage_page),
            usage: Some(col.usage),
            interface_number: col.interface_number,
            ..Default::default()
        },
        protocol: Some(HidProtocolSpec {
            mode,
            report_id,
            report_len,
            request_hex: request_hex.trim().to_string(),
            request_xor_mask: xor_ff.then_some(0xFF),
            request_xor_start: 1,
            checksum,
            delay_ms: 50,
            timeout_ms: 600,
            retries: 3,
            max_reads: 8,
            response_xor_mask: xor_ff.then_some(0xFF),
            response_xor_start: 1,
            response_min_len: min_level_bytes.max(min_chg_bytes).max(2),
            response_match,
            response_ignore: Vec::new(),
            offline_match: Vec::new(),
            level,
            charging: charging_offset.map(|offset| ChargingExtractSpec {
                offset,
                nonzero: true,
                ..Default::default()
            }),
        }),
        bt_options: None,
    }
}

pub fn build_bt_plugin_from_scan(bt: &ScannedBtDevice, kind: DeviceKind) -> PluginSpec {
    let short_mac: String = bt.mac.chars().take(6).collect();
    PluginSpec {
        schema_version: 1,
        id: sanitize_plugin_id(&format!("bt-{}-{}", bt.name, short_mac)),
        name: bt.name.clone(),
        brand: None,
        kind,
        connection: bt.connection,
        enabled: true,
        priority: 120,
        transport: PluginTransport::Bluetooth,
        matcher: PluginMatchRule {
            name_contains: Some(bt.name.clone()),
            mac_prefix: Some(bt.mac.clone()),
            ..Default::default()
        },
        protocol: None,
        bt_options: Some(BluetoothPluginOptions {
            gatt_service_uuid: bt.is_le.then(|| "180F".to_string()),
            gatt_char_uuid: bt.is_le.then(|| "2A19".to_string()),
            level_offset: 0,
            scale_max: 100,
            override_kind: true,
            ignore_device: false,
        }),
    }
}

pub fn save_plugin_to_user_dir(spec: &PluginSpec) -> Result<PathBuf> {
    if spec.id.trim().is_empty() {
        bail!("插件 ID 不能为空");
    }
    let dir = AppConfig::plugins_dir();
    fs::create_dir_all(&dir)?;
    let filename = format!("{}.json", sanitize_plugin_id(&spec.id));
    let path = dir.join(filename);
    let json = serde_json::to_string_pretty(spec)?;
    fs::write(&path, json)?;
    Ok(path)
}

pub fn delete_user_plugin(path: &Path) -> Result<()> {
    if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub fn mask_mac(mac: &str) -> String {
    let hex_only: String = mac
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect::<String>()
        .to_ascii_uppercase();
    if hex_only.len() >= 6 {
        let oui = &hex_only[..6];
        format!("{}:{}:{}:**:**:**", &oui[0..2], &oui[2..4], &oui[4..6])
    } else {
        "**:**:**:**:**:**".to_string()
    }
}

/// Builds a privacy-safe Markdown + JSON diagnostic bundle suitable for GitHub Issues.
/// Omits raw Windows device paths, serial numbers, and unmasked Bluetooth MAC addresses.
pub fn build_sanitized_diagnostic_bundle(
    snap: &ScanSnapshot,
    selected: Option<&ScannedHidCollection>,
    probe_logs: &[String],
) -> String {
    let mut out = String::new();
    out.push_str("# VoltDock Device Diagnostic Bundle\n\n");
    out.push_str(&format!(
        "- App Version: `{}`\n- Scanned At: `{}`\n\n",
        env!("CARGO_PKG_VERSION"),
        snap.scanned_at
    ));

    if let Some(sel) = selected {
        out.push_str("## Selected HID Channel\n");
        out.push_str(&format!(
            "- VID: `{:04X}`, PID: `{:04X}`, MI: `{}`, UsagePage: `{:04X}`, Usage: `{:04X}`, In/Out/Feat: `{}/{}/{}`\n- Product: `{}`\n\n",
            sel.vid,
            sel.pid,
            sel.interface_number
                .map(|m| format!("{m:02X}"))
                .unwrap_or_else(|| "--".to_string()),
            sel.usage_page,
            sel.usage,
            sel.input_len,
            sel.output_len,
            sel.feature_len,
            sel.product.trim()
        ));
    }

    out.push_str("## USB HID Devices\n```json\n");
    let hid_json: Vec<serde_json::Value> = snap
        .hid_groups
        .iter()
        .map(|g| {
            let cols: Vec<serde_json::Value> = g
                .collections
                .iter()
                .map(|c| {
                    serde_json::json!({
                        "mi": c.interface_number,
                        "usage_page": format!("0x{:04X}", c.usage_page),
                        "usage": format!("0x{:04X}", c.usage),
                        "in": c.input_len,
                        "out": c.output_len,
                        "feat": c.feature_len,
                        "vendor_channel": c.is_vendor_channel,
                        "support": c.support.label_lang(LanguagePreference::En),
                    })
                })
                .collect();
            serde_json::json!({
                "vid": format!("0x{:04X}", g.vid),
                "pid": format!("0x{:04X}", g.pid),
                "name": g.display_name,
                "manufacturer": g.manufacturer,
                "support": g.support.label_lang(LanguagePreference::En),
                "collections": cols,
            })
        })
        .collect();
    out.push_str(&serde_json::to_string_pretty(&hid_json).unwrap_or_else(|_| "[]".into()));
    out.push_str("\n```\n\n## Paired Bluetooth Devices (MAC Masked)\n```json\n");
    let bt_json: Vec<serde_json::Value> = snap
        .bt_devices
        .iter()
        .map(|b| {
            serde_json::json!({
                "name": b.name,
                "mac_oui": mask_mac(&b.mac),
                "is_le": b.is_le,
                "has_classic": b.has_classic,
                "connected": b.connected,
                "battery_percent": b.battery_percent,
                "support": b.support.label_lang(LanguagePreference::En),
            })
        })
        .collect();
    out.push_str(&serde_json::to_string_pretty(&bt_json).unwrap_or_else(|_| "[]".into()));
    out.push_str("\n```\n");

    if !probe_logs.is_empty() {
        out.push_str("\n## Probe Traces\n```text\n");
        for line in probe_logs.iter().take(40) {
            out.push_str(line);
            out.push('\n');
        }
        out.push_str("```\n");
    }
    out
}

pub fn save_diagnostic_bundle(content: &str, hint: &str) -> Result<PathBuf> {
    let dir = AppConfig::diagnostics_dir();
    fs::create_dir_all(&dir)?;
    let ts = Local::now().format("%Y%m%d-%H%M%S");
    let clean_hint = sanitize_plugin_id(hint);
    let path = dir.join(format!("diag-{clean_hint}-{ts}.md"));
    fs::write(&path, content)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_and_prioritizes_vendor_channels() {
        let col = ScannedHidCollection {
            path: "p".into(),
            vid: 0x1234,
            pid: 0x5678,
            usage_page: 0xFF01,
            usage: 0x0001,
            input_len: 64,
            output_len: 64,
            feature_len: 21,
            interface_number: Some(2),
            manufacturer: "Acme".into(),
            product: "Acme Mouse".into(),
            is_vendor_channel: true,
            support: SupportStatus::Unmatched,
        };
        let spec = build_hid_plugin_from_scan(
            &col,
            "我的鼠标".into(),
            DeviceKind::Mouse,
            HidProtocolMode::FeatureReport,
            "11 06".into(),
            true,
            ChecksumKind::None,
            LevelExtractSpec {
                offset: 11,
                ..Default::default()
            },
            Some(12),
            &[0x11, 0x06, 0x53, 0x52],
        );
        assert_eq!(spec.id, "user-1234-5678");
        assert_eq!(spec.matcher.vid, Some(0x1234));
        assert_eq!(spec.matcher.pids, vec![0x5678]);
        let proto = spec.protocol.unwrap();
        assert_eq!(proto.request_xor_mask, Some(0xFF));
        assert_eq!(proto.level.offset, 11);
        assert_eq!(proto.charging.unwrap().offset, 12);
        assert_eq!(proto.response_match.len(), 2);

        let candidates = extract_candidate_battery_offsets(&[0x11, 0x06, 0xFF, 0x4E, 0x00, 100]);
        assert!(candidates.contains(&(1, 0x06)));
        assert!(candidates.contains(&(3, 0x4E)));
        assert!(candidates.contains(&(5, 100)));
    }

    #[test]
    fn sanitized_diagnostic_bundle_masks_mac_and_omits_device_paths() {
        let snap = ScanSnapshot {
            hid_groups: vec![ScannedHidGroup {
                vid: 0x3554,
                pid: 0xF501,
                display_name: "Test Mouse".into(),
                manufacturer: "VGN".into(),
                has_vendor_channel: true,
                support: SupportStatus::Unmatched,
                collections: vec![ScannedHidCollection {
                    path: r"\\?\hid#vid_3554&pid_f501&mi_02#secret_serial".into(),
                    vid: 0x3554,
                    pid: 0xF501,
                    usage_page: 0xFF02,
                    usage: 0x0002,
                    input_len: 17,
                    output_len: 17,
                    feature_len: 0,
                    interface_number: Some(2),
                    manufacturer: "VGN".into(),
                    product: "Test Mouse".into(),
                    is_vendor_channel: true,
                    support: SupportStatus::Unmatched,
                }],
            }],
            bt_devices: vec![ScannedBtDevice {
                mac: "AABBCCDDEEFF".into(),
                name: "Test BT".into(),
                is_le: true,
                has_classic: false,
                connected: true,
                kind: DeviceKind::Headset,
                connection: ConnectionType::BluetoothLE,
                battery_percent: None,
                support: SupportStatus::Unmatched,
            }],
            scanned_at: "12:00:00".into(),
        };
        let bundle = build_sanitized_diagnostic_bundle(&snap, None, &["08 04 -> 08 04 ...".into()]);
        assert!(bundle.contains("0x3554"));
        assert!(bundle.contains("0xF501"));
        assert!(bundle.contains("0xFF02"));
        assert!(bundle.contains("AA:BB:CC:**:**:**"));
        assert!(!bundle.contains(r"\\?\hid#"));
        assert!(!bundle.contains("secret_serial"));
        assert!(!bundle.contains("AABBCCDDEEFF"));
    }
}
