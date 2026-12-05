<div align="center">

# ⚡ VoltDock

**轻量级 Windows 桌面无线外设电量悬浮窗 · 基于 Rust + GPUI Kit (`gpui-kit`)**

无需安装各品牌臃肿的官方控制中心，统一监控 **2.4GHz 无线接收器 / 有线 USB** 与 **蓝牙（Classic + BLE GATT）** 鼠标、耳机、手柄和键盘的实时电量与充电状态。

![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011-0284c7?style=flat-square)
![Rust](https://img.shields.io/badge/Rust-2024%20Edition-ea580c?style=flat-square)
![UI](https://img.shields.io/badge/UI-GPUI%20Kit-16a34a?style=flat-square)
![License](https://img.shields.io/badge/License-MIT-64748b?style=flat-square)

<p>
  <b>简体中文</b> &nbsp;|&nbsp; <a href="README.en.md">English</a>
</p>

</div>

---

## 界面预览

### 完整卡片模式（暗色 / 亮色主题）

<p align="center">
  <img src="docs/images/preview-card-dark.png" alt="暗色完整卡片模式" width="315" />
  &nbsp;&nbsp;&nbsp;
  <img src="docs/images/preview-card-light.png" alt="亮色完整卡片模式" width="315" />
</p>
<p align="center">
  <sub>设备图标、连接徽章（<code>2.4G</code> / <code>蓝牙</code> / <code>有线</code>）、充放电状态、分级进度条与低电量高亮警示</sub>
</p>

### 精简悬浮条模式（单行横条 / 多行网格自适应）

<p align="center">
  <img src="docs/images/preview-compact-single.png" alt="精简悬浮条（单行横向自适应）" width="462" />
</p>
<p align="center">
  <img src="docs/images/preview-compact-wrap.png" alt="精简悬浮条（多行暗色网格）" width="196" />
  &nbsp;&nbsp;&nbsp;&nbsp;
  <img src="docs/images/preview-compact-wrap-light.png" alt="精简悬浮条（多行亮色网格）" width="196" />
</p>
<p align="center">
  <sub>单行自动横向舒展，多行自动切换带迷你顶栏的对称网格布局，支持抓手/胶囊区拖拽、置顶切换与悬停查看设备详情</sub>
</p>

### 设置抽屉 & 设备扫描与协议探测向导

<p align="center">
  <img src="docs/images/preview-settings.png" alt="设置抽屉" height="470" />
  &nbsp;&nbsp;&nbsp;&nbsp;
  <img src="docs/images/preview-scanner.png" alt="设备扫描与协议探测向导" height="470" />
</p>
<p align="center">
  <sub>左：刷新频率、精简每行设备数、主题、中英文切换、休眠设备保留与开机自启 &nbsp;|&nbsp; 右：一键扫描 HID 驱动通道、试发指令并生成自定义设备插件</sub>
</p>

---

## 核心特性

- **双形态悬浮小组件**：
  - **完整卡片模式**：清晰呈现设备类型图标、连接徽章（`2.4G` / `蓝牙` / `BLE` / `有线`）、充放电状态、精确电量百分比、低电量警示与分级进度条。
  - **精简悬浮条模式**：单行少设备时呈现 `42px` 超薄横条；当在线设备超出每行上限（1–5 个可调）自动换行时，智能切换为**带迷你拖拽顶栏的对称网格卡片**，均配备刷新、**始终置顶**与展开按钮，鼠标悬停即可查看完整设备名与连接方式。
- **中英文双语界面**：
  - 支持在设置抽屉中一键实时切换 **中文 / English**（同步生效于悬浮窗卡片、精简条、扫描探测器、托盘菜单与低电量通知，配置自动持久化）。
- **只显示已连接设备 + 边缘感知自适应扩展**：
  - 未开机或未建立连接的 2.4GHz 接收器默认自动隐藏，窗口尺寸严格贴合当前在线设备数量；也可按需在设置中开启“显示最近休眠的设备”。
  - 根据小组件当前停靠的屏幕工作区边缘自动决定延伸方向——靠左向右扩展、靠右向左扩展、靠底向上扩展、靠顶向下扩展，始终不越过屏幕边界或任务栏。
- **插件化扩展 + 智能协议探测向导**：
  - 支持编写声明式 `.json` 配置文件快速适配冷门品牌外设（HID 特征报告、Interrupt IN/OUT、XOR 掩码、校验和、**16-bit 原始电压与非线性放电曲线**、离散档位与 BLE 自定义 GATT UUID 均可配置）。
  - **通用电池化学曲线与防抖自校准**：内置 `1S 锂电 / 1S 高压锂电 / 单节 AA / 双节 AA / 2S 锂电` 非线性放电曲线、脉冲负载中位数防抖、充电内阻虚高补偿，并支持设备卡片内一键切换电芯类型与「满电 100%」校准。
  - **内置 USB/HID & 蓝牙扫描探测向导**：支持**一键公版指纹自动识别**（CompX / 荣源 / RealTek / GameSir / QMK-VIA 等）、**无线/充电差分定位向导**、**WebHID 网页驱动抓包导入**与**脱敏诊断包一键导出**。
- **社区设备库热更新**：
  - 内置 `registry/registry.json` 第三方社区设备规则库，支持在「已加载插件」页一键在线同步（WinHTTP HTTPS），无需重新编译即可适配更多型号。
- **低资源占用与系统托盘**：
  - 托盘左键快速显隐，右键支持立即刷新、置顶切换、切换精简模式、打开扫描器与退出；单实例防重保护（重复启动自动唤醒已有窗口置前）与用户级开机自启。

---

## 支持设备与协议

| 类别 / 品牌 | 支持范围 | 连接方式 |
| :--- | :--- | :--- |
| **迈从 MCHOSE 鼠标** | A7 Ultra / A7 V2 Ultra / M7 Ultra / L7 系列 / K7（`0x5253` / `0x3837`）、G7、A5 Pro Max | 2.4GHz / 有线 |
| **迈从 MCHOSE 耳机** | V9 Pro（`0x291D:0x385D`）、X9、V9 Turbo / Turbo+ | 2.4GHz / 有线 |
| **盖世小鸡 GameSir** | Nova 2 Lite 等 Zikway/Sapjoy 私有协议手柄接收器（`0x3537` / `0xFF7A`，支持 `0xFF` 充电态识别） | 2.4GHz / 有线 |
| **通用蓝牙设备** | 所有向系统上报电量的蓝牙/BLE 耳机、TWS、键盘、鼠标、手柄与手机（PnP + GATT `0x180F`） | 蓝牙 Classic / BLE |
| **游戏手柄** | Xbox（WGI / XInput 四段回退）、Sony DualSense / DualShock 4、Switch Pro / Joy-Con、8BitDo、飞智 FlyDigi | 2.4GHz / 蓝牙 / 有线 |
| **更多 2.4GHz 品牌** | Logitech HID++ 1.0/2.0、Razer（90B 特征报告）、SteelSeries、HyperX、Corsair、CompX ODM（VGN/ATK/蜻蜓/狼蛛/Lamzu/Scyrox等）、荣源/Yichip（Attack Shark/黑爵等）、QMK/VIA 键盘及标准 HID 电池（`0x0084`/`0x0085`） | 2.4GHz / 有线 |
| **社区设备库 + 自定义扩展** | 内置社区设备规则库（支持一键在线同步）与用户 `.json` 插件（支持电压曲线/离散档位/HID/BLE） | 2.4GHz / 蓝牙 / 有线 |

---

## 快速使用

可直接前往 [GitHub Releases](https://github.com/SinsAlgorithms/VoltDock/releases/latest) 下载预编译绿色版，或运行编译产物 `voltdock.exe` 即可在桌面显示电量小组件（若后台已在运行，再次打开会自动唤醒并置前）。

### 命令行辅助工具

```powershell
# 查看所有检测到的设备电量与底层诊断日志
.\voltdock.exe --probe

# 以 JSON 格式输出当前探测结果
.\voltdock.exe --probe-json

# 扫描本机全部 USB HID 驱动属性（VID/PID/MI/UsagePage/ReportLen）与蓝牙设备
.\voltdock.exe --scan

# 查看插件目录与已加载的自定义插件
.\voltdock.exe --plugins

# 单独测试某个自定义插件 JSON 文件
.\voltdock.exe --test-plugin "%APPDATA%\BatteryDisplay\plugins\my_device.json"

# 对未适配的 USB/HID 设备执行公版指纹自动识别
.\voltdock.exe --auto-probe

# 从在线社区设备库同步最新第三方兼容规则
.\voltdock.exe --sync-registry

# 导出脱敏硬件诊断报告（自动隐藏路径与完整 MAC）
.\voltdock.exe --export-diag

# 使用内置演示数据预览界面（card-dark / card-light / compact-single / compact / compact-light / settings / scanner，可选 --lang zh|en）
.\voltdock.exe --demo --demo-view card-dark
```

---

## 自定义设备插件指南

VoltDock 会自动扫描以下目录中的 `*.json` 插件文件：
1. `%APPDATA%\BatteryDisplay\plugins\`
2. 与 `voltdock.exe` 同级的 `plugins\` 目录

首次启动时会自动生成示例模板目录 `plugins/examples/`（仓库中亦附带于 [plugins/examples](plugins/examples)），将 `.json.example` 复制并重命名为 `.json` 放入插件目录后点击刷新或重载即可生效。

### HID 插件配置示例

```json
{
  "schema_version": 1,
  "id": "custom-mouse",
  "name": "自定义无线鼠标",
  "brand": "Custom",
  "kind": "Mouse",
  "connection": "Dongle24G",
  "enabled": true,
  "priority": 120,
  "transport": "hid",
  "match": {
    "vid": "0x5253",
    "pids": ["0x1020"],
    "usage_page": "0xFF01",
    "usage": "0x0001",
    "interface_number": 2
  },
  "protocol": {
    "mode": "feature_report",
    "report_id": "0x11",
    "report_len": 21,
    "request_hex": "11 06",
    "request_xor_mask": "0xFF",
    "request_xor_start": 1,
    "checksum": "none",
    "delay_ms": 60,
    "timeout_ms": 400,
    "retries": 3,
    "response_xor_mask": "0xFF",
    "response_xor_start": 1,
    "response_min_len": 13,
    "response_match": [
      { "offset": 0, "equals": "0x11" },
      { "offset": 1, "equals": "0x06" }
    ],
    "level": {
      "offset": 11,
      "mask": "0xFF",
      "shift_right": 0,
      "scale_max": 100,
      "min_valid": 0,
      "max_valid": 100
    },
    "charging": {
      "offset": 12,
      "mask": "0xFF",
      "nonzero": true
    }
  }
}
```

核心字段说明：
- **`kind`**：`"Mouse"` | `"Headset"` | `"Gamepad"` | `"Earbuds"` | `"Keyboard"` | `"Phone"` | `"Other"`
- **`connection`**：`"Dongle24G"` | `"Bluetooth"` | `"BluetoothLE"` | `"Wired"`
- **`protocol.mode`**：`"feature_report"` | `"output_input"` | `"output_with_feature_fallback"` | `"passive_input"`
- **`checksum`**：`"none"` | `"xor_last"` | `"sum_last"` | `"comp_x55"`
- 十六进制标识字段（`vid`、`pids`、`usage_page`、`usage`、`mask`、`equals`）支持 `"0xXXXX"` 字符串或十进制整数。

> **提示**：对于未知协议的冷门设备，推荐使用小组件右上角的 **「扫描/插件」** 按钮：选中对应 `0xFFxx` 厂商通道后试发指令，界面会自动解密并标出可能的电量字节位置，点击即可直接生成可用的 `.json` 插件文件。

---

## 目录结构

```text
VoltDock/
├── docs/images/          # 界面展示截图（含 en/ 英文截图）
├── plugins/examples/     # 自定义设备插件参考模板（HID / 电压上报 / BLE GATT）
├── registry/             # 社区维护的第三方外设规则库 (registry.json)
├── src/
│   ├── plugins/          # 插件 Schema、通用执行器、公版自动识别、差分向导与社区库同步
│   ├── providers/        # 内置各品牌设备协议实现（MCHOSE / GameSir / 蓝牙 / 手柄 / 主流与公版外设）
│   ├── transport/        # Windows SetupAPI + Win32 Overlapped HID 通信层
│   ├── ui/               # GPUI Kit 界面（完整卡片、精简悬浮条、电压校准条、设置与扫描探测向导）
│   ├── battery_curve.rs  # 多体系非线性电池电压-电量转换与校准引擎
│   ├── config.rs         # 用户配置持久化、版本迁移与异常崩溃日志
│   ├── manager.rs        # 后台轮询调度、多通道去重、休眠状态缓存与低电量提醒
│   └── platform_win.rs   # 系统托盘、单实例唤醒与边缘感知窗口定位引擎
├── Cargo.toml
├── LICENSE
├── README.md
└── README.en.md
```

---

## 从源码构建

### 环境要求
- Windows 10 / 11（x64）
- [Rust 工具链](https://rustup.rs/)（Edition 2024）与 Windows MSVC 构建环境（Visual Studio C++ Build Tools + Windows SDK）

```powershell
# 运行静态检查与单元测试
cargo clippy --all-targets -- -D warnings
cargo test

# 编译 Release 版本
cargo build --release
```

编译产物位于 `target\release\voltdock.exe`。

---

## 开源协议

本项目基于 [MIT License](LICENSE) 开源。
