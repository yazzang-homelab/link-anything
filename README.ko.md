# Link Anything

**단일 Rust 바이너리 + 내장 PWA로 구현한 오픈소스 크로스 플랫폼 원격 데스크톱 · 파일 탐색기 · 영상 스트리밍**

**Linux ↔ Linux**, **macOS ↔ Linux**, **Windows ↔ macOS**, **Windows ↔ Linux**, **iOS / iPadOS / Android → 모든 PC** 간 연결을 비공개 클라우드 종속 없이 직접 실행하고 제어할 수 있습니다.

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)

> English documentation: [README.md](README.md)

---

## 주요 기능

- **저지연 원격 데스크톱**
  - **WebRTC H.264** (`OpenH264` Constrained Baseline) + P2P ICE 차단 환경에서 자동 전환되는 **WebSocket 적응형 MJPEG + PCM16 오디오 스트림** 지원.
  - 멀티 모니터 목록 조회 및 실시간 전환 (Linux Wayland Portal + PipeWire / X11 RandR, macOS CoreGraphics, Windows EnumDisplayMonitors + GDI).
  - 모바일 터치 트랙패드(한 손가락 이동 · 탭 클릭 · 두 손가락 탭 우클릭 · 두 손가락 스크롤 · 길게 눌러 드래그 · 핀치 확대), 직접 터치, 데스크톱 마우스/포인터 잠금, 가상 키보드, 사용자 정의 단축키 바, **한/영 전환 버튼** 제공.
  - Linux PipeWire(`pw-record`) / PulseAudio(`parec`) 기반 시스템 오디오 루프백 전송.
  - 양방향 클립보드 동기화.

- **독립형 샌드박스 파일 탐색기**
  - 원격 화면을 켜지 않고도 공유 폴더를 즉시 탐색할 수 있습니다.
  - 정규화 경로 검증(상위 경로 `..` 탈출, NUL 바이트, 공유 루트 외부 심볼릭 링크 차단).
  - 이미지, PDF, 텍스트/코드/마크다운 브라우저 미리보기 지원.
  - HTTP `Range` 이어받기 다운로드, 멀티파트 업로드, 즐겨찾기 고정, 검색·정렬, 폴더 생성·이름 변경·삭제(호스트 쓰기 권한 연동).

- **시네마 영상 스트리밍**
  - 공유 폴더 내 `.mp4`, `.mov`, `.mkv`, `.webm`, `.avi`, `.m4v` 자동 탐색.
  - HTTP `Range` (`206 Partial Content`) 탐색 재생 및 MKV/AVI용 선택적 `ffmpeg` 실시간 fMP4 transmuxing 지원.
  - 사이드카 자막 자동 감지 및 **SRT / ASS / SSA → WebVTT** 실시간 변환.
  - 작은 화면(PiP), 재생 속도 조절, 시청 위치 자동 저장 및 **이어보기**.

- **자체 호스팅 중심 보안 구조 & 네이티브 GUI**
  - **크로스 플랫폼 데스크톱 GUI** (`link-anything` / `link-anything gui`): `egui`/`eframe` 기반 네이티브 창에서 호스트 시작/중지, QR/10자리 코드 발급, 연결 요청 승인, **LAN mDNS + Tailscale 피어 자동 탐색**, 네이티브 원격 데스크톱 조작, 원격 파일 탐색/다운로드, `doctor` 진단을 모두 제공합니다.
  - **10자리 일회용 연결 코드** (`XXXXX-XXXXX`) + 상수 시간 비교 + IP당 5회 실패 시 60초 잠금 + 호스트 승인 대기열(`--auto-approve` 선택 가능).
  - **Ed25519** 기기 신원 키(`0600`) 기반 신뢰 기기 챌린지-응답 인증.
  - **mDNS LAN 자동 검색** (`_link-anything._tcp.local.`) 및 선택적 **Tailscale 피어 자동 감지** (`tailscale status --json`).
  - `--tls` 옵션으로 로컬 IP SAN 포함 자체 서명 TLS 인증서 자동 생성 (`rcgen` + `rustls`).
  - 자체 호스팅 가능한 **WebSocket 시그널링 릴레이** (`link-anything relay`) 및 Cloudflare Workers 템플릿(`deploy/cloudflare-worker/`) 제공.

---

## 빠른 시작

### 1. 소스에서 빌드

`web/dist`가 포함되어 있어 Node/Bun 없이도 Rust만으로 바로 빌드됩니다.

```bash
git clone https://github.com/yazzang-homelab/link-anything.git
cd link-anything
cargo build --release -p link-host
./target/release/link-anything doctor
```

(GUI가 필요 없는 헤드리스 서버는 `cargo build --release -p link-host --no-default-features`로 빌드할 수 있습니다.)

### 2. 데스크톱 GUI 실행

인자 없이 `link-anything`을 실행하거나 Windows에서 `link-anything.exe`를 실행하면 네이티브 GUI가 열립니다.

```bash
./target/release/link-anything
# 실행과 동시에 호스트 자동 시작:
./target/release/link-anything gui --start-host
```

Linux 데스크톱 메뉴 등록은 [`deploy/linux/link-anything.desktop`](deploy/linux/link-anything.desktop) 파일을 참고하세요.

### 3. CLI로 호스트 실행 (헤드리스/데몬)

```bash
./target/release/link-anything host --bind 0.0.0.0:8484
```

터미널에 **10자리 연결 코드**, **LAN 접속 주소**, **QR 코드**가 출력됩니다.

주요 옵션:
- `--tls`: 자체 서명 HTTPS/WSS 활성화
- `--auto-approve`: 10자리 코드 일치 시 호스트 추가 승인 없이 즉시 허용
- `--backend auto|portal|x11|headless`: Linux 캡처 백엔드 직접 지정
- `--share <경로>`: 공유 루트 폴더 지정(여러 번 지정 가능, 기본값 홈 디렉터리)
- `--relay wss://<릴레이주소>/ws/relay`: 외부 네트워크(WAN) 시그널링 릴레이 연결

### 3. Linux 권한 참고 (`doctor` 확인)

- **Wayland 입력 제어 (`/dev/uinput`)**:
  ```bash
  sudo usermod -aG input "$USER"
  echo 'KERNEL=="uinput", MODE="0660", GROUP="input"' | sudo tee /etc/udev/rules.d/99-link-anything-uinput.rules
  sudo udevadm control --reload-rules && sudo udevadm trigger
  ```
- **Wayland 화면 캡처**: `xdg-desktop-portal` 백엔드 및 `libpipewire-0.3.so.0` 런타임 라이브러리 필요(빌드 시 `-dev` 헤더 불필요).

## 라이선스

**MIT** ([LICENSE-MIT](LICENSE-MIT)) 또는 **Apache-2.0** ([LICENSE-APACHE](LICENSE-APACHE)) 듀얼 라이선스입니다.
