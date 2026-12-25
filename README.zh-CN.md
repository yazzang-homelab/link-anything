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
[![Rust](https://img.shields.io/badge/Rust-1.89%2B-e2701f?style=for-the-badge&logo=rust&logoColor=white)](Cargo.toml)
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
      <img src="docs/assets/preview-window.png" alt="电脑上的窗口" width="100%"/>
      <br/><sub><b>在电脑上</b> · 一个地址、一个二维码，并可设定已连接设备的权限</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/preview-phone.png" alt="在手机上查看电脑" width="100%"/>
      <br/><sub><b>在手机上</b> · 触控板或直接触控，键盘上方带有电脑按键</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/preview-files.png" alt="浏览器中的文件" width="100%"/>
      <br/><sub><b>文件</b> · 浏览、预览、上传，并可一次下载多个文件</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/preview-auth.png" alt="浏览器中的配对页面" width="100%"/>
      <br/><sub><b>配对</b> · 扫描二维码，或输入 10 位数字</sub>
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

- **影院级视频流媒体**：自动扫描共享目录中的 `.mp4`、`.mov`、`.mkv`、`.webm`、`.avi`、`.m4v`，支持 HTTP `Range`（`206`）拖动播放、`ffmpeg` 实时 fMP4 转封装、**SRT / ASS / SMI → WebVTT** 字幕自动转换（自动识别常见编码）、画中画与断点续播。
- **多人协作控制**：单台主机支持多控制端同时接入，支持 **所有设备均可操控 / 每次仅一台 / 电脑前的用户优先** 输入仲裁策略。“电脑前的用户优先”会在有人使用主机本身时暂停远程输入，适用于 Windows、macOS、X11、GNOME 以及支持 `ext-idle-notify` 的 Wayland 桌面（如 KDE、sway）。还可以将单个设备设为 **仅观看**。
- **为手机和平板打造**：触控板或直接触控（轻点单击、双指滚动或右键、长按拖拽、双指缩放），手机键盘上方有 Ctrl、Alt、Win、方向键和 F1–F12，可自定义快捷键，并可输入任何语言的文字。
- **自动恢复的连接**：网络中断、屏幕锁定或电脑重启后，画面会自动恢复，在此期间会说明问题所在。有设备连接时，电脑不会进入睡眠。

---

## 05 · 平台支持与快速开始

| 主机 \ 控制端 | Linux | macOS | Windows | iOS / iPadOS（应用或浏览器） | Android（应用或浏览器） |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **Linux** (Wayland Portal/PipeWire, X11, Headless) | ✅ | ✅ | ✅ | ✅ | ✅ |
| **macOS** (CoreGraphics + CGEvent + VideoToolbox) | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Windows** (DXGI + GDI + SendInput + AMF/NVENC/QSV) | ✅ | ✅ | ✅ | ✅ | ✅ |

### 方式一 · 下载预编译版本（推荐）

前往 [**GitHub Releases**](https://github.com/yazzang-homelab/link-anything/releases/latest) 下载最新版本：

- **Linux** x86-64 与 ARM64：Debian 12+、Ubuntu 22.04+ 及其衍生版使用 `.deb`，其他发行版使用 `.tar.gz`（glibc 2.35 或更高）
- **Windows** 10 / 11：`.zip`，无需安装其他组件
- **macOS** Apple Silicon 与 Intel：`.tar.gz`

在需要访问的电脑上运行并点击 **开始共享**，用手机扫描二维码，然后在电脑上点击 **批准**。之后手机即可直接连接。手机端可使用浏览器或 [**iPhone / iPad 应用**](https://apps.apple.com/app/id6845082697)。如需随时访问，请开启 **登录时自动启动**。

### 方式二 · 从源码编译

需要 Rust `1.89+` 和 C++ 编译器。x86 电脑还请安装 [NASM](https://www.nasm.us)（`apt`、`dnf`、`pacman`、`brew` 中的 `nasm`），否则软件视频编码器会慢约 3 倍。`web/dist` 已内嵌，无需 Node/Bun。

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

# 在另一个终端中：查看配对码、允许等待中的设备、移除设备
link-anything devices --code
link-anything devices --approve last
link-anything devices --revoke "我的手机"

# 实验性信令中继：目前还没有查看端通过它连接。外网访问请使用 Tailscale
link-anything relay --bind 0.0.0.0:9443 --stun stun:stun.l.google.com:19302
```

---

## 06 · 平台配置与文档

<details>
<summary><b>Linux（Wayland / PipeWire / uinput / systemd）</b></summary>

```bash
# .deb：安装应用、图标、用户服务，并授予 Wayland 输入权限
sudo apt install ./link-anything-*.deb

# 非 .deb 安装：允许在 Wayland 下输入键盘和鼠标
echo 'KERNEL=="uinput", SUBSYSTEM=="misc", OPTIONS+="static_node=uinput", TAG+="uaccess"' \
  | sudo tee /etc/udev/rules.d/60-link-anything.rules
sudo udevadm control --reload-rules && sudo udevadm trigger --name-match=uinput

# 从源码编译时：注册应用图标
./deploy/linux/install-desktop.sh

# 在后台运行主机，不显示窗口（需使用 .deb 安装）
systemctl --user enable --now link-anything
```

- **Wayland 屏幕采集**：运行时需要 `xdg-desktop-portal` 与 `libpipewire-0.3.so.0`。
- **系统音频回传**：自动使用 `pw-record`（PipeWire）或 `parec`（PulseAudio）。
- **systemd 服务**：参考 [`deploy/systemd/link-anything.service`](deploy/systemd/link-anything.service)。

</details>

<details>
<summary><b>macOS 与 Windows 配置</b></summary>

- **macOS**：需要时应用会请求 **录屏** 与 **辅助功能** 权限，两者都在 *系统设置 → 隐私与安全性* 中；缺少权限时窗口会提示。下载文件未经 Apple 公证，如果 macOS 拒绝打开，请执行一次 `xattr -d com.apple.quarantine link-anything`。
- **Windows**：允许 `link-anything.exe` 通过 Windows Defender 专用网络防火墙；下载文件未签名，如出现 SmartScreen 提示，请选择 *更多信息 → 仍要运行*；若 `PATH` 中存在 `ffmpeg`，将自动启用 `AMF`/`NVENC`/`QSV` 硬件编码。

</details>

<details>
<summary><b>从外网访问</b></summary>

在两台设备上安装 [Tailscale](https://tailscale.com)，Link Anything 会自动找到您 tailnet 中的电脑。信令中继（`link-anything relay` 或 [`deploy/cloudflare-worker/`](deploy/cloudflare-worker/README.md)）仍处于实验阶段：主机可以注册，但目前还没有查看端通过它连接。

</details>

### 文档与社区

- [架构与后端说明](docs/ARCHITECTURE.md) · [HTTP / WebSocket / WebRTC 协议](docs/PROTOCOL.md)
- [贡献指南](CONTRIBUTING.md) · [安全策略](SECURITY.md)

### 开源协议

采用 **MIT**（[LICENSE-MIT](LICENSE-MIT)）或 **Apache-2.0**（[LICENSE-APACHE](LICENSE-APACHE)）双重开源协议，任选其一。

程序中的 JPEG 编码器部分基于 Independent JPEG Group 的成果（based in part on the work of the Independent JPEG Group）。
