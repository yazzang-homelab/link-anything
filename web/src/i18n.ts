export type Lang = 'ko' | 'en' | 'zh';

export interface Translations {
  appName: string;
  tagline: string;
  pairTitle: string;
  pairSubtitle: string;
  pairingCode: string;
  pairingPlaceholder: string;
  deviceName: string;
  deviceNamePlaceholder: string;
  connectBtn: string;
  waitingApproval: string;
  relayConnectTitle: string;
  relayUrl: string;
  relayCode: string;
  connectRelayBtn: string;
  tabRemote: string;
  tabFiles: string;
  tabVideo: string;
  tabDevices: string;
  tabSettings: string;
  disconnect: string;
  connectedTo: string;
  statusConnecting: string;
  statusConnected: string;
  statusFallback: string;
  statusDisconnected: string;
  reconnect: string;
  displayLabel: string;
  refreshDisplays: string;
  transportAuto: string;
  transportWebrtc: string;
  transportWsH264: string;
  transportWsH264SecureNote: string;
  transportWsTile: string;
  transportWsMjpeg: string;
  qualityAuto: string;
  qualityCrisp: string;
  qualityBalanced: string;
  qualityLow: string;
  modeTrackpad: string;
  modeDirect: string;
  modeMouse: string;
  imeToggle: string;
  keyboardBtn: string;
  clipboardBtn: string;
  audioOn: string;
  audioOff: string;
  fullscreen: string;
  exitFullscreen: string;
  pinHud: string;
  unpinHud: string;
  controlsBtn: string;
  diagnosticsTitle: string;
  diagTransport: string;
  diagCodec: string;
  diagEncoder: string;
  diagCapture: string;
  diagResolution: string;
  diagBitrate: string;
  diagRtt: string;
  diagDropped: string;
  diagEncodeMs: string;
  roleController: string;
  roleViewOnly: string;
  inputLockYou: string;
  inputLockOther: string;
  inputHostPriority: string;
  requestControl: string;
  releaseControl: string;
  remoteDisabled: string;
  trackpadHint: string;
  clipboardTitle: string;
  clipboardFetch: string;
  clipboardSend: string;
  clipboardPlaceholder: string;
  shortcutAdd: string;
  shortcutModalTitle: string;
  shortcutCustomPrompt: string;
  shortcutPlaceholder: string;
  filesTitle: string;
  filesDisabled: string;
  searchFiles: string;
  sortName: string;
  sortSize: string;
  sortTime: string;
  favorites: string;
  pinFolder: string;
  uploadBtn: string;
  newFolderBtn: string;
  newFolderTitle: string;
  newFolderPrompt: string;
  renameTitle: string;
  renamePrompt: string;
  deleteTitle: string;
  deleteConfirm: string;
  download: string;
  preview: string;
  rename: string;
  delete: string;
  close: string;
  confirm: string;
  cancel: string;
  emptyFolder: string;
  videoTitle: string;
  videoEmpty: string;
  videoSubtitles: string;
  videoNoSubtitles: string;
  videoPip: string;
  videoResumePrompt: string;
  videoResumeBtn: string;
  videoRestartBtn: string;
  videoTransmuxNote: string;
  videoTransmuxTry: string;
  devicesTitle: string;
  hostCapabilities: string;
  hwEncoders: string;
  noHwEncoders: string;
  liveViewers: string;
  noLiveViewers: string;
  arbitrationPolicy: string;
  policyShared: string;
  policySingleLock: string;
  policyHostPriority: string;
  grantLock: string;
  makeController: string;
  makeViewOnly: string;
  kickViewer: string;
  kickViewerConfirm: string;
  lanHosts: string;
  scanLan: string;
  noLanHosts: string;
  pendingApprovals: string;
  approve: string;
  deny: string;
  trustedDevices: string;
  revoke: string;
  rotateCode: string;
  currentCode: string;
  settingsTitle: string;
  language: string;
  theme: string;
  themeAuto: string;
  themeDark: string;
  themeLight: string;
  trackpadSpeed: string;
  defaultQuality: string;
  hanYeongKey: string;
  hostPermissions: string;
  permRemote: string;
  permFiles: string;
  permWrite: string;
  permClipboard: string;
  permAudio: string;
  saved: string;
  copyCode: string;
  copied: string;
  codeRotated: string;
  themeAutoDesc: string;
  themeDarkDesc: string;
  themeLightDesc: string;
  permRemoteDesc: string;
  permFilesDesc: string;
  permWriteDesc: string;
  permClipboardDesc: string;
  permAudioDesc: string;
  dropFilesHere: string;
  monitorMap: string;
  fpsHistory: string;
  rttHistory: string;
  displaySwitched: string;
  clipboardSynced: string;
  reconnecting: string;
  fileRenamed: string;
  fileDeleted: string;
  folderCreated: string;
  uploadComplete: string;
  uploadFailed: string;
  policyUpdated: string;
  roleUpdated: string;
  viewerKicked: string;
  folderPinned: string;
  studioBadge: string;
  selectAll: string;
  selectedCount: string;
  batchDownload: string;
  batchDelete: string;
  writableBadge: string;
  readOnlyBadge: string;
  shortcutHint: string;
  trustZeroCloud: string;
  trustControlIsland: string;
  trustHwCodec: string;
  trustEd25519: string;
}

const ko: Translations = {
  appName: 'Link Anything',
  tagline: '어디서나 모든 기기를 연결하는 오픈소스 원격 제어 · 파일 · 영상',
  pairTitle: '호스트에 연결하기',
  pairSubtitle: '호스트 터미널에 표시된 10자리 연결 코드를 입력하세요.',
  pairingCode: '10자리 연결 코드',
  pairingPlaceholder: '12345-67890',
  deviceName: '내 기기 이름',
  deviceNamePlaceholder: '예: 내 iPhone / 노트북',
  connectBtn: '연결하기',
  waitingApproval: '호스트에서 연결 승인을 기다리는 중입니다...',
  relayConnectTitle: '릴레이로 원격 연결 (WAN)',
  relayUrl: '릴레이 WebSocket URL',
  relayCode: '릴레이 10자리 코드',
  connectRelayBtn: '릴레이로 접속',
  tabRemote: '원격 화면',
  tabFiles: '파일 탐색',
  tabVideo: '영상 재생',
  tabDevices: '기기 · 연결',
  tabSettings: '설정',
  disconnect: '연결 해제',
  connectedTo: '연결됨',
  statusConnecting: '연결 중...',
  statusConnected: '연결됨',
  statusFallback: 'WS 스트림',
  statusDisconnected: '연결 끊김',
  reconnect: '다시 연결',
  displayLabel: '모니터',
  refreshDisplays: '모니터 목록 새로고침',
  transportAuto: '자동 전송',
  transportWebrtc: 'WebRTC H.264',
  transportWsH264: 'WS H.264 (WebCodecs)',
  transportWsH264SecureNote: 'WS H.264 (HTTPS 필요)',
  transportWsTile: 'WS 타일 델타',
  transportWsMjpeg: 'WS MJPEG',
  qualityAuto: '화질: 자동 (1080p60)',
  qualityCrisp: '화질: 선명 (4K60)',
  qualityBalanced: '화질: 균형 (1600p30)',
  qualityLow: '화질: 저대역폭 (20fps)',
  modeTrackpad: '트랙패드',
  modeDirect: '직접 터치',
  modeMouse: '데스크톱 마우스',
  imeToggle: '한/영',
  keyboardBtn: '키보드',
  clipboardBtn: '클립보드',
  audioOn: '소리 켜짐',
  audioOff: '소리 꺼짐',
  fullscreen: '전체화면',
  exitFullscreen: '전체화면 종료',
  pinHud: 'HUD 고정',
  unpinHud: 'HUD 고정 해제',
  controlsBtn: '제어',
  diagnosticsTitle: '스트림 진단 정보',
  diagTransport: '전송 방식',
  diagCodec: '코덱',
  diagEncoder: '인코더',
  diagCapture: '캡처 백엔드',
  diagResolution: '해상도 / FPS',
  diagBitrate: '비트레이트',
  diagRtt: '왕복 지연 (RTT)',
  diagDropped: '드롭된 프레임',
  diagEncodeMs: '인코드 지연',
  roleController: '제어 가능',
  roleViewOnly: '보기 전용',
  inputLockYou: '입력 제어권 보유',
  inputLockOther: '다른 기기가 제어 중',
  inputHostPriority: '호스트 우선 제어 중',
  requestControl: '제어권 요청',
  releaseControl: '제어권 반납',
  remoteDisabled: '호스트 설정에서 원격 화면 제어가 꺼져 있습니다.',
  trackpadHint: '한 손가락 이동 · 탭 클릭 · 두 손가락 탭 우클릭 · 두 손가락 스크롤 · 길게 눌러 드래그 · 핀치 확대 · F11 / Ctrl+Alt+F 전체화면',
  clipboardTitle: '클립보드 동기화',
  clipboardFetch: '호스트에서 가져오기',
  clipboardSend: '호스트로 보내기',
  clipboardPlaceholder: '공유할 텍스트를 입력하세요...',
  shortcutAdd: '+ 단축키',
  shortcutModalTitle: '사용자 단축키 추가',
  shortcutCustomPrompt: '단축키 조합 (예: Ctrl+Shift+T 또는 Alt+F4)',
  shortcutPlaceholder: 'Ctrl+Shift+T',
  filesTitle: '파일 탐색기',
  filesDisabled: '호스트 설정에서 파일 탐색이 꺼져 있습니다.',
  searchFiles: '현재 폴더 검색...',
  sortName: '이름순',
  sortSize: '크기순',
  sortTime: '수정일순',
  favorites: '즐겨찾기',
  pinFolder: '현재 폴더 즐겨찾기',
  uploadBtn: '파일 올리기',
  newFolderBtn: '새 폴더',
  newFolderTitle: '새 폴더 만들기',
  newFolderPrompt: '폴더 이름',
  renameTitle: '이름 변경',
  renamePrompt: '새 이름',
  deleteTitle: '항목 삭제',
  deleteConfirm: '이 항목을 삭제하시겠습니까?',
  download: '내려받기',
  preview: '미리보기',
  rename: '이름 변경',
  delete: '삭제',
  close: '닫기',
  confirm: '확인',
  cancel: '취소',
  emptyFolder: '폴더가 비어 있습니다.',
  videoTitle: '영상 라이브러리',
  videoEmpty: '공유 폴더에서 영상을 찾지 못했습니다.',
  videoSubtitles: '자막',
  videoNoSubtitles: '자막 없음',
  videoPip: '작은 화면 (PiP)',
  videoResumePrompt: '이전 시청 위치가 있습니다:',
  videoResumeBtn: '이어보기',
  videoRestartBtn: '처음부터',
  videoTransmuxNote: '브라우저가 이 형식을 바로 재생하지 못하면 ffmpeg 실시간 변환을 시도하거나 파일을 내려받을 수 있습니다.',
  videoTransmuxTry: '실시간 변환(transmux) 재생 시도',
  devicesTitle: '기기 및 연결 관리',
  hostCapabilities: '호스트 기능 및 백엔드',
  hwEncoders: '하드웨어 인코더',
  noHwEncoders: '소프트웨어 (OpenH264)',
  liveViewers: '실시간 연결된 뷰어',
  noLiveViewers: '현재 연결된 원격 뷰어가 없습니다.',
  arbitrationPolicy: '입력 제어 정책',
  policyShared: '공유 제어 (Shared)',
  policySingleLock: '단독 제어권 (Single Lock)',
  policyHostPriority: '호스트 우선 (Host Priority)',
  grantLock: '제어권 부여',
  makeController: '제어 허용',
  makeViewOnly: '보기 전용',
  kickViewer: '연결 끊기',
  kickViewerConfirm: '이 뷰어 세션을 강제로 종료하시겠습니까?',
  lanHosts: '같은 네트워크(LAN) 기기',
  scanLan: '새로고침',
  noLanHosts: '검색된 LAN 호스트가 없습니다.',
  pendingApprovals: '승인 대기 중인 요청',
  approve: '승인',
  deny: '거부',
  trustedDevices: '등록된 신뢰 기기',
  revoke: '권한 해제',
  rotateCode: '새 10자리 코드 발급',
  currentCode: '현재 연결 코드',
  settingsTitle: '설정',
  language: '언어',
  theme: '테마',
  themeAuto: '시스템 자동',
  themeDark: '다크',
  themeLight: '라이트',
  trackpadSpeed: '트랙패드 감도',
  defaultQuality: '기본 화질',
  hanYeongKey: '한/영 전환 키 동작',
  hostPermissions: '호스트 접근 권한',
  permRemote: '원격 화면 · 입력 허용',
  permFiles: '파일 탐색 · 스트리밍 허용',
  permWrite: '파일 업로드 · 수정 · 삭제 허용',
  permClipboard: '클립보드 동기화 허용',
  permAudio: '시스템 오디오 전송 허용',
  saved: '저장됨',
  copyCode: '코드 복사',
  copied: '클립보드에 복사되었습니다',
  codeRotated: '새 10자리 연결 코드가 발급되었습니다',
  themeAutoDesc: '시스템 설정에 맞춰 자동 전환',
  themeDarkDesc: '깊은 옵시디언 다크 스튜디오',
  themeLightDesc: '깔끔한 스튜디오 라이트 테마',
  permRemoteDesc: '원격 화면 스트리밍 및 마우스·키보드 입력 제어',
  permFilesDesc: '공유 폴더 탐색, 미리보기 및 파일 다운로드',
  permWriteDesc: '파일 업로드, 새 폴더 생성, 이름 변경 및 삭제',
  permClipboardDesc: '호스트와 뷰어 간 양방향 텍스트 클립보드 동기화',
  permAudioDesc: '호스트 시스템 오디오를 실시간으로 전송',
  dropFilesHere: '여기에 파일을 놓아 바로 업로드하세요',
  monitorMap: '모니터 배치 지도',
  fpsHistory: 'FPS 추이',
  rttHistory: 'RTT 지연 (ms)',
  displaySwitched: '모니터 전환됨',
  clipboardSynced: '클립보드가 동기화되었습니다',
  reconnecting: '스트림 다시 연결 중...',
  fileRenamed: '이름이 변경되었습니다',
  fileDeleted: '항목이 삭제되었습니다',
  folderCreated: '새 폴더가 생성되었습니다',
  uploadComplete: '업로드 완료',
  uploadFailed: '업로드 실패',
  policyUpdated: '입력 제어 정책이 변경되었습니다',
  roleUpdated: '뷰어 권한이 변경되었습니다',
  viewerKicked: '뷰어 연결이 해제되었습니다',
  folderPinned: '즐겨찾기에 추가되었습니다',
  studioBadge: 'Studio v0.6',
  selectAll: '전체 선택',
  selectedCount: '선택됨',
  batchDownload: '선택 내려받기',
  batchDelete: '선택 삭제',
  writableBadge: '쓰기 허용',
  readOnlyBadge: '읽기 전용',
  shortcutHint: '↑↓ 이동 · Space 선택 · Ctrl+A 전체 · Enter 열기 · Backspace 상위 · F2 이름변경 · F7 새폴더 · Del 삭제',
  trustZeroCloud: '클라우드 종속 제로',
  trustControlIsland: '110µs Control Island',
  trustHwCodec: 'HW H.264 가속',
  trustEd25519: 'Ed25519 제로트러스트',
};

const en: Translations = {
  appName: 'Link Anything',
  tagline: 'Open-source cross-platform remote desktop, files & video streaming',
  pairTitle: 'Connect to Host',
  pairSubtitle: 'Enter the 10-digit pairing code shown on the host terminal.',
  pairingCode: '10-digit Pairing Code',
  pairingPlaceholder: '12345-67890',
  deviceName: 'This Device Name',
  deviceNamePlaceholder: 'e.g. My iPhone / Laptop',
  connectBtn: 'Connect',
  waitingApproval: 'Waiting for host approval...',
  relayConnectTitle: 'Connect via Relay (WAN)',
  relayUrl: 'Relay WebSocket URL',
  relayCode: 'Relay 10-digit Code',
  connectRelayBtn: 'Connect via Relay',
  tabRemote: 'Remote',
  tabFiles: 'Files',
  tabVideo: 'Videos',
  tabDevices: 'Devices',
  tabSettings: 'Settings',
  disconnect: 'Disconnect',
  connectedTo: 'Connected',
  statusConnecting: 'Connecting...',
  statusConnected: 'Connected',
  statusFallback: 'WS Stream',
  statusDisconnected: 'Disconnected',
  reconnect: 'Reconnect',
  displayLabel: 'Display',
  refreshDisplays: 'Refresh displays',
  transportAuto: 'Auto Transport',
  transportWebrtc: 'WebRTC H.264',
  transportWsH264: 'WS H.264 (WebCodecs)',
  transportWsH264SecureNote: 'WS H.264 (HTTPS only)',
  transportWsTile: 'WS Tile Delta',
  transportWsMjpeg: 'WS MJPEG',
  qualityAuto: 'Quality: Auto (1080p60)',
  qualityCrisp: 'Quality: Crisp (4K60)',
  qualityBalanced: 'Quality: Balanced (1600p30)',
  qualityLow: 'Quality: Low (20fps)',
  modeTrackpad: 'Trackpad',
  modeDirect: 'Direct Touch',
  modeMouse: 'Desktop Mouse',
  imeToggle: '한/영',
  keyboardBtn: 'Keyboard',
  clipboardBtn: 'Clipboard',
  audioOn: 'Audio On',
  audioOff: 'Audio Off',
  fullscreen: 'Fullscreen',
  exitFullscreen: 'Exit Fullscreen',
  pinHud: 'Pin HUD',
  unpinHud: 'Unpin HUD',
  controlsBtn: 'Controls',
  diagnosticsTitle: 'Stream Diagnostics',
  diagTransport: 'Transport',
  diagCodec: 'Codec',
  diagEncoder: 'Encoder',
  diagCapture: 'Capture',
  diagResolution: 'Resolution / FPS',
  diagBitrate: 'Bitrate',
  diagRtt: 'RTT',
  diagDropped: 'Dropped Frames',
  diagEncodeMs: 'Encode Time',
  roleController: 'Controller',
  roleViewOnly: 'View-Only',
  inputLockYou: 'Input Lock Held',
  inputLockOther: 'Locked by Another Viewer',
  inputHostPriority: 'Host Priority Active',
  requestControl: 'Request Control',
  releaseControl: 'Release Control',
  remoteDisabled: 'Remote desktop control is disabled in host settings.',
  trackpadHint: '1-finger move · Tap click · 2-finger tap right-click · 2-finger scroll · Long-press drag · Pinch zoom · F11 / Ctrl+Alt+F fullscreen',
  clipboardTitle: 'Clipboard Sync',
  clipboardFetch: 'Fetch from Host',
  clipboardSend: 'Send to Host',
  clipboardPlaceholder: 'Enter text to send to host...',
  shortcutAdd: '+ Shortcut',
  shortcutModalTitle: 'Add Custom Shortcut',
  shortcutCustomPrompt: 'Shortcut combo (e.g. Ctrl+Shift+T or Alt+F4)',
  shortcutPlaceholder: 'Ctrl+Shift+T',
  filesTitle: 'File Explorer',
  filesDisabled: 'File browsing is disabled in host settings.',
  searchFiles: 'Filter current folder...',
  sortName: 'Name',
  sortSize: 'Size',
  sortTime: 'Modified',
  favorites: 'Favorites',
  pinFolder: 'Pin Current Folder',
  uploadBtn: 'Upload',
  newFolderBtn: 'New Folder',
  newFolderTitle: 'Create New Folder',
  newFolderPrompt: 'Folder name',
  renameTitle: 'Rename Item',
  renamePrompt: 'New name',
  deleteTitle: 'Delete Item',
  deleteConfirm: 'Are you sure you want to delete this item?',
  download: 'Download',
  preview: 'Preview',
  rename: 'Rename',
  delete: 'Delete',
  close: 'Close',
  confirm: 'Confirm',
  cancel: 'Cancel',
  emptyFolder: 'Folder is empty.',
  videoTitle: 'Video Library',
  videoEmpty: 'No video files found in shared roots.',
  videoSubtitles: 'Subtitles',
  videoNoSubtitles: 'No subtitles',
  videoPip: 'Picture-in-Picture',
  videoResumePrompt: 'Saved playback position:',
  videoResumeBtn: 'Resume',
  videoRestartBtn: 'Start Over',
  videoTransmuxNote: 'If this container is not natively playable by your browser, try on-the-fly ffmpeg transmuxing or download the file.',
  videoTransmuxTry: 'Try Live Transmux',
  devicesTitle: 'Devices & Connections',
  hostCapabilities: 'Host Capabilities',
  hwEncoders: 'HW Encoders',
  noHwEncoders: 'Software (OpenH264)',
  liveViewers: 'Live Connected Viewers',
  noLiveViewers: 'No active remote viewers connected.',
  arbitrationPolicy: 'Input Arbitration Policy',
  policyShared: 'Shared Control',
  policySingleLock: 'Single Lock',
  policyHostPriority: 'Host Priority',
  grantLock: 'Grant Lock',
  makeController: 'Controller',
  makeViewOnly: 'View-Only',
  kickViewer: 'Kick',
  kickViewerConfirm: 'Disconnect this active viewer session?',
  lanHosts: 'LAN Discovered Hosts',
  scanLan: 'Refresh',
  noLanHosts: 'No peer hosts discovered on LAN.',
  pendingApprovals: 'Pending Approvals',
  approve: 'Approve',
  deny: 'Deny',
  trustedDevices: 'Trusted Devices',
  revoke: 'Revoke',
  rotateCode: 'Rotate 10-digit Code',
  currentCode: 'Current Pairing Code',
  settingsTitle: 'Settings',
  language: 'Language',
  theme: 'Theme',
  themeAuto: 'Auto',
  themeDark: 'Dark',
  themeLight: 'Light',
  trackpadSpeed: 'Trackpad Sensitivity',
  defaultQuality: 'Default Quality',
  hanYeongKey: 'Han/Yeong Key Action',
  hostPermissions: 'Host Permissions',
  permRemote: 'Allow Remote Screen & Input',
  permFiles: 'Allow File Browsing & Streaming',
  permWrite: 'Allow File Upload, Rename & Delete',
  permClipboard: 'Allow Clipboard Sync',
  permAudio: 'Allow System Audio Streaming',
  saved: 'Saved',
  copyCode: 'Copy Code',
  copied: 'Copied to clipboard',
  codeRotated: 'New 10-digit pairing code generated',
  themeAutoDesc: 'Follows your OS appearance automatically',
  themeDarkDesc: 'Deep obsidian dark studio workspace',
  themeLightDesc: 'Crisp studio light workspace',
  permRemoteDesc: 'Screen streaming and remote mouse/keyboard input',
  permFilesDesc: 'Browse shared folders, preview & download files',
  permWriteDesc: 'Upload files, create folders, rename & delete items',
  permClipboardDesc: 'Two-way text clipboard sync with the host',
  permAudioDesc: 'Stream host system audio in real time',
  dropFilesHere: 'Drop files here to upload immediately',
  monitorMap: 'Monitor Topology',
  fpsHistory: 'FPS History',
  rttHistory: 'RTT Latency (ms)',
  displaySwitched: 'Switched display',
  clipboardSynced: 'Clipboard synced',
  reconnecting: 'Reconnecting stream...',
  fileRenamed: 'Item renamed',
  fileDeleted: 'Item deleted',
  folderCreated: 'Folder created',
  uploadComplete: 'Upload complete',
  uploadFailed: 'Upload failed',
  policyUpdated: 'Arbitration policy updated',
  roleUpdated: 'Viewer role updated',
  viewerKicked: 'Viewer disconnected',
  folderPinned: 'Pinned to favorites',
  studioBadge: 'Studio v0.6',
  selectAll: 'Select All',
  selectedCount: 'selected',
  batchDownload: 'Download Selected',
  batchDelete: 'Delete Selected',
  writableBadge: 'Writable',
  readOnlyBadge: 'Read-Only',
  shortcutHint: '↑↓ Move · Space Mark · Ctrl+A All · Enter Open · Backspace Up · F2 Rename · F7 Mkdir · Del Delete',
  trustZeroCloud: 'Zero Cloud Lock-in',
  trustControlIsland: '110µs Control Island',
  trustHwCodec: 'HW H.264 Accel',
  trustEd25519: 'Ed25519 Zero-Trust',
};

const zh: Translations = {
  appName: 'Link Anything',
  tagline: '开源跨平台远程桌面 · 双栏文件传输 · 影院级视频流媒体',
  pairTitle: '连接到主机',
  pairSubtitle: '请输入主机界面或终端上显示的 10 位一次性配对码。',
  pairingCode: '10 位配对码',
  pairingPlaceholder: '12345-67890',
  deviceName: '本机名称',
  deviceNamePlaceholder: '例如：我的 iPhone / 笔记本',
  connectBtn: '立即连接',
  waitingApproval: '正在等待主机批准连接请求…',
  relayConnectTitle: '通过自建中继连接 (WAN)',
  relayUrl: '中继服务器地址',
  relayCode: '10 位房间码',
  connectRelayBtn: '通过中继连接',
  tabRemote: '远程桌面',
  tabFiles: '文件传输',
  tabVideo: '视频影院',
  tabDevices: '设备管理',
  tabSettings: '系统设置',
  disconnect: '断开连接',
  connectedTo: '已连接至',
  statusConnecting: '正在连接…',
  statusConnected: '已连接 (WebRTC)',
  statusFallback: '已连接 (WS)',
  statusDisconnected: '已断开',
  reconnect: '重新连接',
  displayLabel: '显示器',
  refreshDisplays: '刷新',
  transportAuto: '自动 (最佳)',
  transportWebrtc: 'WebRTC P2P',
  transportWsH264: 'WS H.264',
  transportWsH264SecureNote: 'WS H.264 需要 HTTPS 或 localhost 环境，正在自动切换至 WS Tile。',
  transportWsTile: 'WS Tile',
  transportWsMjpeg: 'WS MJPEG',
  qualityAuto: '自动画质',
  qualityCrisp: '超清 60fps',
  qualityBalanced: '均衡 30fps',
  qualityLow: '省流 18fps',
  modeTrackpad: '触控板',
  modeDirect: '直接触控',
  modeMouse: '鼠标锁定',
  imeToggle: '输入法切换',
  keyboardBtn: '虚拟键盘',
  clipboardBtn: '剪贴板',
  audioOn: '音频开',
  audioOff: '音频关',
  fullscreen: '全屏',
  exitFullscreen: '退出全屏',
  pinHud: '固定悬浮栏',
  unpinHud: '取消固定',
  controlsBtn: '控制面板',
  diagnosticsTitle: '实时链路诊断',
  diagTransport: '传输通道',
  diagCodec: '视频编解码',
  diagEncoder: '编码器',
  diagCapture: '采集后端',
  diagResolution: '分辨率',
  diagBitrate: '码率',
  diagRtt: '往返延迟',
  diagDropped: '丢帧数',
  diagEncodeMs: '编码耗时',
  roleController: '控制者',
  roleViewOnly: '仅观看',
  inputLockYou: '当前由你控制',
  inputLockOther: '其他用户控制中',
  inputHostPriority: '主机优先',
  requestControl: '请求控制权',
  releaseControl: '释放控制权',
  remoteDisabled: '主机已禁用远程桌面权限。',
  trackpadHint: '单指移动 · 轻点左键 · 双指轻点右键 · 双指滚动 · 长按拖拽 · 双指缩放',
  clipboardTitle: '双向剪贴板同步',
  clipboardFetch: '从主机获取',
  clipboardSend: '发送到主机',
  clipboardPlaceholder: '输入要发送到远程主机的文本…',
  shortcutAdd: '+ 添加快捷键',
  shortcutModalTitle: '添加自定义快捷键',
  shortcutCustomPrompt: '请输入组合键（例如 Ctrl+Shift+T、Alt+F4）',
  shortcutPlaceholder: 'Ctrl+Shift+T',
  filesTitle: '文件资源管理器',
  filesDisabled: '主机已禁用文件浏览权限。',
  searchFiles: '搜索当前目录…',
  sortName: '按名称',
  sortSize: '按大小',
  sortTime: '按修改时间',
  favorites: '收藏夹',
  pinFolder: '固定当前目录',
  uploadBtn: '上传文件',
  newFolderBtn: '新建文件夹',
  newFolderTitle: '新建文件夹',
  newFolderPrompt: '请输入文件夹名称',
  renameTitle: '重命名',
  renamePrompt: '请输入新名称',
  deleteTitle: '确认删除',
  deleteConfirm: '确定要永久删除所选项目吗？',
  download: '下载',
  preview: '预览',
  rename: '重命名',
  delete: '删除',
  close: '关闭',
  confirm: '确认',
  cancel: '取消',
  emptyFolder: '当前文件夹为空。',
  videoTitle: '影院视频库',
  videoEmpty: '共享目录中未发现视频文件。',
  videoSubtitles: '字幕',
  videoNoSubtitles: '无字幕',
  videoPip: '画中画 (PiP)',
  videoResumePrompt: '上次观看进度：',
  videoResumeBtn: '继续播放',
  videoRestartBtn: '从头播放',
  videoTransmuxNote: '若浏览器无法原生解码该封装格式，可尝试实时 ffmpeg 转封装或直接下载。',
  videoTransmuxTry: '尝试实时转封装',
  devicesTitle: '设备与连接管理',
  hostCapabilities: '主机硬件能力',
  hwEncoders: '硬件编码器',
  noHwEncoders: '软件编码 (OpenH264)',
  liveViewers: '在线控制端',
  noLiveViewers: '当前无在线远程控制端。',
  arbitrationPolicy: '输入仲裁策略',
  policyShared: '多人共享控制',
  policySingleLock: '单人独占锁',
  policyHostPriority: '主机本地优先',
  grantLock: '授予控制锁',
  makeController: '设为控制者',
  makeViewOnly: '设为仅观看',
  kickViewer: '断开',
  kickViewerConfirm: '确定断开该远程会话吗？',
  lanHosts: '局域网发现的主机',
  scanLan: '刷新',
  noLanHosts: '局域网中未发现其他主机。',
  pendingApprovals: '待审批连接',
  approve: '批准',
  deny: '拒绝',
  trustedDevices: '受信任设备',
  revoke: '吊销',
  rotateCode: '刷新 10 位配对码',
  currentCode: '当前配对码',
  settingsTitle: '系统设置',
  language: '界面语言',
  theme: '外观主题',
  themeAuto: '跟随系统',
  themeDark: '深邃暗黑',
  themeLight: '纯净浅色',
  trackpadSpeed: '触控板灵敏度',
  defaultQuality: '默认画质',
  hanYeongKey: '输入法切换键',
  hostPermissions: '主机安全权限',
  permRemote: '允许远程桌面与输入控制',
  permFiles: '允许文件浏览与流媒体',
  permWrite: '允许文件上传、重命名与删除',
  permClipboard: '允许双向剪贴板同步',
  permAudio: '允许系统音频实时回传',
  saved: '已保存',
  copyCode: '复制配对码',
  copied: '已复制到剪贴板',
  codeRotated: '已生成新的 10 位配对码',
  themeAutoDesc: '自动跟随操作系统深浅色外观',
  themeDarkDesc: '曜石暗黑 Studio 专业工作区',
  themeLightDesc: '通透浅色 Studio 专业工作区',
  permRemoteDesc: '远程屏幕流传输与鼠标键盘控制',
  permFilesDesc: '浏览共享目录、在线预览与下载',
  permWriteDesc: '上传文件、新建文件夹、重命名及删除',
  permClipboardDesc: '主机与控制端双向文本剪贴板同步',
  permAudioDesc: '实时回传主机系统音频流',
  dropFilesHere: '拖拽文件到此处即可立即上传',
  monitorMap: '多显示器拓扑',
  fpsHistory: '帧率历史 (FPS)',
  rttHistory: '网络延迟 (ms)',
  displaySwitched: '已切换显示器',
  clipboardSynced: '剪贴板已同步',
  reconnecting: '正在重新连接视频流…',
  fileRenamed: '已重命名',
  fileDeleted: '已删除',
  folderCreated: '文件夹已创建',
  uploadComplete: '上传完成',
  uploadFailed: '上传失败',
  policyUpdated: '仲裁策略已更新',
  roleUpdated: '会话角色已更新',
  viewerKicked: '已断开该控制端',
  folderPinned: '已添加到收藏夹',
  studioBadge: 'Studio v0.6',
  selectAll: '全选',
  selectedCount: '项已选',
  batchDownload: '批量下载',
  batchDelete: '批量删除',
  writableBadge: '允许写入',
  readOnlyBadge: '只读模式',
  shortcutHint: '↑↓ 移动 · Space 选中 · Ctrl+A 全选 · Enter 打开 · Backspace 上级 · F2 重命名 · F7 新建 · Del 删除',
  trustZeroCloud: '零云端锁定',
  trustControlIsland: '110µs 控制岛',
  trustHwCodec: '硬件 H.264 加速',
  trustEd25519: 'Ed25519 零信任',
};

export function detectLang(): Lang {
  const saved = localStorage.getItem('link_lang');
  if (saved === 'ko' || saved === 'en' || saved === 'zh') return saved;
  const nav = navigator.language.toLowerCase();
  if (nav.startsWith('ko')) return 'ko';
  if (nav.startsWith('zh')) return 'zh';
  return 'en';
}

export function setLang(lang: Lang): void {
  localStorage.setItem('link_lang', lang);
}

export function t(lang: Lang): Translations {
  if (lang === 'ko') return ko;
  if (lang === 'zh') return zh;
  return en;
}
