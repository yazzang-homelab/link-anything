<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/hero-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/hero-light.svg">
  <img alt="Link Anything Studio Edition" src="docs/assets/hero-dark.svg" width="100%">
</picture>

<br/>

[English](README.md) · [한국어](README.ko.md) · **简体中文**

[![Release](https://img.shields.io/github/v/release/yazzang-homelab/link-anything?style=for-the-badge&color=1d5fd1&label=Release)](https://github.com/yazzang-homelab/link-anything/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yazzang-homelab/link-anything/ci.yml?branch=main&style=for-the-badge&label=CI)](https://github.com/yazzang-homelab/link-anything/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/License-MIT%20%7C%20Apache--2.0-0f8a7e?style=for-the-badge)](LICENSE-MIT)
[![Rust](https://img.shields.io/badge/Rust-1.83%2B-e2701f?style=for-the-badge&logo=rust&logoColor=white)](Cargo.toml)
[![Platforms](https://img.shields.io/badge/Platforms-Linux%20%7C%20macOS%20%7C%20Windows%20%7C%20PWA-6366f1?style=for-the-badge)](#05--平台支持与快速开始)

<br/>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/kpi-strip-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/kpi-strip-light.svg">
  <img alt="Link Anything 核心指标" src="docs/assets/kpi-strip-dark.svg" width="100%">
</picture>

</div>

---

## 01 · 端到端架构

**Link Anything** 将 **超低延迟远程桌面**、**经典 DOS 双栏双向文件管理器** 与 **影院级视频流媒体** 融为一体，打包为 **单个 Rust 可执行文件 + 内嵌三语 PWA** —— **零云端锁定**、**无需注册账号**，全平台自由直连。

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/architecture-e2e-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/architecture-e2e-light.svg">
  <img alt="端到端架构图" src="docs/assets/architecture-e2e-dark.svg" width="100%">
</picture>
</div>

| 架构层 | 核心原则 | 技术实现 |
| :--- | :--- | :--- |
| **Control Island** | 输入至上，绝不被视频拥塞阻塞 | 独立 `/ws/control` 二进制通道（`15B` 移动 · `17B` 原子点击），`TCP_NODELAY`，独立 OS 线程（`link-input-island`） |
| **Disposable Video** | 丢弃过期帧，绝不累积延迟 | `VideoBudgetGovernor`，硬件 H.264（`AMF`、`NVENC`、`QSV`、`VideoToolbox`、`VA-API`、`OpenH264`）与 GPU 自动恢复 |
| **双栏文件管理器** | 经典 DOS 效率 + 大文件流式传输 | 左栏（本机主机）↔ 右栏（远程设备），框选多选、跨栏拖拽、文件夹递归流式收发 |
| **零信任安全** | 局域网 / Tailscale / 自建中继直连 | 10 位一次性配对码（`XXXXX-XXXXX`）、Ed25519 设备身份（`0600`）、可选 `--tls`、规范路径沙箱 |

---

## 02 · Studio 界面预览

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/preview-auth.png" alt="零信任配对入口" width="100%"/>
      <br/><sub><b>零信任配对入口</b> · 10 位 OTP · 中 / 英 / 韩三语 · 深浅主题</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/preview-remote.png" alt="远程桌面 Studio" width="100%"/>
      <br/><sub><b>远程桌面 Studio</b> · 多显示器切换 · Control Island 悬浮栏 · 实时遥测</sub>
    </td>
  </tr>
</table>

---

## 03 · 经典 DOS 双栏文件管理器

左侧显示**本机主机目录**，右侧显示**已连接远程设备目录**，支持文件和整个文件夹树的双向流式传输（零内存暴涨）、鼠标框选、跨栏拖拽以及经典 Norton / Midnight Commander 快捷键。

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/dos-commander-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/dos-commander-light.svg">
  <img alt="DOS 双栏文件管理器" src="docs/assets/dos-commander-dark.svg" width="100%">
</picture>
</div>

| 快捷键 | 功能说明 |
| :--- | :--- |
| `Tab` | 切换活动面板（**本机 ↔ 远程**） |
| `↑` / `↓` / `PgUp` / `PgDn` / `Home` / `End` | 移动光标（按住 `Shift` 范围多选） |
| `Space` / `Insert` | 勾选/取消当前项并自动下移光标 |
| `Ctrl+A` / `Esc` | 全选当前面板 / 取消弹窗或清空选择 |
| `Enter` / `Backspace` | 进入文件夹（含 `..` 上级） / 返回上级目录 |
| `F5` | **复制 / 传输**所选项至对侧面板（支持文件夹递归传输） |
| `F2` / `F6` | 就地重命名当前项 |
| `F7` | 在当前面板新建文件夹 |
| `F8` / `Delete` | 删除所选项（带确认横幅） |
| `Ctrl+R` | 同时刷新两侧面板 |
| **鼠标拖拽** | 面板内拖拽 = **矩形框选多选** · 跨栏拖拽 = **直接传输** · 拖入系统文件/文件夹 = **立即上传** |

---

## 04 · 核心能力与实测性能

### Control Island 实测基准 *(Tailscale DERP 广域网)*

| 性能指标 | 实测数据 |
| :--- | :--- |
| **主机输入执行耗时（`p50` / `p99`）** | **`110 µs`** / **`542 µs`** |
| **输入 → ACK 往返延迟（`p50` / `p99`）** | **`67 ms`** / **`122 ms`** |
| **高负载视频流下的输入卡顿** | **`0` 次** |
| **二进制控制包体积** | **`15 B`** 鼠标移动 · **`17 B`** 原子点击 · **`14 B`** ACK |
| **硬件采集与编码** | Windows **DXGI + AMF / NVENC / QSV**，Linux **PipeWire / X11 + VA-API**，macOS **CoreGraphics + VideoToolbox**，**OpenH264** 回退 |

### 更多内置模块

- **影院级视频流媒体**：自动扫描共享目录中的 `.mp4`、`.mov`、`.mkv`、`.webm`、`.avi`、`.m4v`，支持 HTTP `Range`（`206`）拖动播放、`ffmpeg` 实时 fMP4 转封装、**SRT / ASS → WebVTT** 字幕自动转换、画中画与断点续播。
- **多人协作控制**：单台主机支持多控制端同时接入，支持 **多人共享 / 单人独占锁 / 主机优先** 输入仲裁策略。
- **移动端优先 PWA**：触控板手势（单指移动、轻点左键、双指右键/滚动、长按拖拽、双指缩放）、直接触控、虚拟键盘、自定义快捷键栏及输入法切换。

---

## 05 · 平台支持与快速开始

| 主机 \ 控制端 | Linux | macOS | Windows | iOS / iPadOS (PWA) | Android (PWA) |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **Linux** (Wayland Portal/PipeWire, X11, Headless) | ✅ | ✅ | ✅ | ✅ | ✅ |
| **macOS** (CoreGraphics + CGEvent + VideoToolbox) | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Windows** (DXGI + GDI + SendInput + AMF/NVENC/QSV) | ✅ | ✅ | ✅ | ✅ | ✅ |

### 方式一 · 下载预编译版本（推荐）

前往 [**GitHub Releases**](https://github.com/yazzang-homelab/link-anything/releases/latest) 直接下载 **Linux（`.tar.gz` / `.deb`）**、**Windows（`.zip`）** 或 **macOS（Apple Silicon / Intel）** 安装包。

### 方式二 · 从源码编译

仅需 Rust `1.83+`（`web/dist` 已内嵌，无需 Node/Bun）：

```bash
git clone https://github.com/yazzang-homelab/link-anything.git
cd link-anything
cargo build --release -p link-host
./target/release/link-anything doctor
```

*（无界面服务器编译：`cargo build --release -p link-host --no-default-features`）*

### 启动方式

```bash
# 启动原生桌面 Studio GUI（Linux / macOS / Windows）
link-anything

# 启动 GUI 并自动开启主机共享
link-anything gui --start-host

# 无界面 CLI 主机守护进程（输出 10 位配对码、URL 与二维码）
link-anything host --bind 0.0.0.0:8484 --tls

# 自建广域网信令中继服务器（可选）
link-anything relay --bind 0.0.0.0:9443 --stun stun:stun.l.google.com:19302
```

---

## 06 · 平台配置与文档

<details>
<summary><b>Linux（Wayland / PipeWire / uinput / systemd）</b></summary>

```bash
# 为 Wayland 输入注入授予 /dev/uinput 权限
sudo usermod -aG input "$USER"
echo 'KERNEL=="uinput", MODE="0660", GROUP="input"' | sudo tee /etc/udev/rules.d/99-link-anything-uinput.rules
sudo udevadm control --reload-rules && sudo udevadm trigger

# 注册桌面应用图标
./deploy/linux/install-desktop.sh
```

- **Wayland 屏幕采集**：运行时需要 `xdg-desktop-portal` 与 `libpipewire-0.3.so.0`。
- **系统音频回传**：自动使用 `pw-record`（PipeWire）或 `parec`（PulseAudio）。
- **systemd 服务**：参考 [`deploy/systemd/link-anything.service`](deploy/systemd/link-anything.service)。

</details>

<details>
<summary><b>macOS 与 Windows 配置</b></summary>

- **macOS**：在 *系统设置 → 隐私与安全性* 中授予 **录屏** 与 **辅助功能** 权限。
- **Windows**：允许 `link-anything.exe` 通过 Windows Defender 专用网络防火墙；若 `PATH` 中存在 `ffmpeg`，将自动启用 `AMF`/`NVENC`/`QSV` 硬件编码。

</details>

<details>
<summary><b>Cloudflare Worker 广域网中继</b></summary>

可使用 [`deploy/cloudflare-worker/`](deploy/cloudflare-worker/README.md) 免费部署自托管 WebSocket 信令中继。

</details>

### 文档与社区

- [架构与后端说明](docs/ARCHITECTURE.md) · [HTTP / WebSocket / WebRTC 协议](docs/PROTOCOL.md)
- [贡献指南](CONTRIBUTING.md) · [安全策略](SECURITY.md)

### 开源协议

采用 **MIT**（[LICENSE-MIT](LICENSE-MIT)）或 **Apache-2.0**（[LICENSE-APACHE](LICENSE-APACHE)）双重开源协议，任选其一。
