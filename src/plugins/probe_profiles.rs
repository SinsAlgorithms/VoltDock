use crate::battery_curve::{BatteryChemistry, VoltageUnit};
use crate::config::LanguagePreference;
use crate::model::{ConnectionType, DeviceKind};
use crate::plugins::runner::{ParsedPluginReading, build_plugin_request, parse_plugin_response};
use crate::plugins::scanner::{ScannedHidCollection, sanitize_plugin_id};
use crate::plugins::schema::{
    ByteCondition, ChargingExtractSpec, ChecksumKind, HidProtocolMode, HidProtocolSpec,
    LevelExtractSpec, LevelMode, PluginMatchRule, PluginSpec, PluginTransport, ValueFormat,
    format_hex_bytes,
};
use crate::transport::hid::HidHandle;

#[derive(Debug, Clone)]
pub struct AutoProbeOutcome {
    pub matched: bool,
    #[allow(dead_code)]
    pub profile_id: Option<String>,
    #[allow(dead_code)]
    pub profile_label: String,
    pub collection: Option<ScannedHidCollection>,
    #[allow(dead_code)]
    pub reading: Option<ParsedPluginReading>,
    #[allow(dead_code)]
    pub raw_hex: String,
    pub decoded_hex: String,
    pub suggested_spec: Option<PluginSpec>,
    pub message: String,
    pub logs: Vec<String>,
}

struct AutoProbeTemplate {
    id: &'static str,
    label_zh: &'static str,
    label_en: &'static str,
    kind: DeviceKind,
    preferred_up: Option<u16>,
    preferred_usage: Option<u16>,
    min_out_len: u16,
    min_feat_len: u16,
    build_proto: fn() -> HidProtocolSpec,
}

fn proto_compx_0804() -> HidProtocolSpec {
    HidProtocolSpec {
        mode: HidProtocolMode::OutputInput,
        report_id: Some(0x08),
        report_len: 17,
        request_hex: "08 04".to_string(),
        checksum: ChecksumKind::CompX55,
        timeout_ms: 320,
        max_reads: 4,
        response_min_len: 10,
        response_match: vec![
            ByteCondition {
                offset: 0,
                equals: 0x08,
                mask: None,
            },
            ByteCondition {
                offset: 1,
                equals: 0x04,
                mask: None,
            },
        ],
        level: LevelExtractSpec {
            offset: 6,
            min_valid: Some(1),
            max_valid: Some(100),
            ..Default::default()
        },
        charging: Some(ChargingExtractSpec {
            offset: 7,
            nonzero: true,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn proto_compx_0804_voltage() -> HidProtocolSpec {
    let mut p = proto_compx_0804();
    p.level = LevelExtractSpec {
        offset: 8,
        format: ValueFormat::U16Be,
        mode: LevelMode::Voltage,
        voltage_unit: VoltageUnit::Auto,
        chemistry: BatteryChemistry::LiPo1S,
        ..Default::default()
    };
    p
}

fn proto_compx_0803() -> HidProtocolSpec {
    let mut p = proto_compx_0804();
    p.request_hex = "08 03".to_string();
    p.response_match[1].equals = 0x03;
    p
}

fn proto_mchose_1106() -> HidProtocolSpec {
    HidProtocolSpec {
        mode: HidProtocolMode::FeatureReport,
        report_id: Some(0x11),
        report_len: 21,
        request_hex: "11 06".to_string(),
        request_xor_mask: Some(0xFF),
        request_xor_start: 1,
        delay_ms: 55,
        timeout_ms: 400,
        retries: 2,
        response_xor_mask: Some(0xFF),
        response_xor_start: 1,
        response_min_len: 13,
        response_match: vec![
            ByteCondition {
                offset: 0,
                equals: 0x11,
                mask: None,
            },
            ByteCondition {
                offset: 1,
                equals: 0x06,
                mask: None,
            },
            ByteCondition {
                offset: 2,
                equals: 0x53,
                mask: None,
            },
            ByteCondition {
                offset: 3,
                equals: 0x52,
                mask: None,
            },
        ],
        level: LevelExtractSpec {
            offset: 11,
            min_valid: Some(1),
            max_valid: Some(100),
            ..Default::default()
        },
        charging: Some(ChargingExtractSpec {
            offset: 12,
            nonzero: true,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn proto_gamesir_000101() -> HidProtocolSpec {
    HidProtocolSpec {
        mode: HidProtocolMode::OutputInput,
        report_id: Some(0x00),
        report_len: 65,
        request_hex: "00 01 01".to_string(),
        timeout_ms: 550,
        max_reads: 8,
        response_min_len: 20,
        response_match: vec![ByteCondition {
            offset: 1,
            equals: 0x01,
            mask: None,
        }],
        response_ignore: vec![vec![
            ByteCondition {
                offset: 1,
                equals: 0xF4,
                mask: None,
            },
            ByteCondition {
                offset: 2,
                equals: 0x00,
                mask: None,
            },
        ]],
        level: LevelExtractSpec {
            offset: 19,
            min_valid: Some(1),
            max_valid: Some(100),
            charging_special_value: Some(0xFF),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn proto_rongyuan_0703() -> HidProtocolSpec {
    HidProtocolSpec {
        mode: HidProtocolMode::OutputInput,
        report_id: Some(0x07),
        report_len: 64,
        request_hex: "07 03".to_string(),
        timeout_ms: 350,
        max_reads: 4,
        response_min_len: 6,
        response_match: vec![
            ByteCondition {
                offset: 0,
                equals: 0x07,
                mask: None,
            },
            ByteCondition {
                offset: 1,
                equals: 0x03,
                mask: None,
            },
        ],
        level: LevelExtractSpec {
            offset: 4,
            min_valid: Some(1),
            max_valid: Some(100),
            ..Default::default()
        },
        charging: Some(ChargingExtractSpec {
            offset: 5,
            nonzero: true,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn proto_rongyuan_f030() -> HidProtocolSpec {
    HidProtocolSpec {
        mode: HidProtocolMode::FeatureReport,
        report_id: Some(0xF0),
        report_len: 64,
        request_hex: "F0 30".to_string(),
        delay_ms: 45,
        timeout_ms: 350,
        retries: 2,
        response_min_len: 5,
        response_match: vec![
            ByteCondition {
                offset: 0,
                equals: 0xF0,
                mask: None,
            },
            ByteCondition {
                offset: 1,
                equals: 0x30,
                mask: None,
            },
        ],
        level: LevelExtractSpec {
            offset: 2,
            min_valid: Some(1),
            max_valid: Some(100),
            ..Default::default()
        },
        charging: Some(ChargingExtractSpec {
            offset: 3,
            nonzero: true,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn proto_telink_0501() -> HidProtocolSpec {
    HidProtocolSpec {
        mode: HidProtocolMode::OutputInput,
        report_id: Some(0x05),
        report_len: 16,
        request_hex: "05 01".to_string(),
        timeout_ms: 300,
        max_reads: 4,
        response_min_len: 5,
        response_match: vec![
            ByteCondition {
                offset: 0,
                equals: 0x05,
                mask: None,
            },
            ByteCondition {
                offset: 1,
                equals: 0x01,
                mask: None,
            },
        ],
        level: LevelExtractSpec {
            offset: 2,
            min_valid: Some(1),
            max_valid: Some(100),
            ..Default::default()
        },
        charging: Some(ChargingExtractSpec {
            offset: 3,
            nonzero: true,
            ..Default::default()
        }),
        ..Default::default()
    }
}

const TEMPLATES: &[AutoProbeTemplate] = &[
    AutoProbeTemplate {
        id: "compx-0804",
        label_zh: "CompX / CX52850 / Nordic 公版 (08 04)",
        label_en: "CompX / CX52850 / Nordic (08 04)",
        kind: DeviceKind::Mouse,
        preferred_up: Some(0xFF02),
        preferred_usage: Some(0x0002),
        min_out_len: 17,
        min_feat_len: 0,
        build_proto: proto_compx_0804,
    },
    AutoProbeTemplate {
        id: "compx-0804-voltage",
        label_zh: "CompX 公版电压上报 (08 04 mV)",
        label_en: "CompX Voltage Mode (08 04 mV)",
        kind: DeviceKind::Mouse,
        preferred_up: Some(0xFF02),
        preferred_usage: Some(0x0002),
        min_out_len: 17,
        min_feat_len: 0,
        build_proto: proto_compx_0804_voltage,
    },
    AutoProbeTemplate {
        id: "compx-0803",
        label_zh: "CompX 变体方案 (08 03)",
        label_en: "CompX Variant (08 03)",
        kind: DeviceKind::Mouse,
        preferred_up: Some(0xFF02),
        preferred_usage: Some(0x0002),
        min_out_len: 17,
        min_feat_len: 0,
        build_proto: proto_compx_0803,
    },
    AutoProbeTemplate {
        id: "mchose-realtek-xor",
        label_zh: "RealTek / MCHOSE Feature XOR (11 06)",
        label_en: "RealTek / MCHOSE Feature XOR (11 06)",
        kind: DeviceKind::Mouse,
        preferred_up: Some(0xFF01),
        preferred_usage: Some(0x0001),
        min_out_len: 0,
        min_feat_len: 13,
        build_proto: proto_mchose_1106,
    },
    AutoProbeTemplate {
        id: "gamesir-zikway",
        label_zh: "Zikway / GameSir 手柄协议 (00 01 01)",
        label_en: "Zikway / GameSir Gamepad (00 01 01)",
        kind: DeviceKind::Gamepad,
        preferred_up: Some(0xFF7A),
        preferred_usage: None,
        min_out_len: 64,
        min_feat_len: 0,
        build_proto: proto_gamesir_000101,
    },
    AutoProbeTemplate {
        id: "rongyuan-0703",
        label_zh: "荣源 / Yichip Out+In (07 03)",
        label_en: "RongYuan / Yichip Out+In (07 03)",
        kind: DeviceKind::Mouse,
        preferred_up: None,
        preferred_usage: None,
        min_out_len: 16,
        min_feat_len: 0,
        build_proto: proto_rongyuan_0703,
    },
    AutoProbeTemplate {
        id: "rongyuan-f030",
        label_zh: "荣源 / Yichip Feature (F0 30)",
        label_en: "RongYuan / Yichip Feature (F0 30)",
        kind: DeviceKind::Mouse,
        preferred_up: None,
        preferred_usage: None,
        min_out_len: 0,
        min_feat_len: 16,
        build_proto: proto_rongyuan_f030,
    },
    AutoProbeTemplate {
        id: "telink-0501",
        label_zh: "Telink / Beken 通用通道 (05 01)",
        label_en: "Telink / Beken Generic (05 01)",
        kind: DeviceKind::Mouse,
        preferred_up: None,
        preferred_usage: None,
        min_out_len: 16,
        min_feat_len: 0,
        build_proto: proto_telink_0501,
    },
];

fn probe_with_raw(
    col: &ScannedHidCollection,
    proto: &HidProtocolSpec,
) -> Option<(Vec<u8>, ParsedPluginReading)> {
    match proto.mode {
        HidProtocolMode::FeatureReport => {
            let cap_len = (col.feature_len as usize).max(1);
            let req = build_plugin_request(proto, cap_len).ok()?;
            let rid = proto
                .report_id
                .unwrap_or_else(|| req.first().copied().unwrap_or(0));
            let read_len = req.len().max(cap_len);
            let handle = HidHandle::open(&col.path, false).ok()?;
            handle.set_feature(&req).ok()?;
            std::thread::sleep(std::time::Duration::from_millis(proto.delay_ms.min(120)));
            let resp = handle.get_feature(rid, read_len).ok()?;
            let parsed = parse_plugin_response(proto, &resp)?;
            Some((resp, parsed))
        }
        HidProtocolMode::OutputInput | HidProtocolMode::OutputWithFeatureFallback => {
            let cap_out = (col.output_len as usize).max(1);
            let req = build_plugin_request(proto, cap_out).ok()?;
            let in_len = (col.input_len as usize)
                .max(proto.report_len)
                .max(req.len())
                .max(64);
            let handle = HidHandle::open(&col.path, true).ok()?;
            let mut hit: Option<(Vec<u8>, ParsedPluginReading)> = None;
            let _ = handle.write_and_read_queued(
                &req,
                in_len,
                proto.timeout_ms.clamp(120, 900),
                proto.max_reads.clamp(1, 8),
                |pkt| {
                    if let Some(parsed) = parse_plugin_response(proto, pkt) {
                        hit = Some((pkt.to_vec(), parsed));
                        true
                    } else {
                        false
                    }
                },
            );
            hit
        }
        HidProtocolMode::PassiveInput => None,
    }
}

fn build_spec_from_match(
    col: &ScannedHidCollection,
    tmpl: &AutoProbeTemplate,
    proto: HidProtocolSpec,
) -> PluginSpec {
    let base_name = if col.product.trim().is_empty() || col.product.eq_ignore_ascii_case("USB Input Device") {
        format!("Custom {:04X}:{:04X}", col.vid, col.pid)
    } else {
        col.product.trim().to_string()
    };
    PluginSpec {
        schema_version: 1,
        id: sanitize_plugin_id(&format!("auto-{:04x}-{:04x}-{}", col.vid, col.pid, tmpl.id)),
        name: base_name,
        brand: (!col.manufacturer.trim().is_empty()).then(|| col.manufacturer.trim().to_string()),
        kind: tmpl.kind,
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
        protocol: Some(proto),
        bt_options: None,
    }
}

/// Safely probes vendor channels of a device group using read-only OEM battery templates.
pub fn run_auto_fingerprint_probe(
    collections: &[ScannedHidCollection],
    lang: LanguagePreference,
) -> AutoProbeOutcome {
    let mut logs = Vec::new();
    let vendor_cols: Vec<&ScannedHidCollection> = collections
        .iter()
        .filter(|c| c.is_vendor_channel)
        .collect();
    if vendor_cols.is_empty() {
        return AutoProbeOutcome {
            matched: false,
            profile_id: None,
            profile_label: String::new(),
            collection: None,
            reading: None,
            raw_hex: String::new(),
            decoded_hex: String::new(),
            suggested_spec: None,
            message: lang
                .pick(
                    "该设备没有 0xFFxx 厂商通道，请尝试蓝牙扫描或显示全部 HID 后使用差分向导",
                    "No 0xFFxx vendor channel found. Try Bluetooth tab or Diff Wizard.",
                )
                .to_string(),
            logs,
        };
    }

    for tmpl in TEMPLATES {
        let mut candidates: Vec<&ScannedHidCollection> = vendor_cols
            .iter()
            .copied()
            .filter(|c| c.output_len >= tmpl.min_out_len && c.feature_len >= tmpl.min_feat_len)
            .collect();
        // Prioritize exact UsagePage/Usage matches first
        candidates.sort_by_key(|c| {
            let up_hit = tmpl.preferred_up.is_some_and(|u| u == c.usage_page);
            let u_hit = tmpl.preferred_usage.is_some_and(|u| u == c.usage);
            (!up_hit, !u_hit)
        });

        for col in candidates {
            if let Some(pref_up) = tmpl.preferred_up
                && col.usage_page != pref_up
                && tmpl.id.starts_with("gamesir")
            {
                continue;
            }
            let proto = (tmpl.build_proto)();
            logs.push(format!(
                "Try [{}] on {:04X}:{:04X} UP={:04X} U={:04X}",
                tmpl.id, col.vid, col.pid, col.usage_page, col.usage
            ));
            if let Some((raw, parsed)) = probe_with_raw(col, &proto) {
                let raw_hex = format_hex_bytes(&raw);
                let decoded = crate::plugins::runner::decode_plugin_response(&proto, &raw);
                let decoded_hex = format_hex_bytes(&decoded);
                let label = lang.pick(tmpl.label_zh, tmpl.label_en).to_string();
                let pct_txt = parsed
                    .percent
                    .map(|p| format!("{p}%"))
                    .unwrap_or_else(|| "--".to_string());
                let volt_txt = parsed
                    .voltage_mv
                    .map(|mv| format!(" · {:.2}V", mv as f32 / 1000.0))
                    .unwrap_or_default();
                let spec = build_spec_from_match(col, tmpl, proto);
                let message = if lang.is_en() {
                    format!("Matched [{label}]: {pct_txt}{volt_txt}")
                } else {
                    format!("自动识别成功 [{label}]: {pct_txt}{volt_txt}")
                };
                return AutoProbeOutcome {
                    matched: true,
                    profile_id: Some(tmpl.id.to_string()),
                    profile_label: label,
                    collection: Some(col.clone()),
                    reading: Some(parsed),
                    raw_hex,
                    decoded_hex,
                    suggested_spec: Some(spec),
                    message,
                    logs,
                };
            }
        }
    }

    // Fallback: quick passive sniff on vendor channels
    let mut passive_sample: Option<(ScannedHidCollection, Vec<u8>)> = None;
    for col in &vendor_cols {
        if col.input_len == 0 {
            continue;
        }
        if let Ok(h) = HidHandle::open_read_only(&col.path, true)
            && let Ok(Some(pkt)) = h.read_overlapped((col.input_len as usize).max(64), 160)
            && pkt.iter().any(|&b| b != 0)
        {
            passive_sample = Some(((*col).clone(), pkt));
            break;
        }
    }

    if let Some((col, pkt)) = passive_sample {
        let hex = format_hex_bytes(&pkt);
        return AutoProbeOutcome {
            matched: false,
            profile_id: None,
            profile_label: String::new(),
            collection: Some(col),
            reading: None,
            raw_hex: hex.clone(),
            decoded_hex: hex,
            suggested_spec: None,
            message: lang
                .pick(
                    "未命中常见公版协议，但捕获到主动上报帧，请使用下方「差分向导」定位字节",
                    "No known OEM match, but captured passive frame. Use Diff Wizard below.",
                )
                .to_string(),
            logs,
        };
    }

    AutoProbeOutcome {
        matched: false,
        profile_id: None,
        profile_label: String::new(),
        collection: vendor_cols.first().copied().cloned(),
        reading: None,
        raw_hex: String::new(),
        decoded_hex: String::new(),
        suggested_spec: None,
        message: lang
            .pick(
                "常见公版均未应答（请确认设备已开机未休眠，或用差分向导/WebHID导入）",
                "No OEM fingerprint replied (ensure device is awake, or use Diff Wizard / WebHID import)",
            )
            .to_string(),
        logs,
    }
}
