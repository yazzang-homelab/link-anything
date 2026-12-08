export type Lang = 'ko' | 'en';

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
  studioBadge: 'Studio Edition',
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
  studioBadge: 'Studio Edition',
};

export function detectLang(): Lang {
  const saved = localStorage.getItem('link_lang');
  if (saved === 'ko' || saved === 'en') return saved;
  return navigator.language.toLowerCase().startsWith('ko') ? 'ko' : 'en';
}

export function setLang(lang: Lang): void {
  localStorage.setItem('link_lang', lang);
}

export function t(lang: Lang): Translations {
  return lang === 'ko' ? ko : en;
}
