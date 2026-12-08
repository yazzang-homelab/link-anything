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
  transportAuto: string;
  transportWebrtc: string;
  transportWs: string;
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
  remoteDisabled: string;
  trackpadHint: string;
  clipboardTitle: string;
  clipboardFetch: string;
  clipboardSend: string;
  clipboardPlaceholder: string;
  shortcutAdd: string;
  shortcutCustomPrompt: string;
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
  newFolderPrompt: string;
  renamePrompt: string;
  deleteConfirm: string;
  download: string;
  preview: string;
  rename: string;
  delete: string;
  close: string;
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
  statusFallback: 'WS 적응형 스트림',
  statusDisconnected: '연결 끊김',
  reconnect: '다시 연결',
  displayLabel: '모니터',
  transportAuto: '자동 전송',
  transportWebrtc: 'WebRTC H.264',
  transportWs: 'WS 적응형',
  qualityAuto: '화질: 자동',
  qualityCrisp: '화질: 선명',
  qualityBalanced: '화질: 균형',
  qualityLow: '화질: 저대역폭',
  modeTrackpad: '트랙패드',
  modeDirect: '직접 터치',
  modeMouse: '데스크톱 마우스',
  imeToggle: '한/영',
  keyboardBtn: '키보드',
  clipboardBtn: '클립보드',
  audioOn: '소리 켜짐',
  audioOff: '소리 꺼짐',
  fullscreen: '전체화면',
  remoteDisabled: '호스트 설정에서 원격 화면 제어가 꺼져 있습니다.',
  trackpadHint: '한 손가락 이동 · 탭 클릭 · 두 손가락 탭 우클릭 · 두 손가락 스크롤 · 길게 눌러 드래그 · 핀치 확대',
  clipboardTitle: '클립보드 동기화',
  clipboardFetch: '호스트에서 가져오기',
  clipboardSend: '호스트로 보내기',
  clipboardPlaceholder: '공유할 텍스트를 입력하세요...',
  shortcutAdd: '+ 단축키',
  shortcutCustomPrompt: '단축키 입력 (예: Ctrl+Shift+T 또는 Alt+F4):',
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
  newFolderPrompt: '새 폴더 이름:',
  renamePrompt: '새 이름:',
  deleteConfirm: '정말 삭제하시겠습니까?',
  download: '내려받기',
  preview: '미리보기',
  rename: '이름 변경',
  delete: '삭제',
  close: '닫기',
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
  statusFallback: 'WS Adaptive Stream',
  statusDisconnected: 'Disconnected',
  reconnect: 'Reconnect',
  displayLabel: 'Display',
  transportAuto: 'Auto Transport',
  transportWebrtc: 'WebRTC H.264',
  transportWs: 'WS Adaptive',
  qualityAuto: 'Quality: Auto',
  qualityCrisp: 'Quality: Crisp',
  qualityBalanced: 'Quality: Balanced',
  qualityLow: 'Quality: Low',
  modeTrackpad: 'Trackpad',
  modeDirect: 'Direct Touch',
  modeMouse: 'Desktop Mouse',
  imeToggle: '한/영',
  keyboardBtn: 'Keyboard',
  clipboardBtn: 'Clipboard',
  audioOn: 'Audio On',
  audioOff: 'Audio Off',
  fullscreen: 'Fullscreen',
  remoteDisabled: 'Remote desktop control is disabled in host settings.',
  trackpadHint: '1-finger move · Tap click · 2-finger tap right-click · 2-finger scroll · Long-press drag · Pinch zoom',
  clipboardTitle: 'Clipboard Sync',
  clipboardFetch: 'Fetch from Host',
  clipboardSend: 'Send to Host',
  clipboardPlaceholder: 'Enter text to send to host...',
  shortcutAdd: '+ Shortcut',
  shortcutCustomPrompt: 'Shortcut combo (e.g. Ctrl+Shift+T or Alt+F4):',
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
  newFolderPrompt: 'New folder name:',
  renamePrompt: 'New name:',
  deleteConfirm: 'Delete this item?',
  download: 'Download',
  preview: 'Preview',
  rename: 'Rename',
  delete: 'Delete',
  close: 'Close',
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
