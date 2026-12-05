use gpui_kit::base::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::config::AppConfig;
use crate::model::DeviceKind;
use crate::platform_win::open_folder_in_explorer;
use crate::plugins::diff_wizard::FieldCandidateKind;
use crate::plugins::runner::PluginSource;
use crate::plugins::scanner::SupportStatus;
use crate::plugins::schema::{HidProtocolMode, LevelMode, PluginTransport, ValueFormat};
use crate::ui::Palette;
use crate::ui::widget::BatteryWidget;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScannerTab {
    #[default]
    Hid,
    Bluetooth,
    Plugins,
}

fn support_colors(support: &SupportStatus, palette: &Palette) -> (Hsla, Hsla) {
    match support {
        SupportStatus::Plugin(_) => (palette.cyan.opacity(0.18), palette.cyan),
        SupportStatus::BuiltIn(_) => (palette.emerald.opacity(0.18), palette.emerald),
        SupportStatus::Unmatched => (palette.pill_bg, palette.text_muted),
    }
}

pub fn render_scanner_panel(
    widget: &BatteryWidget,
    palette: &Palette,
    cx: &mut Context<BatteryWidget>,
) -> impl IntoElement {
    let lang = widget.language();
    let tabs: &[(ScannerTab, &str)] = &[
        (ScannerTab::Hid, lang.pick("USB/HID 扫描", "USB/HID")),
        (ScannerTab::Bluetooth, lang.pick("蓝牙扫描", "Bluetooth")),
        (ScannerTab::Plugins, lang.pick("已加载插件", "Plugins")),
    ];

    let hid_modes: &[(HidProtocolMode, &str)] = &[
        (HidProtocolMode::FeatureReport, "Feature"),
        (HidProtocolMode::OutputInput, "Out+In"),
        (HidProtocolMode::PassiveInput, lang.pick("被动读取", "Passive")),
    ];

    let kind_choices: &[(DeviceKind, &str)] = &[
        (DeviceKind::Mouse, lang.pick("鼠标", "Mouse")),
        (DeviceKind::Headset, lang.pick("耳机", "Headset")),
        (DeviceKind::Gamepad, lang.pick("手柄", "Pad")),
        (DeviceKind::Keyboard, lang.pick("键盘", "Kbd")),
        (DeviceKind::Other, lang.pick("其他", "Other")),
    ];

    let plugin_count = widget.loaded_plugins.len();

    v_flex()
        .w_full()
        .px_2p5()
        .py_2()
        .gap_2()
        .border_t_1()
        .border_color(palette.divider)
        // Top Tab Strip + Utility buttons
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_1()
                .child(h_flex().gap_1().children(tabs.iter().enumerate().map(|(i, &(tab, lbl))| {
                    let active = widget.scanner_tab == tab;
                    let full_label = if tab == ScannerTab::Plugins {
                        format!("{lbl} ({plugin_count})")
                    } else {
                        lbl.to_string()
                    };
                    div()
                        .id(("scan-tab", i))
                        .cursor_pointer()
                        .px_2()
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .text_size(px(11.0))
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .bg(if active {
                            palette.accent.opacity(0.22)
                        } else {
                            palette.pill_bg
                        })
                        .text_color(if active {
                            palette.accent
                        } else {
                            palette.text_secondary
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.set_scanner_tab(tab, window, cx);
                        }))
                        .child(full_label)
                })))
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("scan-refresh-btn")
                                .ghost()
                                .xsmall()
                                .icon(
                                    Icon::default()
                                        .path("icons/refresh.svg")
                                        .size(px(12.0))
                                        .text_color(if widget.scanning_devices {
                                            palette.accent
                                        } else {
                                            palette.text_secondary
                                        }),
                                )
                                .tooltip(lang.pick("重新扫描硬件与插件", "Rescan hardware & plugins"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.trigger_device_scan(cx);
                                    this.reload_all_plugins_now(cx);
                                })),
                        )
                        .child(
                            Button::new("scan-folder-btn")
                                .ghost()
                                .xsmall()
                                .icon(
                                    Icon::default()
                                        .path("icons/folder.svg")
                                        .size(px(12.0))
                                        .text_color(palette.text_secondary),
                                )
                                .tooltip(lang.pick("打开插件配置目录", "Open plugins folder"))
                                .on_click(|_, _, _| {
                                    open_folder_in_explorer(&AppConfig::plugins_dir());
                                }),
                        ),
                ),
        )
        // Optional feedback banner
        .when_some(widget.scanner_status.as_ref(), |this, (is_err, msg)| {
            this.child(
                div()
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .bg(if *is_err {
                        palette.rose.opacity(0.16)
                    } else {
                        palette.emerald.opacity(0.16)
                    })
                    .text_size(px(10.5))
                    .text_color(if *is_err { palette.rose } else { palette.emerald })
                    .child(msg.clone()),
            )
        })
        // ============================================================
        // TAB 1: USB/HID Scanner & Probe Generator
        // ============================================================
        .when(widget.scanner_tab == ScannerTab::Hid, |this| {
            let vendor_only = widget.scanner_vendor_only;
            let selected_path = widget
                .selected_hid_col
                .as_ref()
                .map(|c| c.path.as_str())
                .unwrap_or("");

            // Flatten groups & matching collections for scrollable list
            let mut rows = Vec::new();
            for grp in &widget.scan_snapshot.hid_groups {
                if vendor_only && !grp.has_vendor_channel {
                    continue;
                }
                let cols: Vec<_> = grp
                    .collections
                    .iter()
                    .filter(|c| !vendor_only || c.is_vendor_channel)
                    .cloned()
                    .collect();
                if !cols.is_empty() {
                    rows.push((grp.clone(), cols));
                }
            }

            this.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(palette.text_muted)
                            .child({
                                let ts = if widget.scan_snapshot.scanned_at.is_empty() {
                                    "--:--"
                                } else {
                                    widget.scan_snapshot.scanned_at.as_str()
                                };
                                if lang.is_en() {
                                    format!("Scanned {ts} · {} HID groups", rows.len())
                                } else {
                                    format!("扫描时间 {ts} · {} 组 HID 设备", rows.len())
                                }
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .id("scan-export-diag")
                                    .cursor_pointer()
                                    .px_1p5()
                                    .py(px(1.5))
                                    .rounded(px(4.0))
                                    .bg(palette.pill_bg)
                                    .text_size(px(10.0))
                                    .text_color(palette.text_secondary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.export_sanitized_diagnostics(cx);
                                    }))
                                    .child(lang.pick("导出诊断", "Export Diag")),
                            )
                            .child(
                                div()
                                    .id("scan-vendor-filter")
                                    .cursor_pointer()
                                    .px_1p5()
                                    .py(px(1.5))
                                    .rounded(px(4.0))
                                    .text_size(px(10.0))
                                    .bg(if vendor_only {
                                        palette.accent.opacity(0.20)
                                    } else {
                                        palette.pill_bg
                                    })
                                    .text_color(if vendor_only {
                                        palette.accent
                                    } else {
                                        palette.text_secondary
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_vendor_only_filter(cx);
                                    }))
                                    .child(if vendor_only {
                                        lang.pick("仅厂商通道 (0xFFxx)", "Vendor only (0xFFxx)")
                                    } else {
                                        lang.pick("显示全部 HID", "Show all HID")
                                    }),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .id("hid-scan-list")
                    .w_full()
                    .h(px(138.0))
                    .p_1p5()
                    .gap_1()
                    .rounded(px(7.0))
                    .bg(palette.card_bg)
                    .border_1()
                    .border_color(palette.card_border)
                    .overflow_y_scroll()
                    .when(rows.is_empty(), |box_el| {
                        box_el.child(
                            div()
                                .py_4()
                                .text_center()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child(if widget.scanning_devices {
                                    lang.pick(
                                        "正在扫描 USB HID 驱动属性...",
                                        "Scanning USB HID interfaces...",
                                    )
                                } else {
                                    lang.pick(
                                        "暂无匹配 HID 接口，可点击“显示全部 HID”或刷新",
                                        "No matching HID interfaces. Try 'Show all HID' or refresh.",
                                    )
                                }),
                        )
                    })
                    .children(rows.into_iter().enumerate().map(|(gi, (grp, cols))| {
                        let (badge_bg, badge_fg) = support_colors(&grp.support, palette);
                        v_flex()
                            .id(("hid-grp", gi))
                            .w_full()
                            .p_1p5()
                            .gap_1()
                            .rounded(px(6.0))
                            .bg(palette.header_bg)
                            .border_1()
                            .border_color(palette.card_border)
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .child(
                                        div()
                                            .flex_1()
                                            .truncate()
                                            .text_size(px(11.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(palette.text_primary)
                                            .child(format!(
                                                "{} [{:04X}:{:04X}]",
                                                grp.display_name, grp.vid, grp.pid
                                            )),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .when(grp.has_vendor_channel, |el| {
                                                let g_vid = grp.vid;
                                                let g_pid = grp.pid;
                                                el.child(
                                                    div()
                                                        .id(("auto-probe", gi))
                                                        .cursor_pointer()
                                                        .px_1p5()
                                                        .py(px(1.0))
                                                        .rounded(px(4.0))
                                                        .bg(palette.accent.opacity(0.18))
                                                        .text_size(px(9.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(palette.accent)
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.trigger_auto_probe_group(g_vid, g_pid, cx);
                                                        }))
                                                        .child(if widget.auto_probing_hid {
                                                            lang.pick("识别中...", "Probing...")
                                                        } else {
                                                            lang.pick("自动识别", "Auto Detect")
                                                        }),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py(px(1.0))
                                                    .rounded(px(4.0))
                                                    .bg(badge_bg)
                                                    .text_size(px(9.5))
                                                    .text_color(badge_fg)
                                                    .child(grp.support.label_lang(lang)),
                                            ),
                                    ),
                            )
                            .children(cols.into_iter().enumerate().map(|(ci, col)| {
                                let is_sel = col.path == selected_path;
                                let mi_txt = col
                                    .interface_number
                                    .map(|m| format!("MI_{m:02X}"))
                                    .unwrap_or_else(|| "MI_--".to_string());
                                let col_for_click = col.clone();
                                h_flex()
                                    .id(("hid-col", gi * 100 + ci))
                                    .w_full()
                                    .cursor_pointer()
                                    .items_center()
                                    .justify_between()
                                    .px_1p5()
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(if is_sel {
                                        palette.accent.opacity(0.20)
                                    } else {
                                        palette.card_bg.opacity(0.6)
                                    })
                                    .border_1()
                                    .border_color(if is_sel {
                                        palette.accent
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.select_hid_collection(col_for_click.clone(), window, cx);
                                    }))
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(if is_sel {
                                                palette.text_primary
                                            } else {
                                                palette.text_secondary
                                            })
                                            .child(format!(
                                                "{mi_txt}  UP={:04X} U={:04X}  I:{} O:{} F:{}",
                                                col.usage_page,
                                                col.usage,
                                                col.input_len,
                                                col.output_len,
                                                col.feature_len
                                            )),
                                    )
                                    .when(col.is_vendor_channel, |el| {
                                        el.child(
                                            div()
                                                .px_1()
                                                .rounded(px(3.0))
                                                .bg(palette.cyan.opacity(0.16))
                                                .text_size(px(9.0))
                                                .text_color(palette.cyan)
                                                .child(lang.pick("厂商通道", "Vendor")),
                                        )
                                    })
                            }))
                    })),
            )
            // Auto-Detect Result Banner
            .when_some(widget.auto_probe_outcome.as_ref(), |outer, outcome| {
                outer.child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_1p5()
                        .px_2()
                        .py_1p5()
                        .rounded(px(6.0))
                        .bg(if outcome.matched {
                            palette.emerald.opacity(0.16)
                        } else {
                            palette.amber.opacity(0.16)
                        })
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(10.0))
                                .text_color(if outcome.matched {
                                    palette.emerald
                                } else {
                                    palette.amber
                                })
                                .child(outcome.message.clone()),
                        )
                        .when(outcome.matched && outcome.suggested_spec.is_some(), |el| {
                            el.child(
                                Button::new("btn-save-auto-match")
                                    .primary()
                                    .xsmall()
                                    .label(lang.pick("一键保存插件", "Save Match"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_auto_matched_plugin(cx);
                                    })),
                            )
                        }),
                )
            })
            // Probe & Quick Plugin Builder for selected HID interface
            .when_some(widget.selected_hid_col.as_ref(), |outer, sel| {
                let is_wiz = widget.scanner_wizard_mode;
                let value_presets: &[(LevelMode, ValueFormat, u16, &str)] = &[
                    (LevelMode::Percent, ValueFormat::U8, 100, "% u8"),
                    (LevelMode::Percent, ValueFormat::U8, 255, "0-255"),
                    (LevelMode::Voltage, ValueFormat::U16Be, 100, "mV BE"),
                    (LevelMode::Voltage, ValueFormat::U16Le, 100, "mV LE"),
                ];
                outer.child(
                    v_flex()
                        .w_full()
                        .p_2()
                        .gap_1p5()
                        .rounded(px(7.0))
                        .bg(palette.card_bg)
                        .border_1()
                        .border_color(palette.card_border)
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(palette.text_primary)
                                                .child(format!(
                                                    "[{:04X}:{:04X} · {:04X}]",
                                                    sel.vid, sel.pid, sel.usage_page
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("tab-manual-probe")
                                                .cursor_pointer()
                                                .px_1p5()
                                                .py(px(1.5))
                                                .rounded(px(4.0))
                                                .text_size(px(9.5))
                                                .bg(if !is_wiz {
                                                    palette.accent.opacity(0.22)
                                                } else {
                                                    palette.pill_bg
                                                })
                                                .text_color(if !is_wiz {
                                                    palette.accent
                                                } else {
                                                    palette.text_secondary
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.set_scanner_wizard_mode(false, window, cx);
                                                }))
                                                .child(lang.pick("手动探测", "Manual")),
                                        )
                                        .child(
                                            div()
                                                .id("tab-diff-wizard")
                                                .cursor_pointer()
                                                .px_1p5()
                                                .py(px(1.5))
                                                .rounded(px(4.0))
                                                .text_size(px(9.5))
                                                .bg(if is_wiz {
                                                    palette.cyan.opacity(0.22)
                                                } else {
                                                    palette.pill_bg
                                                })
                                                .text_color(if is_wiz {
                                                    palette.cyan
                                                } else {
                                                    palette.text_secondary
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.set_scanner_wizard_mode(true, window, cx);
                                                }))
                                                .child(lang.pick("差分向导", "Diff Wizard")),
                                        ),
                                )
                                .child(h_flex().gap_1().children(hid_modes.iter().enumerate().map(|(i, &(m, lbl))| {
                                    let active = widget.probe_mode == m;
                                    div()
                                        .id(("pmode", i))
                                        .cursor_pointer()
                                        .px_1p5()
                                        .py(px(1.5))
                                        .rounded(px(4.0))
                                        .text_size(px(9.5))
                                        .bg(if active {
                                            palette.accent.opacity(0.22)
                                        } else {
                                            palette.pill_bg
                                        })
                                        .text_color(if active {
                                            palette.accent
                                        } else {
                                            palette.text_secondary
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_probe_mode(m, cx);
                                        }))
                                        .child(lbl)
                                }))),
                        )
                        // Manual Probe command input + XOR 0xFF toggle + Send button
                        .when(!is_wiz, |m_el| {
                            m_el.child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .flex_1()
                                            .child(Input::new(&widget.input_probe_hex).xsmall()),
                                    )
                                    .child(
                                        div()
                                            .id("btn-xor-toggle")
                                            .cursor_pointer()
                                            .px_1p5()
                                            .py(px(3.0))
                                            .rounded(px(4.0))
                                            .text_size(px(10.0))
                                            .bg(if widget.probe_xor_ff {
                                                palette.cyan.opacity(0.22)
                                            } else {
                                                palette.pill_bg
                                            })
                                            .text_color(if widget.probe_xor_ff {
                                                palette.cyan
                                            } else {
                                                palette.text_secondary
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_probe_xor(cx);
                                            }))
                                            .child("XOR FF"),
                                    )
                                    .child(
                                        Button::new("btn-send-probe")
                                            .secondary()
                                            .xsmall()
                                            .disabled(widget.probing_hid)
                                            .icon(
                                                Icon::default()
                                                    .path("icons/play.svg")
                                                    .size(px(11.0))
                                                    .text_color(palette.accent),
                                            )
                                            .label(if widget.probing_hid {
                                                lang.pick("探测中", "Probing")
                                            } else {
                                                lang.pick("试发读取", "Probe")
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.trigger_hid_probe(cx);
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(9.5))
                                            .text_color(palette.text_muted)
                                            .child(lang.pick("数值格式:", "Format:")),
                                    )
                                    .children(value_presets.iter().enumerate().map(|(pi, &(pmode, pfmt, pscale, plbl))| {
                                        let active = widget.probe_level_mode == pmode
                                            && widget.probe_level_format == pfmt
                                            && widget.probe_level_scale == pscale;
                                        div()
                                            .id(("val-preset", pi))
                                            .cursor_pointer()
                                            .px_1p5()
                                            .py(px(1.5))
                                            .rounded(px(4.0))
                                            .text_size(px(9.5))
                                            .bg(if active {
                                                palette.accent.opacity(0.20)
                                            } else {
                                                palette.pill_bg
                                            })
                                            .text_color(if active {
                                                palette.accent
                                            } else {
                                                palette.text_secondary
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.set_probe_value_preset(pmode, pfmt, pscale, cx);
                                            }))
                                            .child(plbl)
                                    })),
                            )
                        })
                        // Diff Wizard + WebHID Import UI
                        .when(is_wiz, |w_el| {
                            w_el.child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new("btn-cap-discharging")
                                            .secondary()
                                            .xsmall()
                                            .disabled(widget.probing_hid)
                                            .label(lang.pick("1.采无线快照", "1.Wireless"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.capture_diff_snapshot(false, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("btn-cap-charging")
                                            .secondary()
                                            .xsmall()
                                            .disabled(widget.probing_hid)
                                            .label(lang.pick("2.采充电快照", "2.Charging"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.capture_diff_snapshot(true, cx);
                                            })),
                                    )
                                    .child(
                                        div()
                                            .w(px(64.0))
                                            .child(Input::new(&widget.input_known_percent).xsmall()),
                                    )
                                    .child(
                                        Button::new("btn-clear-diff")
                                            .ghost()
                                            .xsmall()
                                            .label(lang.pick("清空", "Clear"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.clear_diff_samples(window, cx);
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(9.5))
                                            .text_color(palette.text_secondary)
                                            .child(if lang.is_en() {
                                                format!("Samples: {} · WebHID:", widget.diff_samples.len())
                                            } else {
                                                format!("已采样 {} 帧 · WebHID抓包:", widget.diff_samples.len())
                                            }),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .child(
                                                Button::new("btn-copy-webhid")
                                                    .ghost()
                                                    .xsmall()
                                                    .label(lang.pick("复制脚本", "Copy Script"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.copy_webhid_sniffer_script(cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("btn-paste-webhid")
                                                    .secondary()
                                                    .xsmall()
                                                    .label(lang.pick("粘贴导入", "Paste Import"))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.import_webhid_from_clipboard(window, cx);
                                                    })),
                                            ),
                                    ),
                            )
                            .when(!widget.diff_analysis.candidates.is_empty(), |d_el| {
                                d_el.child(
                                    h_flex()
                                        .w_full()
                                        .flex_wrap()
                                        .gap_1()
                                        .children(
                                            widget
                                                .diff_analysis
                                                .candidates
                                                .iter()
                                                .take(8)
                                                .enumerate()
                                                .map(|(ci, cand)| {
                                                    let (c_bg, c_fg, tag) = match cand.kind {
                                                        FieldCandidateKind::Percent => (
                                                            palette.emerald.opacity(0.16),
                                                            palette.emerald,
                                                            lang.pick("电量", "Bat"),
                                                        ),
                                                        FieldCandidateKind::Voltage => (
                                                            palette.cyan.opacity(0.16),
                                                            palette.cyan,
                                                            lang.pick("电压", "Volt"),
                                                        ),
                                                        FieldCandidateKind::Charging => (
                                                            palette.amber.opacity(0.16),
                                                            palette.amber,
                                                            lang.pick("充电", "Chg"),
                                                        ),
                                                    };
                                                    div()
                                                        .id(("diff-cand", ci))
                                                        .cursor_pointer()
                                                        .px_1p5()
                                                        .py(px(1.5))
                                                        .rounded(px(4.0))
                                                        .bg(c_bg)
                                                        .text_size(px(9.5))
                                                        .text_color(c_fg)
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            this.apply_diff_candidate(ci, window, cx);
                                                        }))
                                                        .child(format!(
                                                            "{tag} [{}]={}",
                                                            cand.offset, cand.preview
                                                        ))
                                                }),
                                        ),
                                )
                            })
                        })
                        // Probe response & clickable byte offset pills
                        .when_some(widget.probe_result.as_ref(), |box_el, res| {
                            box_el
                                .child(
                                    div()
                                        .w_full()
                                        .text_size(px(10.0))
                                        .text_color(if res.ok {
                                            palette.emerald
                                        } else {
                                            palette.amber
                                        })
                                        .child(res.message.clone()),
                                )
                                .when(res.ok, |ok_el| {
                                    ok_el
                                        .child(
                                            div()
                                                .w_full()
                                                .p_1()
                                                .rounded(px(4.0))
                                                .bg(palette.header_bg)
                                                .text_size(px(9.5))
                                                .text_color(palette.text_secondary)
                                                .child(if res.raw_hex != res.decoded_hex {
                                                    if lang.is_en() {
                                                        format!(
                                                            "Decoded: {}\nRaw: {}",
                                                            res.decoded_hex, res.raw_hex
                                                        )
                                                    } else {
                                                        format!(
                                                            "解码: {}\n原始: {}",
                                                            res.decoded_hex, res.raw_hex
                                                        )
                                                    }
                                                } else {
                                                    res.decoded_hex.clone()
                                                }),
                                        )
                                        .when(!res.candidate_offsets.is_empty(), |c_el| {
                                            c_el.child(
                                                h_flex()
                                                    .w_full()
                                                    .flex_wrap()
                                                    .gap_1()
                                                    .children(res.candidate_offsets.iter().take(10).map(|&(idx, val)| {
                                                        div()
                                                            .id(("cand-off", idx))
                                                            .cursor_pointer()
                                                            .px_1p5()
                                                            .py(px(1.5))
                                                            .rounded(px(4.0))
                                                            .bg(palette.accent.opacity(0.16))
                                                            .text_size(px(9.5))
                                                            .text_color(palette.accent)
                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                this.apply_candidate_offset(idx, window, cx);
                                                            }))
                                                            .child(format!("[{idx}]={val}%"))
                                                    })),
                                            )
                                        })
                                })
                        })
                        // Quick Plugin Form: Name + Kind + Level/Charging offsets
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .flex_1()
                                        .child(Input::new(&widget.input_plugin_name).xsmall()),
                                )
                                .child(
                                    h_flex().gap(px(2.0)).children(kind_choices.iter().enumerate().map(|(i, &(k, lbl))| {
                                        let active = widget.scanner_kind == k;
                                        div()
                                            .id(("skind", i))
                                            .cursor_pointer()
                                            .px_1p5()
                                            .py(px(2.5))
                                            .rounded(px(4.0))
                                            .text_size(px(10.0))
                                            .bg(if active {
                                                palette.accent.opacity(0.22)
                                            } else {
                                                palette.pill_bg
                                            })
                                            .text_color(if active {
                                                palette.accent
                                            } else {
                                                palette.text_secondary
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.set_scanner_kind(k, cx);
                                            }))
                                            .child(lbl)
                                    })),
                                ),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(palette.text_secondary)
                                        .child(lang.pick("电量字节:", "Battery:")),
                                )
                                .child(
                                    div()
                                        .w(px(54.0))
                                        .child(Input::new(&widget.input_level_offset).xsmall()),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(palette.text_secondary)
                                        .child(lang.pick("充电字节:", "Charge:")),
                                )
                                .child(
                                    div()
                                        .w(px(54.0))
                                        .child(Input::new(&widget.input_charging_offset).xsmall()),
                                )
                                .child(
                                    Button::new("btn-save-hid-plugin")
                                        .primary()
                                        .xsmall()
                                        .label(lang.pick("保存插件并生效", "Save Plugin"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_scanned_hid_plugin(false, cx);
                                        })),
                                ),
                        ),
                )
            })
        })
        // ============================================================
        // TAB 2: Bluetooth Devices Scanner
        // ============================================================
        .when(widget.scanner_tab == ScannerTab::Bluetooth, |this| {
            this.child(
                v_flex()
                    .id("bt-scan-list")
                    .w_full()
                    .h(px(240.0))
                    .p_1p5()
                    .gap_1p5()
                    .rounded(px(7.0))
                    .bg(palette.card_bg)
                    .border_1()
                    .border_color(palette.card_border)
                    .overflow_y_scroll()
                    .when(widget.scan_snapshot.bt_devices.is_empty(), |box_el| {
                        box_el.child(
                            div()
                                .py_6()
                                .text_center()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child(lang.pick(
                                    "未扫描到已配对蓝牙设备，点击右上角刷新重试",
                                    "No paired Bluetooth devices found. Click refresh to rescan.",
                                )),
                        )
                    })
                    .children(widget.scan_snapshot.bt_devices.iter().enumerate().map(|(i, bt)| {
                        let (badge_bg, badge_fg) = support_colors(&bt.support, palette);
                        let bt_clone = bt.clone();
                        h_flex()
                            .id(("bt-row", i))
                            .w_full()
                            .p_1p5()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .rounded(px(6.0))
                            .bg(palette.header_bg)
                            .border_1()
                            .border_color(palette.card_border)
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(palette.text_primary)
                                                    .child(bt.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .px_1()
                                                    .rounded(px(3.0))
                                                    .bg(if bt.connected {
                                                        palette.emerald.opacity(0.18)
                                                    } else {
                                                        palette.pill_bg
                                                    })
                                                    .text_size(px(9.5))
                                                    .text_color(if bt.connected {
                                                        palette.emerald
                                                    } else {
                                                        palette.text_muted
                                                    })
                                                    .child(if bt.connected {
                                                        lang.pick("已连接", "Connected")
                                                    } else {
                                                        lang.pick("未连接", "Offline")
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(palette.text_secondary)
                                            .child({
                                                let mode = if bt.is_le && bt.has_classic {
                                                    "BLE+Classic"
                                                } else if bt.is_le {
                                                    "BLE"
                                                } else {
                                                    "Classic"
                                                };
                                                let bat = bt
                                                    .battery_percent
                                                    .map(|p| format!("{p}%"))
                                                    .unwrap_or_else(|| {
                                                        lang.pick("无/未读到", "N/A").into()
                                                    });
                                                if lang.is_en() {
                                                    format!(
                                                        "MAC:{} · {mode} · Bat:{bat}",
                                                        bt.mac
                                                    )
                                                } else {
                                                    format!(
                                                        "MAC:{} · {mode} · 电量:{bat}",
                                                        bt.mac
                                                    )
                                                }
                                            }),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py(px(1.5))
                                            .rounded(px(4.0))
                                            .bg(badge_bg)
                                            .text_size(px(9.5))
                                            .text_color(badge_fg)
                                            .child(bt.support.label_lang(lang)),
                                    )
                                    .child(
                                        Button::new(("bt-add-plugin", i))
                                            .secondary()
                                            .xsmall()
                                            .label(lang.pick("生成插件", "Create Plugin"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.create_bt_plugin_for_device(bt_clone.clone(), cx);
                                            })),
                                    ),
                            )
                    })),
            )
        })
        // ============================================================
        // TAB 3: Loaded Plugins Manager
        // ============================================================
        .when(widget.scanner_tab == ScannerTab::Plugins, |this| {
            let reg_count = widget
                .loaded_plugins
                .iter()
                .filter(|p| p.source == PluginSource::Registry)
                .count();
            let user_count = widget.loaded_plugins.len().saturating_sub(reg_count);
            this.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(palette.text_secondary)
                            .child(if lang.is_en() {
                                format!("User: {user_count} · Community Registry: {reg_count}")
                            } else {
                                format!("用户插件: {user_count} · 社区设备库: {reg_count} 款")
                            }),
                    )
                    .child(
                        Button::new("btn-sync-registry")
                            .secondary()
                            .xsmall()
                            .disabled(widget.syncing_registry)
                            .label(if widget.syncing_registry {
                                lang.pick("同步中...", "Syncing...")
                            } else {
                                lang.pick("同步社区库", "Sync Registry")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.trigger_sync_registry(cx);
                            })),
                    ),
            )
            .child(
                v_flex()
                    .id("loaded-plugins-list")
                    .w_full()
                    .h(px(210.0))
                    .p_1p5()
                    .gap_1p5()
                    .rounded(px(7.0))
                    .bg(palette.card_bg)
                    .border_1()
                    .border_color(palette.card_border)
                    .overflow_y_scroll()
                    .when(!widget.plugin_errors.is_empty(), |box_el| {
                        box_el.children(widget.plugin_errors.iter().enumerate().map(|(i, err)| {
                            div()
                                .id(("plg-err", i))
                                .w_full()
                                .p_1p5()
                                .rounded(px(5.0))
                                .bg(palette.rose.opacity(0.15))
                                .text_size(px(10.0))
                                .text_color(palette.rose)
                                .child(if lang.is_en() {
                                    format!(
                                        "Parse error {:?}: {}",
                                        err.path.file_name().unwrap_or_default(),
                                        err.error
                                    )
                                } else {
                                    format!(
                                        "解析失败 {:?}: {}",
                                        err.path.file_name().unwrap_or_default(),
                                        err.error
                                    )
                                })
                        }))
                    })
                    .when(widget.loaded_plugins.is_empty() && widget.plugin_errors.is_empty(), |box_el| {
                        box_el.child(
                            v_flex()
                                .py_6()
                                .gap_1()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(palette.text_secondary)
                                        .child(lang.pick(
                                            "当前未启用任何 .json 自定义设备插件",
                                            "No custom .json plugins active",
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(palette.text_muted)
                                        .child(lang.pick(
                                            "可在“USB/HID 扫描”快速保存，或将 plugins\\examples 模板改为 .json",
                                            "Save one from the USB/HID tab or rename a template in plugins\\examples",
                                        )),
                                ),
                        )
                    })
                    .children(widget.loaded_plugins.iter().enumerate().map(|(i, lp)| {
                        let match_summary = match lp.spec.transport {
                            PluginTransport::Hid => format!(
                                "HID VID={}{}",
                                lp.spec
                                    .matcher
                                    .vid
                                    .map(|v| format!("{v:04X}"))
                                    .unwrap_or_else(|| "*".into()),
                                lp.spec
                                    .matcher
                                    .usage_page
                                    .map(|u| format!(" UP={u:04X}"))
                                    .unwrap_or_default()
                            ),
                            PluginTransport::Bluetooth => format!(
                                "BT name='{}'",
                                lp.spec
                                    .matcher
                                    .name_contains
                                    .as_deref()
                                    .unwrap_or("*")
                            ),
                        };
                        let path_for_del = lp.path.clone();
                        let is_user = lp.is_user_dir;
                        let (src_bg, src_fg, src_lbl) = match lp.source {
                            PluginSource::User => (
                                palette.cyan.opacity(0.18),
                                palette.cyan,
                                lang.pick("用户", "User"),
                            ),
                            PluginSource::Bundled => (
                                palette.emerald.opacity(0.18),
                                palette.emerald,
                                lang.pick("内置", "Bundled"),
                            ),
                            PluginSource::Registry => (
                                palette.pill_bg,
                                palette.text_secondary,
                                lang.pick("社区库", "Registry"),
                            ),
                        };
                        h_flex()
                            .id(("plg-item", i))
                            .w_full()
                            .p_1p5()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .rounded(px(6.0))
                            .bg(palette.header_bg)
                            .border_1()
                            .border_color(palette.card_border)
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                Icon::default()
                                                    .path("icons/plug.svg")
                                                    .size(px(12.0))
                                                    .text_color(src_fg),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(palette.text_primary)
                                                    .child(lp.spec.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .px_1()
                                                    .rounded(px(3.0))
                                                    .bg(src_bg)
                                                    .text_size(px(9.0))
                                                    .text_color(src_fg)
                                                    .child(src_lbl),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(10.0))
                                            .text_color(palette.text_secondary)
                                            .child(format!(
                                                "{} · {match_summary} · {:?}",
                                                lp.spec.id,
                                                lp.path.file_name().unwrap_or_default()
                                            )),
                                    ),
                            )
                            .when(is_user, |el| {
                                el.child(
                                    Button::new(("plg-del", i))
                                        .ghost()
                                        .xsmall()
                                        .icon(
                                            Icon::default()
                                                .path("icons/trash.svg")
                                                .size(px(12.0))
                                                .text_color(palette.rose),
                                        )
                                        .tooltip(lang.pick("删除此插件配置", "Delete plugin"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.delete_loaded_plugin(path_for_del.clone(), cx);
                                        })),
                                )
                            })
                    })),
            )
        })
}
