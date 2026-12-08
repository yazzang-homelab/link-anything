(function(){const t=document.createElement("link").relList;if(t&&t.supports&&t.supports("modulepreload"))return;for(const a of document.querySelectorAll('link[rel="modulepreload"]'))e(a);new MutationObserver(a=>{for(const l of a)if(l.type==="childList")for(const r of l.addedNodes)r.tagName==="LINK"&&r.rel==="modulepreload"&&e(r)}).observe(document,{childList:!0,subtree:!0});function s(a){const l={};return a.integrity&&(l.integrity=a.integrity),a.referrerPolicy&&(l.referrerPolicy=a.referrerPolicy),a.crossOrigin==="use-credentials"?l.credentials="include":a.crossOrigin==="anonymous"?l.credentials="omit":l.credentials="same-origin",l}function e(a){if(a.ep)return;a.ep=!0;const l=s(a);fetch(a.href,l)}})();function rt(o){const t=new Uint8Array(o);return crypto.getRandomValues(t),Array.from(t,s=>s.toString(16).padStart(2,"0")).join("")}function Le(){const o="link_viewer_id";let t=localStorage.getItem(o);return t||(t=`web-${rt(8)}`,localStorage.setItem(o,t)),t}function ct(){return localStorage.getItem("link_device_name")||navigator.platform||"Web Viewer"}function he(){return localStorage.getItem("link_session_token")}function ne(o){o?localStorage.setItem("link_session_token",o):localStorage.removeItem("link_session_token")}function et(){const o=navigator.userAgent.toLowerCase();return/iphone|ipad|ipod/.test(o)?"ios":/android/.test(o)?"android":/mac os x/.test(o)?"macos":/windows/.test(o)?"windows":/linux/.test(o)?"linux":"web"}function ee(o){const t=he()||"",s=o.includes("?")?"&":"?";return`${o}${s}token=${encodeURIComponent(t)}`}async function _(o,t={}){const s=new Headers(t.headers||{}),e=he();e&&s.set("Authorization",`Bearer ${e}`),t.body&&!(t.body instanceof FormData)&&!s.has("Content-Type")&&s.set("Content-Type","application/json");const a=await fetch(o,{...t,headers:s});if(a.status===401)throw ne(null),new Error("UNAUTHORIZED");if(!a.ok){const r=await a.text();let d=r;try{const c=JSON.parse(r);c.error&&(d=c.error)}catch{}throw new Error(d||`HTTP ${a.status}`)}return(a.headers.get("content-type")||"").includes("application/json")?await a.json():await a.text()}async function dt(o,t){return _("/api/auth/pair",{method:"POST",body:JSON.stringify({code:o,device_id:Le(),device_name:t,os:et()})})}async function ut(o){return _(`/api/auth/pair/status?request_id=${encodeURIComponent(o)}`)}async function Pe(){return _("/api/host")}async function pt(){return _("/api/remote/displays")}async function ht(){return _("/api/remote/sessions")}async function mt(o){return _("/api/remote/sessions/policy",{method:"POST",body:JSON.stringify({policy:o})})}async function Qe(o,t,s){const e={role:t};return s!==void 0&&(e.grant_lock=s),_(`/api/remote/sessions/${encodeURIComponent(o)}/role`,{method:"POST",body:JSON.stringify(e)})}async function ft(o){return _(`/api/remote/sessions/${encodeURIComponent(o)}`,{method:"DELETE"})}function tt(o){if(o<1024)return`${o} B`;const t=["KB","MB","GB","TB"];let s=o,e=-1;for(;s>=1024&&e<t.length-1;)s/=1024,e++;return`${s.toFixed(s>=10?1:2)} ${t[e]}`}function Xe(o){if(!o||!Number.isFinite(o))return"0:00";const t=Math.floor(o),s=Math.floor(t/3600),e=Math.floor(t%3600/60),a=t%60;return s>0?`${s}:${String(e).padStart(2,"0")}:${String(a).padStart(2,"0")}`:`${e}:${String(a).padStart(2,"0")}`}function i(o){return o.replace(/[&<>"']/g,t=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"})[t]||t)}const yt={appName:"Link Anything",tagline:"어디서나 모든 기기를 연결하는 오픈소스 원격 제어 · 파일 · 영상",pairTitle:"호스트에 연결하기",pairSubtitle:"호스트 터미널에 표시된 10자리 연결 코드를 입력하세요.",pairingCode:"10자리 연결 코드",pairingPlaceholder:"12345-67890",deviceName:"내 기기 이름",deviceNamePlaceholder:"예: 내 iPhone / 노트북",connectBtn:"연결하기",waitingApproval:"호스트에서 연결 승인을 기다리는 중입니다...",relayConnectTitle:"릴레이로 원격 연결 (WAN)",relayUrl:"릴레이 WebSocket URL",relayCode:"릴레이 10자리 코드",connectRelayBtn:"릴레이로 접속",tabRemote:"원격 화면",tabFiles:"파일 탐색",tabVideo:"영상 재생",tabDevices:"기기 · 연결",tabSettings:"설정",disconnect:"연결 해제",connectedTo:"연결됨",statusConnecting:"연결 중...",statusConnected:"연결됨",statusFallback:"WS 스트림",statusDisconnected:"연결 끊김",reconnect:"다시 연결",displayLabel:"모니터",refreshDisplays:"모니터 목록 새로고침",transportAuto:"자동 전송",transportWebrtc:"WebRTC H.264",transportWsH264:"WS H.264 (WebCodecs)",transportWsH264SecureNote:"WS H.264 (HTTPS 필요)",transportWsTile:"WS 타일 델타",transportWsMjpeg:"WS MJPEG",qualityAuto:"화질: 자동 (1080p60)",qualityCrisp:"화질: 선명 (4K60)",qualityBalanced:"화질: 균형 (1600p30)",qualityLow:"화질: 저대역폭 (20fps)",modeTrackpad:"트랙패드",modeDirect:"직접 터치",modeMouse:"데스크톱 마우스",imeToggle:"한/영",keyboardBtn:"키보드",clipboardBtn:"클립보드",audioOn:"소리 켜짐",audioOff:"소리 꺼짐",fullscreen:"전체화면",exitFullscreen:"전체화면 종료",pinHud:"HUD 고정",unpinHud:"HUD 고정 해제",controlsBtn:"제어",diagnosticsTitle:"스트림 진단 정보",diagTransport:"전송 방식",diagCodec:"코덱",diagEncoder:"인코더",diagCapture:"캡처 백엔드",diagResolution:"해상도 / FPS",diagBitrate:"비트레이트",diagRtt:"왕복 지연 (RTT)",diagDropped:"드롭된 프레임",diagEncodeMs:"인코드 지연",roleController:"제어 가능",roleViewOnly:"보기 전용",inputLockYou:"입력 제어권 보유",inputLockOther:"다른 기기가 제어 중",inputHostPriority:"호스트 우선 제어 중",requestControl:"제어권 요청",releaseControl:"제어권 반납",remoteDisabled:"호스트 설정에서 원격 화면 제어가 꺼져 있습니다.",trackpadHint:"한 손가락 이동 · 탭 클릭 · 두 손가락 탭 우클릭 · 두 손가락 스크롤 · 길게 눌러 드래그 · 핀치 확대 · F11 / Ctrl+Alt+F 전체화면",clipboardTitle:"클립보드 동기화",clipboardFetch:"호스트에서 가져오기",clipboardSend:"호스트로 보내기",clipboardPlaceholder:"공유할 텍스트를 입력하세요...",shortcutAdd:"+ 단축키",shortcutModalTitle:"사용자 단축키 추가",shortcutCustomPrompt:"단축키 조합 (예: Ctrl+Shift+T 또는 Alt+F4)",shortcutPlaceholder:"Ctrl+Shift+T",filesTitle:"파일 탐색기",filesDisabled:"호스트 설정에서 파일 탐색이 꺼져 있습니다.",searchFiles:"현재 폴더 검색...",sortName:"이름순",sortSize:"크기순",sortTime:"수정일순",favorites:"즐겨찾기",pinFolder:"현재 폴더 즐겨찾기",uploadBtn:"파일 올리기",newFolderBtn:"새 폴더",newFolderTitle:"새 폴더 만들기",newFolderPrompt:"폴더 이름",renameTitle:"이름 변경",renamePrompt:"새 이름",deleteTitle:"항목 삭제",deleteConfirm:"이 항목을 삭제하시겠습니까?",download:"내려받기",preview:"미리보기",rename:"이름 변경",delete:"삭제",close:"닫기",confirm:"확인",cancel:"취소",emptyFolder:"폴더가 비어 있습니다.",videoTitle:"영상 라이브러리",videoEmpty:"공유 폴더에서 영상을 찾지 못했습니다.",videoSubtitles:"자막",videoNoSubtitles:"자막 없음",videoPip:"작은 화면 (PiP)",videoResumePrompt:"이전 시청 위치가 있습니다:",videoResumeBtn:"이어보기",videoRestartBtn:"처음부터",videoTransmuxNote:"브라우저가 이 형식을 바로 재생하지 못하면 ffmpeg 실시간 변환을 시도하거나 파일을 내려받을 수 있습니다.",videoTransmuxTry:"실시간 변환(transmux) 재생 시도",devicesTitle:"기기 및 연결 관리",hostCapabilities:"호스트 기능 및 백엔드",hwEncoders:"하드웨어 인코더",noHwEncoders:"소프트웨어 (OpenH264)",liveViewers:"실시간 연결된 뷰어",noLiveViewers:"현재 연결된 원격 뷰어가 없습니다.",arbitrationPolicy:"입력 제어 정책",policyShared:"공유 제어 (Shared)",policySingleLock:"단독 제어권 (Single Lock)",policyHostPriority:"호스트 우선 (Host Priority)",grantLock:"제어권 부여",makeController:"제어 허용",makeViewOnly:"보기 전용",kickViewer:"연결 끊기",kickViewerConfirm:"이 뷰어 세션을 강제로 종료하시겠습니까?",lanHosts:"같은 네트워크(LAN) 기기",scanLan:"새로고침",noLanHosts:"검색된 LAN 호스트가 없습니다.",pendingApprovals:"승인 대기 중인 요청",approve:"승인",deny:"거부",trustedDevices:"등록된 신뢰 기기",revoke:"권한 해제",rotateCode:"새 10자리 코드 발급",currentCode:"현재 연결 코드",settingsTitle:"설정",language:"언어",theme:"테마",themeAuto:"시스템 자동",themeDark:"다크",themeLight:"라이트",trackpadSpeed:"트랙패드 감도",defaultQuality:"기본 화질",hanYeongKey:"한/영 전환 키 동작",hostPermissions:"호스트 접근 권한",permRemote:"원격 화면 · 입력 허용",permFiles:"파일 탐색 · 스트리밍 허용",permWrite:"파일 업로드 · 수정 · 삭제 허용",permClipboard:"클립보드 동기화 허용",permAudio:"시스템 오디오 전송 허용",saved:"저장됨"},bt={appName:"Link Anything",tagline:"Open-source cross-platform remote desktop, files & video streaming",pairTitle:"Connect to Host",pairSubtitle:"Enter the 10-digit pairing code shown on the host terminal.",pairingCode:"10-digit Pairing Code",pairingPlaceholder:"12345-67890",deviceName:"This Device Name",deviceNamePlaceholder:"e.g. My iPhone / Laptop",connectBtn:"Connect",waitingApproval:"Waiting for host approval...",relayConnectTitle:"Connect via Relay (WAN)",relayUrl:"Relay WebSocket URL",relayCode:"Relay 10-digit Code",connectRelayBtn:"Connect via Relay",tabRemote:"Remote",tabFiles:"Files",tabVideo:"Videos",tabDevices:"Devices",tabSettings:"Settings",disconnect:"Disconnect",connectedTo:"Connected",statusConnecting:"Connecting...",statusConnected:"Connected",statusFallback:"WS Stream",statusDisconnected:"Disconnected",reconnect:"Reconnect",displayLabel:"Display",refreshDisplays:"Refresh displays",transportAuto:"Auto Transport",transportWebrtc:"WebRTC H.264",transportWsH264:"WS H.264 (WebCodecs)",transportWsH264SecureNote:"WS H.264 (HTTPS only)",transportWsTile:"WS Tile Delta",transportWsMjpeg:"WS MJPEG",qualityAuto:"Quality: Auto (1080p60)",qualityCrisp:"Quality: Crisp (4K60)",qualityBalanced:"Quality: Balanced (1600p30)",qualityLow:"Quality: Low (20fps)",modeTrackpad:"Trackpad",modeDirect:"Direct Touch",modeMouse:"Desktop Mouse",imeToggle:"한/영",keyboardBtn:"Keyboard",clipboardBtn:"Clipboard",audioOn:"Audio On",audioOff:"Audio Off",fullscreen:"Fullscreen",exitFullscreen:"Exit Fullscreen",pinHud:"Pin HUD",unpinHud:"Unpin HUD",controlsBtn:"Controls",diagnosticsTitle:"Stream Diagnostics",diagTransport:"Transport",diagCodec:"Codec",diagEncoder:"Encoder",diagCapture:"Capture",diagResolution:"Resolution / FPS",diagBitrate:"Bitrate",diagRtt:"RTT",diagDropped:"Dropped Frames",diagEncodeMs:"Encode Time",roleController:"Controller",roleViewOnly:"View-Only",inputLockYou:"Input Lock Held",inputLockOther:"Locked by Another Viewer",inputHostPriority:"Host Priority Active",requestControl:"Request Control",releaseControl:"Release Control",remoteDisabled:"Remote desktop control is disabled in host settings.",trackpadHint:"1-finger move · Tap click · 2-finger tap right-click · 2-finger scroll · Long-press drag · Pinch zoom · F11 / Ctrl+Alt+F fullscreen",clipboardTitle:"Clipboard Sync",clipboardFetch:"Fetch from Host",clipboardSend:"Send to Host",clipboardPlaceholder:"Enter text to send to host...",shortcutAdd:"+ Shortcut",shortcutModalTitle:"Add Custom Shortcut",shortcutCustomPrompt:"Shortcut combo (e.g. Ctrl+Shift+T or Alt+F4)",shortcutPlaceholder:"Ctrl+Shift+T",filesTitle:"File Explorer",filesDisabled:"File browsing is disabled in host settings.",searchFiles:"Filter current folder...",sortName:"Name",sortSize:"Size",sortTime:"Modified",favorites:"Favorites",pinFolder:"Pin Current Folder",uploadBtn:"Upload",newFolderBtn:"New Folder",newFolderTitle:"Create New Folder",newFolderPrompt:"Folder name",renameTitle:"Rename Item",renamePrompt:"New name",deleteTitle:"Delete Item",deleteConfirm:"Are you sure you want to delete this item?",download:"Download",preview:"Preview",rename:"Rename",delete:"Delete",close:"Close",confirm:"Confirm",cancel:"Cancel",emptyFolder:"Folder is empty.",videoTitle:"Video Library",videoEmpty:"No video files found in shared roots.",videoSubtitles:"Subtitles",videoNoSubtitles:"No subtitles",videoPip:"Picture-in-Picture",videoResumePrompt:"Saved playback position:",videoResumeBtn:"Resume",videoRestartBtn:"Start Over",videoTransmuxNote:"If this container is not natively playable by your browser, try on-the-fly ffmpeg transmuxing or download the file.",videoTransmuxTry:"Try Live Transmux",devicesTitle:"Devices & Connections",hostCapabilities:"Host Capabilities",hwEncoders:"HW Encoders",noHwEncoders:"Software (OpenH264)",liveViewers:"Live Connected Viewers",noLiveViewers:"No active remote viewers connected.",arbitrationPolicy:"Input Arbitration Policy",policyShared:"Shared Control",policySingleLock:"Single Lock",policyHostPriority:"Host Priority",grantLock:"Grant Lock",makeController:"Controller",makeViewOnly:"View-Only",kickViewer:"Kick",kickViewerConfirm:"Disconnect this active viewer session?",lanHosts:"LAN Discovered Hosts",scanLan:"Refresh",noLanHosts:"No peer hosts discovered on LAN.",pendingApprovals:"Pending Approvals",approve:"Approve",deny:"Deny",trustedDevices:"Trusted Devices",revoke:"Revoke",rotateCode:"Rotate 10-digit Code",currentCode:"Current Pairing Code",settingsTitle:"Settings",language:"Language",theme:"Theme",themeAuto:"Auto",themeDark:"Dark",themeLight:"Light",trackpadSpeed:"Trackpad Sensitivity",defaultQuality:"Default Quality",hanYeongKey:"Han/Yeong Key Action",hostPermissions:"Host Permissions",permRemote:"Allow Remote Screen & Input",permFiles:"Allow File Browsing & Streaming",permWrite:"Allow File Upload, Rename & Delete",permClipboard:"Allow Clipboard Sync",permAudio:"Allow System Audio Streaming",saved:"Saved"};function vt(){const o=localStorage.getItem("link_lang");return o==="ko"||o==="en"?o:navigator.language.toLowerCase().startsWith("ko")?"ko":"en"}function st(o){localStorage.setItem("link_lang",o)}function te(o){return o==="ko"?yt:bt}function qe(o,t){return new Promise(s=>{const e=document.activeElement;o.innerHTML=`
      <div class="modal-backdrop" role="presentation">
        <div class="modal modal-sm" role="dialog" aria-modal="true" aria-labelledby="dlg-title">
          <div class="row" style="justify-content:space-between;margin-bottom:12px">
            <strong id="dlg-title">${i(t.title)}</strong>
            <button type="button" class="btn sm" id="dlg-x" aria-label="${i(t.cancelLabel)}">✕</button>
          </div>
          <form id="dlg-form">
            <div class="field">
              ${t.label?`<label for="dlg-input">${i(t.label)}</label>`:""}
              <input type="text" id="dlg-input" value="${i(t.initialValue||"")}" placeholder="${i(t.placeholder||"")}" autocomplete="off">
            </div>
            <div class="row" style="justify-content:flex-end;margin-top:14px">
              <button type="button" class="btn" id="dlg-cancel">${i(t.cancelLabel)}</button>
              <button type="submit" class="btn primary">${i(t.confirmLabel)}</button>
            </div>
          </form>
        </div>
      </div>
    `;const a=o.querySelector("#dlg-input"),l=o.querySelector("#dlg-form"),r=o.querySelector(".modal-backdrop"),d=h=>{window.removeEventListener("keydown",c,!0),o.innerHTML="",e?.focus?.(),s(h)},c=h=>{h.key==="Escape"&&(h.preventDefault(),h.stopPropagation(),d(null))};window.addEventListener("keydown",c,!0),r.onclick=h=>{h.target===r&&d(null)},o.querySelector("#dlg-x").onclick=()=>d(null),o.querySelector("#dlg-cancel").onclick=()=>d(null),l.onsubmit=h=>{h.preventDefault();const C=a.value.trim();d(C||null)},requestAnimationFrame(()=>{a.focus(),a.select()})})}function ot(o,t){return new Promise(s=>{const e=document.activeElement;o.innerHTML=`
      <div class="modal-backdrop" role="presentation">
        <div class="modal modal-sm" role="dialog" aria-modal="true" aria-labelledby="cdlg-title">
          <div class="row" style="justify-content:space-between;margin-bottom:10px">
            <strong id="cdlg-title">${i(t.title)}</strong>
            <button type="button" class="btn sm" id="cdlg-x" aria-label="${i(t.cancelLabel)}">✕</button>
          </div>
          <p style="margin:0 0 16px;font-size:14px;color:var(--muted);line-height:1.5">${i(t.message)}</p>
          <div class="row" style="justify-content:flex-end">
            <button type="button" class="btn" id="cdlg-cancel">${i(t.cancelLabel)}</button>
            <button type="button" class="btn ${t.danger?"danger":"primary"}" id="cdlg-ok">${i(t.confirmLabel)}</button>
          </div>
        </div>
      </div>
    `;const a=o.querySelector(".modal-backdrop"),l=o.querySelector("#cdlg-ok"),r=c=>{window.removeEventListener("keydown",d,!0),o.innerHTML="",e?.focus?.(),s(c)},d=c=>{c.key==="Escape"&&(c.preventDefault(),c.stopPropagation(),r(!1))};window.addEventListener("keydown",d,!0),a.onclick=c=>{c.target===a&&r(!1)},o.querySelector("#cdlg-x").onclick=()=>r(!1),o.querySelector("#cdlg-cancel").onclick=()=>r(!1),l.onclick=()=>r(!0),requestAnimationFrame(()=>l.focus())})}function gt(o,t,s){const e=te(s);let a=!1;const l=t.capabilities.hw_encoders&&t.capabilities.hw_encoders.length>0?t.capabilities.hw_encoders.map(T=>`<span class="badge ok">${i(T)}</span>`).join(""):`<span class="badge">${i(e.noHwEncoders)}</span>`;o.innerHTML=`
    <div class="grid-2">
      <div class="card">
        <h2 style="margin-top:0;font-size:18px">${i(e.hostCapabilities)}</h2>
        <p style="margin:6px 0"><strong>${i(t.name)}</strong> <span class="badge">${i(t.os)}</span> <span class="badge ok">v${i(t.version)}</span></p>
        <div class="row" style="margin:10px 0">
          <span class="badge">Capture: ${i(t.capabilities.capture_backend)}</span>
          <span class="badge">Input: ${i(t.capabilities.input_backend)}</span>
          <span class="badge">${t.capabilities.audio_available?"Audio: On":"Audio: N/A"}</span>
          <span class="badge">${t.capabilities.ffmpeg_available?"ffmpeg: Yes":"ffmpeg: No"}</span>
        </div>
        <div style="margin:10px 0">
          <div style="font-size:12px;color:var(--muted);margin-bottom:6px">${i(e.hwEncoders)}</div>
          <div class="row">${l}</div>
        </div>
        <div class="row" style="margin-top:14px">
          <span style="font-size:13px;color:var(--muted)">${i(e.currentCode)}: <strong id="d-code">•••••-•••••</strong></span>
          <button type="button" class="btn sm" id="d-rotate">${i(e.rotateCode)}</button>
        </div>
      </div>

      <div class="card">
        <div class="row" style="justify-content:space-between;margin-bottom:10px">
          <h2 style="margin:0;font-size:18px">${i(e.liveViewers)}</h2>
          <div class="row" style="gap:6px">
            <label for="d-policy" style="font-size:12px;color:var(--muted)">${i(e.arbitrationPolicy)}</label>
            <select id="d-policy" style="width:auto;padding:5px 10px;font-size:12px">
              <option value="shared">${i(e.policyShared)}</option>
              <option value="single_lock">${i(e.policySingleLock)}</option>
              <option value="host_priority">${i(e.policyHostPriority)}</option>
            </select>
          </div>
        </div>
        <div id="d-session-meta" class="row" style="margin-bottom:8px;font-size:12px;color:var(--muted)"></div>
        <div id="d-viewers"></div>
      </div>

      <div class="card">
        <div class="row" style="justify-content:space-between;margin-bottom:10px">
          <h2 style="margin:0;font-size:18px">${i(e.lanHosts)}</h2>
          <button type="button" class="btn sm" id="d-scan">${i(e.scanLan)}</button>
        </div>
        <div id="d-lan-list"></div>
      </div>

      <div class="card">
        <h2 style="margin-top:0;font-size:18px">${i(e.pendingApprovals)}</h2>
        <div id="d-pending"></div>
      </div>

      <div class="card">
        <h2 style="margin-top:0;font-size:18px">${i(e.trustedDevices)}</h2>
        <div id="d-trusted"></div>
      </div>
    </div>
    <div id="d-modal"></div>
  `;const r=o.querySelector("#d-code"),d=o.querySelector("#d-policy"),c=o.querySelector("#d-session-meta"),h=o.querySelector("#d-viewers"),C=o.querySelector("#d-lan-list"),$=o.querySelector("#d-pending"),u=o.querySelector("#d-trusted"),b=o.querySelector("#d-modal"),x=T=>{if(document.activeElement!==d&&(d.value=T.policy),c.innerHTML=`
      <span class="badge">${i(T.encoder_backend||"-")}</span>
      <span class="badge">${i(T.capture_backend||"-")}</span>
      <span>${T.viewers.length} active</span>
    `,T.viewers.length===0){h.innerHTML=`<p style="color:var(--muted);font-size:13px;margin:6px 0">${i(e.noLiveViewers)}</p>`;return}h.innerHTML=T.viewers.map(y=>{const k=y.role==="view_only",D=k?"controller":"view_only",v=y.rtt_ms!=null?`${y.rtt_ms} ms`:"-",K=T.policy==="single_lock"&&!y.has_input_lock;return`
          <div class="viewer-row">
            <div class="viewer-info">
              <div class="row" style="gap:6px">
                <strong>${i(y.device_name)}</strong>
                <span class="badge">${i(y.os)}</span>
                <span class="badge">${i(y.transport)}</span>
                <span class="badge ${k?"warn":"ok"}">${i(k?e.roleViewOnly:e.roleController)}</span>
                ${y.has_input_lock&&T.policy==="single_lock"?`<span class="badge ok">${i(e.inputLockYou)}</span>`:""}
              </div>
              <div style="font-size:12px;color:var(--muted);margin-top:4px">
                Display: ${i(y.display_id)} · ${Math.round(y.fps)} fps · ${y.bitrate_kbps} kbps · RTT ${i(v)} · Drop ${y.dropped_frames}
              </div>
            </div>
            <div class="row" style="gap:6px">
              <button type="button" class="btn sm" data-role-sid="${i(y.session_id)}" data-next-role="${D}">
                ${i(k?e.makeController:e.makeViewOnly)}
              </button>
              ${K?`<button type="button" class="btn sm primary" data-lock-sid="${i(y.session_id)}">${i(e.grantLock)}</button>`:""}
              <button type="button" class="btn sm danger" data-kick-sid="${i(y.session_id)}" data-kick-name="${i(y.device_name)}">${i(e.kickViewer)}</button>
            </div>
          </div>
        `}).join(""),h.querySelectorAll("[data-role-sid]").forEach(y=>{y.onclick=async()=>{const k=y.dataset.roleSid||"",D=y.dataset.nextRole||"controller";await Qe(k,D).catch(()=>{}),w()}}),h.querySelectorAll("[data-lock-sid]").forEach(y=>{y.onclick=async()=>{const k=y.dataset.lockSid||"";await Qe(k,"controller",!0).catch(()=>{}),w()}}),h.querySelectorAll("[data-kick-sid]").forEach(y=>{y.onclick=async()=>{const k=y.dataset.kickSid||"",D=y.dataset.kickName||k;await ot(b,{title:e.kickViewer,message:`${e.kickViewerConfirm} (${D})`,confirmLabel:e.kickViewer,cancelLabel:e.cancel,danger:!0})&&(await ft(k).catch(()=>{}),w())}})},w=async()=>{if(!a)try{const T=await ht();a||x(T)}catch{}};d.onchange=async()=>{const T=d.value;await mt(T).catch(()=>{}),w()};const p=async()=>{const[T,y,k,D]=await Promise.all([_("/api/devices/code").catch(()=>({code:""})),_("/api/discovery/lan").catch(()=>[]),_("/api/devices/pending").catch(()=>[]),_("/api/devices").catch(()=>[])]);a||(T.code&&(r.textContent=T.code),C.innerHTML=y.length===0?`<p style="color:var(--muted);font-size:13px">${i(e.noLanHosts)}</p>`:y.map(v=>{const K=v.tls?"https":"http",M=v.addresses[0]||"localhost",g=`${K}://${M}:${v.port}`;return`<div class="row" style="justify-content:space-between;padding:8px 0;border-bottom:1px solid var(--border)">
                <div><strong>${i(v.name)}</strong> <span class="badge">${i(v.os)}</span><div style="font-size:12px;color:var(--muted)">${i(g)}</div></div>
                <a class="btn sm primary" href="${i(g)}" target="_blank" rel="noopener" style="text-decoration:none">${i(e.connectBtn)}</a>
              </div>`}).join(""),$.innerHTML=k.length===0?'<p style="color:var(--muted);font-size:13px">-</p>':k.map(v=>`<div class="row" style="justify-content:space-between;padding:8px 0;border-bottom:1px solid var(--border)">
                <div><strong>${i(v.device_name)}</strong> <span class="badge">${i(v.os)}</span><div style="font-size:12px;color:var(--muted)">${i(v.remote_addr)}</div></div>
                <div class="row">
                  <button type="button" class="btn sm primary" data-app="${i(v.request_id)}">${i(e.approve)}</button>
                  <button type="button" class="btn sm danger" data-deny="${i(v.request_id)}">${i(e.deny)}</button>
                </div>
              </div>`).join(""),$.querySelectorAll("[data-app]").forEach(v=>{v.onclick=async()=>{await _("/api/devices/approve",{method:"POST",body:JSON.stringify({request_id:v.dataset.app,approved:!0})}),p()}}),$.querySelectorAll("[data-deny]").forEach(v=>{v.onclick=async()=>{await _("/api/devices/approve",{method:"POST",body:JSON.stringify({request_id:v.dataset.deny,approved:!1})}),p()}}),u.innerHTML=D.length===0?'<p style="color:var(--muted);font-size:13px">-</p>':D.map(v=>`<div class="row" style="justify-content:space-between;padding:8px 0;border-bottom:1px solid var(--border)">
                <div><strong>${i(v.name)}</strong> <span class="badge">${i(v.os)}</span><div style="font-size:11px;color:var(--muted)">${i(v.device_id)}</div></div>
                <button type="button" class="btn sm danger" data-rev="${i(v.device_id)}">${i(e.revoke)}</button>
              </div>`).join(""),u.querySelectorAll("[data-rev]").forEach(v=>{v.onclick=async()=>{await _(`/api/devices/${encodeURIComponent(v.dataset.rev||"")}`,{method:"DELETE"}),p()}}))};o.querySelector("#d-scan").onclick=()=>{p(),w()},o.querySelector("#d-rotate").onclick=async()=>{const T=await _("/api/devices/rotate-code",{method:"POST"});r.textContent=T.code},p(),w();const H=window.setInterval(w,2e3);return()=>{a=!0,window.clearInterval(H)}}function wt(o,t,s){const e=te(s);if(!t.permissions.allow_files)return o.innerHTML=`<div class="card"><p>${i(e.filesDisabled)}</p></div>`,()=>{};let a="",l="name",r="",d=[],c=[];o.innerHTML=`
    <div class="card" id="files-card">
      <div class="row files-header" style="justify-content:space-between;margin-bottom:12px">
        <h2 style="margin:0;font-size:18px">${i(e.filesTitle)}</h2>
        <div class="row files-actions">
          <button type="button" class="btn sm" id="f-pin">${i(e.pinFolder)}</button>
          <button type="button" class="btn sm" id="f-mkdir" style="display:none">${i(e.newFolderBtn)}</button>
          <label class="btn sm primary" id="f-upload-lbl" style="display:none;cursor:pointer">
            ${i(e.uploadBtn)}
            <input type="file" id="f-upload-input" multiple hidden>
          </label>
        </div>
      </div>
      <div class="row" id="f-roots" style="margin-bottom:8px"></div>
      <div class="row" id="f-favs" style="margin-bottom:10px"></div>
      <div class="breadcrumbs" id="f-breadcrumbs"></div>
      <div class="row files-filter-row" style="margin-bottom:12px">
        <input type="search" id="f-search" placeholder="${i(e.searchFiles)}" style="flex:1;min-width:160px">
        <select id="f-sort" style="width:auto">
          <option value="name">${i(e.sortName)}</option>
          <option value="size">${i(e.sortSize)}</option>
          <option value="mtime">${i(e.sortTime)}</option>
        </select>
      </div>
      <div id="f-upload-progress" style="margin-bottom:8px;font-size:12px;color:var(--accent-2)"></div>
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
  `;const h=o.querySelector("#files-card"),C=o.querySelector("#f-roots"),$=o.querySelector("#f-favs"),u=o.querySelector("#f-breadcrumbs"),b=o.querySelector("#f-tbody"),x=o.querySelector("#f-search"),w=o.querySelector("#f-sort"),p=o.querySelector("#f-mkdir"),H=o.querySelector("#f-upload-lbl"),T=o.querySelector("#f-upload-input"),y=o.querySelector("#f-upload-progress"),k=o.querySelector("#f-modal"),D=async()=>{c=await _("/api/files/favorites").catch(()=>[]),$.innerHTML=c.length===0?"":`<span style="font-size:12px;color:var(--muted)">★ ${i(e.favorites)}:</span>`+c.map(g=>`<button type="button" class="btn sm" data-fav="${i(g.path)}">${i(g.label)}</button>`).join(""),$.querySelectorAll("[data-fav]").forEach(g=>{g.onclick=()=>v(g.dataset.fav||"")})},v=async g=>{a=g;const F=`/api/files/list?path=${encodeURIComponent(g)}&sort=${encodeURIComponent(l)}&q=${encodeURIComponent(r)}`,q=await _(F);a=q.path,p.style.display=q.writable?"inline-flex":"none",H.style.display=q.writable?"inline-flex":"none";const U=q.path.split("/").filter(Boolean);if(u.innerHTML=(q.parent?`<button type="button" class="btn sm" data-nav="${i(q.parent)}">↑</button>`:"")+'<button type="button" class="btn sm" data-nav="/">/</button>'+U.map((m,L)=>{const A="/"+U.slice(0,L+1).join("/");return`<span style="color:var(--muted)">/</span><button type="button" class="btn sm" data-nav="${i(A)}">${i(m)}</button>`}).join(""),u.querySelectorAll("[data-nav]").forEach(m=>{m.onclick=()=>v(m.dataset.nav||"/")}),q.entries.length===0){b.innerHTML=`<tr><td colspan="3" style="color:var(--muted)">${i(e.emptyFolder)}</td></tr>`;return}b.innerHTML=q.entries.map(m=>{const L=m.is_dir?"📁":m.is_video?"🎬":m.is_image?"🖼️":m.is_pdf?"📄":"📃",A=!m.is_dir&&(m.is_image||m.is_pdf||m.is_text),O=ee(`/api/files/download?path=${encodeURIComponent(m.path)}`);return`
          <tr>
            <td class="file-name-cell">
              <a href="#" class="file-link" data-open="${i(m.path)}" data-dir="${m.is_dir?"1":"0"}">
                ${L} ${i(m.name)}
              </a>
            </td>
            <td class="col-size" style="color:var(--muted);white-space:nowrap">${m.is_dir?"-":tt(m.size)}</td>
            <td>
              <div class="row file-row-actions">
                ${A?`<button type="button" class="btn sm" data-preview="${i(m.path)}">${i(e.preview)}</button>`:""}
                ${m.is_dir?"":`<a class="btn sm" href="${O}" download="${i(m.name)}" style="text-decoration:none">${i(e.download)}</a>`}
                ${q.writable?`<button type="button" class="btn sm" data-rename="${i(m.path)}" data-name="${i(m.name)}">${i(e.rename)}</button><button type="button" class="btn sm danger" data-del="${i(m.path)}" data-name="${i(m.name)}">${i(e.delete)}</button>`:""}
              </div>
            </td>
          </tr>
        `}).join(""),b.querySelectorAll("[data-open]").forEach(m=>{m.onclick=L=>{L.preventDefault();const A=m.dataset.open||"";if(m.dataset.dir==="1")v(A);else{const O=q.entries.find(Se=>Se.path===A);O&&K(O)}}}),b.querySelectorAll("[data-preview]").forEach(m=>{m.onclick=()=>{const L=q.entries.find(A=>A.path===m.dataset.preview);L&&K(L)}}),b.querySelectorAll("[data-rename]").forEach(m=>{m.onclick=async()=>{const L=m.dataset.rename||"",A=await qe(k,{title:e.renameTitle,label:e.renamePrompt,initialValue:m.dataset.name||"",confirmLabel:e.confirm,cancelLabel:e.cancel});!A||!A.trim()||(await _("/api/files/rename",{method:"POST",body:JSON.stringify({path:L,new_name:A.trim()})}),v(a))}}),b.querySelectorAll("[data-del]").forEach(m=>{m.onclick=async()=>{const L=m.dataset.name||"";await ot(k,{title:e.deleteTitle,message:L?`${e.deleteConfirm} (${L})`:e.deleteConfirm,confirmLabel:e.delete,cancelLabel:e.cancel,danger:!0})&&(await _(`/api/files/item?path=${encodeURIComponent(m.dataset.del||"")}`,{method:"DELETE"}),v(a))}})},K=async g=>{const F=ee(`/api/files/download?path=${encodeURIComponent(g.path)}`);let q=`<p><a class="btn primary" href="${F}" download="${i(g.name)}">${i(e.download)}</a></p>`;if(g.is_image)q=`<img class="preview-media" src="${F}" alt="${i(g.name)}">`;else if(g.is_pdf)q=`<iframe src="${F}" style="width:100%;height:70dvh;border:none;border-radius:8px"></iframe>`;else if(g.is_text){const L=await _(`/api/files/download?path=${encodeURIComponent(g.path)}`);q=`<pre class="preview-text">${i(L.slice(0,64e3))}</pre>`}k.innerHTML=`
      <div class="modal-backdrop" role="presentation">
        <div class="modal" role="dialog" aria-modal="true" aria-labelledby="f-prev-title">
          <div class="row" style="justify-content:space-between;margin-bottom:12px">
            <strong id="f-prev-title" style="word-break:break-word">${i(g.name)}</strong>
            <button type="button" class="btn sm" id="f-modal-close">${i(e.close)}</button>
          </div>
          ${q}
        </div>
      </div>
    `;const U=()=>{window.removeEventListener("keydown",m,!0),k.innerHTML=""},m=L=>{L.key==="Escape"&&(L.preventDefault(),U())};window.addEventListener("keydown",m,!0),k.querySelector(".modal-backdrop").onclick=L=>{L.target===L.currentTarget&&U()},k.querySelector("#f-modal-close").onclick=U},M=g=>{if(!g||g.length===0)return;const F=new FormData;for(const m of Array.from(g))F.append("file",m,m.name);const q=new XMLHttpRequest;q.open("POST",`/api/files/upload?dir=${encodeURIComponent(a)}`);const U=he();U&&q.setRequestHeader("Authorization",`Bearer ${U}`),q.upload.onprogress=m=>{if(m.lengthComputable){const L=Math.round(m.loaded/m.total*100);y.textContent=`${e.uploadBtn}: ${L}%`}},q.onload=()=>{y.textContent="",v(a)},q.onerror=()=>{y.textContent="Upload failed"},q.send(F)};return T.onchange=()=>M(T.files),h.ondragover=g=>{g.preventDefault(),h.classList.add("dropzone-active")},h.ondragleave=()=>h.classList.remove("dropzone-active"),h.ondrop=g=>{g.preventDefault(),h.classList.remove("dropzone-active"),M(g.dataTransfer?.files||null)},o.querySelector("#f-pin").onclick=async()=>{const g=a.split("/").filter(Boolean).pop()||"Root";await _("/api/files/favorites",{method:"POST",body:JSON.stringify({label:g,path:a})}),D()},p.onclick=async()=>{const g=await qe(k,{title:e.newFolderTitle,label:e.newFolderPrompt,confirmLabel:e.confirm,cancelLabel:e.cancel});!g||!g.trim()||(await _("/api/files/mkdir",{method:"POST",body:JSON.stringify({dir:a,name:g.trim()})}),v(a))},x.oninput=()=>{r=x.value,v(a)},w.onchange=()=>{l=w.value,v(a)},(async()=>(d=await _("/api/files/roots").catch(()=>[]),C.innerHTML=d.map(g=>`<button type="button" class="btn sm" data-root="${i(g)}">💾 ${i(g)}</button>`).join(""),C.querySelectorAll("[data-root]").forEach(g=>{g.onclick=()=>v(g.dataset.root||"")}),await D(),d[0]&&await v(d[0])))(),()=>{}}class kt{constructor(t,s,e,a){this.stageEl=t,this.mediaEl=s,this.cursorEl=e,this.send=a,this.bindEvents(),this.updateCursorUi(),window.addEventListener("blur",this.onWindowBlur)}mode="trackpad";sensitivity=1.4;displayId;enabled=!0;cursorX=.5;cursorY=.5;zoom=1;panX=0;panY=0;heldKeys=new Map;activeTouches=new Map;touchStartTime=0;touchMoved=!1;twoFingerTap=!1;lastTouchPos=null;lastPinchDist=null;longPressTimer=null;draggingLeft=!1;disposed=!1;onWindowBlur=()=>{this.releaseAllHeldKeys()};setMode(t){this.mode=t,this.updateCursorUi()}setEnabled(t){this.enabled&&!t&&this.releaseAllHeldKeys(),this.enabled=t,this.updateCursorUi()}setSensitivity(t){this.sensitivity=Math.max(.4,Math.min(4,t))}setDisplayId(t){this.displayId=t}resetZoom(){this.zoom=1,this.panX=0,this.panY=0,this.applyTransform()}releaseModifiers(t){const s={ctrl:!1,alt:!1,shift:!1,meta:!1},e=[[!!(t?.ctrl??!0),"ControlLeft","Control"],[!!(t?.alt??!0),"AltLeft","Alt"],[!!(t?.shift??!1),"ShiftLeft","Shift"],[!!(t?.meta??!1),"MetaLeft","Meta"]];for(const[a,l,r]of e)(a||this.heldKeys.has(l))&&(this.heldKeys.delete(l),this.enabled&&this.emitInput({kind:"key",code:l,key:r,down:!1,modifiers:s}));for(const a of["ControlRight","AltRight","ShiftRight","MetaRight"]){const l=this.heldKeys.get(a);l&&(this.heldKeys.delete(a),this.enabled&&this.emitInput({kind:"key",code:a,key:l.key,down:!1,modifiers:s}))}}releaseAllHeldKeys(){if(this.heldKeys.size===0)return;const t={ctrl:!1,alt:!1,shift:!1,meta:!1};for(const s of this.heldKeys.values())this.emitInput({kind:"key",code:s.code,key:s.key,down:!1,modifiers:t});this.heldKeys.clear()}updateCursorUi(){this.mode==="trackpad"&&this.enabled?(this.cursorEl.style.display="block",this.cursorEl.style.left=`${this.cursorX*100}%`,this.cursorEl.style.top=`${this.cursorY*100}%`):this.cursorEl.style.display="none"}applyTransform(){const t=this.mediaEl();t&&(t.style.transform=`translate(${this.panX}px, ${this.panY}px) scale(${this.zoom})`)}emitInput(t){!this.enabled||this.disposed||this.send({type:"input",...t})}normalizedCoords(t,s){const a=(this.mediaEl()||this.stageEl).getBoundingClientRect();if(a.width<=0||a.height<=0)return null;const l=Math.max(0,Math.min(1,(t-a.left)/a.width)),r=Math.max(0,Math.min(1,(s-a.top)/a.height));return{x:l,y:r}}bindEvents(){this.stageEl.addEventListener("contextmenu",s=>s.preventDefault()),this.stageEl.addEventListener("mousemove",s=>{if(!this.enabled)return;if(this.mode==="mouse"&&document.pointerLockElement===this.stageEl){this.emitInput({kind:"mouse_move_rel",dx:s.movementX,dy:s.movementY});return}if(this.activeTouches.size>0||performance.now()-this.touchStartTime<500)return;const e=this.normalizedCoords(s.clientX,s.clientY);e&&this.emitInput({kind:"mouse_move_abs",x:e.x,y:e.y,display_id:this.displayId})}),this.stageEl.addEventListener("mousedown",s=>{if(!this.enabled)return;this.mode==="mouse"&&document.pointerLockElement!==this.stageEl&&this.stageEl.requestPointerLock?.();const e=this.normalizedCoords(s.clientX,s.clientY);e&&document.pointerLockElement!==this.stageEl&&this.emitInput({kind:"mouse_move_abs",x:e.x,y:e.y,display_id:this.displayId});const a=s.button===2?"right":s.button===1?"middle":"left";this.emitInput({kind:"mouse_button",button:a,down:!0})}),this.stageEl.addEventListener("mouseup",s=>{if(!this.enabled)return;const e=s.button===2?"right":s.button===1?"middle":"left";this.emitInput({kind:"mouse_button",button:e,down:!1})}),this.stageEl.addEventListener("wheel",s=>{s.preventDefault(),this.enabled&&this.emitInput({kind:"mouse_scroll",dx:s.deltaX,dy:s.deltaY})},{passive:!1}),this.stageEl.addEventListener("touchstart",s=>{s.preventDefault();for(const a of Array.from(s.changedTouches))this.activeTouches.set(a.identifier,{x:a.clientX,y:a.clientY});const e=this.activeTouches.size;if(this.touchStartTime=performance.now(),this.touchMoved=!1,e===1){const a=s.touches[0];if(this.lastTouchPos={x:a.clientX,y:a.clientY},this.twoFingerTap=!1,this.mode==="direct"&&this.enabled){const l=this.normalizedCoords(a.clientX,a.clientY);l&&this.emitInput({kind:"mouse_move_abs",x:l.x,y:l.y,display_id:this.displayId})}this.clearLongPress(),this.enabled&&(this.longPressTimer=window.setTimeout(()=>{!this.touchMoved&&this.activeTouches.size===1&&(this.draggingLeft=!0,this.emitInput({kind:"mouse_button",button:"left",down:!0}))},360))}else if(e===2){this.clearLongPress(),this.twoFingerTap=!0;const[a,l]=Array.from(this.activeTouches.values());this.lastTouchPos={x:(a.x+l.x)/2,y:(a.y+l.y)/2},this.lastPinchDist=Math.hypot(a.x-l.x,a.y-l.y)}},{passive:!1}),this.stageEl.addEventListener("touchmove",s=>{s.preventDefault();for(const a of Array.from(s.changedTouches))this.activeTouches.set(a.identifier,{x:a.clientX,y:a.clientY});const e=Array.from(this.activeTouches.values());if(e.length===1&&this.lastTouchPos){const a=e[0].x-this.lastTouchPos.x,l=e[0].y-this.lastTouchPos.y;if(Math.hypot(a,l)>3&&(this.touchMoved=!0,this.clearLongPress()),this.lastTouchPos={...e[0]},!this.enabled)return;if(this.mode==="direct"){const r=this.normalizedCoords(e[0].x,e[0].y);r&&this.emitInput({kind:"mouse_move_abs",x:r.x,y:r.y,display_id:this.displayId})}else{const r=(this.mediaEl()||this.stageEl).getBoundingClientRect(),d=Math.max(300,r.width),c=Math.max(200,r.height);this.cursorX=Math.max(0,Math.min(1,this.cursorX+a*this.sensitivity/d)),this.cursorY=Math.max(0,Math.min(1,this.cursorY+l*this.sensitivity/c)),this.updateCursorUi(),this.emitInput({kind:"mouse_move_abs",x:this.cursorX,y:this.cursorY,display_id:this.displayId})}}else if(e.length===2&&this.lastTouchPos){const a={x:(e[0].x+e[1].x)/2,y:(e[0].y+e[1].y)/2},l=Math.hypot(e[0].x-e[1].x,e[0].y-e[1].y),r=a.x-this.lastTouchPos.x,d=a.y-this.lastTouchPos.y;if((Math.hypot(r,d)>5||this.lastPinchDist&&Math.abs(l-this.lastPinchDist)>10)&&(this.twoFingerTap=!1,this.touchMoved=!0),this.lastPinchDist&&Math.abs(l-this.lastPinchDist)>6){const c=l/this.lastPinchDist;this.zoom=Math.max(1,Math.min(4,this.zoom*c)),this.zoom<=1.02&&(this.zoom=1,this.panX=0,this.panY=0),this.applyTransform()}else this.zoom>1.05?(this.panX+=r,this.panY+=d,this.applyTransform()):this.enabled&&this.emitInput({kind:"mouse_scroll",dx:-r*1.8,dy:-d*1.8});this.lastTouchPos=a,this.lastPinchDist=l}},{passive:!1});const t=s=>{for(const a of Array.from(s.changedTouches))this.activeTouches.delete(a.identifier);if(this.clearLongPress(),this.draggingLeft&&this.activeTouches.size===0){this.draggingLeft=!1,this.emitInput({kind:"mouse_button",button:"left",down:!1});return}if(s.type==="touchcancel")return;const e=performance.now()-this.touchStartTime;if(this.twoFingerTap&&this.activeTouches.size===0&&e<350){this.twoFingerTap=!1,this.emitInput({kind:"mouse_button",button:"right",down:!0}),this.emitInput({kind:"mouse_button",button:"right",down:!1});return}!this.touchMoved&&this.activeTouches.size===0&&e<260&&(this.emitInput({kind:"mouse_button",button:"left",down:!0}),this.emitInput({kind:"mouse_button",button:"left",down:!1}))};this.stageEl.addEventListener("touchend",t),this.stageEl.addEventListener("touchcancel",t)}clearLongPress(){this.longPressTimer!==null&&(window.clearTimeout(this.longPressTimer),this.longPressTimer=null)}handleKeyEvent(t,s){if(this.disposed||!this.enabled)return;if(t.key==="HangulMode"||t.code==="HangulMode"||t.code==="AltRight"&&!t.ctrlKey&&!t.metaKey){s&&(t.preventDefault(),this.emitInput({kind:"ime_toggle"}));return}t.preventDefault();const e={ctrl:t.ctrlKey,alt:t.altKey,shift:t.shiftKey,meta:t.metaKey};s?this.heldKeys.set(t.code,{code:t.code,key:t.key,modifiers:e}):this.heldKeys.delete(t.code),this.emitInput({kind:"key",code:t.code,key:t.key,down:s,modifiers:e})}sendShortcut(t){if(!this.enabled)return;const s=t.split("+").map(r=>r.trim()),e={ctrl:s.some(r=>r.toLowerCase()==="ctrl"),alt:s.some(r=>r.toLowerCase()==="alt"),shift:s.some(r=>r.toLowerCase()==="shift"),meta:s.some(r=>["meta","win","cmd"].includes(r.toLowerCase()))},a=s.find(r=>!["ctrl","alt","shift","meta","win","cmd"].includes(r.toLowerCase())),l=[[e.ctrl,"ControlLeft","Control"],[e.alt,"AltLeft","Alt"],[e.shift,"ShiftLeft","Shift"],[e.meta,"MetaLeft","Meta"]];for(const[r,d,c]of l)r&&this.emitInput({kind:"key",code:d,key:c,down:!0,modifiers:e});if(a){const r=St(a);this.emitInput({kind:"key",code:r,key:a,down:!0,modifiers:e}),this.emitInput({kind:"key",code:r,key:a,down:!1,modifiers:e})}for(const[r,d,c]of[...l].reverse())r&&this.emitInput({kind:"key",code:d,key:c,down:!1,modifiers:e})}dispose(){this.disposed=!0,this.clearLongPress(),window.removeEventListener("blur",this.onWindowBlur),this.releaseAllHeldKeys()}}function St(o){const t=o.toLowerCase();return t==="esc"||t==="escape"?"Escape":t==="tab"?"Tab":t==="enter"||t==="return"?"Enter":t==="space"?"Space":t==="del"||t==="delete"?"Delete":t==="backspace"?"Backspace":t==="up"||t==="arrowup"?"ArrowUp":t==="down"||t==="arrowdown"?"ArrowDown":t==="left"||t==="arrowleft"?"ArrowLeft":t==="right"||t==="arrowright"?"ArrowRight":t.startsWith("f")&&/^f\d{1,2}$/.test(t)?o.toUpperCase():o.length===1&&/[a-z]/i.test(o)?`Key${o.toUpperCase()}`:o.length===1&&/[0-9]/.test(o)?`Digit${o}`:o}async function it(){if(typeof window>"u"||!window.isSecureContext||typeof VideoDecoder>"u"||typeof VideoDecoder.isConfigSupported!="function")return!1;try{return!!(await VideoDecoder.isConfigSupported({codec:"avc1.42e01f",optimizeForLatency:!0}))?.supported}catch{return!1}}class $t{constructor(t,s,e){this.videoEl=t,this.canvasEl=s,this.callbacks=e}ws=null;audioWs=null;pc=null;dc=null;audioCtx=null;nextAudioTime=0;audioEnabled=!1;transport="auto";activeWsMode="ws-tile";closed=!1;connGen=0;rttTimer=null;lastRttMs;initialDisplayId;webCodecsSupported=!1;videoDecoder=null;decoderCodec="";decoderW=0;decoderH=0;awaitingKeyframe=!0;lastH264Seq=null;lastKeyframeReqMs=0;h264FallbackTriggered=!1;lastTileSeq=null;tileCanvas=null;tileQueue=Promise.resolve();mjpegDecoding=!1;setInitialDisplay(t){this.initialDisplayId=t||void 0}async connect(t="auto",s){s!==void 0&&(this.initialDisplayId=s||void 0),this.disconnect(),this.closed=!1;const e=++this.connGen;if(this.transport=t,this.callbacks.onState("connecting"),this.webCodecsSupported=await it(),!(this.closed||e!==this.connGen)){if(t==="ws-mjpeg"||t==="ws-tile"){this.connectWs(t,e);return}if(t==="ws-h264"){this.webCodecsSupported?this.connectWs("ws-h264",e):this.connectWs("ws-tile",e);return}if(t==="web-rtc"||t==="auto"){if(typeof RTCPeerConnection>"u"){t==="auto"?this.connectWs(this.webCodecsSupported?"ws-h264":"ws-tile",e):this.callbacks.onState("disconnected","WebRTC unsupported");return}try{await this.connectWebRtc(e)}catch(a){if(this.closed||e!==this.connGen)return;if(t==="auto"){const l=this.webCodecsSupported?"ws-h264":"ws-tile";this.connectWs(l,e)}else this.callbacks.onState("disconnected",String(a))}}}}async connectWebRtc(t){const s=he()||"",e=await fetch("/api/remote/ice-config",{headers:{Authorization:`Bearer ${s}`}}).catch(()=>null),a=e&&e.ok?await e.json():{iceServers:[]};if(this.closed||t!==this.connGen)return;const l=new RTCPeerConnection({iceServers:a.iceServers||[]});this.pc=l,l.addTransceiver("video",{direction:"recvonly"});const r=l.createDataChannel("control",{ordered:!0});this.dc=r,r.onopen=()=>{this.closed||t!==this.connGen||(this.callbacks.onState("connected","WebRTC H.264"),this.sendHello(r,"web-rtc",!1),this.initialDisplayId&&this.sendControl({type:"select_display",id:this.initialDisplayId}),this.startPingLoop(),this.audioEnabled&&this.connectAudioWs())},r.onmessage=C=>{typeof C.data=="string"&&this.handleControlJson(C.data)},l.ontrack=C=>{if(this.closed||t!==this.connGen)return;const $=C.receiver;if($&&"playoutDelayHint"in $)try{$.playoutDelayHint=0}catch{}C.streams&&C.streams[0]?this.videoEl.srcObject=C.streams[0]:this.videoEl.srcObject=new MediaStream([C.track]),this.videoEl.style.display="block",this.canvasEl.style.display="none",this.videoEl.play().catch(()=>{})},l.oniceconnectionstatechange=()=>{if(!(this.closed||t!==this.connGen)&&(l.iceConnectionState==="failed"||l.iceConnectionState==="disconnected"))if(this.transport==="auto"){this.cleanupWebRtc();const C=this.webCodecsSupported?"ws-h264":"ws-tile";this.connectWs(C,t)}else l.iceConnectionState==="failed"&&this.callbacks.onState("disconnected","ICE failed")};const d=await l.createOffer();if(await l.setLocalDescription(d),await Ct(l,1500),this.closed||t!==this.connGen)return;const c=await fetch("/api/remote/webrtc/offer",{method:"POST",headers:{"Content-Type":"application/json",Authorization:`Bearer ${s}`},body:JSON.stringify({viewer_id:Le(),sdp:l.localDescription?.sdp||d.sdp})});if(!c.ok)throw new Error(`WebRTC offer failed (${c.status})`);const{sdp:h}=await c.json();this.closed||t!==this.connGen||await l.setRemoteDescription({type:"answer",sdp:h})}connectWs(t,s){const e=t==="ws-h264"&&!this.webCodecsSupported?"ws-tile":t;this.activeWsMode=e,this.resetCodecs();const l=`${location.protocol==="https:"?"wss:":"ws:"}//${location.host}${ee("/ws/remote")}`,r=new WebSocket(l);r.binaryType="arraybuffer",this.ws=r,this.videoEl.style.display="none",this.canvasEl.style.display="block";const d=e==="ws-h264"?"WS H.264":e==="ws-tile"?"WS Tile":"WS MJPEG";r.onopen=()=>{this.closed||s!==this.connGen||(this.callbacks.onState(e==="ws-h264"?"connected":"fallback",d),this.sendHello(r,e,!1),(e==="ws-h264"||e==="ws-tile"||e==="ws-mjpeg")&&this.sendControl({type:"switch_transport",mode:e,audio_only:!1}),this.initialDisplayId&&this.sendControl({type:"select_display",id:this.initialDisplayId}),this.startPingLoop(),this.audioEnabled&&this.sendControl({type:"set_audio",enabled:!0}))},r.onmessage=c=>{this.closed||s!==this.connGen||(typeof c.data=="string"?this.handleControlJson(c.data):c.data instanceof ArrayBuffer&&this.handleBinaryFrame(c.data,s))},r.onclose=()=>{!this.closed&&s===this.connGen&&this.callbacks.onState("disconnected")}}sendHello(t,s,e){const a=JSON.stringify({type:"hello",viewer_id:Le(),device_name:ct(),os:et(),supports_h264:e?!1:this.webCodecsSupported,supports_tile:!e,preferred_transport:s,audio_only:e});t instanceof WebSocket?t.readyState===WebSocket.OPEN&&t.send(a):t.readyState==="open"&&t.send(a)}handleControlJson(t){try{const s=JSON.parse(t);switch(s.type){case"stats":{const e={transport:String(s.transport||""),fps:Number(s.fps||0),bitrate_kbps:Number(s.bitrate_kbps||0),width:Number(s.width||0),height:Number(s.height||0),rtt_ms:s.rtt_ms??this.lastRttMs,dropped_frames:Number(s.dropped_frames||0),codec:s.codec??null,encoder_backend:s.encoder_backend??null,encode_ms:s.encode_ms??null};this.callbacks.onStats(e);break}case"clipboard_data":this.callbacks.onClipboard(String(s.text||""));break;case"displays_updated":this.callbacks.onDisplays(Array.isArray(s.displays)?s.displays:[]);break;case"display_selected":this.callbacks.onDisplaySelected?.({id:String(s.id||""),width:Number(s.width||0),height:Number(s.height||0)});break;case"session_state":this.callbacks.onSessionState?.({session_id:String(s.session_id||""),role:s.role==="view_only"?"view_only":"controller",policy:s.policy==="single_lock"||s.policy==="host_priority"?s.policy:"shared",lock_holder:s.lock_holder??null,active_display:String(s.active_display||""),encoder_backend:String(s.encoder_backend||""),capture_backend:String(s.capture_backend||""),viewer_count:Number(s.viewer_count||0)});break;case"viewers_updated":s.summary&&this.callbacks.onViewersUpdated?.(s.summary);break;case"ping":typeof s.ts=="number"&&this.sendControl({type:"pong",ts:s.ts});break;case"pong":typeof s.ts=="number"&&(this.lastRttMs=Math.max(0,Math.round(performance.now()-s.ts)));break;default:break}}catch{}}handleBinaryFrame(t,s){if(t.byteLength<1)return;const e=new DataView(t),a=e.getUint8(0);if(a===1&&t.byteLength>13)this.handleMjpegFrame(t,s);else if(a===2&&t.byteLength>6&&this.audioEnabled){const l=e.getUint32(1,!1),r=e.getUint8(5);this.playPcm16(t.slice(6),l,r)}else a===3&&t.byteLength>18?this.handleH264Frame(t,e,s):a===4&&t.byteLength>=24&&this.handleTileDeltaFrame(t,e,s)}handleMjpegFrame(t,s){if(this.mjpegDecoding)return;this.mjpegDecoding=!0;const e=new Uint8Array(t,13),a=new Blob([e],{type:"image/jpeg"});createImageBitmap(a).then(l=>{try{if(this.closed||s!==this.connGen)return;this.showCanvas(),(this.canvasEl.width!==l.width||this.canvasEl.height!==l.height)&&(this.canvasEl.width=l.width,this.canvasEl.height=l.height),this.canvasEl.getContext("2d")?.drawImage(l,0,0)}finally{l.close()}}).catch(()=>{}).finally(()=>{this.mjpegDecoding=!1})}handleH264Frame(t,s,e){if(!this.webCodecsSupported){this.fallbackToTile("Insecure context");return}const l=(s.getUint8(1)&1)!==0,r=s.getUint32(2,!1),d=s.getUint16(6,!1),c=s.getUint16(8,!1),h=Number(s.getBigUint64(10,!1)),C=new Uint8Array(t,18);if(d===0||c===0||C.byteLength===0)return;this.lastH264Seq!==null&&!l&&r!==this.lastH264Seq+1>>>0&&(this.awaitingKeyframe=!0,this.requestKeyframeThrottled());const $=Tt(C),u=$||this.decoderCodec||"avc1.42e01f";if(!this.videoDecoder||this.videoDecoder.state==="closed"||this.decoderW!==d||this.decoderH!==c||$!==null&&$!==this.decoderCodec){if(!l&&!$){this.awaitingKeyframe=!0,this.requestKeyframeThrottled();return}this.configureH264Decoder(u,d,c,e)}const b=this.videoDecoder;if(!(!b||b.state!=="configured")){if(this.awaitingKeyframe){if(!l){this.requestKeyframeThrottled();return}this.awaitingKeyframe=!1}if(b.decodeQueueSize>2){this.awaitingKeyframe=!0,this.lastH264Seq=null,this.requestKeyframeThrottled();return}try{const x=new EncodedVideoChunk({type:l?"key":"delta",timestamp:h*1e3,data:C});b.decode(x),this.lastH264Seq=r}catch{this.fallbackToTile("WebCodecs decode error")}}}configureH264Decoder(t,s,e,a){if(!this.videoDecoder||this.videoDecoder.state==="closed")this.videoDecoder=new VideoDecoder({output:l=>{try{if(this.closed||a!==this.connGen)return;this.showCanvas(),(this.canvasEl.width!==l.displayWidth||this.canvasEl.height!==l.displayHeight)&&(this.canvasEl.width=l.displayWidth,this.canvasEl.height=l.displayHeight),this.canvasEl.getContext("2d")?.drawImage(l,0,0)}finally{l.close()}},error:()=>{this.closed||a!==this.connGen||this.fallbackToTile("WebCodecs error")}});else if(this.videoDecoder.state==="configured")try{this.videoDecoder.reset()}catch{}this.decoderCodec=t,this.decoderW=s,this.decoderH=e,this.awaitingKeyframe=!0,this.lastH264Seq=null;try{this.videoDecoder.configure({codec:t,codedWidth:s,codedHeight:e,optimizeForLatency:!0})}catch{this.fallbackToTile("WebCodecs unsupported config")}}fallbackToTile(t){this.h264FallbackTriggered||this.closed||(this.h264FallbackTriggered=!0,this.closeVideoDecoder(),this.activeWsMode="ws-tile",this.callbacks.onState("fallback",`WS Tile (${t})`),this.sendControl({type:"switch_transport",mode:"ws-tile",audio_only:!1}),this.sendControl({type:"request_keyframe"}))}handleTileDeltaFrame(t,s,e){const l=(s.getUint8(1)&1)!==0,r=s.getUint32(2,!1),d=s.getUint32(6,!1),c=s.getUint16(10,!1),h=s.getUint16(12,!1),C=s.getUint16(22,!1);if(c===0||h===0)return;if(!l&&(this.lastTileSeq===null||d!==this.lastTileSeq)){this.lastTileSeq=null,this.requestKeyframeThrottled();return}if(this.lastTileSeq=r,C===0&&!l)return;const $=[];let u=24;for(let b=0;b<C;b++){if(u+13>t.byteLength){this.lastTileSeq=null,this.requestKeyframeThrottled();return}const x=s.getUint16(u,!1),w=s.getUint16(u+2,!1),p=s.getUint16(u+4,!1),H=s.getUint16(u+6,!1),T=s.getUint8(u+8),y=s.getUint32(u+9,!1);if(u+=13,u+y>t.byteLength){this.lastTileSeq=null,this.requestKeyframeThrottled();return}const k=new Uint8Array(t,u,y);$.push({x,y:w,w:p,h:H,codec:T,payload:k}),u+=y}this.tileQueue=this.tileQueue.then(async()=>{if(this.closed||e!==this.connGen)return;this.tileCanvas||(this.tileCanvas=document.createElement("canvas")),(this.tileCanvas.width!==c||this.tileCanvas.height!==h)&&(this.tileCanvas.width=c,this.tileCanvas.height=h);const b=this.tileCanvas.getContext("2d");if(!b)return;l&&$.length===0&&b.clearRect(0,0,c,h);const x=await Promise.all($.map(async w=>{if(w.codec===1||w.codec===2){const p=w.codec===1?"image/png":"image/jpeg",H=new Uint8Array(w.payload.byteLength);return H.set(w.payload),await createImageBitmap(new Blob([H],{type:p}))}return null}));try{if(this.closed||e!==this.connGen)return;for(let w=0;w<$.length;w++){const p=$[w],H=x[w];if(p.codec===0){const T=p.w*p.h*4;if(p.w>0&&p.h>0&&p.payload.byteLength>=T){const y=new Uint8ClampedArray(T);y.set(p.payload.subarray(0,T));const k=new ImageData(y,p.w,p.h);b.putImageData(k,p.x,p.y)}}else H&&b.drawImage(H,p.x,p.y)}this.showCanvas(),(this.canvasEl.width!==c||this.canvasEl.height!==h)&&(this.canvasEl.width=c,this.canvasEl.height=h),this.canvasEl.getContext("2d")?.drawImage(this.tileCanvas,0,0)}finally{for(const w of x)w?.close()}}).catch(()=>{this.lastTileSeq=null,this.requestKeyframeThrottled()})}showCanvas(){this.videoEl.style.display!=="none"&&(this.videoEl.style.display="none"),this.canvasEl.style.display!=="block"&&(this.canvasEl.style.display="block")}requestKeyframeThrottled(){const t=performance.now();t-this.lastKeyframeReqMs<400||(this.lastKeyframeReqMs=t,this.sendControl({type:"request_keyframe"}))}playPcm16(t,s,e){if(e<=0||s<=0)return;this.audioCtx||(this.audioCtx=new AudioContext({sampleRate:s}),this.nextAudioTime=this.audioCtx.currentTime),this.audioCtx.state==="suspended"&&this.audioCtx.resume().catch(()=>{});const a=new Int16Array(t),l=Math.floor(a.length/e);if(l<=0)return;const r=this.audioCtx.createBuffer(e,l,s);for(let h=0;h<e;h++){const C=r.getChannelData(h);for(let $=0;$<l;$++)C[$]=a[$*e+h]/32768}const d=this.audioCtx.createBufferSource();d.buffer=r,d.connect(this.audioCtx.destination);const c=this.audioCtx.currentTime;(this.nextAudioTime<c||this.nextAudioTime>c+.25)&&(this.nextAudioTime=c+.02),d.start(this.nextAudioTime),this.nextAudioTime+=r.duration}setAudio(t){this.audioEnabled=t,!t&&this.audioCtx&&(this.audioCtx.close().catch(()=>{}),this.audioCtx=null),this.sendControl({type:"set_audio",enabled:t}),t&&this.pc&&!this.audioWs?this.connectAudioWs():!t&&this.audioWs&&(this.audioWs.close(),this.audioWs=null)}connectAudioWs(){if(this.audioWs)return;const t=location.protocol==="https:"?"wss:":"ws:",s=new WebSocket(`${t}//${location.host}${ee("/ws/remote")}`);s.binaryType="arraybuffer",this.audioWs=s,s.onopen=()=>{this.sendHello(s,"web-rtc",!0),s.send(JSON.stringify({type:"switch_transport",mode:"web-rtc",audio_only:!0})),s.send(JSON.stringify({type:"set_audio",enabled:!0}))},s.onmessage=e=>{if(e.data instanceof ArrayBuffer){const a=new DataView(e.data);e.data.byteLength>6&&a.getUint8(0)===2&&this.audioEnabled&&this.playPcm16(e.data.slice(6),a.getUint32(1,!1),a.getUint8(5))}},s.onclose=()=>{this.audioWs===s&&(this.audioWs=null)}}sendControl=t=>{const s=JSON.stringify(t);this.dc&&this.dc.readyState==="open"?this.dc.send(s):this.ws&&this.ws.readyState===WebSocket.OPEN&&this.ws.send(s)};getActiveTransportLabel(){return this.pc&&this.dc?.readyState==="open"?"web-rtc":this.activeWsMode}startPingLoop(){this.rttTimer!==null&&window.clearInterval(this.rttTimer),this.rttTimer=window.setInterval(()=>{this.sendControl({type:"ping",ts:Math.round(performance.now())})},2e3)}cleanupWebRtc(){this.dc&&(this.dc.close(),this.dc=null),this.pc&&(this.pc.close(),this.pc=null),this.videoEl.srcObject=null}closeVideoDecoder(){if(this.videoDecoder){try{this.videoDecoder.state!=="closed"&&this.videoDecoder.close()}catch{}this.videoDecoder=null}this.decoderCodec="",this.decoderW=0,this.decoderH=0,this.awaitingKeyframe=!0,this.lastH264Seq=null}resetCodecs(){this.h264FallbackTriggered=!1,this.closeVideoDecoder(),this.lastTileSeq=null,this.mjpegDecoding=!1,this.tileQueue=Promise.resolve()}disconnect(){this.closed=!0,this.connGen++,this.rttTimer!==null&&(window.clearInterval(this.rttTimer),this.rttTimer=null),this.cleanupWebRtc(),this.ws&&(this.ws.close(),this.ws=null),this.audioWs&&(this.audioWs.close(),this.audioWs=null),this.resetCodecs(),this.audioCtx&&(this.audioCtx.close().catch(()=>{}),this.audioCtx=null)}}function Tt(o){const t=o.byteLength;let s=0;for(;s+3<t;){let e=0;if(o[s]===0&&o[s+1]===0&&o[s+2]===1?e=3:s+4<t&&o[s]===0&&o[s+1]===0&&o[s+2]===0&&o[s+3]===1&&(e=4),e===0){s++;continue}const a=s+e;if(a>=t)break;if((o[a]&31)===7&&a+3<t){const r=o[a+1].toString(16).padStart(2,"0"),d=o[a+2].toString(16).padStart(2,"0"),c=o[a+3].toString(16).padStart(2,"0");return`avc1.${r}${d}${c}`}s=a+1}return null}function Ct(o,t){return o.iceGatheringState==="complete"?Promise.resolve():new Promise(s=>{const e=window.setTimeout(s,t);o.addEventListener("icegatheringstatechange",()=>{o.iceGatheringState==="complete"&&(window.clearTimeout(e),s())})})}const xt=["Esc","Tab","Ctrl+C","Ctrl+V","Alt+Tab","Meta+D","Up","Down","Left","Right"],ce={auto:{fps:60,max_edge:1920,bitrate_kbps:6e3},crisp:{fps:60,max_edge:3840,bitrate_kbps:14e3},balanced:{fps:30,max_edge:1600,bitrate_kbps:3500},low:{fps:20,max_edge:1024,bitrate_kbps:1e3}};function Ze(o,t){return t&&o.some(e=>e.id===t)?t:o.find(e=>e.primary)?.id??o[0]?.id??""}function Et(o,t,s){const e=te(s);if(!t.permissions.allow_remote)return o.innerHTML=`<div class="card"><p>${i(e.remoteDisabled)}</p></div>`,{dispose:()=>{}};let a=_t(),l=!1,r=!1,d=!1,c=!1,h=!1,C=!1,$=!1,u=!1,b=!1,x=null,w=[...t.displays],p=Ze(w),H=null,T=null;const y=new Set,k=localStorage.getItem("link_default_quality")||"auto",D=ce[k]?k:"auto",v="ontouchstart"in window||navigator.maxTouchPoints>0,K=(n,f)=>n.map(S=>`<option value="${i(S.id)}" ${S.id===f?"selected":""}>${i(S.name)} (${S.width}x${S.height})${S.primary?" ★":""}</option>`).join("");o.innerHTML=`
    <div class="remote-shell" id="rm-shell">
      <div class="remote-toolbar" id="rm-toolbar">
        <div class="remote-toolbar-head">
          <span class="badge warn" id="rm-status">${i(e.statusConnecting)}</span>
          <button type="button" class="badge badge-btn" id="rm-stats" aria-expanded="false" title="${i(e.diagnosticsTitle)}">-- fps</button>
          <span class="badge" id="rm-lock-badge" style="display:none"></span>
          <button type="button" class="btn sm" id="rm-ctrl-btn" style="display:none"></button>
          <div class="remote-head-spacer"></div>
          <button type="button" class="btn sm mobile-only" id="rm-drawer-toggle" aria-expanded="false">${i(e.controlsBtn)} ▾</button>
          <button type="button" class="btn sm mobile-only" id="rm-fs-mobile" title="${i(e.fullscreen)}">⛶</button>
        </div>
        <div class="remote-controls-group" id="rm-controls-group">
          <div class="remote-display-wrap">
            <select id="rm-display" aria-label="${i(e.displayLabel)}">
              ${K(w,p)}
            </select>
            <button type="button" class="btn sm icon-btn" id="rm-refresh-disp" title="${i(e.refreshDisplays)}" aria-label="${i(e.refreshDisplays)}">↻</button>
          </div>
          <select id="rm-transport" aria-label="Transport">
            <option value="auto">${i(e.transportAuto)}</option>
            <option value="web-rtc">${i(e.transportWebrtc)}</option>
            <option value="ws-h264" id="rm-opt-wsh264">${i(e.transportWsH264)}</option>
            <option value="ws-tile">${i(e.transportWsTile)}</option>
            <option value="ws-mjpeg">${i(e.transportWsMjpeg)}</option>
          </select>
          <select id="rm-quality" aria-label="Quality">
            <option value="auto">${i(e.qualityAuto)}</option>
            <option value="crisp">${i(e.qualityCrisp)}</option>
            <option value="balanced">${i(e.qualityBalanced)}</option>
            <option value="low">${i(e.qualityLow)}</option>
          </select>
          <select id="rm-mode" aria-label="Input mode">
            <option value="trackpad">${i(e.modeTrackpad)}</option>
            <option value="direct">${i(e.modeDirect)}</option>
            <option value="mouse">${i(e.modeMouse)}</option>
          </select>
          <button type="button" class="btn sm" id="rm-ime">${i(e.imeToggle)}</button>
          <button type="button" class="btn sm" id="rm-kb">${i(e.keyboardBtn)}</button>
          <button type="button" class="btn sm" id="rm-clip">${i(e.clipboardBtn)}</button>
          <button type="button" class="btn sm" id="rm-audio">${i(e.audioOff)}</button>
          <button type="button" class="btn sm desktop-only" id="rm-fs" title="${i(e.fullscreen)} (F11)">${i(e.fullscreen)}</button>
          <button type="button" class="btn sm primary" id="rm-reconnect">${i(e.reconnect)}</button>
        </div>
      </div>

      <div class="diag-popover" id="rm-diag-popover" style="display:none" role="dialog" aria-label="${i(e.diagnosticsTitle)}"></div>

      <button type="button" class="hud-grabber" id="rm-hud-grabber" aria-label="Show HUD">
        <span class="hud-grabber-bar"></span>
      </button>

      <div class="remote-hud" id="rm-hud" aria-hidden="true">
        <span class="badge warn" id="hud-status">${i(e.statusConnecting)}</span>
        <button type="button" class="badge badge-btn" id="hud-stats">-- fps</button>
        <select id="hud-display" aria-label="${i(e.displayLabel)}">
          ${K(w,p)}
        </select>
        <select id="hud-quality" aria-label="Quality">
          <option value="auto">${i(e.qualityAuto)}</option>
          <option value="crisp">${i(e.qualityCrisp)}</option>
          <option value="balanced">${i(e.qualityBalanced)}</option>
          <option value="low">${i(e.qualityLow)}</option>
        </select>
        <select id="hud-transport" aria-label="Transport">
          <option value="auto">${i(e.transportAuto)}</option>
          <option value="web-rtc">${i(e.transportWebrtc)}</option>
          <option value="ws-h264" id="hud-opt-wsh264">${i(e.transportWsH264)}</option>
          <option value="ws-tile">${i(e.transportWsTile)}</option>
          <option value="ws-mjpeg">${i(e.transportWsMjpeg)}</option>
        </select>
        <span class="badge" id="hud-lock-badge" style="display:none"></span>
        <button type="button" class="btn sm" id="hud-ctrl-btn" style="display:none"></button>
        <button type="button" class="btn sm" id="hud-clip">${i(e.clipboardBtn)}</button>
        <button type="button" class="btn sm" id="hud-audio">${i(e.audioOff)}</button>
        <button type="button" class="btn sm" id="hud-pin">${i(e.pinHud)}</button>
        <button type="button" class="btn sm primary" id="hud-exit-fs">${i(e.exitFullscreen)}</button>
      </div>

      <div class="remote-stage" id="rm-stage">
        <video id="rm-video" autoplay playsinline muted></video>
        <canvas id="rm-canvas" style="display:none"></canvas>
        <div class="virtual-cursor" id="rm-cursor"></div>
      </div>

      <div class="shortcut-bar" id="rm-shortcuts"></div>
      <div class="remote-hint">${i(e.trackpadHint)}</div>
      <input class="hidden-kb-input" id="rm-kb-input" type="text" autocomplete="off" autocapitalize="off" spellcheck="false">
      <div id="rm-modal-host"></div>
    </div>
  `;const M=o.querySelector("#rm-shell"),g=o.querySelector("#rm-stage"),F=o.querySelector("#rm-video"),q=o.querySelector("#rm-canvas"),U=o.querySelector("#rm-cursor"),m=o.querySelector("#rm-status"),L=o.querySelector("#rm-stats"),A=o.querySelector("#rm-lock-badge"),O=o.querySelector("#rm-ctrl-btn"),Se=o.querySelector("#rm-controls-group"),$e=o.querySelector("#rm-drawer-toggle"),me=o.querySelector("#rm-shortcuts"),fe=o.querySelector("#rm-diag-popover"),G=o.querySelector("#rm-display"),Te=o.querySelector("#rm-refresh-disp"),ae=o.querySelector("#rm-transport"),se=o.querySelector("#rm-quality"),ye=o.querySelector("#rm-mode"),Ce=o.querySelector("#rm-audio"),Ae=o.querySelector("#rm-fs"),nt=o.querySelector("#rm-fs-mobile"),oe=o.querySelector("#rm-kb-input"),V=o.querySelector("#rm-modal-host"),Y=o.querySelector("#rm-hud"),He=o.querySelector("#rm-hud-grabber"),Ie=o.querySelector("#hud-status"),Me=o.querySelector("#hud-stats"),J=o.querySelector("#hud-display"),be=o.querySelector("#hud-quality"),xe=o.querySelector("#hud-transport"),ve=o.querySelector("#hud-lock-badge"),ie=o.querySelector("#hud-ctrl-btn"),Ee=o.querySelector("#hud-audio"),_e=o.querySelector("#hud-pin");se.value=D,be.value=D,ye.value=v?"trackpad":"mouse",it().then(n=>{const f=o.querySelector("#rm-opt-wsh264"),S=o.querySelector("#hud-opt-wsh264");n||(f&&(f.disabled=!0,f.textContent=e.transportWsH264SecureNote),S&&(S.disabled=!0,S.textContent=e.transportWsH264SecureNote))});const ge=()=>{if(!d){fe.style.display="none",L.setAttribute("aria-expanded","false");return}L.setAttribute("aria-expanded","true"),fe.style.display="block";const n=H,f=T,S=n?.encoder_backend||f?.encoder_backend||"-",E=S.includes("nvenc")||S.includes("qsv")||S.includes("amf")||S.includes("vaapi")||S.includes("videotoolbox")||S.includes("mf"),R=S==="-"?"-":`${i(S)} (${E?"HW":"SW"})`;fe.innerHTML=`
      <div class="row" style="justify-content:space-between;margin-bottom:8px">
        <strong style="font-size:13px">${i(e.diagnosticsTitle)}</strong>
        <button type="button" class="btn sm" id="diag-close">${i(e.close)}</button>
      </div>
      <div class="diag-grid">
        <span>${i(e.diagTransport)}</span><strong>${i(n?.transport||P.getActiveTransportLabel())}</strong>
        <span>${i(e.diagCodec)}</span><strong>${i(n?.codec||"-")}</strong>
        <span>${i(e.diagEncoder)}</span><strong>${R}</strong>
        <span>${i(e.diagCapture)}</span><strong>${i(f?.capture_backend||t.capabilities.capture_backend)}</strong>
        <span>${i(e.diagResolution)}</span><strong>${n?`${n.width}×${n.height} · ${Math.round(n.fps)} fps`:"-"}</strong>
        <span>${i(e.diagBitrate)}</span><strong>${n?`${n.bitrate_kbps} kbps`:"-"}</strong>
        <span>${i(e.diagRtt)}</span><strong>${n?.rtt_ms!=null?`${n.rtt_ms} ms`:"-"}</strong>
        <span>${i(e.diagDropped)}</span><strong>${n?String(n.dropped_frames):"0"}</strong>
        <span>${i(e.diagEncodeMs)}</span><strong>${n?.encode_ms!=null?`${n.encode_ms.toFixed(1)} ms`:"-"}</strong>
      </div>
    `,fe.querySelector("#diag-close").onclick=()=>{d=!1,ge()}};let I;const at=n=>{if(T=n,!n){A.style.display="none",O.style.display="none",ve.style.display="none",ie.style.display="none",I.setEnabled(!0);return}const f=n.role==="view_only",S=n.policy!=="single_lock"||n.lock_holder===n.session_id,E=!f&&S;I.setEnabled(E);let R=e.roleController,j="badge ok";if(f?(R=e.roleViewOnly,j="badge warn"):n.policy==="single_lock"?S?(R=e.inputLockYou,j="badge ok"):(R=e.inputLockOther,j="badge warn"):n.policy==="host_priority"&&(R=e.inputHostPriority,j="badge"),A.className=j,A.textContent=R,A.style.display="inline-flex",ve.className=j,ve.textContent=R,ve.style.display="inline-flex",!f&&n.policy==="single_lock"){const Je=S?e.releaseControl:e.requestControl;O.textContent=Je,O.className=S?"btn sm":"btn sm primary",O.style.display="inline-flex",ie.textContent=Je,ie.className=S?"btn sm":"btn sm primary",ie.style.display="inline-flex"}else O.style.display="none",ie.style.display="none"},Re=(n,f)=>{w=n;const S=p,E=Ze(n,p);p=E;const R=K(n,E);G.innerHTML=R,J.innerHTML=R,E&&(G.value=E,J.value=E),I.setDisplayId(E||void 0),P.setInitialDisplay(E||void 0),E&&E!==S&&P.sendControl({type:"select_display",id:E})},P=new $t(F,q,{onState:(n,f)=>{const S="badge "+(n==="connected"?"ok":n==="disconnected"?"err":"warn"),E=n==="connected"?e.statusConnected:n==="fallback"?e.statusFallback:n==="connecting"?e.statusConnecting:e.statusDisconnected,R=f?`${E} (${f})`:E;if(m.className=S,m.textContent=R,Ie.className=S,Ie.textContent=R,(n==="connected"||n==="fallback")&&D!=="auto"){const j=ce[se.value]||ce.auto;P.sendControl({type:"set_quality",preset:se.value,...j})}},onStats:n=>{H=n;const f=n.rtt_ms!==void 0&&n.rtt_ms!==null?` · ${n.rtt_ms}ms`:"",S=`${n.width}×${n.height} · ${Math.round(n.fps)} fps · ${n.bitrate_kbps} kbps${f}`;L.textContent=S,Me.textContent=S,d&&ge()},onClipboard:n=>{const f=V.querySelector("#clip-text");f&&(f.value=n),navigator.clipboard?.writeText(n).catch(()=>{})},onDisplays:n=>{Re(n)},onDisplaySelected:n=>{n.id&&(p=n.id,w.some(f=>f.id===n.id)&&(G.value=n.id,J.value=n.id),I.setDisplayId(n.id),P.setInitialDisplay(n.id))},onSessionState:n=>{n.active_display&&w.some(f=>f.id===n.active_display)&&(p=n.active_display,G.value=n.active_display,J.value=n.active_display,I.setDisplayId(n.active_display)),at(n),d&&ge()}});I=new kt(g,()=>F.style.display!=="none"?F:q,U,P.sendControl),I.setMode(ye.value),I.setSensitivity(Number(localStorage.getItem("link_trackpad_speed")||"1.4")),I.setDisplayId(p||void 0),P.setInitialDisplay(p||void 0);const Fe=()=>{me.innerHTML=a.map(f=>`<button type="button" class="btn sm" data-sc="${i(f)}">${i(f)}</button>`).join("")+`<button type="button" class="btn sm" id="rm-add-sc">${i(e.shortcutAdd)}</button>`,me.querySelectorAll("[data-sc]").forEach(f=>{f.onclick=()=>I.sendShortcut(f.dataset.sc||"")});const n=me.querySelector("#rm-add-sc");n&&(n.onclick=async()=>{r=!0;const f=await qe(V,{title:e.shortcutModalTitle,label:e.shortcutCustomPrompt,placeholder:e.shortcutPlaceholder,confirmLabel:e.confirm,cancelLabel:e.cancel});r=!1,f&&f.trim()&&(a.push(f.trim()),localStorage.setItem("link_shortcuts",JSON.stringify(a)),Fe())})};Fe();const Be=n=>{p=n,G.value=n,J.value=n,I.setDisplayId(n),P.setInitialDisplay(n),P.sendControl({type:"select_display",id:n})};G.onchange=()=>Be(G.value),J.onchange=()=>Be(J.value),Te.onclick=async()=>{Te.disabled=!0;try{const n=await pt();n.length>0&&Re(n,!0)}catch{}finally{Te.disabled=!1}};const We=n=>{ae.value=n,xe.value=n,P.connect(n,p||void 0)};ae.onchange=()=>We(ae.value),xe.onchange=()=>We(xe.value);const Ne=n=>{se.value=n,be.value=n;const f=ce[n]||ce.auto;P.sendControl({type:"set_quality",preset:n,...f})};se.onchange=()=>Ne(se.value),be.onchange=()=>Ne(be.value),ye.onchange=()=>I.setMode(ye.value);const Ue=()=>{if(!T||T.policy!=="single_lock")return;const n=T.lock_holder===T.session_id;P.sendControl({type:n?"release_input_control":"request_input_control"})};O.onclick=Ue,ie.onclick=Ue;const Oe=()=>{d=!d,ge()};L.onclick=Oe,Me.onclick=Oe,$e.onclick=()=>{c=!c,Se.classList.toggle("is-open",c),me.classList.toggle("is-open",c),$e.setAttribute("aria-expanded",c?"true":"false"),$e.textContent=`${e.controlsBtn} ${c?"▴":"▾"}`},o.querySelector("#rm-ime").onclick=()=>{P.sendControl({type:"toggle_ime"})},o.querySelector("#rm-kb").onclick=()=>{oe.focus()},oe.addEventListener("input",()=>{const n=oe.value;n&&(P.sendControl({type:"input",kind:"text",text:n}),oe.value="")});const ze=()=>{l=!l;const n=l?e.audioOn:e.audioOff;Ce.textContent=n,Ce.classList.toggle("primary",l),Ee.textContent=n,Ee.classList.toggle("primary",l),P.setAudio(l)};Ce.onclick=ze,Ee.onclick=ze;const le=()=>{x!==null&&(window.clearTimeout(x),x=null)},Q=()=>{const n=h&&(C||$||u||b);Y.classList.toggle("is-visible",n),Y.setAttribute("aria-hidden",n?"false":"true"),He.style.display=h&&!n?"flex":"none",_e.textContent=$?e.unpinHud:e.pinHud,_e.classList.toggle("primary",$)},re=()=>{le(),!(!h||$||u||b)&&(x=window.setTimeout(()=>{C=!1,Q()},2400))},Ke=()=>{h&&(C=!0,Q(),re())},X=n=>{h=n,M.classList.toggle("is-fullscreen",n),Ae.textContent=n?e.exitFullscreen:e.fullscreen,n?(C=!0,Q(),re()):(le(),C=!1,u=!1,b=!1,Q())},we=()=>{const n=document,f=M,S=document.fullscreenElement||n.webkitFullscreenElement;if(h)S&&(document.exitFullscreen||n.webkitExitFullscreen)?.call(document).catch(()=>{}),X(!1);else{const E=M.requestFullscreen||f.webkitRequestFullscreen;E?E.call(M).then(()=>X(!0)).catch(()=>X(!0)):X(!0)}},ke=()=>{const n=document,f=!!(document.fullscreenElement||n.webkitFullscreenElement);!f&&h&&!M.classList.contains("is-fullscreen")?X(!1):f?X(!0):!f&&h&&X(!1)};document.addEventListener("fullscreenchange",ke),document.addEventListener("webkitfullscreenchange",ke);const Ve=n=>{if(!h)return;const f=M.getBoundingClientRect();n.clientY-f.top<=36&&Ke()};M.addEventListener("mousemove",Ve),Y.addEventListener("mouseenter",()=>{u=!0,le(),Q()}),Y.addEventListener("mouseleave",()=>{u=!1,re()}),Y.addEventListener("focusin",()=>{b=!0,le(),Q()}),Y.addEventListener("focusout",()=>{window.setTimeout(()=>{Y.contains(document.activeElement)||(b=!1,re())},120)}),He.onclick=()=>Ke(),_e.onclick=()=>{$=!$,Q(),$||re()},o.querySelector("#hud-exit-fs").onclick=()=>{h&&we()},Ae.onclick=we,nt.onclick=we,o.querySelector("#rm-reconnect").onclick=()=>{I.resetZoom(),P.connect(ae.value,p||void 0)};const je=()=>{r=!0,V.innerHTML=`
      <div class="modal-backdrop" role="presentation">
        <div class="modal" role="dialog" aria-modal="true" aria-labelledby="clip-title">
          <div class="row" style="justify-content:space-between;margin-bottom:10px">
            <strong id="clip-title">${i(e.clipboardTitle)}</strong>
            <button type="button" class="btn sm" id="clip-close">${i(e.close)}</button>
          </div>
          <div class="field">
            <textarea id="clip-text" rows="5" placeholder="${i(e.clipboardPlaceholder)}"></textarea>
          </div>
          <div class="row" style="justify-content:flex-end">
            <button type="button" class="btn" id="clip-get">${i(e.clipboardFetch)}</button>
            <button type="button" class="btn primary" id="clip-send">${i(e.clipboardSend)}</button>
          </div>
        </div>
      </div>
    `;const n=V.querySelector("#clip-text"),f=E=>{E.key==="Escape"&&(E.preventDefault(),E.stopPropagation(),S())},S=()=>{window.removeEventListener("keydown",f,!0),r=!1,V.innerHTML=""};window.addEventListener("keydown",f,!0),V.querySelector(".modal-backdrop").onclick=E=>{E.target===E.currentTarget&&S()},V.querySelector("#clip-close").onclick=S,V.querySelector("#clip-get").onclick=async()=>{P.sendControl({type:"clipboard_get"});try{const E=await _("/api/remote/clipboard");n.value=E.text}catch{}},V.querySelector("#clip-send").onclick=async()=>{P.sendControl({type:"clipboard_set",text:n.value}),await _("/api/remote/clipboard",{method:"POST",body:JSON.stringify({text:n.value})}).catch(()=>{}),S()},requestAnimationFrame(()=>n.focus())};o.querySelector("#rm-clip").onclick=je,o.querySelector("#hud-clip").onclick=je;const lt=n=>n.code==="F11"||n.key==="F11"||n.ctrlKey&&n.altKey&&(n.code==="KeyF"||n.key.toLowerCase()==="f"),Ge=n=>{if(!r){if(lt(n)){n.preventDefault(),n.stopPropagation(),n.repeat||(y.add(n.code||n.key),I.releaseModifiers({ctrl:n.ctrlKey,alt:n.altKey,shift:n.shiftKey,meta:n.metaKey}),we());return}document.activeElement&&["INPUT","TEXTAREA","SELECT"].includes(document.activeElement.tagName)&&document.activeElement!==oe||I.handleKeyEvent(n,!0)}},Ye=n=>{const f=n.code||n.key;if(y.has(f)||y.has(n.code)){y.delete(f),y.delete(n.code),n.preventDefault(),n.stopPropagation();return}r||document.activeElement&&["INPUT","TEXTAREA","SELECT"].includes(document.activeElement.tagName)&&document.activeElement!==oe||I.handleKeyEvent(n,!1)};return window.addEventListener("keydown",Ge,!0),window.addEventListener("keyup",Ye,!0),P.connect(ae.value,p||void 0),{dispose:()=>{le(),window.removeEventListener("keydown",Ge,!0),window.removeEventListener("keyup",Ye,!0),document.removeEventListener("fullscreenchange",ke),document.removeEventListener("webkitfullscreenchange",ke),M.removeEventListener("mousemove",Ve),document.fullscreenElement===M&&document.exitFullscreen().catch(()=>{}),I.dispose(),P.disconnect()}}}function _t(){try{const o=localStorage.getItem("link_shortcuts");if(o){const t=JSON.parse(o);if(Array.isArray(t)&&t.length>0)return t}}catch{}return[...xt]}function Lt(o,t,s,e,a){const l=te(s),r=localStorage.getItem("link_theme")||"auto",d=localStorage.getItem("link_trackpad_speed")||"1.4",c=localStorage.getItem("link_default_quality")||"auto";o.innerHTML=`
    <div class="grid-2">
      <div class="card">
        <h2 style="margin-top:0;font-size:18px">${l.settingsTitle}</h2>
        <div class="field">
          <label>${l.language}</label>
          <select id="s-lang">
            <option value="ko" ${s==="ko"?"selected":""}>한국어</option>
            <option value="en" ${s==="en"?"selected":""}>English</option>
          </select>
        </div>
        <div class="field">
          <label>${l.theme}</label>
          <select id="s-theme">
            <option value="auto" ${r==="auto"?"selected":""}>${l.themeAuto}</option>
            <option value="dark" ${r==="dark"?"selected":""}>${l.themeDark}</option>
            <option value="light" ${r==="light"?"selected":""}>${l.themeLight}</option>
          </select>
        </div>
        <div class="field">
          <label>${l.trackpadSpeed}: <span id="s-speed-val">${d}</span>x</label>
          <input type="range" id="s-speed" min="0.5" max="3.0" step="0.1" value="${d}">
        </div>
        <div class="field">
          <label>${l.defaultQuality}</label>
          <select id="s-quality">
            <option value="auto" ${c==="auto"?"selected":""}>${l.qualityAuto}</option>
            <option value="crisp" ${c==="crisp"?"selected":""}>${l.qualityCrisp}</option>
            <option value="balanced" ${c==="balanced"?"selected":""}>${l.qualityBalanced}</option>
            <option value="low" ${c==="low"?"selected":""}>${l.qualityLow}</option>
          </select>
        </div>
      </div>

      <div class="card">
        <h2 style="margin-top:0;font-size:18px">${l.hostPermissions}</h2>
        <div class="field"><label><input type="checkbox" id="p-remote" ${t.permissions.allow_remote?"checked":""}> ${l.permRemote}</label></div>
        <div class="field"><label><input type="checkbox" id="p-files" ${t.permissions.allow_files?"checked":""}> ${l.permFiles}</label></div>
        <div class="field"><label><input type="checkbox" id="p-write" ${t.permissions.allow_file_write?"checked":""}> ${l.permWrite}</label></div>
        <div class="field"><label><input type="checkbox" id="p-clip" ${t.permissions.allow_clipboard?"checked":""}> ${l.permClipboard}</label></div>
        <div class="field"><label><input type="checkbox" id="p-audio" ${t.permissions.allow_audio?"checked":""}> ${l.permAudio}</label></div>
        <div id="p-status" style="font-size:12px;color:var(--ok)"></div>
      </div>
    </div>
  `,o.querySelector("#s-lang").onchange=x=>{const w=x.target.value;st(w),e(w)},o.querySelector("#s-theme").onchange=x=>{const w=x.target.value;localStorage.setItem("link_theme",w),document.documentElement.setAttribute("data-theme",w)};const h=o.querySelector("#s-speed"),C=o.querySelector("#s-speed-val");h.oninput=()=>{C.textContent=h.value,localStorage.setItem("link_trackpad_speed",h.value)},o.querySelector("#s-quality").onchange=x=>{localStorage.setItem("link_default_quality",x.target.value)};const $=["p-remote","p-files","p-write","p-clip","p-audio"],u=o.querySelector("#p-status"),b=async()=>{const x={allow_remote:o.querySelector("#p-remote").checked,allow_files:o.querySelector("#p-files").checked,allow_file_write:o.querySelector("#p-write").checked,allow_clipboard:o.querySelector("#p-clip").checked,allow_audio:o.querySelector("#p-audio").checked},w=await _("/api/settings/permissions",{method:"PUT",body:JSON.stringify(x)});a({...t,permissions:w}),u.textContent=l.saved,window.setTimeout(()=>{u.textContent=""},1800)};return $.forEach(x=>{o.querySelector(`#${x}`).onchange=b}),()=>{}}function qt(o,t,s){const e=te(s);if(!t.permissions.allow_files)return o.innerHTML=`<div class="card"><p>${e.filesDisabled}</p></div>`,()=>{};let a=null,l=null;o.innerHTML=`
    <div id="v-player-wrap" style="display:none;margin-bottom:16px"></div>
    <div class="card">
      <div class="row" style="justify-content:space-between;margin-bottom:12px">
        <h2 style="margin:0;font-size:18px">${e.videoTitle}</h2>
        <button class="btn sm" id="v-refresh">${e.scanLan}</button>
      </div>
      <div id="v-grid" class="video-grid"></div>
    </div>
  `;const r=o.querySelector("#v-player-wrap"),d=o.querySelector("#v-grid"),c=async(u,b,x)=>{!Number.isFinite(b)||b<1||await _("/api/video/resume",{method:"PUT",body:JSON.stringify({path:u.path,position_sec:b,duration_sec:Number.isFinite(x)?x:null})}).catch(()=>{})},h=()=>{a!==null&&(window.clearInterval(a),a=null);const u=r.querySelector("video");u&&l&&c(l,u.currentTime,u.duration),r.style.display="none",r.innerHTML="",l=null},C=(u,b=!1)=>{h(),l=u;const x=ee(`/api/video/stream?path=${encodeURIComponent(u.path)}${b?"&transmux=1":""}`),w=ee(`/api/files/download?path=${encodeURIComponent(u.path)}`);r.style.display="block",r.innerHTML=`
      <div class="card">
        <div class="row" style="justify-content:space-between;margin-bottom:10px">
          <strong>${Z(u.name)}</strong>
          <button class="btn sm" id="v-close">${e.close}</button>
        </div>
        ${u.resume&&u.resume.position_sec>5?`<div class="row" id="v-resume-bar" style="margin-bottom:10px;padding:8px 12px;border-radius:10px;background:rgba(99,102,241,0.16)">
                <span>${e.videoResumePrompt} <strong>${Xe(u.resume.position_sec)}</strong></span>
                <button class="btn sm primary" id="v-do-resume">${e.videoResumeBtn}</button>
                <button class="btn sm" id="v-do-restart">${e.videoRestartBtn}</button>
              </div>`:""}
        <video class="cinema-player" id="v-video" controls playsinline crossorigin="anonymous">
          <source src="${x}" type="${b?"video/mp4":Dt(u.extension)}">
          ${u.subtitles.map((k,D)=>`<track kind="subtitles" label="${Z(k.label)}" srclang="${Z(k.lang)}" src="${ee(`/api/video/subtitle?path=${encodeURIComponent(k.path)}`)}" ${D===0?"default":""}>`).join("")}
        </video>
        <div class="row" style="margin-top:10px">
          <button class="btn sm" id="v-back10">-10s</button>
          <button class="btn sm" id="v-fwd10">+10s</button>
          <select id="v-speed" style="width:auto">
            <option value="0.75">0.75x</option>
            <option value="1" selected>1.0x</option>
            <option value="1.25">1.25x</option>
            <option value="1.5">1.5x</option>
            <option value="2">2.0x</option>
          </select>
          <select id="v-sub-sel" style="width:auto">
            <option value="-1">${e.videoNoSubtitles}</option>
            ${u.subtitles.map((k,D)=>`<option value="${D}" ${D===0?"selected":""}>${e.videoSubtitles}: ${Z(k.label)}</option>`).join("")}
          </select>
          <button class="btn sm" id="v-pip">${e.videoPip}</button>
          ${!u.native_playable&&!b&&u.transmux_available?`<button class="btn sm primary" id="v-transmux">${e.videoTransmuxTry}</button>`:""}
          <a class="btn sm" href="${w}" download="${Z(u.name)}" style="text-decoration:none">${e.download}</a>
        </div>
        ${u.native_playable?"":`<p style="font-size:12px;color:var(--muted);margin:8px 0 0">${e.videoTransmuxNote}</p>`}
      </div>
    `;const p=r.querySelector("#v-video");r.querySelector("#v-close").onclick=()=>h(),r.querySelector("#v-back10").onclick=()=>{p.currentTime=Math.max(0,p.currentTime-10)},r.querySelector("#v-fwd10").onclick=()=>{p.currentTime+=10},r.querySelector("#v-speed").onchange=k=>{p.playbackRate=Number(k.target.value)},r.querySelector("#v-sub-sel").onchange=k=>{const D=Number(k.target.value);for(let v=0;v<p.textTracks.length;v++)p.textTracks[v].mode=v===D?"showing":"disabled"},r.querySelector("#v-pip").onclick=()=>{document.pictureInPictureElement?document.exitPictureInPicture().catch(()=>{}):p.requestPictureInPicture?.().catch(()=>{})};const H=r.querySelector("#v-transmux");H&&(H.onclick=()=>C(u,!0));const T=r.querySelector("#v-do-resume"),y=r.querySelector("#v-do-restart");if(T&&u.resume){const k=u.resume.position_sec;T.onclick=()=>{p.currentTime=k,p.play().catch(()=>{}),r.querySelector("#v-resume-bar")?.remove()}}y&&(y.onclick=()=>{p.currentTime=0,p.play().catch(()=>{}),r.querySelector("#v-resume-bar")?.remove()}),p.onpause=()=>c(u,p.currentTime,p.duration),a=window.setInterval(()=>{p.paused||c(u,p.currentTime,p.duration)},5e3)},$=async()=>{const u=await _("/api/video/library").catch(()=>[]);if(u.length===0){d.innerHTML=`<p style="color:var(--muted)">${e.videoEmpty}</p>`;return}d.innerHTML=u.map((b,x)=>`
        <div class="card video-card" data-vid-idx="${x}">
          <div style="font-weight:600;margin-bottom:6px;word-break:break-word">🎬 ${Z(b.name)}</div>
          <div class="row" style="font-size:12px;color:var(--muted)">
            <span class="badge">${Z(b.extension.toUpperCase())}</span>
            <span>${tt(b.size)}</span>
            ${b.subtitles.length>0?`<span class="badge ok">${e.videoSubtitles} ${b.subtitles.length}</span>`:""}
            ${b.resume?`<span class="badge warn">${Xe(b.resume.position_sec)}</span>`:""}
          </div>
        </div>
      `).join(""),d.querySelectorAll("[data-vid-idx]").forEach(b=>{b.onclick=()=>{const x=Number(b.dataset.vidIdx);u[x]&&C(u[x])}})};return o.querySelector("#v-refresh").onclick=()=>$(),$(),()=>h()}function Dt(o){switch(o.toLowerCase()){case"mp4":case"m4v":return"video/mp4";case"mov":return"video/quicktime";case"webm":return"video/webm";case"mkv":return"video/x-matroska";case"avi":return"video/x-msvideo";default:return"video/mp4"}}function Z(o){return o.replace(/[&<>"']/g,t=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"})[t]||t)}let N=vt(),B="remote",W=null,z=null;document.documentElement.setAttribute("data-theme",localStorage.getItem("link_theme")||"auto");"serviceWorker"in navigator&&navigator.serviceWorker.register("./sw.js").catch(()=>{});const De=document.getElementById("app");async function Pt(){if(location.hash.startsWith("#token=")){const o=decodeURIComponent(location.hash.slice(7));o&&ne(o),history.replaceState(null,"",location.pathname+location.search)}if(he())try{W=await Pe(),pe();return}catch{ne(null)}ue()}function ue(o=""){z&&(z(),z=null);const t=te(N),s=localStorage.getItem("link_device_name")||navigator.platform||"Browser Viewer";De.innerHTML=`
    <header class="topbar">
      <div class="brand"><img src="./icon.svg" alt=""><span>${t.appName}</span></div>
      <div class="topbar-actions">
        <select id="gate-lang" style="width:auto">
          <option value="ko" ${N==="ko"?"selected":""}>한국어</option>
          <option value="en" ${N==="en"?"selected":""}>English</option>
        </select>
      </div>
    </header>
    <main class="main-content">
      <div class="auth-wrap">
        <div class="card">
          <h1 style="margin:0 0 6px;font-size:22px">${t.pairTitle}</h1>
          <p style="margin:0 0 16px;color:var(--muted);font-size:14px">${t.pairSubtitle}</p>
          ${o?`<p class="badge err" style="margin-bottom:12px">${de(o)}</p>`:""}
          <form id="pair-form">
            <div class="field">
              <label>${t.pairingCode}</label>
              <input type="text" id="pair-code" inputmode="numeric" autocomplete="one-time-code" placeholder="${de(t.pairingPlaceholder)}" required>
            </div>
            <div class="field">
              <label>${t.deviceName}</label>
              <input type="text" id="pair-name" value="${de(s)}" placeholder="${de(t.deviceNamePlaceholder)}" required>
            </div>
            <button type="submit" class="btn primary" style="width:100%">${t.connectBtn}</button>
          </form>
          <div id="pair-wait" style="margin-top:12px;color:var(--accent-2);font-size:13px"></div>
        </div>
      </div>
    </main>
  `,document.getElementById("gate-lang").onchange=l=>{N=l.target.value,st(N),ue(o)};const e=document.getElementById("pair-form"),a=document.getElementById("pair-wait");e.onsubmit=async l=>{l.preventDefault();const r=document.getElementById("pair-code").value,d=document.getElementById("pair-name").value.trim()||"Viewer";localStorage.setItem("link_device_name",d);try{const c=await dt(r,d);c.status==="approved"&&c.token?(ne(c.token),W=c.host||await Pe(),pe()):c.status==="pending"&&c.request_id&&(a.textContent=t.waitingApproval,At(c.request_id))}catch(c){ue(c instanceof Error?c.message:String(c))}}}async function At(o){for(let t=0;t<60;t++){await new Promise(s=>setTimeout(s,1500));try{const s=await ut(o);if(s.status==="approved"&&s.token){ne(s.token),W=s.host||await Pe(),pe();return}}catch(s){ue(s instanceof Error?s.message:String(s));return}}}function pe(){if(!W)return;const o=te(N);De.innerHTML=`
    <header class="topbar">
      <div class="brand">
        <img src="./icon.svg" alt="">
        <span>${de(W.name)}</span>
      </div>
      <nav class="nav-tabs">
        <button class="tab-btn ${B==="remote"?"active":""}" data-tab="remote">${o.tabRemote}</button>
        <button class="tab-btn ${B==="files"?"active":""}" data-tab="files">${o.tabFiles}</button>
        <button class="tab-btn ${B==="video"?"active":""}" data-tab="video">${o.tabVideo}</button>
        <button class="tab-btn ${B==="devices"?"active":""}" data-tab="devices">${o.tabDevices}</button>
        <button class="tab-btn ${B==="settings"?"active":""}" data-tab="settings">${o.tabSettings}</button>
      </nav>
      <div class="topbar-actions">
        <button class="btn sm danger" id="logout-btn">${o.disconnect}</button>
      </div>
    </header>
    <main id="tab-root" class="main-content ${B==="remote"?"remote-full":""}"></main>
  `,De.querySelectorAll("[data-tab]").forEach(s=>{s.onclick=()=>{B=s.dataset.tab,pe()}}),document.getElementById("logout-btn").onclick=()=>{ne(null),W=null,ue()},z&&(z(),z=null);const t=document.getElementById("tab-root");B==="remote"?z=Et(t,W,N).dispose:B==="files"?z=wt(t,W,N):B==="video"?z=qt(t,W,N):B==="devices"?z=gt(t,W,N):B==="settings"&&(z=Lt(t,W,N,s=>{N=s,pe()},s=>{W=s}))}function de(o){return o.replace(/[&<>"']/g,t=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"})[t]||t)}Pt();
