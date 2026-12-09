(function(){const t=document.createElement("link").relList;if(t&&t.supports&&t.supports("modulepreload"))return;for(const a of document.querySelectorAll('link[rel="modulepreload"]'))e(a);new MutationObserver(a=>{for(const l of a)if(l.type==="childList")for(const r of l.addedNodes)r.tagName==="LINK"&&r.rel==="modulepreload"&&e(r)}).observe(document,{childList:!0,subtree:!0});function o(a){const l={};return a.integrity&&(l.integrity=a.integrity),a.referrerPolicy&&(l.referrerPolicy=a.referrerPolicy),a.crossOrigin==="use-credentials"?l.credentials="include":a.crossOrigin==="anonymous"?l.credentials="omit":l.credentials="same-origin",l}function e(a){if(a.ep)return;a.ep=!0;const l=o(a);fetch(a.href,l)}})();function Pt(i){const t=new Uint8Array(i);return crypto.getRandomValues(t),Array.from(t,o=>o.toString(16).padStart(2,"0")).join("")}function ze(){const i="link_viewer_id";let t=localStorage.getItem(i);return t||(t=`web-${Pt(8)}`,localStorage.setItem(i,t)),t}function It(){return localStorage.getItem("link_device_name")||navigator.platform||"Web Viewer"}function Ee(){return localStorage.getItem("link_session_token")}function be(i){i?localStorage.setItem("link_session_token",i):localStorage.removeItem("link_session_token")}function wt(){const i=navigator.userAgent.toLowerCase();return/iphone|ipad|ipod/.test(i)?"ios":/android/.test(i)?"android":/mac os x/.test(i)?"macos":/windows/.test(i)?"windows":/linux/.test(i)?"linux":"web"}function te(i){const t=Ee()||"",o=i.includes("?")?"&":"?";return`${i}${o}token=${encodeURIComponent(t)}`}async function q(i,t={}){const o=new Headers(t.headers||{}),e=Ee();e&&o.set("Authorization",`Bearer ${e}`),t.body&&!(t.body instanceof FormData)&&!o.has("Content-Type")&&o.set("Content-Type","application/json");const a=await fetch(i,{...t,headers:o});if(a.status===401)throw be(null),new Error("UNAUTHORIZED");if(!a.ok){const r=await a.text();let d=r;try{const p=JSON.parse(r);p.error&&(d=p.error)}catch{}throw new Error(d||`HTTP ${a.status}`)}return(a.headers.get("content-type")||"").includes("application/json")?await a.json():await a.text()}async function Wt(i,t){return q("/api/auth/pair",{method:"POST",body:JSON.stringify({code:i,device_id:ze(),device_name:t,os:wt()})})}async function Ft(i){return q(`/api/auth/pair/status?request_id=${encodeURIComponent(i)}`)}async function Ge(){return q("/api/host")}async function Rt(){return q("/api/remote/displays")}async function Bt(){return q("/api/remote/sessions")}async function Ut(i){return q("/api/remote/sessions/policy",{method:"POST",body:JSON.stringify({policy:i})})}async function mt(i,t,o){const e={role:t};return o!==void 0&&(e.grant_lock=o),q(`/api/remote/sessions/${encodeURIComponent(i)}/role`,{method:"POST",body:JSON.stringify(e)})}async function Nt(i){return q(`/api/remote/sessions/${encodeURIComponent(i)}`,{method:"DELETE"})}function $t(i){if(i<1024)return`${i} B`;const t=["KB","MB","GB","TB"];let o=i,e=-1;for(;o>=1024&&e<t.length-1;)o/=1024,e++;return`${o.toFixed(o>=10?1:2)} ${t[e]}`}function yt(i){if(!i||!Number.isFinite(i))return"0:00";const t=Math.floor(i),o=Math.floor(t/3600),e=Math.floor(t%3600/60),a=t%60;return o>0?`${o}:${String(e).padStart(2,"0")}:${String(a).padStart(2,"0")}`:`${e}:${String(a).padStart(2,"0")}`}function s(i){return i.replace(/[&<>"']/g,t=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"})[t]||t)}const Vt={appName:"Link Anything",tagline:"어디서나 모든 기기를 연결하는 오픈소스 원격 제어 · 파일 · 영상",pairTitle:"호스트에 연결하기",pairSubtitle:"호스트 터미널에 표시된 10자리 연결 코드를 입력하세요.",pairingCode:"10자리 연결 코드",pairingPlaceholder:"12345-67890",deviceName:"내 기기 이름",deviceNamePlaceholder:"예: 내 iPhone / 노트북",connectBtn:"연결하기",waitingApproval:"호스트에서 연결 승인을 기다리는 중입니다...",relayConnectTitle:"릴레이로 원격 연결 (WAN)",relayUrl:"릴레이 WebSocket URL",relayCode:"릴레이 10자리 코드",connectRelayBtn:"릴레이로 접속",tabRemote:"원격 화면",tabFiles:"파일 탐색",tabVideo:"영상 재생",tabDevices:"기기 · 연결",tabSettings:"설정",disconnect:"연결 해제",connectedTo:"연결됨",statusConnecting:"연결 중...",statusConnected:"연결됨",statusFallback:"WS 스트림",statusDisconnected:"연결 끊김",reconnect:"다시 연결",displayLabel:"모니터",refreshDisplays:"모니터 목록 새로고침",transportAuto:"자동 전송",transportWebrtc:"WebRTC H.264",transportWsH264:"WS H.264 (WebCodecs)",transportWsH264SecureNote:"WS H.264 (HTTPS 필요)",transportWsTile:"WS 타일 델타",transportWsMjpeg:"WS MJPEG",qualityAuto:"화질: 자동 (1080p60)",qualityCrisp:"화질: 선명 (4K60)",qualityBalanced:"화질: 균형 (1600p30)",qualityLow:"화질: 저대역폭 (20fps)",modeTrackpad:"트랙패드",modeDirect:"직접 터치",modeMouse:"데스크톱 마우스",imeToggle:"한/영",keyboardBtn:"키보드",clipboardBtn:"클립보드",audioOn:"소리 켜짐",audioOff:"소리 꺼짐",fullscreen:"전체화면",exitFullscreen:"전체화면 종료",pinHud:"HUD 고정",unpinHud:"HUD 고정 해제",controlsBtn:"제어",diagnosticsTitle:"스트림 진단 정보",diagTransport:"전송 방식",diagCodec:"코덱",diagEncoder:"인코더",diagCapture:"캡처 백엔드",diagResolution:"해상도 / FPS",diagBitrate:"비트레이트",diagRtt:"왕복 지연 (RTT)",diagDropped:"드롭된 프레임",diagEncodeMs:"인코드 지연",roleController:"제어 가능",roleViewOnly:"보기 전용",inputLockYou:"입력 제어권 보유",inputLockOther:"다른 기기가 제어 중",inputHostPriority:"호스트 우선 제어 중",requestControl:"제어권 요청",releaseControl:"제어권 반납",remoteDisabled:"호스트 설정에서 원격 화면 제어가 꺼져 있습니다.",trackpadHint:"한 손가락 이동 · 탭 클릭 · 두 손가락 탭 우클릭 · 두 손가락 스크롤 · 길게 눌러 드래그 · 핀치 확대 · F11 / Ctrl+Alt+F 전체화면",clipboardTitle:"클립보드 동기화",clipboardFetch:"호스트에서 가져오기",clipboardSend:"호스트로 보내기",clipboardPlaceholder:"공유할 텍스트를 입력하세요...",shortcutAdd:"+ 단축키",shortcutModalTitle:"사용자 단축키 추가",shortcutCustomPrompt:"단축키 조합 (예: Ctrl+Shift+T 또는 Alt+F4)",shortcutPlaceholder:"Ctrl+Shift+T",filesTitle:"파일 탐색기",filesDisabled:"호스트 설정에서 파일 탐색이 꺼져 있습니다.",searchFiles:"현재 폴더 검색...",sortName:"이름순",sortSize:"크기순",sortTime:"수정일순",favorites:"즐겨찾기",pinFolder:"현재 폴더 즐겨찾기",uploadBtn:"파일 올리기",newFolderBtn:"새 폴더",newFolderTitle:"새 폴더 만들기",newFolderPrompt:"폴더 이름",renameTitle:"이름 변경",renamePrompt:"새 이름",deleteTitle:"항목 삭제",deleteConfirm:"이 항목을 삭제하시겠습니까?",download:"내려받기",preview:"미리보기",rename:"이름 변경",delete:"삭제",close:"닫기",confirm:"확인",cancel:"취소",emptyFolder:"폴더가 비어 있습니다.",videoTitle:"영상 라이브러리",videoEmpty:"공유 폴더에서 영상을 찾지 못했습니다.",videoSubtitles:"자막",videoNoSubtitles:"자막 없음",videoPip:"작은 화면 (PiP)",videoResumePrompt:"이전 시청 위치가 있습니다:",videoResumeBtn:"이어보기",videoRestartBtn:"처음부터",videoTransmuxNote:"브라우저가 이 형식을 바로 재생하지 못하면 ffmpeg 실시간 변환을 시도하거나 파일을 내려받을 수 있습니다.",videoTransmuxTry:"실시간 변환(transmux) 재생 시도",devicesTitle:"기기 및 연결 관리",hostCapabilities:"호스트 기능 및 백엔드",hwEncoders:"하드웨어 인코더",noHwEncoders:"소프트웨어 (OpenH264)",liveViewers:"실시간 연결된 뷰어",noLiveViewers:"현재 연결된 원격 뷰어가 없습니다.",arbitrationPolicy:"입력 제어 정책",policyShared:"공유 제어 (Shared)",policySingleLock:"단독 제어권 (Single Lock)",policyHostPriority:"호스트 우선 (Host Priority)",grantLock:"제어권 부여",makeController:"제어 허용",makeViewOnly:"보기 전용",kickViewer:"연결 끊기",kickViewerConfirm:"이 뷰어 세션을 강제로 종료하시겠습니까?",lanHosts:"같은 네트워크(LAN) 기기",scanLan:"새로고침",noLanHosts:"검색된 LAN 호스트가 없습니다.",pendingApprovals:"승인 대기 중인 요청",approve:"승인",deny:"거부",trustedDevices:"등록된 신뢰 기기",revoke:"권한 해제",rotateCode:"새 10자리 코드 발급",currentCode:"현재 연결 코드",settingsTitle:"설정",language:"언어",theme:"테마",themeAuto:"시스템 자동",themeDark:"다크",themeLight:"라이트",trackpadSpeed:"트랙패드 감도",defaultQuality:"기본 화질",hanYeongKey:"한/영 전환 키 동작",hostPermissions:"호스트 접근 권한",permRemote:"원격 화면 · 입력 허용",permFiles:"파일 탐색 · 스트리밍 허용",permWrite:"파일 업로드 · 수정 · 삭제 허용",permClipboard:"클립보드 동기화 허용",permAudio:"시스템 오디오 전송 허용",saved:"저장됨",copyCode:"코드 복사",copied:"클립보드에 복사되었습니다",codeRotated:"새 10자리 연결 코드가 발급되었습니다",themeAutoDesc:"시스템 설정에 맞춰 자동 전환",themeDarkDesc:"깊은 옵시디언 다크 스튜디오",themeLightDesc:"깔끔한 스튜디오 라이트 테마",permRemoteDesc:"원격 화면 스트리밍 및 마우스·키보드 입력 제어",permFilesDesc:"공유 폴더 탐색, 미리보기 및 파일 다운로드",permWriteDesc:"파일 업로드, 새 폴더 생성, 이름 변경 및 삭제",permClipboardDesc:"호스트와 뷰어 간 양방향 텍스트 클립보드 동기화",permAudioDesc:"호스트 시스템 오디오를 실시간으로 전송",dropFilesHere:"여기에 파일을 놓아 바로 업로드하세요",monitorMap:"모니터 배치 지도",fpsHistory:"FPS 추이",rttHistory:"RTT 지연 (ms)",displaySwitched:"모니터 전환됨",clipboardSynced:"클립보드가 동기화되었습니다",reconnecting:"스트림 다시 연결 중...",fileRenamed:"이름이 변경되었습니다",fileDeleted:"항목이 삭제되었습니다",folderCreated:"새 폴더가 생성되었습니다",uploadComplete:"업로드 완료",uploadFailed:"업로드 실패",policyUpdated:"입력 제어 정책이 변경되었습니다",roleUpdated:"뷰어 권한이 변경되었습니다",viewerKicked:"뷰어 연결이 해제되었습니다",folderPinned:"즐겨찾기에 추가되었습니다",studioBadge:"Studio Edition"},Ot={appName:"Link Anything",tagline:"Open-source cross-platform remote desktop, files & video streaming",pairTitle:"Connect to Host",pairSubtitle:"Enter the 10-digit pairing code shown on the host terminal.",pairingCode:"10-digit Pairing Code",pairingPlaceholder:"12345-67890",deviceName:"This Device Name",deviceNamePlaceholder:"e.g. My iPhone / Laptop",connectBtn:"Connect",waitingApproval:"Waiting for host approval...",relayConnectTitle:"Connect via Relay (WAN)",relayUrl:"Relay WebSocket URL",relayCode:"Relay 10-digit Code",connectRelayBtn:"Connect via Relay",tabRemote:"Remote",tabFiles:"Files",tabVideo:"Videos",tabDevices:"Devices",tabSettings:"Settings",disconnect:"Disconnect",connectedTo:"Connected",statusConnecting:"Connecting...",statusConnected:"Connected",statusFallback:"WS Stream",statusDisconnected:"Disconnected",reconnect:"Reconnect",displayLabel:"Display",refreshDisplays:"Refresh displays",transportAuto:"Auto Transport",transportWebrtc:"WebRTC H.264",transportWsH264:"WS H.264 (WebCodecs)",transportWsH264SecureNote:"WS H.264 (HTTPS only)",transportWsTile:"WS Tile Delta",transportWsMjpeg:"WS MJPEG",qualityAuto:"Quality: Auto (1080p60)",qualityCrisp:"Quality: Crisp (4K60)",qualityBalanced:"Quality: Balanced (1600p30)",qualityLow:"Quality: Low (20fps)",modeTrackpad:"Trackpad",modeDirect:"Direct Touch",modeMouse:"Desktop Mouse",imeToggle:"한/영",keyboardBtn:"Keyboard",clipboardBtn:"Clipboard",audioOn:"Audio On",audioOff:"Audio Off",fullscreen:"Fullscreen",exitFullscreen:"Exit Fullscreen",pinHud:"Pin HUD",unpinHud:"Unpin HUD",controlsBtn:"Controls",diagnosticsTitle:"Stream Diagnostics",diagTransport:"Transport",diagCodec:"Codec",diagEncoder:"Encoder",diagCapture:"Capture",diagResolution:"Resolution / FPS",diagBitrate:"Bitrate",diagRtt:"RTT",diagDropped:"Dropped Frames",diagEncodeMs:"Encode Time",roleController:"Controller",roleViewOnly:"View-Only",inputLockYou:"Input Lock Held",inputLockOther:"Locked by Another Viewer",inputHostPriority:"Host Priority Active",requestControl:"Request Control",releaseControl:"Release Control",remoteDisabled:"Remote desktop control is disabled in host settings.",trackpadHint:"1-finger move · Tap click · 2-finger tap right-click · 2-finger scroll · Long-press drag · Pinch zoom · F11 / Ctrl+Alt+F fullscreen",clipboardTitle:"Clipboard Sync",clipboardFetch:"Fetch from Host",clipboardSend:"Send to Host",clipboardPlaceholder:"Enter text to send to host...",shortcutAdd:"+ Shortcut",shortcutModalTitle:"Add Custom Shortcut",shortcutCustomPrompt:"Shortcut combo (e.g. Ctrl+Shift+T or Alt+F4)",shortcutPlaceholder:"Ctrl+Shift+T",filesTitle:"File Explorer",filesDisabled:"File browsing is disabled in host settings.",searchFiles:"Filter current folder...",sortName:"Name",sortSize:"Size",sortTime:"Modified",favorites:"Favorites",pinFolder:"Pin Current Folder",uploadBtn:"Upload",newFolderBtn:"New Folder",newFolderTitle:"Create New Folder",newFolderPrompt:"Folder name",renameTitle:"Rename Item",renamePrompt:"New name",deleteTitle:"Delete Item",deleteConfirm:"Are you sure you want to delete this item?",download:"Download",preview:"Preview",rename:"Rename",delete:"Delete",close:"Close",confirm:"Confirm",cancel:"Cancel",emptyFolder:"Folder is empty.",videoTitle:"Video Library",videoEmpty:"No video files found in shared roots.",videoSubtitles:"Subtitles",videoNoSubtitles:"No subtitles",videoPip:"Picture-in-Picture",videoResumePrompt:"Saved playback position:",videoResumeBtn:"Resume",videoRestartBtn:"Start Over",videoTransmuxNote:"If this container is not natively playable by your browser, try on-the-fly ffmpeg transmuxing or download the file.",videoTransmuxTry:"Try Live Transmux",devicesTitle:"Devices & Connections",hostCapabilities:"Host Capabilities",hwEncoders:"HW Encoders",noHwEncoders:"Software (OpenH264)",liveViewers:"Live Connected Viewers",noLiveViewers:"No active remote viewers connected.",arbitrationPolicy:"Input Arbitration Policy",policyShared:"Shared Control",policySingleLock:"Single Lock",policyHostPriority:"Host Priority",grantLock:"Grant Lock",makeController:"Controller",makeViewOnly:"View-Only",kickViewer:"Kick",kickViewerConfirm:"Disconnect this active viewer session?",lanHosts:"LAN Discovered Hosts",scanLan:"Refresh",noLanHosts:"No peer hosts discovered on LAN.",pendingApprovals:"Pending Approvals",approve:"Approve",deny:"Deny",trustedDevices:"Trusted Devices",revoke:"Revoke",rotateCode:"Rotate 10-digit Code",currentCode:"Current Pairing Code",settingsTitle:"Settings",language:"Language",theme:"Theme",themeAuto:"Auto",themeDark:"Dark",themeLight:"Light",trackpadSpeed:"Trackpad Sensitivity",defaultQuality:"Default Quality",hanYeongKey:"Han/Yeong Key Action",hostPermissions:"Host Permissions",permRemote:"Allow Remote Screen & Input",permFiles:"Allow File Browsing & Streaming",permWrite:"Allow File Upload, Rename & Delete",permClipboard:"Allow Clipboard Sync",permAudio:"Allow System Audio Streaming",saved:"Saved",copyCode:"Copy Code",copied:"Copied to clipboard",codeRotated:"New 10-digit pairing code generated",themeAutoDesc:"Follows your OS appearance automatically",themeDarkDesc:"Deep obsidian dark studio workspace",themeLightDesc:"Crisp studio light workspace",permRemoteDesc:"Screen streaming and remote mouse/keyboard input",permFilesDesc:"Browse shared folders, preview & download files",permWriteDesc:"Upload files, create folders, rename & delete items",permClipboardDesc:"Two-way text clipboard sync with the host",permAudioDesc:"Stream host system audio in real time",dropFilesHere:"Drop files here to upload immediately",monitorMap:"Monitor Topology",fpsHistory:"FPS History",rttHistory:"RTT Latency (ms)",displaySwitched:"Switched display",clipboardSynced:"Clipboard synced",reconnecting:"Reconnecting stream...",fileRenamed:"Item renamed",fileDeleted:"Item deleted",folderCreated:"Folder created",uploadComplete:"Upload complete",uploadFailed:"Upload failed",policyUpdated:"Arbitration policy updated",roleUpdated:"Viewer role updated",viewerKicked:"Viewer disconnected",folderPinned:"Pinned to favorites",studioBadge:"Studio Edition"};function zt(){const i=localStorage.getItem("link_lang");return i==="ko"||i==="en"?i:navigator.language.toLowerCase().startsWith("ko")?"ko":"en"}function kt(i){localStorage.setItem("link_lang",i)}function oe(i){return i==="ko"?Vt:Ot}const ft={monitor:'<rect x="2" y="3" width="20" height="14" rx="2"/><line x1="8" y1="21" x2="16" y2="21"/><line x1="12" y1="17" x2="12" y2="21"/>',"multi-monitor":'<rect x="2" y="4" width="13" height="10" rx="1.5"/><path d="M5 18h7"/><path d="M8.5 14v4"/><path d="M15 7h5a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2h-5"/><path d="M17.5 18v3"/><path d="M15.5 21h4"/>',server:'<rect x="2" y="2" width="20" height="8" rx="2"/><rect x="2" y="14" width="20" height="8" rx="2"/><line x1="6" y1="6" x2="6.01" y2="6"/><line x1="6" y1="18" x2="6.01" y2="18"/>',folder:'<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>',file:'<path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/>',video:'<rect x="2" y="5" width="15" height="14" rx="2"/><path d="m17 10 5-3v10l-5-3Z"/>',image:'<rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/>',code:'<polyline points="16 18 22 12 16 6"/><polyline points="8 6 2 12 8 18"/>',archive:'<rect x="2" y="3" width="20" height="5" rx="1"/><path d="M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8"/><path d="M10 12h4"/>',users:'<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/>',settings:'<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9c.26.6.85 1 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1Z"/>',shield:'<path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10Z"/>',lock:'<rect x="3" y="11" width="18" height="11" rx="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>',unlock:'<rect x="3" y="11" width="18" height="11" rx="2"/><path d="M7 11V7a5 5 0 0 1 9.9-1"/>',key:'<circle cx="7.5" cy="15.5" r="5.5"/><path d="m21 2-9.6 9.6"/><path d="m15.5 7.5 3 3L22 7l-3-3"/>',copy:'<rect x="9" y="9" width="13" height="13" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>',check:'<polyline points="20 6 9 17 4 12"/>',refresh:'<path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16"/><path d="M16 16h5v5"/>',search:'<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>',plus:'<line x1="12" y1="5" x2="12" y2="19"/><line x1="5" y1="12" x2="19" y2="12"/>',trash:'<path d="M3 6h18"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/>',edit:'<path d="M17 3a2.85 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z"/>',download:'<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/>',upload:'<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" y1="3" x2="12" y2="15"/>',"chevron-right":'<polyline points="9 18 15 12 9 6"/>',"arrow-up":'<line x1="12" y1="19" x2="12" y2="5"/><polyline points="5 12 12 5 19 12"/>',maximize:'<polyline points="15 3 21 3 21 9"/><polyline points="9 21 3 21 3 15"/><line x1="21" y1="3" x2="14" y2="10"/><line x1="3" y1="21" x2="10" y2="14"/>',minimize:'<polyline points="4 14 10 14 10 20"/><polyline points="20 10 14 10 14 4"/><line x1="14" y1="10" x2="21" y2="3"/><line x1="3" y1="21" x2="10" y2="14"/>',pin:'<line x1="12" y1="17" x2="12" y2="22"/><path d="M5 17h14v-1.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V6h1a2 2 0 0 0 0-4H8a2 2 0 0 0 0 4h1v4.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24Z"/>',keyboard:'<rect x="2" y="4" width="20" height="16" rx="2"/><path d="M6 8h.01"/><path d="M10 8h.01"/><path d="M14 8h.01"/><path d="M18 8h.01"/><path d="M8 12h.01"/><path d="M12 12h.01"/><path d="M16 12h.01"/><path d="M7 16h10"/>',clipboard:'<rect x="8" y="2" width="8" height="4" rx="1"/><path d="M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2"/>',volume:'<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/>',"volume-x":'<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><line x1="22" y1="9" x2="16" y2="15"/><line x1="16" y1="9" x2="22" y2="15"/>',sliders:'<line x1="4" y1="21" x2="4" y2="14"/><line x1="4" y1="10" x2="4" y2="3"/><line x1="12" y1="21" x2="12" y2="12"/><line x1="12" y1="8" x2="12" y2="3"/><line x1="20" y1="21" x2="20" y2="16"/><line x1="20" y1="12" x2="20" y2="3"/><line x1="1" y1="14" x2="7" y2="14"/><line x1="9" y1="8" x2="15" y2="8"/><line x1="17" y1="16" x2="23" y2="16"/>',power:'<path d="M18.36 6.64a9 9 0 1 1-12.73 0"/><line x1="12" y1="2" x2="12" y2="12"/>',sun:'<circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="m17.66 17.66 1.41 1.41"/><path d="M2 12h2"/><path d="M20 12h2"/><path d="m6.34 17.66-1.41 1.41"/><path d="m19.07 4.93-1.41 1.41"/>',moon:'<path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"/>',globe:'<circle cx="12" cy="12" r="10"/><line x1="2" y1="12" x2="22" y2="12"/><path d="M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10Z"/>',wifi:'<path d="M5 12.55a11 11 0 0 1 14.08 0"/><path d="M1.42 9a16 16 0 0 1 21.16 0"/><path d="M8.53 16.11a6 6 0 0 1 6.95 0"/><line x1="12" y1="20" x2="12.01" y2="20"/>',star:'<polygon points="12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26 12 2"/>',x:'<line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/>',alert:'<path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3Z"/><line x1="12" y1="9" x2="12" y2="13"/><line x1="12" y1="17" x2="12.01" y2="17"/>',info:'<circle cx="12" cy="12" r="10"/><line x1="12" y1="16" x2="12" y2="12"/><line x1="12" y1="8" x2="12.01" y2="8"/>',play:'<polygon points="6 3 20 12 6 21 6 3"/>',pip:'<rect x="2" y="4" width="20" height="16" rx="2"/><rect x="12" y="11" width="7" height="6" rx="1"/>',"external-link":'<path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/><polyline points="15 3 21 3 21 9"/><line x1="10" y1="14" x2="21" y2="3"/>',windows:'<rect x="3" y="3" width="8" height="8" rx="1"/><rect x="13" y="3" width="8" height="8" rx="1"/><rect x="3" y="13" width="8" height="8" rx="1"/><rect x="13" y="13" width="8" height="8" rx="1"/>',linux:'<circle cx="12" cy="8" r="4"/><path d="M6 20c0-3.3 2.7-6 6-6s6 2.7 6 6"/><path d="M9 19h6"/>',apple:'<path d="M12 20.94c1.5 0 2.75 1.06 4 1.06 3 0 6-8 6-12.22A4.91 4.91 0 0 0 17 5c-2.22 0-4 1.44-5 2-1-.56-2.78-2-5-2a4.9 4.9 0 0 0-5 4.78C2 14 5 22 8 22c1.25 0 2.5-1.06 4-1.06Z"/><path d="M10 2c1 .5 2 2 2 5"/>'};function c(i,t=16,o=""){const e=ft[i]??ft.info;return`<svg${o?` class="ui-icon ${o}"`:' class="ui-icon"'} width="${t}" height="${t}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${e}</svg>`}function Se(i,t=16){const o=(i||"").toLowerCase();return o.includes("win")?c("windows",t):o.includes("mac")||o.includes("darwin")||o.includes("ios")?c("apple",t):o.includes("linux")||o.includes("ubuntu")||o.includes("debian")?c("linux",t):c("server",t)}const Kt={info:"info",success:"check",warn:"alert",error:"alert"};function jt(){let i=document.getElementById("toast-root");return i||(i=document.createElement("div"),i.id="toast-root",i.className="toast-stack",i.setAttribute("aria-live","polite"),i.setAttribute("aria-atomic","false"),document.body.appendChild(i)),i}function A(i,t="info"){const o=jt(),e=document.createElement("div");for(e.className=`toast-item toast-${t}`,e.setAttribute("role","status"),e.innerHTML=`
    <span class="toast-icon">${c(Kt[t],16)}</span>
    <span class="toast-msg">${s(i)}</span>
  `,o.appendChild(e);o.children.length>4;)o.firstElementChild?.remove();requestAnimationFrame(()=>{e.classList.add("is-shown")}),window.setTimeout(()=>{e.classList.remove("is-shown"),e.classList.add("is-leaving"),window.setTimeout(()=>e.remove(),260)},3500)}function Ke(i,t){return new Promise(o=>{const e=document.activeElement;i.innerHTML=`
      <div class="modal-backdrop" role="presentation">
        <div class="modal modal-sm" role="dialog" aria-modal="true" aria-labelledby="dlg-title">
          <div class="row" style="justify-content:space-between;margin-bottom:14px">
            <strong id="dlg-title" style="font-size:15px">${s(t.title)}</strong>
            <button type="button" class="btn sm icon-btn" id="dlg-x" aria-label="${s(t.cancelLabel)}">${c("x",15)}</button>
          </div>
          <form id="dlg-form">
            <div class="field">
              ${t.label?`<label for="dlg-input">${s(t.label)}</label>`:""}
              <input type="text" id="dlg-input" value="${s(t.initialValue||"")}" placeholder="${s(t.placeholder||"")}" autocomplete="off">
            </div>
            <div class="row" style="justify-content:flex-end;margin-top:14px">
              <button type="button" class="btn" id="dlg-cancel">${s(t.cancelLabel)}</button>
              <button type="submit" class="btn primary">${s(t.confirmLabel)}</button>
            </div>
          </form>
        </div>
      </div>
    `;const a=i.querySelector("#dlg-input"),l=i.querySelector("#dlg-form"),r=i.querySelector(".modal-backdrop"),d=b=>{window.removeEventListener("keydown",p,!0),i.innerHTML="",e?.focus?.(),o(b)},p=b=>{b.key==="Escape"&&(b.preventDefault(),b.stopPropagation(),d(null))};window.addEventListener("keydown",p,!0),r.onclick=b=>{b.target===r&&d(null)},i.querySelector("#dlg-x").onclick=()=>d(null),i.querySelector("#dlg-cancel").onclick=()=>d(null),l.onsubmit=b=>{b.preventDefault();const h=a.value.trim();d(h||null)},requestAnimationFrame(()=>{a.focus(),a.select()})})}function xt(i,t){return new Promise(o=>{const e=document.activeElement;i.innerHTML=`
      <div class="modal-backdrop" role="presentation">
        <div class="modal modal-sm" role="dialog" aria-modal="true" aria-labelledby="cdlg-title">
          <div class="row" style="justify-content:space-between;margin-bottom:12px">
            <strong id="cdlg-title" style="font-size:15px">${s(t.title)}</strong>
            <button type="button" class="btn sm icon-btn" id="cdlg-x" aria-label="${s(t.cancelLabel)}">${c("x",15)}</button>
          </div>
          <p style="margin:0 0 16px;font-size:14px;color:var(--muted);line-height:1.5">${s(t.message)}</p>
          <div class="row" style="justify-content:flex-end">
            <button type="button" class="btn" id="cdlg-cancel">${s(t.cancelLabel)}</button>
            <button type="button" class="btn ${t.danger?"danger":"primary"}" id="cdlg-ok">${s(t.confirmLabel)}</button>
          </div>
        </div>
      </div>
    `;const a=i.querySelector(".modal-backdrop"),l=i.querySelector("#cdlg-ok"),r=p=>{window.removeEventListener("keydown",d,!0),i.innerHTML="",e?.focus?.(),o(p)},d=p=>{p.key==="Escape"&&(p.preventDefault(),p.stopPropagation(),r(!1))};window.addEventListener("keydown",d,!0),a.onclick=p=>{p.target===a&&r(!1)},i.querySelector("#cdlg-x").onclick=()=>r(!1),i.querySelector("#cdlg-cancel").onclick=()=>r(!1),l.onclick=()=>r(!0),requestAnimationFrame(()=>l.focus())})}function Oe(i){return(i||"•••••-•••••").split("").map(o=>o==="-"?'<span class="otp-sep">-</span>':`<span class="otp-tile">${s(o)}</span>`).join("")}function Gt(i,t,o){const e=oe(o);let a=!1,l="",r="shared";const d=t.capabilities.hw_encoders&&t.capabilities.hw_encoders.length>0?t.capabilities.hw_encoders.map(T=>`<span class="badge ok">${s(T)}</span>`).join(""):`<span class="badge">${s(e.noHwEncoders)}</span>`;i.innerHTML=`
    <div class="grid-2">
      <div class="card">
        <div class="card-title-row">
          <h2 class="card-title">${Se(t.os,18)} ${s(e.hostCapabilities)}</h2>
          <span class="badge ok">v${s(t.version)}</span>
        </div>
        <div class="row" style="margin-bottom:6px">
          <strong style="font-size:15px">${s(t.name)}</strong>
          <span class="badge">${s(t.os)}</span>
        </div>
        <div class="kpi-grid">
          <div class="kpi-tile">
            <span class="kpi-label">Capture</span>
            <span class="kpi-value" title="${s(t.capabilities.capture_backend)}">${s(t.capabilities.capture_backend)}</span>
          </div>
          <div class="kpi-tile">
            <span class="kpi-label">Input</span>
            <span class="kpi-value" title="${s(t.capabilities.input_backend)}">${s(t.capabilities.input_backend)}</span>
          </div>
          <div class="kpi-tile">
            <span class="kpi-label">Audio</span>
            <span class="kpi-value">${t.capabilities.audio_available?"Ready":"N/A"}</span>
          </div>
          <div class="kpi-tile">
            <span class="kpi-label">FFmpeg</span>
            <span class="kpi-value">${t.capabilities.ffmpeg_available?"Available":"Missing"}</span>
          </div>
        </div>
        <div style="margin:12px 0">
          <div style="font-size:11.5px;font-weight:600;color:var(--muted);margin-bottom:6px;text-transform:uppercase;letter-spacing:0.04em">${s(e.hwEncoders)}</div>
          <div class="row">${d}</div>
        </div>
        <div style="margin-top:16px;padding-top:14px;border-top:1px solid var(--border)">
          <div style="font-size:11.5px;font-weight:600;color:var(--muted);margin-bottom:8px;display:flex;align-items:center;gap:5px">
            ${c("key",13)} ${s(e.currentCode)}
          </div>
          <div class="row" style="justify-content:space-between;gap:10px">
            <div class="otp-tiles" id="d-code">${Oe("")}</div>
            <div class="row" style="gap:6px">
              <button type="button" class="btn sm" id="d-copy">${c("copy",13)} ${s(e.copyCode)}</button>
              <button type="button" class="btn sm" id="d-rotate">${c("refresh",13)} ${s(e.rotateCode)}</button>
            </div>
          </div>
        </div>
      </div>

      <div class="card">
        <div class="card-title-row" style="flex-wrap:wrap">
          <h2 class="card-title">${c("users",18)} ${s(e.liveViewers)}</h2>
          <div class="segmented" id="d-policy-seg" role="group" aria-label="${s(e.arbitrationPolicy)}">
            <button type="button" data-policy="shared" class="active">${s(e.policyShared.split(" (")[0])}</button>
            <button type="button" data-policy="single_lock">${s(e.policySingleLock.split(" (")[0])}</button>
            <button type="button" data-policy="host_priority">${s(e.policyHostPriority.split(" (")[0])}</button>
          </div>
        </div>
        <div id="d-session-meta" class="row" style="margin-bottom:12px;font-size:12px;color:var(--muted)"></div>
        <div id="d-viewers"></div>
      </div>

      <div class="card">
        <div class="card-title-row">
          <h2 class="card-title">${c("wifi",18)} ${s(e.lanHosts)}</h2>
          <button type="button" class="btn sm" id="d-scan">${c("refresh",13)} ${s(e.scanLan)}</button>
        </div>
        <div id="d-lan-list"></div>
      </div>

      <div class="card">
        <div class="card-title-row">
          <h2 class="card-title">${c("alert",18)} ${s(e.pendingApprovals)}</h2>
        </div>
        <div id="d-pending"></div>
      </div>

      <div class="card">
        <div class="card-title-row">
          <h2 class="card-title">${c("shield",18)} ${s(e.trustedDevices)}</h2>
        </div>
        <div id="d-trusted"></div>
      </div>
    </div>
    <div id="d-modal"></div>
  `;const p=i.querySelector("#d-code"),b=i.querySelector("#d-policy-seg"),h=i.querySelector("#d-session-meta"),x=i.querySelector("#d-viewers"),y=i.querySelector("#d-lan-list"),v=i.querySelector("#d-pending"),_=i.querySelector("#d-trusted"),S=i.querySelector("#d-modal"),u=T=>{r=T,b.querySelectorAll("[data-policy]").forEach($=>{$.classList.toggle("active",$.dataset.policy===T)})};b.querySelectorAll("[data-policy]").forEach(T=>{T.onclick=async()=>{const $=T.dataset.policy||"shared";$!==r&&(u($),await Ut($).catch(()=>{}),A(e.policyUpdated,"info"),I())}});const E=T=>{if(u(T.policy),h.innerHTML=`
      <span class="badge">${s(T.encoder_backend||"-")}</span>
      <span class="badge">${s(T.capture_backend||"-")}</span>
      <span class="badge ok">${T.viewers.length} active</span>
    `,T.viewers.length===0){x.innerHTML=`<p style="color:var(--muted);font-size:13px;margin:6px 0">${s(e.noLiveViewers)}</p>`;return}x.innerHTML=T.viewers.map($=>{const M=$.role==="view_only",z=M?"controller":"view_only",k=$.rtt_ms!=null?`${$.rtt_ms} ms`:"-",se=T.policy==="single_lock"&&!$.has_input_lock;return`
          <div class="viewer-row">
            <div class="viewer-info">
              <div class="row" style="gap:6px">
                ${Se($.os,15)}
                <strong>${s($.device_name)}</strong>
                <span class="badge">${s($.transport)}</span>
                <span class="badge ${M?"warn":"ok"}">${s(M?e.roleViewOnly:e.roleController)}</span>
                ${$.has_input_lock&&T.policy==="single_lock"?`<span class="badge ok">${c("lock",11)} ${s(e.inputLockYou)}</span>`:""}
              </div>
              <div style="font-size:12px;color:var(--muted);margin-top:5px">
                Display: ${s($.display_id)} · ${Math.round($.fps)} fps · ${$.bitrate_kbps} kbps · RTT ${s(k)} · Drop ${$.dropped_frames}
              </div>
            </div>
            <div class="row" style="gap:6px">
              <button type="button" class="btn sm" data-role-sid="${s($.session_id)}" data-next-role="${z}">
                ${c(M?"unlock":"lock",13)} ${s(M?e.makeController:e.makeViewOnly)}
              </button>
              ${se?`<button type="button" class="btn sm primary" data-lock-sid="${s($.session_id)}">${c("key",13)} ${s(e.grantLock)}</button>`:""}
              <button type="button" class="btn sm danger" data-kick-sid="${s($.session_id)}" data-kick-name="${s($.device_name)}">${c("x",13)} ${s(e.kickViewer)}</button>
            </div>
          </div>
        `}).join(""),x.querySelectorAll("[data-role-sid]").forEach($=>{$.onclick=async()=>{const M=$.dataset.roleSid||"",z=$.dataset.nextRole||"controller";await mt(M,z).catch(()=>{}),A(e.roleUpdated,"info"),I()}}),x.querySelectorAll("[data-lock-sid]").forEach($=>{$.onclick=async()=>{const M=$.dataset.lockSid||"";await mt(M,"controller",!0).catch(()=>{}),A(e.roleUpdated,"success"),I()}}),x.querySelectorAll("[data-kick-sid]").forEach($=>{$.onclick=async()=>{const M=$.dataset.kickSid||"",z=$.dataset.kickName||M;await xt(S,{title:e.kickViewer,message:`${e.kickViewerConfirm} (${z})`,confirmLabel:e.kickViewer,cancelLabel:e.cancel,danger:!0})&&(await Nt(M).catch(()=>{}),A(e.viewerKicked,"warn"),I())}})},I=async()=>{if(!a)try{const T=await Bt();a||E(T)}catch{}},P=async()=>{const[T,$,M,z]=await Promise.all([q("/api/devices/code").catch(()=>({code:""})),q("/api/discovery/lan").catch(()=>[]),q("/api/devices/pending").catch(()=>[]),q("/api/devices").catch(()=>[])]);a||(T.code&&(l=T.code,p.innerHTML=Oe(T.code)),y.innerHTML=$.length===0?`<p style="color:var(--muted);font-size:13px">${s(e.noLanHosts)}</p>`:$.map(k=>{const se=k.tls?"https":"http",ie=k.addresses[0]||"localhost",J=`${se}://${ie}:${k.port}`;return`<div class="lan-host-card">
                <div style="min-width:0">
                  <div class="row" style="gap:6px">${Se(k.os,15)}<strong>${s(k.name)}</strong><span class="badge">${s(k.os)}</span></div>
                  <div style="font-size:12px;color:var(--muted);margin-top:3px">${s(J)}</div>
                </div>
                <a class="btn sm primary" href="${s(J)}" target="_blank" rel="noopener" style="text-decoration:none">${c("external-link",13)} ${s(e.connectBtn)}</a>
              </div>`}).join(""),v.innerHTML=M.length===0?'<p style="color:var(--muted);font-size:13px">-</p>':M.map(k=>`<div class="pending-card">
                <div>
                  <div class="row" style="gap:6px">${Se(k.os,15)}<strong>${s(k.device_name)}</strong><span class="badge warn">${s(k.os)}</span></div>
                  <div style="font-size:12px;color:var(--muted);margin-top:3px">${s(k.remote_addr)}</div>
                </div>
                <div class="row">
                  <button type="button" class="btn sm primary" data-app="${s(k.request_id)}">${c("check",13)} ${s(e.approve)}</button>
                  <button type="button" class="btn sm danger" data-deny="${s(k.request_id)}">${c("x",13)} ${s(e.deny)}</button>
                </div>
              </div>`).join(""),v.querySelectorAll("[data-app]").forEach(k=>{k.onclick=async()=>{await q("/api/devices/approve",{method:"POST",body:JSON.stringify({request_id:k.dataset.app,approved:!0})}),A(e.approve,"success"),P()}}),v.querySelectorAll("[data-deny]").forEach(k=>{k.onclick=async()=>{await q("/api/devices/approve",{method:"POST",body:JSON.stringify({request_id:k.dataset.deny,approved:!1})}),A(e.deny,"warn"),P()}}),_.innerHTML=z.length===0?'<p style="color:var(--muted);font-size:13px">-</p>':z.map(k=>`<div class="lan-host-card">
                <div style="min-width:0">
                  <div class="row" style="gap:6px">${Se(k.os,15)}<strong>${s(k.name)}</strong><span class="badge">${s(k.os)}</span></div>
                  <div style="font-size:11px;color:var(--muted);margin-top:3px;font-family:monospace">${s(k.device_id)}</div>
                </div>
                <button type="button" class="btn sm danger" data-rev="${s(k.device_id)}">${c("trash",13)} ${s(e.revoke)}</button>
              </div>`).join(""),_.querySelectorAll("[data-rev]").forEach(k=>{k.onclick=async()=>{await q(`/api/devices/${encodeURIComponent(k.dataset.rev||"")}`,{method:"DELETE"}),A(e.revoke,"warn"),P()}}))};i.querySelector("#d-copy").onclick=()=>{l&&navigator.clipboard?.writeText(l).then(()=>A(e.copied,"success"),()=>A(l,"info"))},i.querySelector("#d-scan").onclick=()=>{P(),I()},i.querySelector("#d-rotate").onclick=async()=>{const T=await q("/api/devices/rotate-code",{method:"POST"});l=T.code,p.innerHTML=Oe(T.code),A(e.codeRotated,"success")},P(),I();const W=window.setInterval(I,2e3);return()=>{a=!0,window.clearInterval(W)}}function bt(i){if(i.is_dir)return`<span class="file-icon-folder">${c("folder",16)}</span>`;if(i.is_video)return`<span class="file-icon-video">${c("video",16)}</span>`;if(i.is_image)return`<span class="file-icon-image">${c("image",16)}</span>`;const t=i.name.toLowerCase();return/\.(zip|tar|gz|bz2|xz|7z|rar)$/.test(t)?`<span class="file-icon-archive">${c("archive",16)}</span>`:i.is_text||/\.(ts|tsx|js|jsx|rs|py|json|toml|yaml|yml|md|sh|css|html)$/.test(t)?`<span class="file-icon-code">${c("code",16)}</span>`:`<span class="file-icon-default">${c("file",16)}</span>`}function Jt(i,t,o){const e=oe(o);if(!t.permissions.allow_files)return i.innerHTML=`<div class="card"><p>${s(e.filesDisabled)}</p></div>`,()=>{};let a="",l="name",r="",d=[],p=[];i.innerHTML=`
    <div class="card" id="files-card">
      <div class="drop-overlay">
        ${c("upload",34)}
        <span>${s(e.dropFilesHere)}</span>
      </div>
      <div class="row files-header" style="justify-content:space-between;margin-bottom:14px">
        <h2 class="card-title">${c("folder",18)} ${s(e.filesTitle)}</h2>
        <div class="row files-actions">
          <button type="button" class="btn sm" id="f-pin">${c("star",14)} ${s(e.pinFolder)}</button>
          <button type="button" class="btn sm" id="f-mkdir" style="display:none">${c("plus",14)} ${s(e.newFolderBtn)}</button>
          <label class="btn sm primary" id="f-upload-lbl" style="display:none;cursor:pointer">
            ${c("upload",14)} ${s(e.uploadBtn)}
            <input type="file" id="f-upload-input" multiple hidden>
          </label>
        </div>
      </div>
      <div class="row" id="f-roots" style="margin-bottom:8px"></div>
      <div class="row" id="f-favs" style="margin-bottom:10px"></div>
      <div class="breadcrumbs" id="f-breadcrumbs"></div>
      <div class="row files-filter-row" style="margin-bottom:12px">
        <input type="search" id="f-search" placeholder="${s(e.searchFiles)}" style="flex:1;min-width:160px">
        <select id="f-sort" style="width:auto">
          <option value="name">${s(e.sortName)}</option>
          <option value="size">${s(e.sortSize)}</option>
          <option value="mtime">${s(e.sortTime)}</option>
        </select>
      </div>
      <div id="f-upload-progress" style="display:none;margin-bottom:12px">
        <div class="row" style="justify-content:space-between;font-size:12px;color:var(--accent-2)">
          <span id="f-upload-text"></span>
          <strong id="f-upload-pct">0%</strong>
        </div>
        <div class="upload-bar-wrap"><div class="upload-bar-fill" id="f-upload-fill" style="width:0%"></div></div>
      </div>
      <div class="file-table-wrap">
        <table class="file-table">
          <thead>
            <tr><th>Name</th><th class="col-size">Size</th><th>Actions</th></tr>
          </thead>
          <tbody id="f-tbody"></tbody>
        </table>
      </div>
    </div>
    <div id="f-modal"></div>
  `;const b=i.querySelector("#files-card"),h=i.querySelector("#f-roots"),x=i.querySelector("#f-favs"),y=i.querySelector("#f-breadcrumbs"),v=i.querySelector("#f-tbody"),_=i.querySelector("#f-search"),S=i.querySelector("#f-sort"),u=i.querySelector("#f-mkdir"),E=i.querySelector("#f-upload-lbl"),I=i.querySelector("#f-upload-input"),P=i.querySelector("#f-upload-progress"),W=i.querySelector("#f-upload-text"),T=i.querySelector("#f-upload-pct"),$=i.querySelector("#f-upload-fill"),M=i.querySelector("#f-modal"),z=async()=>{p=await q("/api/files/favorites").catch(()=>[]),x.innerHTML=p.length===0?"":`<span style="font-size:12px;color:var(--muted);display:inline-flex;align-items:center;gap:4px">${c("star",13)} ${s(e.favorites)}:</span>`+p.map(g=>`<button type="button" class="btn sm" data-fav="${s(g.path)}">${s(g.label)}</button>`).join(""),x.querySelectorAll("[data-fav]").forEach(g=>{g.onclick=()=>k(g.dataset.fav||"")})},k=async g=>{a=g;const Z=`/api/files/list?path=${encodeURIComponent(g)}&sort=${encodeURIComponent(l)}&q=${encodeURIComponent(r)}`,D=await q(Z);a=D.path,u.style.display=D.writable?"inline-flex":"none",E.style.display=D.writable?"inline-flex":"none";const U=d.filter(f=>D.path.startsWith(f)).sort((f,L)=>L.length-f.length)[0],B=(U||D.path).includes("\\")?"\\":"/",K=[];if(U){K.push({label:U,path:U});const f=D.path.slice(U.length).replace(/^[/\\]+/,"");let L=U;for(const H of f.split(/[/\\]+/).filter(Boolean))!L.endsWith("/")&&!L.endsWith("\\")&&(L+=B),L+=H,K.push({label:H,path:L})}else{const f=D.path.split(/[/\\]+/).filter(Boolean);K.push({label:B,path:B});let L="";for(const H of f)L=L?`${L}${B}${H}`:B==="/"?`/${H}`:H,K.push({label:H,path:L})}if(y.innerHTML=(D.parent?`<button type="button" class="btn sm icon-btn" data-nav="${s(D.parent)}" title="Up">${c("arrow-up",14)}</button>`:"")+K.map((f,L)=>`${L===0?"":`<span style="color:var(--muted);display:inline-flex">${c("chevron-right",14)}</span>`}<button type="button" class="btn sm" data-nav="${s(f.path)}">${s(f.label)}</button>`).join(""),y.querySelectorAll("[data-nav]").forEach(f=>{f.onclick=()=>k(f.dataset.nav||"/")}),D.entries.length===0){v.innerHTML=`<tr><td colspan="3" style="color:var(--muted);padding:18px 8px;text-align:center">${s(e.emptyFolder)}</td></tr>`;return}v.innerHTML=D.entries.map(f=>{const L=!f.is_dir&&(f.is_image||f.is_pdf||f.is_text),H=te(`/api/files/download?path=${encodeURIComponent(f.path)}&download=1`);return`
          <tr>
            <td class="file-name-cell">
              <a href="#" class="file-link" data-open="${s(f.path)}" data-dir="${f.is_dir?"1":"0"}">
                ${bt(f)}
                <span>${s(f.name)}</span>
              </a>
            </td>
            <td class="col-size" style="color:var(--muted);white-space:nowrap">${f.is_dir?"-":$t(f.size)}</td>
            <td>
              <div class="row file-row-actions">
                ${L?`<button type="button" class="btn sm" data-preview="${s(f.path)}">${c("search",13)} ${s(e.preview)}</button>`:""}
                ${f.is_dir?"":`<a class="btn sm" href="${s(H)}" download="${s(f.name)}" style="text-decoration:none">${c("download",13)} ${s(e.download)}</a>`}
                ${D.writable?`<button type="button" class="btn sm icon-btn" data-rename="${s(f.path)}" data-name="${s(f.name)}" title="${s(e.rename)}" aria-label="${s(e.rename)}">${c("edit",13)}</button><button type="button" class="btn sm icon-btn danger" data-del="${s(f.path)}" data-name="${s(f.name)}" title="${s(e.delete)}" aria-label="${s(e.delete)}">${c("trash",13)}</button>`:""}
              </div>
            </td>
          </tr>
        `}).join(""),v.querySelectorAll("[data-open]").forEach(f=>{f.onclick=L=>{L.preventDefault();const H=f.dataset.open||"";if(f.dataset.dir==="1")k(H);else{const Le=D.entries.find(ve=>ve.path===H);Le&&se(Le)}}}),v.querySelectorAll("[data-preview]").forEach(f=>{f.onclick=()=>{const L=D.entries.find(H=>H.path===f.dataset.preview);L&&se(L)}}),v.querySelectorAll("[data-rename]").forEach(f=>{f.onclick=async()=>{const L=f.dataset.rename||"",H=await Ke(M,{title:e.renameTitle,label:e.renamePrompt,initialValue:f.dataset.name||"",confirmLabel:e.confirm,cancelLabel:e.cancel});!H||!H.trim()||(await q("/api/files/rename",{method:"POST",body:JSON.stringify({path:L,new_name:H.trim()})}),A(e.fileRenamed,"success"),k(a))}}),v.querySelectorAll("[data-del]").forEach(f=>{f.onclick=async()=>{const L=f.dataset.name||"";await xt(M,{title:e.deleteTitle,message:L?`${e.deleteConfirm} (${L})`:e.deleteConfirm,confirmLabel:e.delete,cancelLabel:e.cancel,danger:!0})&&(await q(`/api/files/item?path=${encodeURIComponent(f.dataset.del||"")}`,{method:"DELETE"}),A(e.fileDeleted,"warn"),k(a))}})},se=async g=>{const Z=te(`/api/files/download?path=${encodeURIComponent(g.path)}`),D=te(`/api/files/download?path=${encodeURIComponent(g.path)}&download=1`);let U=`<p><a class="btn primary" href="${s(D)}" download="${s(g.name)}" style="text-decoration:none">${c("download",14)} ${s(e.download)}</a></p>`;if(g.is_image)U=`<img class="preview-media" src="${s(Z)}" alt="${s(g.name)}">`;else if(g.is_pdf)U=`<iframe src="${s(Z)}" style="width:100%;height:70dvh;border:none;border-radius:8px"></iframe>`;else if(g.is_text){const f=await q(`/api/files/download?path=${encodeURIComponent(g.path)}`);U=`<pre class="preview-text">${s(f.slice(0,64e3))}</pre>`}M.innerHTML=`
      <div class="modal-backdrop" role="presentation">
        <div class="modal" role="dialog" aria-modal="true" aria-labelledby="f-prev-title">
          <div class="row" style="justify-content:space-between;margin-bottom:14px">
            <strong id="f-prev-title" style="word-break:break-word;display:inline-flex;align-items:center;gap:8px">${bt(g)} ${s(g.name)}</strong>
            <div class="row" style="gap:6px">
              <a class="btn sm" href="${s(D)}" download="${s(g.name)}" style="text-decoration:none">${c("download",13)} ${s(e.download)}</a>
              <button type="button" class="btn sm icon-btn" id="f-modal-close" aria-label="${s(e.close)}">${c("x",15)}</button>
            </div>
          </div>
          ${U}
        </div>
      </div>
    `;const B=()=>{window.removeEventListener("keydown",K,!0),M.innerHTML=""},K=f=>{f.key==="Escape"&&(f.preventDefault(),B())};window.addEventListener("keydown",K,!0),M.querySelector(".modal-backdrop").onclick=f=>{f.target===f.currentTarget&&B()},M.querySelector("#f-modal-close").onclick=B},ie=g=>{if(!g||g.length===0)return;const Z=new FormData;for(const B of Array.from(g))Z.append("file",B,B.name);const D=new XMLHttpRequest;D.open("POST",`/api/files/upload?dir=${encodeURIComponent(a)}`);const U=Ee();U&&D.setRequestHeader("Authorization",`Bearer ${U}`),P.style.display="block",W.textContent=`${e.uploadBtn} (${g.length})`,T.textContent="0%",$.style.width="0%",D.upload.onprogress=B=>{if(B.lengthComputable){const K=Math.round(B.loaded/B.total*100);T.textContent=`${K}%`,$.style.width=`${K}%`}},D.onload=()=>{P.style.display="none",A(e.uploadComplete,"success"),k(a)},D.onerror=()=>{P.style.display="none",A(e.uploadFailed,"error")},D.send(Z)};I.onchange=()=>ie(I.files);let J=0;return b.ondragenter=g=>{g.preventDefault(),J++,b.classList.add("dropzone-active")},b.ondragover=g=>{g.preventDefault()},b.ondragleave=()=>{J=Math.max(0,J-1),J===0&&b.classList.remove("dropzone-active")},b.ondrop=g=>{g.preventDefault(),J=0,b.classList.remove("dropzone-active"),ie(g.dataTransfer?.files||null)},i.querySelector("#f-pin").onclick=async()=>{const g=a.split("/").filter(Boolean).pop()||"Root";await q("/api/files/favorites",{method:"POST",body:JSON.stringify({label:g,path:a})}),A(e.folderPinned,"success"),z()},u.onclick=async()=>{const g=await Ke(M,{title:e.newFolderTitle,label:e.newFolderPrompt,confirmLabel:e.confirm,cancelLabel:e.cancel});!g||!g.trim()||(await q("/api/files/mkdir",{method:"POST",body:JSON.stringify({dir:a,name:g.trim()})}),A(e.folderCreated,"success"),k(a))},_.oninput=()=>{r=_.value,k(a)},S.onchange=()=>{l=S.value,k(a)},(async()=>(d=await q("/api/files/roots").catch(()=>[]),h.innerHTML=d.map(g=>`<button type="button" class="btn sm" data-root="${s(g)}">${c("server",13)} ${s(g)}</button>`).join(""),h.querySelectorAll("[data-root]").forEach(g=>{g.onclick=()=>k(g.dataset.root||"")}),await z(),d[0]&&await k(d[0])))(),()=>{}}class Yt{constructor(t,o,e,a){this.stageEl=t,this.mediaEl=o,this.cursorEl=e,this.send=a,this.bindEvents(),this.updateCursorUi(),window.addEventListener("blur",this.onWindowBlur)}mode="trackpad";sensitivity=1.4;displayId;enabled=!0;cursorX=.5;cursorY=.5;zoom=1;panX=0;panY=0;heldKeys=new Map;activeTouches=new Map;touchStartTime=0;touchMoved=!1;twoFingerTap=!1;lastTouchPos=null;lastPinchDist=null;longPressTimer=null;draggingLeft=!1;disposed=!1;onWindowBlur=()=>{this.releaseAllHeldKeys()};setMode(t){this.mode=t,this.updateCursorUi()}setEnabled(t){this.enabled&&!t&&this.releaseAllHeldKeys(),this.enabled=t,this.updateCursorUi()}setSensitivity(t){this.sensitivity=Math.max(.4,Math.min(4,t))}setDisplayId(t){this.displayId=t}resetZoom(){this.zoom=1,this.panX=0,this.panY=0,this.applyTransform()}releaseModifiers(t){const o={ctrl:!1,alt:!1,shift:!1,meta:!1},e=[[!!(t?.ctrl??!0),"ControlLeft","Control"],[!!(t?.alt??!0),"AltLeft","Alt"],[!!(t?.shift??!1),"ShiftLeft","Shift"],[!!(t?.meta??!1),"MetaLeft","Meta"]];for(const[a,l,r]of e)(a||this.heldKeys.has(l))&&(this.heldKeys.delete(l),this.enabled&&this.emitInput({kind:"key",code:l,key:r,down:!1,modifiers:o}));for(const a of["ControlRight","AltRight","ShiftRight","MetaRight"]){const l=this.heldKeys.get(a);l&&(this.heldKeys.delete(a),this.enabled&&this.emitInput({kind:"key",code:a,key:l.key,down:!1,modifiers:o}))}}releaseAllHeldKeys(){if(this.heldKeys.size===0)return;const t={ctrl:!1,alt:!1,shift:!1,meta:!1};for(const o of this.heldKeys.values())this.emitInput({kind:"key",code:o.code,key:o.key,down:!1,modifiers:t});this.heldKeys.clear()}updateCursorUi(){this.mode==="trackpad"&&this.enabled?(this.cursorEl.style.display="block",this.cursorEl.style.left=`${this.cursorX*100}%`,this.cursorEl.style.top=`${this.cursorY*100}%`):this.cursorEl.style.display="none"}applyTransform(){const t=this.mediaEl();t&&(t.style.transform=`translate(${this.panX}px, ${this.panY}px) scale(${this.zoom})`)}emitInput(t){!this.enabled||this.disposed||this.send({type:"input",...t})}normalizedCoords(t,o){const a=(this.mediaEl()||this.stageEl).getBoundingClientRect();if(a.width<=0||a.height<=0)return null;const l=Math.max(0,Math.min(1,(t-a.left)/a.width)),r=Math.max(0,Math.min(1,(o-a.top)/a.height));return{x:l,y:r}}bindEvents(){this.stageEl.addEventListener("contextmenu",o=>o.preventDefault()),this.stageEl.addEventListener("mousemove",o=>{if(!this.enabled)return;if(this.mode==="mouse"&&document.pointerLockElement===this.stageEl){this.emitInput({kind:"mouse_move_rel",dx:o.movementX,dy:o.movementY});return}if(this.activeTouches.size>0||performance.now()-this.touchStartTime<500)return;const e=this.normalizedCoords(o.clientX,o.clientY);e&&this.emitInput({kind:"mouse_move_abs",x:e.x,y:e.y,display_id:this.displayId})}),this.stageEl.addEventListener("mousedown",o=>{if(!this.enabled)return;this.mode==="mouse"&&document.pointerLockElement!==this.stageEl&&this.stageEl.requestPointerLock?.();const e=this.normalizedCoords(o.clientX,o.clientY);e&&document.pointerLockElement!==this.stageEl&&this.emitInput({kind:"mouse_move_abs",x:e.x,y:e.y,display_id:this.displayId});const a=o.button===2?"right":o.button===1?"middle":"left";this.emitInput({kind:"mouse_button",button:a,down:!0})}),this.stageEl.addEventListener("mouseup",o=>{if(!this.enabled)return;const e=o.button===2?"right":o.button===1?"middle":"left";this.emitInput({kind:"mouse_button",button:e,down:!1})}),this.stageEl.addEventListener("wheel",o=>{o.preventDefault(),this.enabled&&this.emitInput({kind:"mouse_scroll",dx:o.deltaX,dy:o.deltaY})},{passive:!1}),this.stageEl.addEventListener("touchstart",o=>{o.preventDefault();for(const a of Array.from(o.changedTouches))this.activeTouches.set(a.identifier,{x:a.clientX,y:a.clientY});const e=this.activeTouches.size;if(this.touchStartTime=performance.now(),this.touchMoved=!1,e===1){const a=o.touches[0];if(this.lastTouchPos={x:a.clientX,y:a.clientY},this.twoFingerTap=!1,this.mode==="direct"&&this.enabled){const l=this.normalizedCoords(a.clientX,a.clientY);l&&this.emitInput({kind:"mouse_move_abs",x:l.x,y:l.y,display_id:this.displayId})}this.clearLongPress(),this.enabled&&(this.longPressTimer=window.setTimeout(()=>{!this.touchMoved&&this.activeTouches.size===1&&(this.draggingLeft=!0,this.emitInput({kind:"mouse_button",button:"left",down:!0}))},360))}else if(e===2){this.clearLongPress(),this.twoFingerTap=!0;const[a,l]=Array.from(this.activeTouches.values());this.lastTouchPos={x:(a.x+l.x)/2,y:(a.y+l.y)/2},this.lastPinchDist=Math.hypot(a.x-l.x,a.y-l.y)}},{passive:!1}),this.stageEl.addEventListener("touchmove",o=>{o.preventDefault();for(const a of Array.from(o.changedTouches))this.activeTouches.set(a.identifier,{x:a.clientX,y:a.clientY});const e=Array.from(this.activeTouches.values());if(e.length===1&&this.lastTouchPos){const a=e[0].x-this.lastTouchPos.x,l=e[0].y-this.lastTouchPos.y;if(Math.hypot(a,l)>3&&(this.touchMoved=!0,this.clearLongPress()),this.lastTouchPos={...e[0]},!this.enabled)return;if(this.mode==="direct"){const r=this.normalizedCoords(e[0].x,e[0].y);r&&this.emitInput({kind:"mouse_move_abs",x:r.x,y:r.y,display_id:this.displayId})}else{const r=(this.mediaEl()||this.stageEl).getBoundingClientRect(),d=Math.max(300,r.width),p=Math.max(200,r.height);this.cursorX=Math.max(0,Math.min(1,this.cursorX+a*this.sensitivity/d)),this.cursorY=Math.max(0,Math.min(1,this.cursorY+l*this.sensitivity/p)),this.updateCursorUi(),this.emitInput({kind:"mouse_move_abs",x:this.cursorX,y:this.cursorY,display_id:this.displayId})}}else if(e.length===2&&this.lastTouchPos){const a={x:(e[0].x+e[1].x)/2,y:(e[0].y+e[1].y)/2},l=Math.hypot(e[0].x-e[1].x,e[0].y-e[1].y),r=a.x-this.lastTouchPos.x,d=a.y-this.lastTouchPos.y;if((Math.hypot(r,d)>5||this.lastPinchDist&&Math.abs(l-this.lastPinchDist)>10)&&(this.twoFingerTap=!1,this.touchMoved=!0),this.lastPinchDist&&Math.abs(l-this.lastPinchDist)>6){const p=l/this.lastPinchDist;this.zoom=Math.max(1,Math.min(4,this.zoom*p)),this.zoom<=1.02&&(this.zoom=1,this.panX=0,this.panY=0),this.applyTransform()}else this.zoom>1.05?(this.panX+=r,this.panY+=d,this.applyTransform()):this.enabled&&this.emitInput({kind:"mouse_scroll",dx:-r*1.8,dy:-d*1.8});this.lastTouchPos=a,this.lastPinchDist=l}},{passive:!1});const t=o=>{for(const a of Array.from(o.changedTouches))this.activeTouches.delete(a.identifier);if(this.clearLongPress(),this.draggingLeft&&this.activeTouches.size===0){this.draggingLeft=!1,this.emitInput({kind:"mouse_button",button:"left",down:!1});return}if(o.type==="touchcancel")return;const e=performance.now()-this.touchStartTime;if(this.twoFingerTap&&this.activeTouches.size===0&&e<350){this.twoFingerTap=!1,this.emitInput({kind:"mouse_button",button:"right",down:!0}),this.emitInput({kind:"mouse_button",button:"right",down:!1});return}!this.touchMoved&&this.activeTouches.size===0&&e<260&&(this.emitInput({kind:"mouse_button",button:"left",down:!0}),this.emitInput({kind:"mouse_button",button:"left",down:!1}))};this.stageEl.addEventListener("touchend",t),this.stageEl.addEventListener("touchcancel",t)}clearLongPress(){this.longPressTimer!==null&&(window.clearTimeout(this.longPressTimer),this.longPressTimer=null)}handleKeyEvent(t,o){if(this.disposed||!this.enabled)return;if(t.key==="HangulMode"||t.code==="HangulMode"||t.code==="AltRight"&&!t.ctrlKey&&!t.metaKey){o&&(t.preventDefault(),this.emitInput({kind:"ime_toggle"}));return}t.preventDefault();const e={ctrl:t.ctrlKey,alt:t.altKey,shift:t.shiftKey,meta:t.metaKey};o?this.heldKeys.set(t.code,{code:t.code,key:t.key,modifiers:e}):this.heldKeys.delete(t.code),this.emitInput({kind:"key",code:t.code,key:t.key,down:o,modifiers:e})}sendShortcut(t){if(!this.enabled)return;const o=t.split("+").map(r=>r.trim()),e={ctrl:o.some(r=>r.toLowerCase()==="ctrl"),alt:o.some(r=>r.toLowerCase()==="alt"),shift:o.some(r=>r.toLowerCase()==="shift"),meta:o.some(r=>["meta","win","cmd"].includes(r.toLowerCase()))},a=o.find(r=>!["ctrl","alt","shift","meta","win","cmd"].includes(r.toLowerCase())),l=[[e.ctrl,"ControlLeft","Control"],[e.alt,"AltLeft","Alt"],[e.shift,"ShiftLeft","Shift"],[e.meta,"MetaLeft","Meta"]];for(const[r,d,p]of l)r&&this.emitInput({kind:"key",code:d,key:p,down:!0,modifiers:e});if(a){const r=Qt(a);this.emitInput({kind:"key",code:r,key:a,down:!0,modifiers:e}),this.emitInput({kind:"key",code:r,key:a,down:!1,modifiers:e})}for(const[r,d,p]of[...l].reverse())r&&this.emitInput({kind:"key",code:d,key:p,down:!1,modifiers:e})}dispose(){this.disposed=!0,this.clearLongPress(),window.removeEventListener("blur",this.onWindowBlur),this.releaseAllHeldKeys()}}function Qt(i){const t=i.toLowerCase();return t==="esc"||t==="escape"?"Escape":t==="tab"?"Tab":t==="enter"||t==="return"?"Enter":t==="space"?"Space":t==="del"||t==="delete"?"Delete":t==="backspace"?"Backspace":t==="up"||t==="arrowup"?"ArrowUp":t==="down"||t==="arrowdown"?"ArrowDown":t==="left"||t==="arrowleft"?"ArrowLeft":t==="right"||t==="arrowright"?"ArrowRight":t.startsWith("f")&&/^f\d{1,2}$/.test(t)?i.toUpperCase():i.length===1&&/[a-z]/i.test(i)?`Key${i.toUpperCase()}`:i.length===1&&/[0-9]/.test(i)?`Digit${i}`:i}async function St(){if(typeof window>"u"||!window.isSecureContext||typeof VideoDecoder>"u"||typeof VideoDecoder.isConfigSupported!="function")return!1;try{return!!(await VideoDecoder.isConfigSupported({codec:"avc1.42e01f",optimizeForLatency:!0}))?.supported}catch{return!1}}class Xt{constructor(t,o,e){this.videoEl=t,this.canvasEl=o,this.callbacks=e}ws=null;controlWs=null;controlSeq=1;controlStartMs=performance.now();audioWs=null;pc=null;dc=null;audioCtx=null;nextAudioTime=0;audioEnabled=!1;transport="auto";activeWsMode="ws-tile";closed=!1;connGen=0;rttTimer=null;rtcVideoWatchdog=null;lastRttMs;initialDisplayId;webCodecsSupported=!1;videoDecoder=null;decoderCodec="";decoderW=0;decoderH=0;awaitingKeyframe=!0;lastH264Seq=null;lastKeyframeReqMs=0;h264FallbackTriggered=!1;lastTileSeq=null;tileCanvas=null;tileQueue=Promise.resolve();mjpegDecoding=!1;setInitialDisplay(t){this.initialDisplayId=t||void 0}async connect(t="auto",o){o!==void 0&&(this.initialDisplayId=o||void 0),this.disconnect(),this.closed=!1;const e=++this.connGen;if(this.transport=t,this.callbacks.onState("connecting"),this.webCodecsSupported=await St(),!(this.closed||e!==this.connGen)){if(t==="ws-mjpeg"||t==="ws-tile"){this.connectWs(t,e);return}if(t==="ws-h264"){this.webCodecsSupported?this.connectWs("ws-h264",e):this.connectWs("ws-tile",e);return}if(t==="web-rtc"||t==="auto"){if(typeof RTCPeerConnection>"u"){t==="auto"?this.connectWs(this.webCodecsSupported?"ws-h264":"ws-tile",e):this.callbacks.onState("disconnected","WebRTC unsupported");return}try{await this.connectWebRtc(e)}catch(a){if(this.closed||e!==this.connGen)return;if(t==="auto"){const l=this.webCodecsSupported?"ws-h264":"ws-tile";this.connectWs(l,e)}else this.callbacks.onState("disconnected",String(a))}}}}async connectWebRtc(t){const o=Ee()||"",e=await fetch("/api/remote/ice-config",{headers:{Authorization:`Bearer ${o}`}}).catch(()=>null),a=e&&e.ok?await e.json():{iceServers:[]};if(this.closed||t!==this.connGen)return;const l=new RTCPeerConnection({iceServers:a.iceServers||[]});this.pc=l,l.addTransceiver("video",{direction:"recvonly"});const r=l.createDataChannel("control",{ordered:!0});this.dc=r,r.onopen=()=>{this.closed||t!==this.connGen||(this.callbacks.onState("connected","WebRTC H.264"),this.sendHello(r,"web-rtc",!1),this.initialDisplayId&&this.sendControl({type:"select_display",id:this.initialDisplayId}),this.startPingLoop(),this.audioEnabled&&this.connectAudioWs())},r.onmessage=h=>{typeof h.data=="string"&&this.handleControlJson(h.data)},l.ontrack=h=>{if(this.closed||t!==this.connGen)return;const x=h.receiver;if(x&&"playoutDelayHint"in x)try{x.playoutDelayHint=0}catch{}h.streams&&h.streams[0]?this.videoEl.srcObject=h.streams[0]:this.videoEl.srcObject=new MediaStream([h.track]),this.videoEl.style.display="block",this.canvasEl.style.display="none",this.videoEl.play().catch(()=>{})},l.oniceconnectionstatechange=()=>{if(!(this.closed||t!==this.connGen)&&(l.iceConnectionState==="failed"||l.iceConnectionState==="disconnected"))if(this.transport==="auto"){this.cleanupWebRtc();const h=this.webCodecsSupported?"ws-h264":"ws-tile";this.connectWs(h,t)}else l.iceConnectionState==="failed"&&this.callbacks.onState("disconnected","ICE failed")};const d=await l.createOffer();if(await l.setLocalDescription(d),await es(l,1500),this.closed||t!==this.connGen)return;const p=await fetch("/api/remote/webrtc/offer",{method:"POST",headers:{"Content-Type":"application/json",Authorization:`Bearer ${o}`},body:JSON.stringify({viewer_id:ze(),sdp:l.localDescription?.sdp||d.sdp})});if(!p.ok)throw new Error(`WebRTC offer failed (${p.status})`);const{sdp:b}=await p.json();if(!(this.closed||t!==this.connGen)&&(await l.setRemoteDescription({type:"answer",sdp:b}),this.transport==="auto")){this.rtcVideoWatchdog!==null&&window.clearTimeout(this.rtcVideoWatchdog);const h=()=>{this.rtcVideoWatchdog!==null&&(window.clearTimeout(this.rtcVideoWatchdog),this.rtcVideoWatchdog=null)};this.videoEl.addEventListener("loadeddata",h,{once:!0}),this.videoEl.addEventListener("playing",h,{once:!0}),this.rtcVideoWatchdog=window.setTimeout(()=>{if(this.rtcVideoWatchdog=null,this.closed||t!==this.connGen||this.videoEl.videoWidth>0)return;this.cleanupWebRtc();const x=this.webCodecsSupported?"ws-h264":"ws-tile";this.connectWs(x,t)},3500)}}connectWs(t,o){const e=t==="ws-h264"&&!this.webCodecsSupported?"ws-tile":t;this.activeWsMode=e,this.resetCodecs();const l=`${location.protocol==="https:"?"wss:":"ws:"}//${location.host}${te("/ws/remote")}`,r=new WebSocket(l);r.binaryType="arraybuffer",this.ws=r,this.videoEl.style.display="none",this.canvasEl.style.display="block";const d=e==="ws-h264"?"WS H.264":e==="ws-tile"?"WS Tile":"WS MJPEG";r.onopen=()=>{this.closed||o!==this.connGen||(this.callbacks.onState(e==="ws-h264"?"connected":"fallback",d),this.sendHello(r,e,!1),(e==="ws-h264"||e==="ws-tile"||e==="ws-mjpeg")&&this.sendControl({type:"switch_transport",mode:e,audio_only:!1}),this.initialDisplayId&&this.sendControl({type:"select_display",id:this.initialDisplayId}),this.startPingLoop(),this.audioEnabled&&this.sendControl({type:"set_audio",enabled:!0}))},r.onmessage=p=>{this.closed||o!==this.connGen||(typeof p.data=="string"?this.handleControlJson(p.data):p.data instanceof ArrayBuffer&&this.handleBinaryFrame(p.data,o))},r.onclose=()=>{!this.closed&&o===this.connGen&&this.callbacks.onState("disconnected")}}sendHello(t,o,e){const a=JSON.stringify({type:"hello",viewer_id:ze(),device_name:It(),os:wt(),supports_h264:e?!1:this.webCodecsSupported,supports_tile:!e,preferred_transport:o,audio_only:e});t instanceof WebSocket?t.readyState===WebSocket.OPEN&&t.send(a):t.readyState==="open"&&t.send(a)}handleControlJson(t){try{const o=JSON.parse(t);switch(o.type){case"stats":{const e={transport:String(o.transport||""),fps:Number(o.fps||0),bitrate_kbps:Number(o.bitrate_kbps||0),width:Number(o.width||0),height:Number(o.height||0),rtt_ms:o.rtt_ms??this.lastRttMs,dropped_frames:Number(o.dropped_frames||0),codec:o.codec??null,encoder_backend:o.encoder_backend??null,encode_ms:o.encode_ms??null};this.callbacks.onStats(e);break}case"clipboard_data":this.callbacks.onClipboard(String(o.text||""));break;case"displays_updated":this.callbacks.onDisplays(Array.isArray(o.displays)?o.displays:[]);break;case"display_selected":this.callbacks.onDisplaySelected?.({id:String(o.id||""),width:Number(o.width||0),height:Number(o.height||0)});break;case"session_state":{const e=String(o.session_id||"");e&&!this.pc&&!this.controlWs&&!this.closed&&this.connectControlWs(e),this.callbacks.onSessionState?.({session_id:e,role:o.role==="view_only"?"view_only":"controller",policy:o.policy==="single_lock"||o.policy==="host_priority"?o.policy:"shared",lock_holder:o.lock_holder??null,active_display:String(o.active_display||""),encoder_backend:String(o.encoder_backend||""),capture_backend:String(o.capture_backend||""),viewer_count:Number(o.viewer_count||0)});break}case"viewers_updated":o.summary&&this.callbacks.onViewersUpdated?.(o.summary);break;case"ping":typeof o.ts=="number"&&this.sendControl({type:"pong",ts:o.ts});break;case"pong":typeof o.ts=="number"&&(this.lastRttMs=Math.max(0,Math.round(performance.now()-o.ts)));break;default:break}}catch{}}handleBinaryFrame(t,o){if(t.byteLength<1)return;const e=new DataView(t),a=e.getUint8(0);if(a===1&&t.byteLength>13)this.handleMjpegFrame(t,o);else if(a===2&&t.byteLength>6&&this.audioEnabled){const l=e.getUint32(1,!1),r=e.getUint8(5);this.playPcm16(t.slice(6),l,r)}else a===3&&t.byteLength>18?this.handleH264Frame(t,e,o):a===4&&t.byteLength>=24&&this.handleTileDeltaFrame(t,e,o)}handleMjpegFrame(t,o){if(this.mjpegDecoding)return;this.mjpegDecoding=!0;const e=new Uint8Array(t,13),a=new Blob([e],{type:"image/jpeg"});createImageBitmap(a).then(l=>{try{if(this.closed||o!==this.connGen)return;this.showCanvas(),(this.canvasEl.width!==l.width||this.canvasEl.height!==l.height)&&(this.canvasEl.width=l.width,this.canvasEl.height=l.height),this.canvasEl.getContext("2d")?.drawImage(l,0,0)}finally{l.close()}}).catch(()=>{}).finally(()=>{this.mjpegDecoding=!1})}handleH264Frame(t,o,e){if(!this.webCodecsSupported){this.fallbackToTile("Insecure context");return}const l=(o.getUint8(1)&1)!==0,r=o.getUint32(2,!1),d=o.getUint16(6,!1),p=o.getUint16(8,!1),b=Number(o.getBigUint64(10,!1)),h=new Uint8Array(t,18);if(d===0||p===0||h.byteLength===0)return;this.lastH264Seq!==null&&!l&&r!==this.lastH264Seq+1>>>0&&(this.awaitingKeyframe=!0,this.requestKeyframeThrottled());const x=Zt(h),y=x||this.decoderCodec||"avc1.42e01f";if(!this.videoDecoder||this.videoDecoder.state==="closed"||this.decoderW!==d||this.decoderH!==p||x!==null&&x!==this.decoderCodec){if(!l&&!x){this.awaitingKeyframe=!0,this.requestKeyframeThrottled();return}this.configureH264Decoder(y,d,p,e)}const v=this.videoDecoder;if(!(!v||v.state!=="configured")){if(this.awaitingKeyframe){if(!l){this.requestKeyframeThrottled();return}this.awaitingKeyframe=!1}if(v.decodeQueueSize>2){this.awaitingKeyframe=!0,this.lastH264Seq=null,this.requestKeyframeThrottled();return}try{const _=new EncodedVideoChunk({type:l?"key":"delta",timestamp:b*1e3,data:h});v.decode(_),this.lastH264Seq=r}catch{this.fallbackToTile("WebCodecs decode error")}}}configureH264Decoder(t,o,e,a){if(!this.videoDecoder||this.videoDecoder.state==="closed")this.videoDecoder=new VideoDecoder({output:l=>{try{if(this.closed||a!==this.connGen)return;this.showCanvas(),(this.canvasEl.width!==l.displayWidth||this.canvasEl.height!==l.displayHeight)&&(this.canvasEl.width=l.displayWidth,this.canvasEl.height=l.displayHeight),this.canvasEl.getContext("2d")?.drawImage(l,0,0)}finally{l.close()}},error:()=>{this.closed||a!==this.connGen||this.fallbackToTile("WebCodecs error")}});else if(this.videoDecoder.state==="configured")try{this.videoDecoder.reset()}catch{}this.decoderCodec=t,this.decoderW=o,this.decoderH=e,this.awaitingKeyframe=!0,this.lastH264Seq=null;try{this.videoDecoder.configure({codec:t,codedWidth:o,codedHeight:e,optimizeForLatency:!0})}catch{this.fallbackToTile("WebCodecs unsupported config")}}fallbackToTile(t){this.h264FallbackTriggered||this.closed||(this.h264FallbackTriggered=!0,this.closeVideoDecoder(),this.activeWsMode="ws-tile",this.callbacks.onState("fallback",`WS Tile (${t})`),this.sendControl({type:"switch_transport",mode:"ws-tile",audio_only:!1}),this.sendControl({type:"request_keyframe"}))}handleTileDeltaFrame(t,o,e){const l=(o.getUint8(1)&1)!==0,r=o.getUint32(2,!1),d=o.getUint32(6,!1),p=o.getUint16(10,!1),b=o.getUint16(12,!1),h=o.getUint16(22,!1);if(p===0||b===0)return;if(!l&&(this.lastTileSeq===null||d!==this.lastTileSeq)){this.lastTileSeq=null,this.requestKeyframeThrottled();return}if(this.lastTileSeq=r,h===0&&!l)return;const x=[];let y=24;for(let v=0;v<h;v++){if(y+13>t.byteLength){this.lastTileSeq=null,this.requestKeyframeThrottled();return}const _=o.getUint16(y,!1),S=o.getUint16(y+2,!1),u=o.getUint16(y+4,!1),E=o.getUint16(y+6,!1),I=o.getUint8(y+8),P=o.getUint32(y+9,!1);if(y+=13,y+P>t.byteLength){this.lastTileSeq=null,this.requestKeyframeThrottled();return}const W=new Uint8Array(t,y,P);x.push({x:_,y:S,w:u,h:E,codec:I,payload:W}),y+=P}this.tileQueue=this.tileQueue.then(async()=>{if(this.closed||e!==this.connGen)return;this.tileCanvas||(this.tileCanvas=document.createElement("canvas")),(this.tileCanvas.width!==p||this.tileCanvas.height!==b)&&(this.tileCanvas.width=p,this.tileCanvas.height=b);const v=this.tileCanvas.getContext("2d");if(!v)return;l&&x.length===0&&v.clearRect(0,0,p,b);const _=await Promise.all(x.map(async S=>{if(S.codec===1||S.codec===2){const u=S.codec===1?"image/png":"image/jpeg",E=new Uint8Array(S.payload.byteLength);return E.set(S.payload),await createImageBitmap(new Blob([E],{type:u}))}return null}));try{if(this.closed||e!==this.connGen)return;for(let S=0;S<x.length;S++){const u=x[S],E=_[S];if(u.codec===0){const I=u.w*u.h*4;if(u.w>0&&u.h>0&&u.payload.byteLength>=I){const P=new Uint8ClampedArray(I);P.set(u.payload.subarray(0,I));const W=new ImageData(P,u.w,u.h);v.putImageData(W,u.x,u.y)}}else E&&v.drawImage(E,u.x,u.y)}this.showCanvas(),(this.canvasEl.width!==p||this.canvasEl.height!==b)&&(this.canvasEl.width=p,this.canvasEl.height=b),this.canvasEl.getContext("2d")?.drawImage(this.tileCanvas,0,0)}finally{for(const S of _)S?.close()}}).catch(()=>{this.lastTileSeq=null,this.requestKeyframeThrottled()})}showCanvas(){this.videoEl.style.display!=="none"&&(this.videoEl.style.display="none"),this.canvasEl.style.display!=="block"&&(this.canvasEl.style.display="block")}requestKeyframeThrottled(){const t=performance.now();t-this.lastKeyframeReqMs<400||(this.lastKeyframeReqMs=t,this.sendControl({type:"request_keyframe"}))}playPcm16(t,o,e){if(e<=0||o<=0)return;this.audioCtx||(this.audioCtx=new AudioContext({sampleRate:o}),this.nextAudioTime=this.audioCtx.currentTime),this.audioCtx.state==="suspended"&&this.audioCtx.resume().catch(()=>{});const a=new Int16Array(t),l=Math.floor(a.length/e);if(l<=0)return;const r=this.audioCtx.createBuffer(e,l,o);for(let b=0;b<e;b++){const h=r.getChannelData(b);for(let x=0;x<l;x++)h[x]=a[x*e+b]/32768}const d=this.audioCtx.createBufferSource();d.buffer=r,d.connect(this.audioCtx.destination);const p=this.audioCtx.currentTime;(this.nextAudioTime<p||this.nextAudioTime>p+.25)&&(this.nextAudioTime=p+.02),d.start(this.nextAudioTime),this.nextAudioTime+=r.duration}setAudio(t){this.audioEnabled=t,!t&&this.audioCtx&&(this.audioCtx.close().catch(()=>{}),this.audioCtx=null),this.sendControl({type:"set_audio",enabled:t}),t&&this.pc&&!this.audioWs?this.connectAudioWs():!t&&this.audioWs&&(this.audioWs.close(),this.audioWs=null)}connectAudioWs(){if(this.audioWs)return;const t=location.protocol==="https:"?"wss:":"ws:",o=new WebSocket(`${t}//${location.host}${te("/ws/remote")}`);o.binaryType="arraybuffer",this.audioWs=o,o.onopen=()=>{this.sendHello(o,"web-rtc",!0),o.send(JSON.stringify({type:"switch_transport",mode:"web-rtc",audio_only:!0})),o.send(JSON.stringify({type:"set_audio",enabled:!0}))},o.onmessage=e=>{if(e.data instanceof ArrayBuffer){const a=new DataView(e.data);e.data.byteLength>6&&a.getUint8(0)===2&&this.audioEnabled&&this.playPcm16(e.data.slice(6),a.getUint32(1,!1),a.getUint8(5))}},o.onclose=()=>{this.audioWs===o&&(this.audioWs=null)}}connectControlWs(t){if(this.controlWs||this.closed)return;const o=location.protocol==="https:"?"wss:":"ws:",e=te("/ws/control"),a=e.includes("?")?"&":"?",l=new WebSocket(`${o}//${location.host}${e}${a}session_id=${encodeURIComponent(t)}`);l.binaryType="arraybuffer",this.controlWs=l,l.onmessage=r=>{if(r.data instanceof ArrayBuffer&&r.data.byteLength>=14){const d=new DataView(r.data);if(d.getUint8(0)===6){const p=d.getUint32(6,!1),h=(Math.round(performance.now()-this.controlStartMs)>>>0)-p>>>0;h<1e4&&(this.lastRttMs=h)}}},l.onclose=()=>{this.controlWs===l&&(this.controlWs=null)},l.onerror=()=>{this.controlWs===l&&(this.controlWs=null)}}encodeBinaryControlInput(t){if(t.type!=="input")return null;const o=t,e=this.controlSeq++>>>0,a=Math.round(performance.now()-this.controlStartMs)>>>0,l=new TextEncoder;if(o.kind==="mouse_move_abs"){const r=typeof o.display_id=="string"?l.encode(o.display_id).slice(0,255):new Uint8Array(0),d=new ArrayBuffer(15+r.byteLength),p=new DataView(d);return p.setUint8(0,5),p.setUint8(1,1),p.setUint32(2,e,!1),p.setUint32(6,a,!1),p.setUint16(10,Math.round(Math.max(0,Math.min(1,Number(o.x||0)))*65535),!1),p.setUint16(12,Math.round(Math.max(0,Math.min(1,Number(o.y||0)))*65535),!1),p.setUint8(14,r.byteLength),new Uint8Array(d,15).set(r),new Uint8Array(d)}if(o.kind==="mouse_scroll"){const r=new ArrayBuffer(18),d=new DataView(r);return d.setUint8(0,5),d.setUint8(1,4),d.setUint32(2,e,!1),d.setUint32(6,a,!1),d.setFloat32(10,Number(o.dx||0),!1),d.setFloat32(14,Number(o.dy||0),!1),new Uint8Array(r)}if(o.kind==="ime_toggle"){const r=new ArrayBuffer(10),d=new DataView(r);return d.setUint8(0,5),d.setUint8(1,6),d.setUint32(2,e,!1),d.setUint32(6,a,!1),new Uint8Array(r)}return null}sendControl=t=>{if(this.dc&&this.dc.readyState==="open"){this.dc.send(JSON.stringify(t));return}if(this.controlWs&&this.controlWs.readyState===WebSocket.OPEN&&t.type==="input"){const o=this.encodeBinaryControlInput(t);if(o){this.controlWs.send(o);return}this.controlWs.send(JSON.stringify(t));return}this.ws&&this.ws.readyState===WebSocket.OPEN&&this.ws.send(JSON.stringify(t))};getActiveTransportLabel(){return this.pc&&this.dc?.readyState==="open"?"web-rtc":this.activeWsMode}startPingLoop(){this.rttTimer!==null&&window.clearInterval(this.rttTimer),this.rttTimer=window.setInterval(()=>{this.sendControl({type:"ping",ts:Math.round(performance.now())})},2e3)}cleanupWebRtc(){this.rtcVideoWatchdog!==null&&(window.clearTimeout(this.rtcVideoWatchdog),this.rtcVideoWatchdog=null),this.dc&&(this.dc.close(),this.dc=null),this.pc&&(this.pc.close(),this.pc=null),this.videoEl.srcObject=null}closeVideoDecoder(){if(this.videoDecoder){try{this.videoDecoder.state!=="closed"&&this.videoDecoder.close()}catch{}this.videoDecoder=null}this.decoderCodec="",this.decoderW=0,this.decoderH=0,this.awaitingKeyframe=!0,this.lastH264Seq=null}resetCodecs(){this.h264FallbackTriggered=!1,this.closeVideoDecoder(),this.lastTileSeq=null,this.mjpegDecoding=!1,this.tileQueue=Promise.resolve()}disconnect(){this.closed=!0,this.connGen++,this.rttTimer!==null&&(window.clearInterval(this.rttTimer),this.rttTimer=null),this.cleanupWebRtc(),this.ws&&(this.ws.close(),this.ws=null),this.controlWs&&(this.controlWs.close(),this.controlWs=null),this.audioWs&&(this.audioWs.close(),this.audioWs=null),this.resetCodecs(),this.audioCtx&&(this.audioCtx.close().catch(()=>{}),this.audioCtx=null)}}function Zt(i){const t=i.byteLength;let o=0;for(;o+3<t;){let e=0;if(i[o]===0&&i[o+1]===0&&i[o+2]===1?e=3:o+4<t&&i[o]===0&&i[o+1]===0&&i[o+2]===0&&i[o+3]===1&&(e=4),e===0){o++;continue}const a=o+e;if(a>=t)break;if((i[a]&31)===7&&a+3<t){const r=i[a+1].toString(16).padStart(2,"0"),d=i[a+2].toString(16).padStart(2,"0"),p=i[a+3].toString(16).padStart(2,"0");return`avc1.${r}${d}${p}`}o=a+1}return null}function es(i,t){return i.iceGatheringState==="complete"?Promise.resolve():new Promise(o=>{const e=window.setTimeout(o,t);i.addEventListener("icegatheringstatechange",()=>{i.iceGatheringState==="complete"&&(window.clearTimeout(e),o())})})}const ts=["Esc","Tab","Ctrl+C","Ctrl+V","Alt+Tab","Meta+D","Up","Down","Left","Right"],Te={auto:{fps:60,max_edge:1920,bitrate_kbps:6e3},crisp:{fps:60,max_edge:3840,bitrate_kbps:14e3},balanced:{fps:30,max_edge:1600,bitrate_kbps:3500},low:{fps:20,max_edge:1024,bitrate_kbps:1e3}};function vt(i,t){return t&&i.some(e=>e.id===t)?t:i.find(e=>e.primary)?.id??i[0]?.id??""}function gt(i,t,o=10){if(i.length<2)return'<svg width="116" height="30" viewBox="0 0 116 30"><line x1="0" y1="26" x2="116" y2="26" stroke="rgba(255,255,255,0.12)" stroke-width="1.5" stroke-dasharray="3 3"/></svg>';const l=Math.max(o,...i),r=116/Math.max(1,i.length-1),d=i.map((b,h)=>{const x=(h*r).toFixed(1),y=(27-Math.max(0,b)/l*24).toFixed(1);return`${x},${y}`}).join(" ");return`<svg width="116" height="30" viewBox="0 0 116 30" preserveAspectRatio="none">
    <polygon points="${`0,30 ${d} 116,30`}" fill="${t}" fill-opacity="0.16"/>
    <polyline points="${d}" fill="none" stroke="${t}" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>
  </svg>`}function ss(i,t,o){const e=oe(o);if(!t.permissions.allow_remote)return i.innerHTML=`<div class="card"><p>${s(e.remoteDisabled)}</p></div>`,{dispose:()=>{}};let a=is(),l=!1,r=!1,d=!1,p=!1,b=!1,h=!1,x=!1,y=!1,v=!1,_=!1,S=null,u=[...t.displays],E=vt(u),I=null,P=null,W=null;const T=[],$=[],M=new Set,z=localStorage.getItem("link_default_quality")||"auto",k=Te[z]?z:"auto",se="ontouchstart"in window||navigator.maxTouchPoints>0,ie=(n,m)=>n.map((w,C)=>`<option value="${s(w.id)}" ${w.id===m?"selected":""}>${C+1}. ${s(w.name)} (${w.width}x${w.height})${w.primary?" *":""}</option>`).join(""),J=(n,m)=>n.map((w,C)=>`<button type="button" class="monitor-chip ${w.id===m?"active":""}" data-disp-chip="${s(w.id)}" title="${s(w.name)} (${w.width}x${w.height})">${C+1}</button>`).join("");i.innerHTML=`
    <div class="remote-shell" id="rm-shell">
      <div class="remote-toolbar" id="rm-toolbar">
        <div class="remote-toolbar-head">
          <span class="badge warn" id="rm-status">${s(e.statusConnecting)}</span>
          <button type="button" class="badge badge-btn" id="rm-stats" aria-expanded="false" title="${s(e.diagnosticsTitle)}">-- fps</button>
          <span class="badge" id="rm-lock-badge" style="display:none"></span>
          <button type="button" class="btn sm" id="rm-ctrl-btn" style="display:none"></button>
          <div class="remote-head-spacer"></div>
          <button type="button" class="btn sm mobile-only" id="rm-drawer-toggle" aria-expanded="false">${c("sliders",14)} ${s(e.controlsBtn)}</button>
          <button type="button" class="btn sm icon-btn mobile-only" id="rm-fs-mobile" title="${s(e.fullscreen)}" aria-label="${s(e.fullscreen)}">${c("maximize",14)}</button>
        </div>
        <div class="remote-controls-group" id="rm-controls-group">
          <div class="remote-display-wrap">
            <div class="monitor-chips desktop-only" id="rm-disp-chips">${J(u,E)}</div>
            <button type="button" class="btn sm icon-btn desktop-only" id="rm-disp-map-btn" title="${s(e.monitorMap)}" aria-label="${s(e.monitorMap)}">${c("multi-monitor",14)}</button>
            <select id="rm-display" aria-label="${s(e.displayLabel)}">
              ${ie(u,E)}
            </select>
            <button type="button" class="btn sm icon-btn" id="rm-refresh-disp" title="${s(e.refreshDisplays)}" aria-label="${s(e.refreshDisplays)}">${c("refresh",14)}</button>
          </div>
          <select id="rm-transport" aria-label="Transport">
            <option value="auto">${s(e.transportAuto)}</option>
            <option value="web-rtc">${s(e.transportWebrtc)}</option>
            <option value="ws-h264" id="rm-opt-wsh264">${s(e.transportWsH264)}</option>
            <option value="ws-tile">${s(e.transportWsTile)}</option>
            <option value="ws-mjpeg">${s(e.transportWsMjpeg)}</option>
          </select>
          <select id="rm-quality" aria-label="Quality">
            <option value="auto">${s(e.qualityAuto)}</option>
            <option value="crisp">${s(e.qualityCrisp)}</option>
            <option value="balanced">${s(e.qualityBalanced)}</option>
            <option value="low">${s(e.qualityLow)}</option>
          </select>
          <select id="rm-mode" aria-label="Input mode">
            <option value="trackpad">${s(e.modeTrackpad)}</option>
            <option value="direct">${s(e.modeDirect)}</option>
            <option value="mouse">${s(e.modeMouse)}</option>
          </select>
          <button type="button" class="btn sm" id="rm-ime">${c("globe",13)} ${s(e.imeToggle)}</button>
          <button type="button" class="btn sm" id="rm-kb" title="${s(e.keyboardBtn)}">${c("keyboard",14)} ${s(e.keyboardBtn)}</button>
          <button type="button" class="btn sm" id="rm-clip" title="${s(e.clipboardBtn)}">${c("clipboard",14)} ${s(e.clipboardBtn)}</button>
          <button type="button" class="btn sm" id="rm-audio">${c("volume-x",14)} <span>${s(e.audioOff)}</span></button>
          <button type="button" class="btn sm desktop-only" id="rm-fs" title="${s(e.fullscreen)} (F11)">${c("maximize",14)} <span>${s(e.fullscreen)}</span></button>
          <button type="button" class="btn sm primary" id="rm-reconnect">${c("refresh",13)} ${s(e.reconnect)}</button>
        </div>
      </div>

      <div class="diag-popover" id="rm-diag-popover" style="display:none" role="dialog" aria-label="${s(e.diagnosticsTitle)}"></div>
      <div class="monitor-map-popover" id="rm-map-popover" style="display:none" role="dialog" aria-label="${s(e.monitorMap)}"></div>

      <button type="button" class="hud-grabber" id="rm-hud-grabber" aria-label="Show HUD">
        <span class="hud-grabber-bar"></span>
      </button>

      <div class="remote-hud" id="rm-hud" aria-hidden="true">
        <span class="badge warn" id="hud-status">${s(e.statusConnecting)}</span>
        <button type="button" class="badge badge-btn" id="hud-stats">-- fps</button>
        <div class="monitor-chips" id="hud-disp-chips">${J(u,E)}</div>
        <button type="button" class="btn sm icon-btn" id="hud-disp-map-btn" title="${s(e.monitorMap)}" aria-label="${s(e.monitorMap)}">${c("multi-monitor",14)}</button>
        <select id="hud-display" aria-label="${s(e.displayLabel)}">
          ${ie(u,E)}
        </select>
        <select id="hud-quality" aria-label="Quality">
          <option value="auto">${s(e.qualityAuto)}</option>
          <option value="crisp">${s(e.qualityCrisp)}</option>
          <option value="balanced">${s(e.qualityBalanced)}</option>
          <option value="low">${s(e.qualityLow)}</option>
        </select>
        <select id="hud-transport" aria-label="Transport">
          <option value="auto">${s(e.transportAuto)}</option>
          <option value="web-rtc">${s(e.transportWebrtc)}</option>
          <option value="ws-h264" id="hud-opt-wsh264">${s(e.transportWsH264)}</option>
          <option value="ws-tile">${s(e.transportWsTile)}</option>
          <option value="ws-mjpeg">${s(e.transportWsMjpeg)}</option>
        </select>
        <span class="badge" id="hud-lock-badge" style="display:none"></span>
        <button type="button" class="btn sm" id="hud-ctrl-btn" style="display:none"></button>
        <button type="button" class="btn sm icon-btn" id="hud-clip" title="${s(e.clipboardBtn)}" aria-label="${s(e.clipboardBtn)}">${c("clipboard",14)}</button>
        <button type="button" class="btn sm" id="hud-audio">${c("volume-x",14)} <span>${s(e.audioOff)}</span></button>
        <button type="button" class="btn sm icon-btn" id="hud-pin" title="${s(e.pinHud)}" aria-label="${s(e.pinHud)}">${c("pin",14)}</button>
        <button type="button" class="btn sm primary" id="hud-exit-fs">${c("minimize",14)} ${s(e.exitFullscreen)}</button>
      </div>

      <div class="remote-stage" id="rm-stage">
        <video id="rm-video" autoplay playsinline muted></video>
        <canvas id="rm-canvas" style="display:none"></canvas>
        <div class="virtual-cursor" id="rm-cursor"></div>
      </div>

      <div class="shortcut-bar" id="rm-shortcuts"></div>
      <div class="remote-hint">${s(e.trackpadHint)}</div>
      <input class="hidden-kb-input" id="rm-kb-input" type="text" autocomplete="off" autocapitalize="off" spellcheck="false">
      <div id="rm-modal-host"></div>
    </div>
  `;const g=i.querySelector("#rm-shell"),Z=i.querySelector("#rm-stage"),D=i.querySelector("#rm-video"),U=i.querySelector("#rm-canvas"),B=i.querySelector("#rm-cursor"),K=i.querySelector("#rm-status"),f=i.querySelector("#rm-stats"),L=i.querySelector("#rm-lock-badge"),H=i.querySelector("#rm-ctrl-btn"),Le=i.querySelector("#rm-controls-group"),ve=i.querySelector("#rm-drawer-toggle"),_e=i.querySelector("#rm-shortcuts"),Me=i.querySelector("#rm-diag-popover"),ne=i.querySelector("#rm-map-popover"),Je=i.querySelector("#rm-disp-chips"),Ye=i.querySelector("#hud-disp-chips"),Ct=i.querySelector("#rm-disp-map-btn"),Et=i.querySelector("#hud-disp-map-btn"),ae=i.querySelector("#rm-display"),Re=i.querySelector("#rm-refresh-disp"),ge=i.querySelector("#rm-transport"),ue=i.querySelector("#rm-quality"),qe=i.querySelector("#rm-mode"),Be=i.querySelector("#rm-audio"),Qe=i.querySelector("#rm-fs"),Lt=i.querySelector("#rm-fs-mobile"),he=i.querySelector("#rm-kb-input"),ee=i.querySelector("#rm-modal-host"),le=i.querySelector("#rm-hud"),Xe=i.querySelector("#rm-hud-grabber"),Ze=i.querySelector("#hud-status"),et=i.querySelector("#hud-stats"),re=i.querySelector("#hud-display"),De=i.querySelector("#hud-quality"),Ue=i.querySelector("#hud-transport"),He=i.querySelector("#hud-lock-badge"),me=i.querySelector("#hud-ctrl-btn"),Ne=i.querySelector("#hud-audio"),Ve=i.querySelector("#hud-pin");ue.value=k,De.value=k,qe.value=se?"trackpad":"mouse",St().then(n=>{const m=i.querySelector("#rm-opt-wsh264"),w=i.querySelector("#hud-opt-wsh264");n||(m&&(m.disabled=!0,m.textContent=e.transportWsH264SecureNote),w&&(w.disabled=!0,w.textContent=e.transportWsH264SecureNote))});const ye=()=>{if(!p){ne.style.display="none";return}ne.style.display="block";const n=u;if(n.length===0){ne.innerHTML=`<div class="row" style="justify-content:space-between"><strong>${s(e.monitorMap)}</strong><button type="button" class="btn sm icon-btn" id="map-close">${c("x",14)}</button></div>`,ne.querySelector("#map-close").onclick=()=>{p=!1,ye()};return}const m=Math.min(...n.map(F=>F.x)),w=Math.min(...n.map(F=>F.y)),C=Math.max(...n.map(F=>F.x+F.width)),V=Math.max(...n.map(F=>F.y+F.height)),j=Math.max(1,C-m),X=Math.max(1,V-w),We=n.map((F,pe)=>{const qt=6+(F.x-m)/j*88,Dt=10+(F.y-w)/X*80,Ht=Math.max(16,F.width/j*86),At=Math.max(24,F.height/X*76);return`
          <button type="button" class="monitor-map-node ${F.id===E?"active":""}" data-map-disp="${s(F.id)}" style="left:${qt.toFixed(1)}%;top:${Dt.toFixed(1)}%;width:${Ht.toFixed(1)}%;height:${At.toFixed(1)}%">
            <span>${pe+1}${F.primary?" ★":""}</span>
            <small>${F.width}×${F.height}</small>
          </button>
        `}).join("");ne.innerHTML=`
      <div class="row" style="justify-content:space-between">
        <strong style="font-size:13px;display:inline-flex;align-items:center;gap:6px">${c("multi-monitor",15)} ${s(e.monitorMap)}</strong>
        <button type="button" class="btn sm icon-btn" id="map-close" aria-label="${s(e.close)}">${c("x",14)}</button>
      </div>
      <div class="monitor-map-canvas">${We}</div>
    `,ne.querySelector("#map-close").onclick=()=>{p=!1,ye()},ne.querySelectorAll("[data-map-disp]").forEach(F=>{F.onclick=()=>{const pe=F.dataset.mapDisp||"";pe&&Ae(pe),p=!1,ye()}})},we=()=>{const n=J(u,E);Je.innerHTML=n,Ye.innerHTML=n,[Je,Ye].forEach(m=>{m.querySelectorAll("[data-disp-chip]").forEach(w=>{w.onclick=()=>{const C=w.dataset.dispChip||"";C&&Ae(C)}})}),p&&ye()},$e=()=>{if(!d){Me.style.display="none",f.setAttribute("aria-expanded","false");return}f.setAttribute("aria-expanded","true"),Me.style.display="block";const n=I,m=P,w=n?.encoder_backend||m?.encoder_backend||"-",C=w.includes("nvenc")||w.includes("qsv")||w.includes("amf")||w.includes("vaapi")||w.includes("videotoolbox")||w.includes("mf"),V=w==="-"?"-":`${s(w)} (${C?"HW":"SW"})`,j=n?`${Math.round(n.fps)} fps`:"--",X=n?.rtt_ms!=null?`${n.rtt_ms} ms`:"--";Me.innerHTML=`
      <div class="row" style="justify-content:space-between;margin-bottom:10px">
        <strong style="font-size:13px">${s(e.diagnosticsTitle)}</strong>
        <button type="button" class="btn sm icon-btn" id="diag-close" aria-label="${s(e.close)}">${c("x",14)}</button>
      </div>
      <div class="sparkline-row">
        <div class="sparkline-box">
          <div class="sparkline-head"><span>${s(e.fpsHistory)}</span><strong>${j}</strong></div>
          ${gt(T,"#38bdf8",60)}
        </div>
        <div class="sparkline-box">
          <div class="sparkline-head"><span>${s(e.rttHistory)}</span><strong>${X}</strong></div>
          ${gt($,"#a855f7",50)}
        </div>
      </div>
      <div class="diag-grid">
        <span>${s(e.diagTransport)}</span><strong>${s(n?.transport||R.getActiveTransportLabel())}</strong>
        <span>${s(e.diagCodec)}</span><strong>${s(n?.codec||"-")}</strong>
        <span>${s(e.diagEncoder)}</span><strong>${V}</strong>
        <span>${s(e.diagCapture)}</span><strong>${s(m?.capture_backend||t.capabilities.capture_backend)}</strong>
        <span>${s(e.diagResolution)}</span><strong>${n?`${n.width}×${n.height} · ${Math.round(n.fps)} fps`:"-"}</strong>
        <span>${s(e.diagBitrate)}</span><strong>${n?`${n.bitrate_kbps} kbps`:"-"}</strong>
        <span>${s(e.diagRtt)}</span><strong>${n?.rtt_ms!=null?`${n.rtt_ms} ms`:"-"}</strong>
        <span>${s(e.diagDropped)}</span><strong>${n?String(n.dropped_frames):"0"}</strong>
        <span>${s(e.diagEncodeMs)}</span><strong>${n?.encode_ms!=null?`${n.encode_ms.toFixed(1)} ms`:"-"}</strong>
      </div>
    `,Me.querySelector("#diag-close").onclick=()=>{d=!1,$e()}};let N;const _t=n=>{if(P=n,!n){L.style.display="none",H.style.display="none",He.style.display="none",me.style.display="none",N.setEnabled(!0);return}W!==null&&W!==n.role&&A(`${e.roleUpdated}: ${n.role==="view_only"?e.roleViewOnly:e.roleController}`,"info"),W=n.role;const m=n.role==="view_only",w=n.policy!=="single_lock"||n.lock_holder===n.session_id,C=!m&&w;N.setEnabled(C);let V=e.roleController,j="badge ok",X=c("unlock",12);m?(V=e.roleViewOnly,j="badge warn",X=c("lock",12)):n.policy==="single_lock"?w?(V=e.inputLockYou,j="badge ok",X=c("unlock",12)):(V=e.inputLockOther,j="badge warn",X=c("lock",12)):n.policy==="host_priority"&&(V=e.inputHostPriority,j="badge",X=c("shield",12));const We=`${X} ${s(V)}`;if(L.className=j,L.innerHTML=We,L.style.display="inline-flex",He.className=j,He.innerHTML=We,He.style.display="inline-flex",!m&&n.policy==="single_lock"){const pe=w?e.releaseControl:e.requestControl;H.textContent=pe,H.className=w?"btn sm":"btn sm primary",H.style.display="inline-flex",me.textContent=pe,me.className=w?"btn sm":"btn sm primary",me.style.display="inline-flex"}else H.style.display="none",me.style.display="none"},tt=(n,m)=>{u=n;const w=E,C=vt(n,E);E=C;const V=ie(n,C);ae.innerHTML=V,re.innerHTML=V,C&&(ae.value=C,re.value=C),we(),N.setDisplayId(C||void 0),R.setInitialDisplay(C||void 0),C&&C!==w&&R.sendControl({type:"select_display",id:C})},R=new Xt(D,U,{onState:(n,m)=>{const w="badge "+(n==="connected"?"ok":n==="disconnected"?"err":"warn"),C=n==="connected"?e.statusConnected:n==="fallback"?e.statusFallback:n==="connecting"?e.statusConnecting:e.statusDisconnected,V=m?`${C} (${m})`:C;if(K.className=w,K.textContent=V,Ze.className=w,Ze.textContent=V,(n==="connected"||n==="fallback")&&k!=="auto"){const j=Te[ue.value]||Te.auto;R.sendControl({type:"set_quality",preset:ue.value,...j})}},onStats:n=>{I=n,T.push(n.fps),T.length>40&&T.shift(),n.rtt_ms!=null&&($.push(n.rtt_ms),$.length>40&&$.shift());const m=n.rtt_ms!==void 0&&n.rtt_ms!==null?` · ${n.rtt_ms}ms`:"",w=`${n.width}×${n.height} · ${Math.round(n.fps)} fps · ${n.bitrate_kbps} kbps${m}`;f.textContent=w,et.textContent=w,d&&$e()},onClipboard:n=>{const m=ee.querySelector("#clip-text");m&&(m.value=n),navigator.clipboard?.writeText(n).catch(()=>{}),A(e.clipboardSynced,"success")},onDisplays:n=>{tt(n)},onDisplaySelected:n=>{n.id&&(E=n.id,u.some(m=>m.id===n.id)&&(ae.value=n.id,re.value=n.id),we(),N.setDisplayId(n.id),R.setInitialDisplay(n.id))},onSessionState:n=>{n.active_display&&u.some(m=>m.id===n.active_display)&&(E=n.active_display,ae.value=n.active_display,re.value=n.active_display,we(),N.setDisplayId(n.active_display)),_t(n),d&&$e()}});N=new Yt(Z,()=>D.style.display!=="none"?D:U,B,R.sendControl),N.setMode(qe.value),N.setSensitivity(Number(localStorage.getItem("link_trackpad_speed")||"1.4")),N.setDisplayId(E||void 0),R.setInitialDisplay(E||void 0);const st=()=>{_e.innerHTML=a.map(m=>`<button type="button" class="btn sm" data-sc="${s(m)}">${s(m)}</button>`).join("")+`<button type="button" class="btn sm" id="rm-add-sc">${c("plus",13)} ${s(e.shortcutAdd.replace(/^\+\s*/,""))}</button>`,_e.querySelectorAll("[data-sc]").forEach(m=>{m.onclick=()=>N.sendShortcut(m.dataset.sc||"")});const n=_e.querySelector("#rm-add-sc");n&&(n.onclick=async()=>{r=!0;const m=await Ke(ee,{title:e.shortcutModalTitle,label:e.shortcutCustomPrompt,placeholder:e.shortcutPlaceholder,confirmLabel:e.confirm,cancelLabel:e.cancel});r=!1,m&&m.trim()&&(a.push(m.trim()),localStorage.setItem("link_shortcuts",JSON.stringify(a)),st())})};st();const Ae=n=>{E=n,ae.value=n,re.value=n,we(),N.setDisplayId(n),R.setInitialDisplay(n),R.sendControl({type:"select_display",id:n});const m=u.find(w=>w.id===n);A(`${e.displaySwitched}: ${m?m.name:n}`,"info")};ae.onchange=()=>Ae(ae.value),re.onchange=()=>Ae(re.value),we();const it=()=>{p=!p,p&&(d=!1,$e()),ye()};Ct.onclick=it,Et.onclick=it,Re.onclick=async()=>{Re.disabled=!0;try{const n=await Rt();n.length>0&&tt(n,!0)}catch{}finally{Re.disabled=!1}};const ot=n=>{ge.value=n,Ue.value=n,R.connect(n,E||void 0)};ge.onchange=()=>ot(ge.value),Ue.onchange=()=>ot(Ue.value);const nt=n=>{ue.value=n,De.value=n;const m=Te[n]||Te.auto;R.sendControl({type:"set_quality",preset:n,...m})};ue.onchange=()=>nt(ue.value),De.onchange=()=>nt(De.value),qe.onchange=()=>N.setMode(qe.value);const at=()=>{if(!P||P.policy!=="single_lock")return;const n=P.lock_holder===P.session_id;R.sendControl({type:n?"release_input_control":"request_input_control"})};H.onclick=at,me.onclick=at;const lt=()=>{d=!d,d&&(p=!1,ye()),$e()};f.onclick=lt,et.onclick=lt,ve.onclick=()=>{b=!b,Le.classList.toggle("is-open",b),_e.classList.toggle("is-open",b),ve.setAttribute("aria-expanded",b?"true":"false"),ve.classList.toggle("primary",b)},i.querySelector("#rm-ime").onclick=()=>{R.sendControl({type:"toggle_ime"})},i.querySelector("#rm-kb").onclick=()=>{he.focus()},he.addEventListener("input",()=>{const n=he.value;n&&(R.sendControl({type:"input",kind:"text",text:n}),he.value="")});const rt=()=>{l=!l;const n=l?e.audioOn:e.audioOff,m=`${c(l?"volume":"volume-x",14)} <span>${s(n)}</span>`;Be.innerHTML=m,Be.classList.toggle("primary",l),Ne.innerHTML=m,Ne.classList.toggle("primary",l),R.setAudio(l)};Be.onclick=rt,Ne.onclick=rt;const ke=()=>{S!==null&&(window.clearTimeout(S),S=null)},ce=()=>{const n=h&&(x||y||v||_);le.classList.toggle("is-visible",n),le.setAttribute("aria-hidden",n?"false":"true"),Xe.style.display=h&&!n?"flex":"none",Ve.title=y?e.unpinHud:e.pinHud,Ve.classList.toggle("primary",y)},xe=()=>{ke(),!(!h||y||v||_)&&(S=window.setTimeout(()=>{x=!1,ce()},2400))},ct=()=>{h&&(x=!0,ce(),xe())},de=n=>{h=n,g.classList.toggle("is-fullscreen",n),Qe.innerHTML=`${c(n?"minimize":"maximize",14)} <span>${s(n?e.exitFullscreen:e.fullscreen)}</span>`,n?(x=!0,ce(),xe()):(ke(),x=!1,v=!1,_=!1,ce())},Pe=()=>{const n=document,m=g,w=document.fullscreenElement||n.webkitFullscreenElement;if(h)w&&(document.exitFullscreen||n.webkitExitFullscreen)?.call(document).catch(()=>{}),de(!1);else{const C=g.requestFullscreen||m.webkitRequestFullscreen;C?C.call(g).then(()=>de(!0)).catch(()=>de(!0)):de(!0)}},Ie=()=>{const n=document,m=!!(document.fullscreenElement||n.webkitFullscreenElement);!m&&h&&!g.classList.contains("is-fullscreen")?de(!1):m?de(!0):!m&&h&&de(!1)};document.addEventListener("fullscreenchange",Ie),document.addEventListener("webkitfullscreenchange",Ie);const dt=n=>{if(!h)return;const m=g.getBoundingClientRect();n.clientY-m.top<=36&&ct()};g.addEventListener("mousemove",dt),le.addEventListener("mouseenter",()=>{v=!0,ke(),ce()}),le.addEventListener("mouseleave",()=>{v=!1,xe()}),le.addEventListener("focusin",()=>{_=!0,ke(),ce()}),le.addEventListener("focusout",()=>{window.setTimeout(()=>{le.contains(document.activeElement)||(_=!1,xe())},120)}),Xe.onclick=()=>ct(),Ve.onclick=()=>{y=!y,ce(),y||xe()},i.querySelector("#hud-exit-fs").onclick=()=>{h&&Pe()},Qe.onclick=Pe,Lt.onclick=Pe,i.querySelector("#rm-reconnect").onclick=()=>{N.resetZoom(),A(e.reconnecting,"info"),R.connect(ge.value,E||void 0)};const pt=()=>{r=!0,ee.innerHTML=`
      <div class="modal-backdrop" role="presentation">
        <div class="modal modal-sm" role="dialog" aria-modal="true" aria-labelledby="clip-title">
          <div class="row" style="justify-content:space-between;margin-bottom:12px">
            <strong id="clip-title" style="display:inline-flex;align-items:center;gap:6px">${c("clipboard",16)} ${s(e.clipboardTitle)}</strong>
            <button type="button" class="btn sm icon-btn" id="clip-close" aria-label="${s(e.close)}">${c("x",15)}</button>
          </div>
          <div class="field">
            <textarea id="clip-text" rows="5" placeholder="${s(e.clipboardPlaceholder)}"></textarea>
          </div>
          <div class="row" style="justify-content:flex-end">
            <button type="button" class="btn" id="clip-get">${c("download",14)} ${s(e.clipboardFetch)}</button>
            <button type="button" class="btn primary" id="clip-send">${c("upload",14)} ${s(e.clipboardSend)}</button>
          </div>
        </div>
      </div>
    `;const n=ee.querySelector("#clip-text"),m=C=>{C.key==="Escape"&&(C.preventDefault(),C.stopPropagation(),w())},w=()=>{window.removeEventListener("keydown",m,!0),r=!1,ee.innerHTML=""};window.addEventListener("keydown",m,!0),ee.querySelector(".modal-backdrop").onclick=C=>{C.target===C.currentTarget&&w()},ee.querySelector("#clip-close").onclick=w,ee.querySelector("#clip-get").onclick=async()=>{R.sendControl({type:"clipboard_get"});try{const C=await q("/api/remote/clipboard");n.value=C.text,A(e.clipboardSynced,"success")}catch{}},ee.querySelector("#clip-send").onclick=async()=>{R.sendControl({type:"clipboard_set",text:n.value}),await q("/api/remote/clipboard",{method:"POST",body:JSON.stringify({text:n.value})}).catch(()=>{}),A(e.clipboardSynced,"success"),w()},requestAnimationFrame(()=>n.focus())};i.querySelector("#rm-clip").onclick=pt,i.querySelector("#hud-clip").onclick=pt;const Mt=n=>n.code==="F11"||n.key==="F11"||n.ctrlKey&&n.altKey&&(n.code==="KeyF"||n.key.toLowerCase()==="f"),ut=n=>{if(!r){if(Mt(n)){n.preventDefault(),n.stopPropagation(),n.repeat||(M.add(n.code||n.key),N.releaseModifiers({ctrl:n.ctrlKey,alt:n.altKey,shift:n.shiftKey,meta:n.metaKey}),Pe());return}document.activeElement&&["INPUT","TEXTAREA","SELECT"].includes(document.activeElement.tagName)&&document.activeElement!==he||N.handleKeyEvent(n,!0)}},ht=n=>{const m=n.code||n.key;if(M.has(m)||M.has(n.code)){M.delete(m),M.delete(n.code),n.preventDefault(),n.stopPropagation();return}r||document.activeElement&&["INPUT","TEXTAREA","SELECT"].includes(document.activeElement.tagName)&&document.activeElement!==he||N.handleKeyEvent(n,!1)};return window.addEventListener("keydown",ut,!0),window.addEventListener("keyup",ht,!0),R.connect(ge.value,E||void 0),{dispose:()=>{ke(),window.removeEventListener("keydown",ut,!0),window.removeEventListener("keyup",ht,!0),document.removeEventListener("fullscreenchange",Ie),document.removeEventListener("webkitfullscreenchange",Ie),g.removeEventListener("mousemove",dt),document.fullscreenElement===g&&document.exitFullscreen().catch(()=>{}),N.dispose(),R.disconnect()}}}function is(){try{const i=localStorage.getItem("link_shortcuts");if(i){const t=JSON.parse(i);if(Array.isArray(t)&&t.length>0)return t}}catch{}return[...ts]}function os(i,t,o,e,a){const l=oe(o);let r=localStorage.getItem("link_theme")||"auto";const d=localStorage.getItem("link_trackpad_speed")||"1.4",p=localStorage.getItem("link_default_quality")||"auto",b=(S,u,E,I)=>`
    <div class="toggle-row">
      <div class="toggle-meta">
        <span class="toggle-title">${s(u)}</span>
        <span class="toggle-desc">${s(E)}</span>
      </div>
      <label class="toggle-switch">
        <input type="checkbox" id="${S}" ${I?"checked":""}>
        <span class="toggle-slider"></span>
      </label>
    </div>
  `;i.innerHTML=`
    <div class="grid-2">
      <div class="card">
        <div class="card-title-row">
          <h2 class="card-title">${c("settings",18)} ${s(l.settingsTitle)}</h2>
        </div>
        <div class="field">
          <label for="s-lang">${c("globe",13)} ${s(l.language)}</label>
          <select id="s-lang">
            <option value="ko" ${o==="ko"?"selected":""}>한국어</option>
            <option value="en" ${o==="en"?"selected":""}>English</option>
          </select>
        </div>
        <div class="field">
          <label>${s(l.theme)}</label>
          <div class="theme-cards" id="s-theme-cards">
            <button type="button" class="theme-card ${r==="auto"?"active":""}" data-theme-opt="auto">
              <span class="theme-card-title">${c("monitor",14)} ${s(l.themeAuto)}</span>
              <span class="theme-card-desc">${s(l.themeAutoDesc)}</span>
            </button>
            <button type="button" class="theme-card ${r==="dark"?"active":""}" data-theme-opt="dark">
              <span class="theme-card-title">${c("moon",14)} ${s(l.themeDark)}</span>
              <span class="theme-card-desc">${s(l.themeDarkDesc)}</span>
            </button>
            <button type="button" class="theme-card ${r==="light"?"active":""}" data-theme-opt="light">
              <span class="theme-card-title">${c("sun",14)} ${s(l.themeLight)}</span>
              <span class="theme-card-desc">${s(l.themeLightDesc)}</span>
            </button>
          </div>
        </div>
        <div class="field">
          <label for="s-speed">${s(l.trackpadSpeed)}: <strong id="s-speed-val">${s(d)}</strong>x</label>
          <input type="range" id="s-speed" min="0.5" max="3.0" step="0.1" value="${s(d)}">
        </div>
        <div class="field" style="margin-bottom:0">
          <label for="s-quality">${s(l.defaultQuality)}</label>
          <select id="s-quality">
            <option value="auto" ${p==="auto"?"selected":""}>${s(l.qualityAuto)}</option>
            <option value="crisp" ${p==="crisp"?"selected":""}>${s(l.qualityCrisp)}</option>
            <option value="balanced" ${p==="balanced"?"selected":""}>${s(l.qualityBalanced)}</option>
            <option value="low" ${p==="low"?"selected":""}>${s(l.qualityLow)}</option>
          </select>
        </div>
      </div>

      <div class="card">
        <div class="card-title-row">
          <h2 class="card-title">${c("shield",18)} ${s(l.hostPermissions)}</h2>
        </div>
        <div>
          ${b("p-remote",l.permRemote,l.permRemoteDesc,t.permissions.allow_remote)}
          ${b("p-files",l.permFiles,l.permFilesDesc,t.permissions.allow_files)}
          ${b("p-write",l.permWrite,l.permWriteDesc,t.permissions.allow_file_write)}
          ${b("p-clip",l.permClipboard,l.permClipboardDesc,t.permissions.allow_clipboard)}
          ${b("p-audio",l.permAudio,l.permAudioDesc,t.permissions.allow_audio)}
        </div>
      </div>
    </div>
  `,i.querySelector("#s-lang").onchange=S=>{const u=S.target.value;kt(u),e(u)};const h=i.querySelector("#s-theme-cards");h.querySelectorAll("[data-theme-opt]").forEach(S=>{S.onclick=()=>{const u=S.dataset.themeOpt||"auto";r=u,localStorage.setItem("link_theme",u),document.documentElement.setAttribute("data-theme",u),h.querySelectorAll("[data-theme-opt]").forEach(E=>{E.classList.toggle("active",E.dataset.themeOpt===u)}),A(l.saved,"success")}});const x=i.querySelector("#s-speed"),y=i.querySelector("#s-speed-val");x.oninput=()=>{y.textContent=x.value,localStorage.setItem("link_trackpad_speed",x.value)},i.querySelector("#s-quality").onchange=S=>{localStorage.setItem("link_default_quality",S.target.value),A(l.saved,"success")};const v=["p-remote","p-files","p-write","p-clip","p-audio"],_=async()=>{const S={allow_remote:i.querySelector("#p-remote").checked,allow_files:i.querySelector("#p-files").checked,allow_file_write:i.querySelector("#p-write").checked,allow_clipboard:i.querySelector("#p-clip").checked,allow_audio:i.querySelector("#p-audio").checked},u=await q("/api/settings/permissions",{method:"PUT",body:JSON.stringify(S)});a({...t,permissions:u}),A(l.saved,"success")};return v.forEach(S=>{i.querySelector(`#${S}`).onchange=_}),()=>{}}function ns(i,t,o){const e=oe(o);if(!t.permissions.allow_files)return i.innerHTML=`<div class="card"><p>${s(e.filesDisabled)}</p></div>`,()=>{};let a=null,l=null;i.innerHTML=`
    <div id="v-player-wrap" style="display:none;margin-bottom:16px"></div>
    <div class="card">
      <div class="card-title-row">
        <h2 class="card-title">${c("video",18)} ${s(e.videoTitle)}</h2>
        <button type="button" class="btn sm" id="v-refresh">${c("refresh",13)} ${s(e.scanLan)}</button>
      </div>
      <div id="v-grid" class="video-grid"></div>
    </div>
  `;const r=i.querySelector("#v-player-wrap"),d=i.querySelector("#v-grid"),p=async(y,v,_)=>{!Number.isFinite(v)||v<1||await q("/api/video/resume",{method:"PUT",body:JSON.stringify({path:y.path,position_sec:v,duration_sec:Number.isFinite(_)?_:null})}).catch(()=>{})},b=()=>{a!==null&&(window.clearInterval(a),a=null);const y=r.querySelector("video");y&&l&&p(l,y.currentTime,y.duration),r.style.display="none",r.innerHTML="",l=null},h=(y,v=!1)=>{b(),l=y;const _=te(`/api/video/stream?path=${encodeURIComponent(y.path)}${v?"&transmux=1":""}`),S=te(`/api/files/download?path=${encodeURIComponent(y.path)}&download=1`);r.style.display="block",r.innerHTML=`
      <div class="card">
        <div class="card-title-row" style="margin-bottom:12px">
          <strong style="display:inline-flex;align-items:center;gap:8px;word-break:break-word">${c("play",16)} ${s(y.name)}</strong>
          <button type="button" class="btn sm icon-btn" id="v-close" title="${s(e.close)}" aria-label="${s(e.close)}">${c("x",15)}</button>
        </div>
        ${y.resume&&y.resume.position_sec>5?`<div class="row" id="v-resume-bar" style="margin-bottom:12px;padding:10px 14px;border-radius:10px;background:rgba(99,102,241,0.14);border:1px solid rgba(99,102,241,0.28)">
                <span style="font-size:13px">${s(e.videoResumePrompt)} <strong>${yt(y.resume.position_sec)}</strong></span>
                <button type="button" class="btn sm primary" id="v-do-resume">${c("play",13)} ${s(e.videoResumeBtn)}</button>
                <button type="button" class="btn sm" id="v-do-restart">${s(e.videoRestartBtn)}</button>
              </div>`:""}
        <video class="cinema-player" id="v-video" controls playsinline crossorigin="anonymous">
          <source src="${_}" type="${v?"video/mp4":as(y.extension)}">
          ${y.subtitles.map((W,T)=>`<track kind="subtitles" label="${s(W.label)}" srclang="${s(W.lang)}" src="${te(`/api/video/subtitle?path=${encodeURIComponent(W.path)}`)}" ${T===0?"default":""}>`).join("")}
        </video>
        <div class="row" style="margin-top:12px">
          <button type="button" class="btn sm" id="v-back10">-10s</button>
          <button type="button" class="btn sm" id="v-fwd10">+10s</button>
          <select id="v-speed" style="width:auto">
            <option value="0.75">0.75x</option>
            <option value="1" selected>1.0x</option>
            <option value="1.25">1.25x</option>
            <option value="1.5">1.5x</option>
            <option value="2">2.0x</option>
          </select>
          <select id="v-sub-sel" style="width:auto">
            <option value="-1">${s(e.videoNoSubtitles)}</option>
            ${y.subtitles.map((W,T)=>`<option value="${T}" ${T===0?"selected":""}>${s(e.videoSubtitles)}: ${s(W.label)}</option>`).join("")}
          </select>
          <button type="button" class="btn sm" id="v-pip">${c("pip",14)} ${s(e.videoPip)}</button>
          ${!y.native_playable&&!v&&y.transmux_available?`<button type="button" class="btn sm primary" id="v-transmux">${c("play",13)} ${s(e.videoTransmuxTry)}</button>`:""}
          <a class="btn sm" href="${s(S)}" download="${s(y.name)}" style="text-decoration:none">${c("download",13)} ${s(e.download)}</a>
        </div>
        ${y.native_playable?"":`<p style="font-size:12px;color:var(--muted);margin:10px 0 0">${s(e.videoTransmuxNote)}</p>`}
      </div>
    `;const u=r.querySelector("#v-video");r.querySelector("#v-close").onclick=()=>b(),r.querySelector("#v-back10").onclick=()=>{u.currentTime=Math.max(0,u.currentTime-10)},r.querySelector("#v-fwd10").onclick=()=>{u.currentTime+=10},r.querySelector("#v-speed").onchange=W=>{u.playbackRate=Number(W.target.value)},r.querySelector("#v-sub-sel").onchange=W=>{const T=Number(W.target.value);for(let $=0;$<u.textTracks.length;$++)u.textTracks[$].mode=$===T?"showing":"disabled"},r.querySelector("#v-pip").onclick=()=>{document.pictureInPictureElement?document.exitPictureInPicture().catch(()=>{}):u.requestPictureInPicture?.().catch(()=>{})};const E=r.querySelector("#v-transmux");E&&(E.onclick=()=>h(y,!0));const I=r.querySelector("#v-do-resume"),P=r.querySelector("#v-do-restart");if(I&&y.resume){const W=y.resume.position_sec;I.onclick=()=>{u.currentTime=W,u.play().catch(()=>{}),r.querySelector("#v-resume-bar")?.remove()}}P&&(P.onclick=()=>{u.currentTime=0,u.play().catch(()=>{}),r.querySelector("#v-resume-bar")?.remove()}),u.onpause=()=>p(y,u.currentTime,u.duration),a=window.setInterval(()=>{u.paused||p(y,u.currentTime,u.duration)},5e3)},x=async()=>{const y=await q("/api/video/library").catch(()=>[]);if(y.length===0){d.innerHTML=`<p style="color:var(--muted)">${s(e.videoEmpty)}</p>`;return}d.innerHTML=y.map((v,_)=>{const S=v.resume&&v.resume.duration_sec&&v.resume.duration_sec>0?Math.min(100,Math.max(2,Math.round(v.resume.position_sec/v.resume.duration_sec*100))):v.resume&&v.resume.position_sec>5?35:0;return`
          <div class="card video-card" data-vid-idx="${_}">
            <div class="video-poster">
              <div class="video-poster-pills">
                <span class="badge">${s(v.extension.toUpperCase())}</span>
                ${v.subtitles.length>0?`<span class="badge ok">${s(e.videoSubtitles)} ${v.subtitles.length}</span>`:""}
              </div>
              <div class="video-play-badge">${c("play",20)}</div>
              ${S>0?`<div class="resume-progress"><div class="resume-progress-fill" style="width:${S}%"></div></div>`:""}
            </div>
            <div class="video-card-body">
              <div style="font-weight:600;font-size:13.5px;margin-bottom:6px;word-break:break-word;line-height:1.35">${s(v.name)}</div>
              <div class="row" style="font-size:12px;color:var(--muted);justify-content:space-between">
                <span>${$t(v.size)}</span>
                ${v.resume?`<span class="badge warn">${yt(v.resume.position_sec)}</span>`:""}
              </div>
            </div>
          </div>
        `}).join(""),d.querySelectorAll("[data-vid-idx]").forEach(v=>{v.onclick=()=>{const _=Number(v.dataset.vidIdx);y[_]&&h(y[_])}})};return i.querySelector("#v-refresh").onclick=()=>x(),x(),()=>b()}function as(i){switch(i.toLowerCase()){case"mp4":case"m4v":return"video/mp4";case"mov":return"video/quicktime";case"webm":return"video/webm";case"mkv":return"video/x-matroska";case"avi":return"video/x-msvideo";default:return"video/mp4"}}let G=zt(),Y="remote",O=null,Q=null;function Fe(){const i=localStorage.getItem("link_theme")||"auto";return i==="dark"||i==="light"?i:window.matchMedia("(prefers-color-scheme: light)").matches?"light":"dark"}function ls(i){localStorage.setItem("link_theme",i),document.documentElement.setAttribute("data-theme",i)}function Tt(){const i=Fe()==="dark"?"light":"dark";ls(i)}document.documentElement.setAttribute("data-theme",localStorage.getItem("link_theme")||"auto");"serviceWorker"in navigator&&navigator.serviceWorker.register("./sw.js").catch(()=>{});const je=document.getElementById("app");async function rs(){if(location.hash.startsWith("#token=")){const i=decodeURIComponent(location.hash.slice(7));i&&be(i),history.replaceState(null,"",location.pathname+location.search)}if(Ee())try{O=await Ge(),Ce();return}catch{be(null)}fe()}function cs(i){const t=i.replace(/\D/g,"").slice(0,10);return t.length>5?`${t.slice(0,5)}-${t.slice(5)}`:t}function fe(i=""){Q&&(Q(),Q=null);const t=oe(G),o=localStorage.getItem("link_device_name")||navigator.platform||"Browser Viewer",e=Fe()==="dark";je.innerHTML=`
    <header class="topbar">
      <div class="brand">
        <img src="./icon.svg" alt="">
        <span>${s(t.appName)}</span>
        <span class="badge violet">${s(t.studioBadge)}</span>
      </div>
      <div class="topbar-actions">
        <button type="button" class="btn sm icon-btn ghost" id="gate-theme" title="${s(t.theme)}" aria-label="${s(t.theme)}">
          ${c(e?"sun":"moon",16)}
        </button>
        <select id="gate-lang" style="width:auto;padding:5px 10px;font-size:12px" aria-label="${s(t.language)}">
          <option value="ko" ${G==="ko"?"selected":""}>한국어</option>
          <option value="en" ${G==="en"?"selected":""}>English</option>
        </select>
      </div>
    </header>
    <main class="auth-backdrop">
      <div class="auth-wrap">
        <div class="auth-hero">
          <div class="auth-logo-glow">
            <img src="./icon.svg" alt="">
          </div>
          <h1 style="margin:0;font-size:24px;letter-spacing:-0.02em">${s(t.pairTitle)}</h1>
          <p style="margin:0;color:var(--muted);font-size:13.5px;max-width:380px;line-height:1.5">${s(t.tagline)}</p>
        </div>
        <div class="auth-card">
          <p style="margin:0 0 16px;color:var(--muted);font-size:13px;text-align:center">${s(t.pairSubtitle)}</p>
          ${i?`<div class="badge err" style="width:100%;justify-content:center;padding:8px 12px;margin-bottom:14px">${c("alert",14)} ${s(i)}</div>`:""}
          <form id="pair-form">
            <div class="field">
              <label for="pair-code">${c("key",13)} ${s(t.pairingCode)}</label>
              <input type="text" class="otp-code-input" id="pair-code" inputmode="numeric" autocomplete="one-time-code" maxlength="11" placeholder="${s(t.pairingPlaceholder)}" required>
            </div>
            <div class="field">
              <label for="pair-name">${c("monitor",13)} ${s(t.deviceName)}</label>
              <input type="text" id="pair-name" value="${s(o)}" placeholder="${s(t.deviceNamePlaceholder)}" required>
            </div>
            <button type="submit" class="btn cta" style="width:100%">
              ${c("shield",16)} ${s(t.connectBtn)}
            </button>
          </form>
          <div id="pair-wait"></div>
        </div>
      </div>
    </main>
  `,document.getElementById("gate-theme").onclick=()=>{Tt(),fe(i)},document.getElementById("gate-lang").onchange=d=>{G=d.target.value,kt(G),fe(i)};const a=document.getElementById("pair-code");a.addEventListener("input",()=>{const d=cs(a.value);a.value!==d&&(a.value=d)});const l=document.getElementById("pair-form"),r=document.getElementById("pair-wait");l.onsubmit=async d=>{d.preventDefault();const p=a.value,b=document.getElementById("pair-name").value.trim()||"Viewer";localStorage.setItem("link_device_name",b);try{const h=await Wt(p,b);h.status==="approved"&&h.token?(be(h.token),O=h.host||await Ge(),A(`${t.connectedTo}: ${O.name}`,"success"),Ce()):h.status==="pending"&&h.request_id&&(r.innerHTML=`<div class="waiting-pill"><span class="waiting-spinner"></span><span>${s(t.waitingApproval)}</span></div>`,ds(h.request_id))}catch(h){fe(h instanceof Error?h.message:String(h))}}}async function ds(i){for(let t=0;t<60;t++){await new Promise(o=>setTimeout(o,1500));try{const o=await Ft(i);if(o.status==="approved"&&o.token){be(o.token),O=o.host||await Ge(),A(`${oe(G).connectedTo}: ${O.name}`,"success"),Ce();return}}catch(o){fe(o instanceof Error?o.message:String(o));return}}}function Ce(){if(!O)return;const i=oe(G),t=Fe()==="dark";je.innerHTML=`
    <header class="topbar">
      <div class="brand">
        <img src="./icon.svg" alt="">
        <div class="topbar-host-pill" title="${s(O.name)}">
          <span class="live-dot"></span>
          <span>${s(O.name)}</span>
        </div>
      </div>
      <nav class="nav-tabs" role="tablist">
        <button class="tab-btn ${Y==="remote"?"active":""}" data-tab="remote">${c("monitor",15)}<span>${s(i.tabRemote)}</span></button>
        <button class="tab-btn ${Y==="files"?"active":""}" data-tab="files">${c("folder",15)}<span>${s(i.tabFiles)}</span></button>
        <button class="tab-btn ${Y==="video"?"active":""}" data-tab="video">${c("video",15)}<span>${s(i.tabVideo)}</span></button>
        <button class="tab-btn ${Y==="devices"?"active":""}" data-tab="devices">${c("users",15)}<span>${s(i.tabDevices)}</span></button>
        <button class="tab-btn ${Y==="settings"?"active":""}" data-tab="settings">${c("settings",15)}<span>${s(i.tabSettings)}</span></button>
      </nav>
      <div class="topbar-actions">
        <button type="button" class="btn sm icon-btn ghost" id="shell-theme" title="${s(i.theme)}" aria-label="${s(i.theme)}">
          ${c(t?"sun":"moon",16)}
        </button>
        <button type="button" class="btn sm icon-btn danger" id="logout-btn" title="${s(i.disconnect)}" aria-label="${s(i.disconnect)}">
          ${c("power",15)}
        </button>
      </div>
    </header>
    <main id="tab-root" class="main-content ${Y==="remote"?"remote-full":""}"></main>
  `,je.querySelectorAll("[data-tab]").forEach(e=>{e.onclick=()=>{Y=e.dataset.tab,Ce()}}),document.getElementById("shell-theme").onclick=()=>{Tt();const e=document.getElementById("shell-theme");e&&(e.innerHTML=c(Fe()==="dark"?"sun":"moon",16))},document.getElementById("logout-btn").onclick=()=>{be(null),O=null,fe()},Q&&(Q(),Q=null);const o=document.getElementById("tab-root");Y==="remote"?Q=ss(o,O,G).dispose:Y==="files"?Q=Jt(o,O,G):Y==="video"?Q=ns(o,O,G):Y==="devices"?Q=Gt(o,O,G):Y==="settings"&&(Q=os(o,O,G,e=>{G=e,Ce()},e=>{O=e}))}rs();
