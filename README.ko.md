<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/hero-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/hero-light.svg">
  <img alt="Link Anything Studio Edition" src="docs/assets/hero-dark.svg" width="100%">
</picture>

<br/>

[English](README.md) · **한국어** · [简体中文](README.zh-CN.md)

[![Release](https://img.shields.io/github/v/release/yazzang-homelab/link-anything?style=for-the-badge&color=1d5fd1&label=Release)](https://github.com/yazzang-homelab/link-anything/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yazzang-homelab/link-anything/ci.yml?branch=main&style=for-the-badge&label=CI)](https://github.com/yazzang-homelab/link-anything/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/License-MIT%20%7C%20Apache--2.0-0f8a7e?style=for-the-badge)](LICENSE-MIT)
[![Rust](https://img.shields.io/badge/Rust-1.83%2B-e2701f?style=for-the-badge&logo=rust&logoColor=white)](Cargo.toml)
[![Platforms](https://img.shields.io/badge/Platforms-Linux%20%7C%20macOS%20%7C%20Windows%20%7C%20PWA-6366f1?style=for-the-badge)](#05--플랫폼-지원-및-빠른-시작)

<br/>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/kpi-strip-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/kpi-strip-light.svg">
  <img alt="Link Anything 핵심 지표" src="docs/assets/kpi-strip-dark.svg" width="100%">
</picture>

</div>

---

## 01 · End-to-End 아키텍처

**Link Anything**은 **초저지연 원격 데스크톱**, **DOS 스타일 2분할 양방향 파일 커맨더**, **시네마 영상 스트리밍**을 **단일 Rust 바이너리 + 내장 3개국어 PWA**로 통합한 오픈소스 솔루션입니다. 비공개 클라우드 종속이나 별도 계정 없이 모든 기기를 직접 연결합니다.

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/architecture-e2e-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/architecture-e2e-light.svg">
  <img alt="End-to-End 아키텍처" src="docs/assets/architecture-e2e-dark.svg" width="100%">
</picture>
</div>

| 계층 | 설계 원칙 | 구현 세부사항 |
| :--- | :--- | :--- |
| **Control Island** | 입력은 영상 지연에 절대 막히지 않는다 | 전용 `/ws/control` 바이너리 채널(`15B` 이동 · `17B` 원자적 클릭), `TCP_NODELAY`, 독립 OS 스레드(`link-input-island`) |
| **Disposable Video** | 오래된 프레임은 즉시 폐기, 지연 누적 차단 | `VideoBudgetGovernor`, 하드웨어 H.264(`AMF`, `NVENC`, `QSV`, `VideoToolbox`, `VA-API`, `OpenH264`) 및 GPU 자동 복구 |
| **2분할 파일 커맨더** | 클래식 DOS 생산성 + 대용량 스트리밍 | 왼쪽(내 호스트) ↔ 오른쪽(접속 기기), 드래그 박스 선택, 패널 간 드래그 앤 드롭, 폴더 재귀 스트리밍 전송 |
| **제로트러스트 보안** | LAN · Tailscale · 자체 릴레이 직접 연결 | 10자리 일회용 코드(`XXXXX-XXXXX`), Ed25519 기기 신원(`0600`), 자체 서명 `--tls`, 정규화 경로 샌드박스 |

---

## 02 · Studio UI 미리보기

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/preview-auth.png" alt="제로트러스트 페어링 화면" width="100%"/>
      <br/><sub><b>제로트러스트 페어링 게이트</b> · 10자리 OTP · 한국어 / EN / 中文 · 다크/라이트</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/preview-remote.png" alt="원격 데스크톱 Studio" width="100%"/>
      <br/><sub><b>원격 데스크톱 Studio</b> · 멀티 모니터 · Control Island HUD · 실시간 텔레메트리</sub>
    </td>
  </tr>
</table>

---

## 03 · DOS 2분할 파일 커맨더

**왼쪽(내 호스트)**과 **오른쪽(접속한 원격 기기)** 폴더를 나란히 보면서 파일과 폴더 전체를 양방향 스트리밍으로 주고받습니다. 마우스 드래그 사각형 다중 선택, 패널 간 드래그 앤 드롭, 그리고 클래식 노턴/미드나잇 커맨더 단축키를 모두 지원합니다.

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/dos-commander-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/dos-commander-light.svg">
  <img alt="DOS 2분할 파일 커맨더" src="docs/assets/dos-commander-dark.svg" width="100%">
</picture>
</div>

| 단축키 | 동작 |
| :--- | :--- |
| `Tab` | 활성 패널 전환 (**로컬 ↔ 원격**) |
| `↑` / `↓` / `PgUp` / `PgDn` / `Home` / `End` | 커서 이동 (`Shift`와 함께 범위 선택) |
| `Space` / `Insert` | 현재 항목 선택 토글 후 다음 줄로 이동 |
| `Ctrl+A` / `Esc` | 전체 선택 / 대화상자 취소 및 선택 해제 |
| `Enter` / `Backspace` | 폴더 열기 (`..` 상위 포함) / 상위 폴더 이동 |
| `F5` | 선택한 항목을 반대쪽 패널로 **복사 / 전송** (폴더 재귀 전송 지원) |
| `F2` / `F6` | 현재 항목 이름 변경 |
| `F7` | 활성 패널에 새 폴더 생성 |
| `F8` / `Delete` | 선택한 항목 삭제 (확인 배너 표시) |
| `Ctrl+R` | 양쪽 패널 새로고침 |
| **마우스 드래그** | 패널 내부 드래그 = **사각형 다중 선택** · 반대쪽 패널로 드래그 = **즉시 전송** · OS 파일/폴더 드롭 = **업로드** |

---

## 04 · 핵심 기능 및 실측 성능

### Control Island 실측 벤치마크 *(Tailscale DERP WAN 환경)*

| 지표 | 실측 결과 |
| :--- | :--- |
| **호스트 입력 주입 (`p50` / `p99`)** | **`110 µs`** / **`542 µs`** |
| **입력 → ACK 왕복 지연 (`p50` / `p99`)** | **`67 ms`** / **`122 ms`** |
| **고부하 영상 스트리밍 중 입력 멈춤** | **`0` 회** |
| **바이너리 제어 패킷 크기** | **`15 B`** 마우스 이동 · **`17 B`** 클릭+좌표 · **`14 B`** ACK |
| **하드웨어 캡처 · 인코딩** | Windows **DXGI + AMF / NVENC / QSV**, Linux **PipeWire / X11 + VA-API**, macOS **CoreGraphics + VideoToolbox**, **OpenH264** 폴백 |

### 추가 내장 기능

- **시네마 영상 스트리밍**: 공유 폴더의 `.mp4`, `.mov`, `.mkv`, `.webm`, `.avi`, `.m4v` 자동 탐색, HTTP `Range`(`206`) 탐색 재생, 실시간 `ffmpeg` fMP4 변환, **SRT / ASS → WebVTT** 자막 자동 변환, PiP 및 이어보기 지원.
- **다중 제어자 협업**: 호스트 1대에 여러 제어자가 동시 접속하며 **공유 제어 / 단일 제어 잠금 / 호스트 우선** 정책을 실시간 전환.
- **모바일 최적화 PWA**: 터치 트랙패드(한 손가락 이동 · 탭 클릭 · 두 손가락 우클릭/스크롤 · 길게 눌러 드래그 · 핀치 확대), 직접 터치, 가상 키보드, 사용자 정의 단축키 바, **한/영 전환** 버튼.

---

## 05 · 플랫폼 지원 및 빠른 시작

| 호스트 \ 뷰어 | Linux | macOS | Windows | iOS / iPadOS (PWA) | Android (PWA) |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **Linux** (Wayland Portal/PipeWire, X11, Headless) | ✅ | ✅ | ✅ | ✅ | ✅ |
| **macOS** (CoreGraphics + CGEvent + VideoToolbox) | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Windows** (DXGI + GDI + SendInput + AMF/NVENC/QSV) | ✅ | ✅ | ✅ | ✅ | ✅ |

### 방법 1 · 미리 빌드된 바이너리 다운로드 (추천)

[**GitHub Releases**](https://github.com/yazzang-homelab/link-anything/releases/latest)에서 **Linux (`.tar.gz` / `.deb`)**, **Windows (`.zip`)**, **macOS (Apple Silicon / Intel)** 버전을 바로 내려받아 실행하세요.

### 방법 2 · 소스에서 직접 빌드

Rust `1.83+`만 있으면 빌드됩니다 (`web/dist`가 내장되어 Node/Bun 불필요):

```bash
git clone https://github.com/yazzang-homelab/link-anything.git
cd link-anything
cargo build --release -p link-host
./target/release/link-anything doctor
```

*(GUI 없는 헤드리스 서버 빌드: `cargo build --release -p link-host --no-default-features`)*

### 실행 방법

```bash
# 네이티브 데스크톱 Studio GUI 실행 (Linux / macOS / Windows)
link-anything

# 실행과 동시에 호스트 자동 시작
link-anything gui --start-host

# CLI 헤드리스 호스트 데몬 (10자리 코드 · 접속 URL · QR 출력)
link-anything host --bind 0.0.0.0:8484 --tls

# 자체 호스팅 WAN 시그널링 릴레이 (선택)
link-anything relay --bind 0.0.0.0:9443 --stun stun:stun.l.google.com:19302
```

---

## 06 · 플랫폼별 설정 및 문서

<details>
<summary><b>Linux (Wayland / PipeWire / uinput / systemd)</b></summary>

```bash
# Wayland 입력 제어를 위한 /dev/uinput 권한 설정
sudo usermod -aG input "$USER"
echo 'KERNEL=="uinput", MODE="0660", GROUP="input"' | sudo tee /etc/udev/rules.d/99-link-anything-uinput.rules
sudo udevadm control --reload-rules && sudo udevadm trigger

# 데스크톱 앱 런처 등록
./deploy/linux/install-desktop.sh
```

- **Wayland 화면 캡처**: 런타임에 `xdg-desktop-portal` 및 `libpipewire-0.3.so.0` 필요.
- **시스템 오디오 루프백**: `pw-record` (PipeWire) 또는 `parec` (PulseAudio) 자동 감지.
- **systemd 서비스**: [`deploy/systemd/link-anything.service`](deploy/systemd/link-anything.service) 참고.

</details>

<details>
<summary><b>macOS 및 Windows 설정</b></summary>

- **macOS**: *시스템 설정 → 개인정보 보호 및 보안*에서 **화면 기록** 및 **손쉬운 사용** 권한 허용.
- **Windows**: Windows Defender 방화벽에서 `link-anything.exe` 개인 네트워크 허용. `PATH`에 `ffmpeg`가 있으면 `AMF`/`NVENC`/`QSV` 하드웨어 인코딩을 자동 활성화합니다.

</details>

<details>
<summary><b>Cloudflare Worker WAN 릴레이</b></summary>

[`deploy/cloudflare-worker/`](deploy/cloudflare-worker/README.md) 템플릿으로 무료 자체 호스팅 시그널링 릴레이를 배포할 수 있습니다.

</details>

### 문서 및 기여

- [아키텍처 및 백엔드](docs/ARCHITECTURE.md) · [HTTP / WebSocket / WebRTC 프로토콜](docs/PROTOCOL.md)
- [기여 가이드](CONTRIBUTING.md) · [보안 정책](SECURITY.md)

### 라이선스

**MIT** ([LICENSE-MIT](LICENSE-MIT)) 또는 **Apache-2.0** ([LICENSE-APACHE](LICENSE-APACHE)) 듀얼 라이선스입니다.
