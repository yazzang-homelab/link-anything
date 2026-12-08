(function(){const e=document.createElement("link").relList;if(e&&e.supports&&e.supports("modulepreload"))return;for(const i of document.querySelectorAll('link[rel="modulepreload"]'))t(i);new MutationObserver(i=>{for(const n of i)if(n.type==="childList")for(const a of n.addedNodes)a.tagName==="LINK"&&a.rel==="modulepreload"&&t(a)}).observe(document,{childList:!0,subtree:!0});function s(i){const n={};return i.integrity&&(n.integrity=i.integrity),i.referrerPolicy&&(n.referrerPolicy=i.referrerPolicy),i.crossOrigin==="use-credentials"?n.credentials="include":i.crossOrigin==="anonymous"?n.credentials="omit":n.credentials="same-origin",n}function t(i){if(i.ep)return;i.ep=!0;const n=s(i);fetch(i.href,n)}})();function oe(o){const e=new Uint8Array(o);return crypto.getRandomValues(e),Array.from(e,s=>s.toString(16).padStart(2,"0")).join("")}function G(){const o="link_viewer_id";let e=localStorage.getItem(o);return e||(e=`web-${oe(8)}`,localStorage.setItem(o,e)),e}function Y(){return localStorage.getItem("link_session_token")}function O(o){o?localStorage.setItem("link_session_token",o):localStorage.removeItem("link_session_token")}function se(){const o=navigator.userAgent.toLowerCase();return/iphone|ipad|ipod/.test(o)?"ios":/android/.test(o)?"android":/mac os x/.test(o)?"macos":/windows/.test(o)?"windows":/linux/.test(o)?"linux":"web"}function H(o){const e=Y()||"",s=o.includes("?")?"&":"?";return`${o}${s}token=${encodeURIComponent(e)}`}async function w(o,e={}){const s=new Headers(e.headers||{}),t=Y();t&&s.set("Authorization",`Bearer ${t}`),e.body&&!(e.body instanceof FormData)&&!s.has("Content-Type")&&s.set("Content-Type","application/json");const i=await fetch(o,{...e,headers:s});if(i.status===401)throw O(null),new Error("UNAUTHORIZED");if(!i.ok){const a=await i.text();let m=a;try{const c=JSON.parse(a);c.error&&(m=c.error)}catch{}throw new Error(m||`HTTP ${i.status}`)}return(i.headers.get("content-type")||"").includes("application/json")?await i.json():await i.text()}async function ie(o,e){return w("/api/auth/pair",{method:"POST",body:JSON.stringify({code:o,device_id:G(),device_name:e,os:se()})})}async function ae(o){return w(`/api/auth/pair/status?request_id=${encodeURIComponent(o)}`)}async function X(){return w("/api/host")}function Z(o){if(o<1024)return`${o} B`;const e=["KB","MB","GB","TB"];let s=o,t=-1;for(;s>=1024&&t<e.length-1;)s/=1024,t++;return`${s.toFixed(s>=10?1:2)} ${e[t]}`}function Q(o){if(!o||!Number.isFinite(o))return"0:00";const e=Math.floor(o),s=Math.floor(e/3600),t=Math.floor(e%3600/60),i=e%60;return s>0?`${s}:${String(t).padStart(2,"0")}:${String(i).padStart(2,"0")}`:`${t}:${String(i).padStart(2,"0")}`}const ne={appName:"Link Anything",tagline:"어디서나 모든 기기를 연결하는 오픈소스 원격 제어 · 파일 · 영상",pairTitle:"호스트에 연결하기",pairSubtitle:"호스트 터미널에 표시된 10자리 연결 코드를 입력하세요.",pairingCode:"10자리 연결 코드",pairingPlaceholder:"12345-67890",deviceName:"내 기기 이름",deviceNamePlaceholder:"예: 내 iPhone / 노트북",connectBtn:"연결하기",waitingApproval:"호스트에서 연결 승인을 기다리는 중입니다...",relayConnectTitle:"릴레이로 원격 연결 (WAN)",relayUrl:"릴레이 WebSocket URL",relayCode:"릴레이 10자리 코드",connectRelayBtn:"릴레이로 접속",tabRemote:"원격 화면",tabFiles:"파일 탐색",tabVideo:"영상 재생",tabDevices:"기기 · 연결",tabSettings:"설정",disconnect:"연결 해제",connectedTo:"연결됨",statusConnecting:"연결 중...",statusConnected:"연결됨",statusFallback:"WS 적응형 스트림",statusDisconnected:"연결 끊김",reconnect:"다시 연결",displayLabel:"모니터",transportAuto:"자동 전송",transportWebrtc:"WebRTC H.264",transportWs:"WS 적응형",qualityAuto:"화질: 자동",qualityCrisp:"화질: 선명",qualityBalanced:"화질: 균형",qualityLow:"화질: 저대역폭",modeTrackpad:"트랙패드",modeDirect:"직접 터치",modeMouse:"데스크톱 마우스",imeToggle:"한/영",keyboardBtn:"키보드",clipboardBtn:"클립보드",audioOn:"소리 켜짐",audioOff:"소리 꺼짐",fullscreen:"전체화면",remoteDisabled:"호스트 설정에서 원격 화면 제어가 꺼져 있습니다.",trackpadHint:"한 손가락 이동 · 탭 클릭 · 두 손가락 탭 우클릭 · 두 손가락 스크롤 · 길게 눌러 드래그 · 핀치 확대",clipboardTitle:"클립보드 동기화",clipboardFetch:"호스트에서 가져오기",clipboardSend:"호스트로 보내기",clipboardPlaceholder:"공유할 텍스트를 입력하세요...",shortcutAdd:"+ 단축키",shortcutCustomPrompt:"단축키 입력 (예: Ctrl+Shift+T 또는 Alt+F4):",filesTitle:"파일 탐색기",filesDisabled:"호스트 설정에서 파일 탐색이 꺼져 있습니다.",searchFiles:"현재 폴더 검색...",sortName:"이름순",sortSize:"크기순",sortTime:"수정일순",favorites:"즐겨찾기",pinFolder:"현재 폴더 즐겨찾기",uploadBtn:"파일 올리기",newFolderBtn:"새 폴더",newFolderPrompt:"새 폴더 이름:",renamePrompt:"새 이름:",deleteConfirm:"정말 삭제하시겠습니까?",download:"내려받기",preview:"미리보기",rename:"이름 변경",delete:"삭제",close:"닫기",emptyFolder:"폴더가 비어 있습니다.",videoTitle:"영상 라이브러리",videoEmpty:"공유 폴더에서 영상을 찾지 못했습니다.",videoSubtitles:"자막",videoNoSubtitles:"자막 없음",videoPip:"작은 화면 (PiP)",videoResumePrompt:"이전 시청 위치가 있습니다:",videoResumeBtn:"이어보기",videoRestartBtn:"처음부터",videoTransmuxNote:"브라우저가 이 형식을 바로 재생하지 못하면 ffmpeg 실시간 변환을 시도하거나 파일을 내려받을 수 있습니다.",videoTransmuxTry:"실시간 변환(transmux) 재생 시도",devicesTitle:"기기 및 연결 관리",hostCapabilities:"호스트 기능 및 백엔드",lanHosts:"같은 네트워크(LAN) 기기",scanLan:"새로고침",noLanHosts:"검색된 LAN 호스트가 없습니다.",pendingApprovals:"승인 대기 중인 요청",approve:"승인",deny:"거부",trustedDevices:"등록된 신뢰 기기",revoke:"권한 해제",rotateCode:"새 10자리 코드 발급",currentCode:"현재 연결 코드",settingsTitle:"설정",language:"언어",theme:"테마",themeAuto:"시스템 자동",themeDark:"다크",themeLight:"라이트",trackpadSpeed:"트랙패드 감도",defaultQuality:"기본 화질",hanYeongKey:"한/영 전환 키 동작",hostPermissions:"호스트 접근 권한",permRemote:"원격 화면 · 입력 허용",permFiles:"파일 탐색 · 스트리밍 허용",permWrite:"파일 업로드 · 수정 · 삭제 허용",permClipboard:"클립보드 동기화 허용",permAudio:"시스템 오디오 전송 허용",saved:"저장됨"},re={appName:"Link Anything",tagline:"Open-source cross-platform remote desktop, files & video streaming",pairTitle:"Connect to Host",pairSubtitle:"Enter the 10-digit pairing code shown on the host terminal.",pairingCode:"10-digit Pairing Code",pairingPlaceholder:"12345-67890",deviceName:"This Device Name",deviceNamePlaceholder:"e.g. My iPhone / Laptop",connectBtn:"Connect",waitingApproval:"Waiting for host approval...",relayConnectTitle:"Connect via Relay (WAN)",relayUrl:"Relay WebSocket URL",relayCode:"Relay 10-digit Code",connectRelayBtn:"Connect via Relay",tabRemote:"Remote",tabFiles:"Files",tabVideo:"Videos",tabDevices:"Devices",tabSettings:"Settings",disconnect:"Disconnect",connectedTo:"Connected",statusConnecting:"Connecting...",statusConnected:"Connected",statusFallback:"WS Adaptive Stream",statusDisconnected:"Disconnected",reconnect:"Reconnect",displayLabel:"Display",transportAuto:"Auto Transport",transportWebrtc:"WebRTC H.264",transportWs:"WS Adaptive",qualityAuto:"Quality: Auto",qualityCrisp:"Quality: Crisp",qualityBalanced:"Quality: Balanced",qualityLow:"Quality: Low",modeTrackpad:"Trackpad",modeDirect:"Direct Touch",modeMouse:"Desktop Mouse",imeToggle:"한/영",keyboardBtn:"Keyboard",clipboardBtn:"Clipboard",audioOn:"Audio On",audioOff:"Audio Off",fullscreen:"Fullscreen",remoteDisabled:"Remote desktop control is disabled in host settings.",trackpadHint:"1-finger move · Tap click · 2-finger tap right-click · 2-finger scroll · Long-press drag · Pinch zoom",clipboardTitle:"Clipboard Sync",clipboardFetch:"Fetch from Host",clipboardSend:"Send to Host",clipboardPlaceholder:"Enter text to send to host...",shortcutAdd:"+ Shortcut",shortcutCustomPrompt:"Shortcut combo (e.g. Ctrl+Shift+T or Alt+F4):",filesTitle:"File Explorer",filesDisabled:"File browsing is disabled in host settings.",searchFiles:"Filter current folder...",sortName:"Name",sortSize:"Size",sortTime:"Modified",favorites:"Favorites",pinFolder:"Pin Current Folder",uploadBtn:"Upload",newFolderBtn:"New Folder",newFolderPrompt:"New folder name:",renamePrompt:"New name:",deleteConfirm:"Delete this item?",download:"Download",preview:"Preview",rename:"Rename",delete:"Delete",close:"Close",emptyFolder:"Folder is empty.",videoTitle:"Video Library",videoEmpty:"No video files found in shared roots.",videoSubtitles:"Subtitles",videoNoSubtitles:"No subtitles",videoPip:"Picture-in-Picture",videoResumePrompt:"Saved playback position:",videoResumeBtn:"Resume",videoRestartBtn:"Start Over",videoTransmuxNote:"If this container is not natively playable by your browser, try on-the-fly ffmpeg transmuxing or download the file.",videoTransmuxTry:"Try Live Transmux",devicesTitle:"Devices & Connections",hostCapabilities:"Host Capabilities",lanHosts:"LAN Discovered Hosts",scanLan:"Refresh",noLanHosts:"No peer hosts discovered on LAN.",pendingApprovals:"Pending Approvals",approve:"Approve",deny:"Deny",trustedDevices:"Trusted Devices",revoke:"Revoke",rotateCode:"Rotate 10-digit Code",currentCode:"Current Pairing Code",settingsTitle:"Settings",language:"Language",theme:"Theme",themeAuto:"Auto",themeDark:"Dark",themeLight:"Light",trackpadSpeed:"Trackpad Sensitivity",defaultQuality:"Default Quality",hanYeongKey:"Han/Yeong Key Action",hostPermissions:"Host Permissions",permRemote:"Allow Remote Screen & Input",permFiles:"Allow File Browsing & Streaming",permWrite:"Allow File Upload, Rename & Delete",permClipboard:"Allow Clipboard Sync",permAudio:"Allow System Audio Streaming",saved:"Saved"};function le(){const o=localStorage.getItem("link_lang");return o==="ko"||o==="en"?o:navigator.language.toLowerCase().startsWith("ko")?"ko":"en"}function ee(o){localStorage.setItem("link_lang",o)}function z(o){return o==="ko"?ne:re}function ce(o,e,s){const t=z(s);o.innerHTML=`
    <div class="grid-2">
      <div class="card">
        <h2 style="margin-top:0;font-size:18px">${t.hostCapabilities}</h2>
        <p style="margin:6px 0"><strong>${k(e.name)}</strong> <span class="badge">${k(e.os)}</span> <span class="badge ok">v${k(e.version)}</span></p>
        <div class="row" style="margin:10px 0">
          <span class="badge">Capture: ${k(e.capabilities.capture_backend)}</span>
          <span class="badge">Input: ${k(e.capabilities.input_backend)}</span>
          <span class="badge">${e.capabilities.audio_available?"Audio: On":"Audio: N/A"}</span>
          <span class="badge">${e.capabilities.ffmpeg_available?"ffmpeg: Yes":"ffmpeg: No"}</span>
        </div>
        <div class="row" style="margin-top:14px">
          <span style="font-size:13px;color:var(--muted)">${t.currentCode}: <strong id="d-code">•••••-•••••</strong></span>
          <button class="btn sm" id="d-rotate">${t.rotateCode}</button>
        </div>
      </div>

      <div class="card">
        <div class="row" style="justify-content:space-between;margin-bottom:10px">
          <h2 style="margin:0;font-size:18px">${t.lanHosts}</h2>
          <button class="btn sm" id="d-scan">${t.scanLan}</button>
        </div>
        <div id="d-lan-list"></div>
      </div>

      <div class="card">
        <h2 style="margin-top:0;font-size:18px">${t.pendingApprovals}</h2>
        <div id="d-pending"></div>
      </div>

      <div class="card">
        <h2 style="margin-top:0;font-size:18px">${t.trustedDevices}</h2>
        <div id="d-trusted"></div>
      </div>
    </div>
  `;const i=o.querySelector("#d-code"),n=o.querySelector("#d-lan-list"),a=o.querySelector("#d-pending"),m=o.querySelector("#d-trusted"),c=async()=>{const[h,C,x,u]=await Promise.all([w("/api/devices/code").catch(()=>({code:""})),w("/api/discovery/lan").catch(()=>[]),w("/api/devices/pending").catch(()=>[]),w("/api/devices").catch(()=>[])]);h.code&&(i.textContent=h.code),n.innerHTML=C.length===0?`<p style="color:var(--muted);font-size:13px">${t.noLanHosts}</p>`:C.map(l=>{const f=l.tls?"https":"http",$=l.addresses[0]||"localhost",y=`${f}://${$}:${l.port}`;return`<div class="row" style="justify-content:space-between;padding:8px 0;border-bottom:1px solid var(--border)">
                <div><strong>${k(l.name)}</strong> <span class="badge">${k(l.os)}</span><div style="font-size:12px;color:var(--muted)">${k(y)}</div></div>
                <a class="btn sm primary" href="${k(y)}" target="_blank" rel="noopener" style="text-decoration:none">${t.connectBtn}</a>
              </div>`}).join(""),a.innerHTML=x.length===0?'<p style="color:var(--muted);font-size:13px">-</p>':x.map(l=>`<div class="row" style="justify-content:space-between;padding:8px 0;border-bottom:1px solid var(--border)">
                <div><strong>${k(l.device_name)}</strong> <span class="badge">${k(l.os)}</span><div style="font-size:12px;color:var(--muted)">${k(l.remote_addr)}</div></div>
                <div class="row">
                  <button class="btn sm primary" data-app="${k(l.request_id)}">${t.approve}</button>
                  <button class="btn sm danger" data-deny="${k(l.request_id)}">${t.deny}</button>
                </div>
              </div>`).join(""),a.querySelectorAll("[data-app]").forEach(l=>{l.onclick=async()=>{await w("/api/devices/approve",{method:"POST",body:JSON.stringify({request_id:l.dataset.app,approved:!0})}),c()}}),a.querySelectorAll("[data-deny]").forEach(l=>{l.onclick=async()=>{await w("/api/devices/approve",{method:"POST",body:JSON.stringify({request_id:l.dataset.deny,approved:!1})}),c()}}),m.innerHTML=u.length===0?'<p style="color:var(--muted);font-size:13px">-</p>':u.map(l=>`<div class="row" style="justify-content:space-between;padding:8px 0;border-bottom:1px solid var(--border)">
                <div><strong>${k(l.name)}</strong> <span class="badge">${k(l.os)}</span><div style="font-size:11px;color:var(--muted)">${k(l.device_id)}</div></div>
                <button class="btn sm danger" data-rev="${k(l.device_id)}">${t.revoke}</button>
              </div>`).join(""),m.querySelectorAll("[data-rev]").forEach(l=>{l.onclick=async()=>{await w(`/api/devices/${encodeURIComponent(l.dataset.rev||"")}`,{method:"DELETE"}),c()}})};return o.querySelector("#d-scan").onclick=()=>c(),o.querySelector("#d-rotate").onclick=async()=>{const h=await w("/api/devices/rotate-code",{method:"POST"});i.textContent=h.code},c(),()=>{}}function k(o){return o.replace(/[&<>"']/g,e=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"})[e]||e)}function de(o,e,s){const t=z(s);if(!e.permissions.allow_files)return o.innerHTML=`<div class="card"><p>${t.filesDisabled}</p></div>`,()=>{};let i="",n="name",a="",m=[],c=[];o.innerHTML=`
    <div class="card" id="files-card">
      <div class="row" style="justify-content:space-between;margin-bottom:12px">
        <h2 style="margin:0;font-size:18px">${t.filesTitle}</h2>
        <div class="row">
          <button class="btn sm" id="f-pin">${t.pinFolder}</button>
          <button class="btn sm" id="f-mkdir" style="display:none">${t.newFolderBtn}</button>
          <label class="btn sm primary" id="f-upload-lbl" style="display:none;cursor:pointer">
            ${t.uploadBtn}
            <input type="file" id="f-upload-input" multiple hidden>
          </label>
        </div>
      </div>
      <div class="row" id="f-roots" style="margin-bottom:8px"></div>
      <div class="row" id="f-favs" style="margin-bottom:10px"></div>
      <div class="breadcrumbs" id="f-breadcrumbs"></div>
      <div class="row" style="margin-bottom:12px">
        <input type="search" id="f-search" placeholder="${S(t.searchFiles)}" style="flex:1;min-width:180px">
        <select id="f-sort" style="width:auto">
          <option value="name">${t.sortName}</option>
          <option value="size">${t.sortSize}</option>
          <option value="mtime">${t.sortTime}</option>
        </select>
      </div>
      <div id="f-upload-progress" style="margin-bottom:8px;font-size:12px;color:var(--accent-2)"></div>
      <div style="overflow-x:auto">
        <table class="file-table">
          <thead>
            <tr><th>Name</th><th>Size</th><th>Actions</th></tr>
          </thead>
          <tbody id="f-tbody"></tbody>
        </table>
      </div>
    </div>
    <div id="f-modal"></div>
  `;const h=o.querySelector("#files-card"),C=o.querySelector("#f-roots"),x=o.querySelector("#f-favs"),u=o.querySelector("#f-breadcrumbs"),l=o.querySelector("#f-tbody"),f=o.querySelector("#f-search"),$=o.querySelector("#f-sort"),y=o.querySelector("#f-mkdir"),N=o.querySelector("#f-upload-lbl"),q=o.querySelector("#f-upload-input"),E=o.querySelector("#f-upload-progress"),T=o.querySelector("#f-modal"),M=async()=>{c=await w("/api/files/favorites").catch(()=>[]),x.innerHTML=c.length===0?"":`<span style="font-size:12px;color:var(--muted)">★ ${t.favorites}:</span>`+c.map(p=>`<button class="btn sm" data-fav="${S(p.path)}">${S(p.label)}</button>`).join(""),x.querySelectorAll("[data-fav]").forEach(p=>{p.onclick=()=>v(p.dataset.fav||"")})},v=async p=>{i=p;const D=`/api/files/list?path=${encodeURIComponent(p)}&sort=${encodeURIComponent(n)}&q=${encodeURIComponent(a)}`,b=await w(D);i=b.path,y.style.display=b.writable?"inline-flex":"none",N.style.display=b.writable?"inline-flex":"none";const d=b.path.split("/").filter(Boolean);if(u.innerHTML=(b.parent?`<button class="btn sm" data-nav="${S(b.parent)}">↑</button>`:"")+'<button class="btn sm" data-nav="/">/</button>'+d.map((r,g)=>{const L="/"+d.slice(0,g+1).join("/");return`<span style="color:var(--muted)">/</span><button class="btn sm" data-nav="${S(L)}">${S(r)}</button>`}).join(""),u.querySelectorAll("[data-nav]").forEach(r=>{r.onclick=()=>v(r.dataset.nav||"/")}),b.entries.length===0){l.innerHTML=`<tr><td colspan="3" style="color:var(--muted)">${t.emptyFolder}</td></tr>`;return}l.innerHTML=b.entries.map(r=>{const g=r.is_dir?"📁":r.is_video?"🎬":r.is_image?"🖼️":r.is_pdf?"📄":"📃",L=!r.is_dir&&(r.is_image||r.is_pdf||r.is_text),V=H(`/api/files/download?path=${encodeURIComponent(r.path)}`);return`
          <tr>
            <td>
              <a href="#" class="file-link" data-open="${S(r.path)}" data-dir="${r.is_dir?"1":"0"}" style="color:inherit;text-decoration:none;font-weight:500">
                ${g} ${S(r.name)}
              </a>
            </td>
            <td style="color:var(--muted)">${r.is_dir?"-":Z(r.size)}</td>
            <td>
              <div class="row">
                ${L?`<button class="btn sm" data-preview="${S(r.path)}">${t.preview}</button>`:""}
                ${r.is_dir?"":`<a class="btn sm" href="${V}" download="${S(r.name)}" style="text-decoration:none">${t.download}</a>`}
                ${b.writable?`<button class="btn sm" data-rename="${S(r.path)}" data-name="${S(r.name)}">${t.rename}</button><button class="btn sm danger" data-del="${S(r.path)}">${t.delete}</button>`:""}
              </div>
            </td>
          </tr>
        `}).join(""),l.querySelectorAll("[data-open]").forEach(r=>{r.onclick=g=>{g.preventDefault();const L=r.dataset.open||"";if(r.dataset.dir==="1")v(L);else{const V=b.entries.find(te=>te.path===L);V&&_(V)}}}),l.querySelectorAll("[data-preview]").forEach(r=>{r.onclick=()=>{const g=b.entries.find(L=>L.path===r.dataset.preview);g&&_(g)}}),l.querySelectorAll("[data-rename]").forEach(r=>{r.onclick=async()=>{const g=r.dataset.rename||"",L=prompt(t.renamePrompt,r.dataset.name||"");!L||!L.trim()||(await w("/api/files/rename",{method:"POST",body:JSON.stringify({path:g,new_name:L.trim()})}),v(i))}}),l.querySelectorAll("[data-del]").forEach(r=>{r.onclick=async()=>{confirm(t.deleteConfirm)&&(await w(`/api/files/item?path=${encodeURIComponent(r.dataset.del||"")}`,{method:"DELETE"}),v(i))}})},_=async p=>{const D=H(`/api/files/download?path=${encodeURIComponent(p.path)}`);let b=`<p><a class="btn primary" href="${D}" download="${S(p.name)}">${t.download}</a></p>`;if(p.is_image)b=`<img class="preview-media" src="${D}" alt="${S(p.name)}">`;else if(p.is_pdf)b=`<iframe src="${D}" style="width:100%;height:70dvh;border:none;border-radius:8px"></iframe>`;else if(p.is_text){const d=await w(`/api/files/download?path=${encodeURIComponent(p.path)}`);b=`<pre class="preview-text">${S(d.slice(0,64e3))}</pre>`}T.innerHTML=`
      <div class="modal-backdrop">
        <div class="modal">
          <div class="row" style="justify-content:space-between;margin-bottom:12px">
            <strong>${S(p.name)}</strong>
            <button class="btn sm" id="f-modal-close">${t.close}</button>
          </div>
          ${b}
        </div>
      </div>
    `,T.querySelector("#f-modal-close").onclick=()=>{T.innerHTML=""}},U=p=>{if(!p||p.length===0)return;const D=new FormData;for(const r of Array.from(p))D.append("file",r,r.name);const b=new XMLHttpRequest;b.open("POST",`/api/files/upload?dir=${encodeURIComponent(i)}`);const d=Y();d&&b.setRequestHeader("Authorization",`Bearer ${d}`),b.upload.onprogress=r=>{if(r.lengthComputable){const g=Math.round(r.loaded/r.total*100);E.textContent=`${t.uploadBtn}: ${g}%`}},b.onload=()=>{E.textContent="",v(i)},b.onerror=()=>{E.textContent="Upload failed"},b.send(D)};return q.onchange=()=>U(q.files),h.ondragover=p=>{p.preventDefault(),h.classList.add("dropzone-active")},h.ondragleave=()=>h.classList.remove("dropzone-active"),h.ondrop=p=>{p.preventDefault(),h.classList.remove("dropzone-active"),U(p.dataTransfer?.files||null)},o.querySelector("#f-pin").onclick=async()=>{const p=i.split("/").filter(Boolean).pop()||"Root";await w("/api/files/favorites",{method:"POST",body:JSON.stringify({label:p,path:i})}),M()},y.onclick=async()=>{const p=prompt(t.newFolderPrompt);!p||!p.trim()||(await w("/api/files/mkdir",{method:"POST",body:JSON.stringify({dir:i,name:p.trim()})}),v(i))},f.oninput=()=>{a=f.value,v(i)},$.onchange=()=>{n=$.value,v(i)},(async()=>(m=await w("/api/files/roots").catch(()=>[]),C.innerHTML=m.map(p=>`<button class="btn sm" data-root="${S(p)}">💾 ${S(p)}</button>`).join(""),C.querySelectorAll("[data-root]").forEach(p=>{p.onclick=()=>v(p.dataset.root||"")}),await M(),m[0]&&await v(m[0])))(),()=>{}}function S(o){return o.replace(/[&<>"']/g,e=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"})[e]||e)}class ue{constructor(e,s,t,i){this.stageEl=e,this.mediaEl=s,this.cursorEl=t,this.send=i,this.bindEvents(),this.updateCursorUi()}mode="trackpad";sensitivity=1.4;displayId;cursorX=.5;cursorY=.5;zoom=1;panX=0;panY=0;activeTouches=new Map;touchStartTime=0;touchMoved=!1;twoFingerTap=!1;lastTouchPos=null;lastPinchDist=null;longPressTimer=null;draggingLeft=!1;disposed=!1;setMode(e){this.mode=e,this.updateCursorUi()}setSensitivity(e){this.sensitivity=Math.max(.4,Math.min(4,e))}setDisplayId(e){this.displayId=e}resetZoom(){this.zoom=1,this.panX=0,this.panY=0,this.applyTransform()}updateCursorUi(){this.mode==="trackpad"?(this.cursorEl.style.display="block",this.cursorEl.style.left=`${this.cursorX*100}%`,this.cursorEl.style.top=`${this.cursorY*100}%`):this.cursorEl.style.display="none"}applyTransform(){const e=this.mediaEl();e&&(e.style.transform=`translate(${this.panX}px, ${this.panY}px) scale(${this.zoom})`)}emitInput(e){this.send({type:"input",...e})}normalizedCoords(e,s){const i=(this.mediaEl()||this.stageEl).getBoundingClientRect();if(i.width<=0||i.height<=0)return null;const n=Math.max(0,Math.min(1,(e-i.left)/i.width)),a=Math.max(0,Math.min(1,(s-i.top)/i.height));return{x:n,y:a}}bindEvents(){this.stageEl.addEventListener("contextmenu",e=>e.preventDefault()),this.stageEl.addEventListener("mousemove",e=>{if(this.mode==="mouse"&&document.pointerLockElement===this.stageEl){this.emitInput({kind:"mouse_move_rel",dx:e.movementX,dy:e.movementY});return}if(this.activeTouches.size>0||performance.now()-this.touchStartTime<500)return;const s=this.normalizedCoords(e.clientX,e.clientY);s&&this.emitInput({kind:"mouse_move_abs",x:s.x,y:s.y,display_id:this.displayId})}),this.stageEl.addEventListener("mousedown",e=>{this.mode==="mouse"&&document.pointerLockElement!==this.stageEl&&this.stageEl.requestPointerLock?.();const s=this.normalizedCoords(e.clientX,e.clientY);s&&document.pointerLockElement!==this.stageEl&&this.emitInput({kind:"mouse_move_abs",x:s.x,y:s.y,display_id:this.displayId});const t=e.button===2?"right":e.button===1?"middle":"left";this.emitInput({kind:"mouse_button",button:t,down:!0})}),this.stageEl.addEventListener("mouseup",e=>{const s=e.button===2?"right":e.button===1?"middle":"left";this.emitInput({kind:"mouse_button",button:s,down:!1})}),this.stageEl.addEventListener("wheel",e=>{e.preventDefault(),this.emitInput({kind:"mouse_scroll",dx:e.deltaX,dy:e.deltaY})},{passive:!1}),this.stageEl.addEventListener("touchstart",e=>{e.preventDefault();for(const t of Array.from(e.changedTouches))this.activeTouches.set(t.identifier,{x:t.clientX,y:t.clientY});const s=this.activeTouches.size;if(this.touchStartTime=performance.now(),this.touchMoved=!1,s===1){const t=e.touches[0];if(this.lastTouchPos={x:t.clientX,y:t.clientY},this.twoFingerTap=!1,this.mode==="direct"){const i=this.normalizedCoords(t.clientX,t.clientY);i&&this.emitInput({kind:"mouse_move_abs",x:i.x,y:i.y,display_id:this.displayId})}this.clearLongPress(),this.longPressTimer=window.setTimeout(()=>{!this.touchMoved&&this.activeTouches.size===1&&(this.draggingLeft=!0,this.emitInput({kind:"mouse_button",button:"left",down:!0}))},360)}else if(s===2){this.clearLongPress(),this.twoFingerTap=!0;const[t,i]=Array.from(this.activeTouches.values());this.lastTouchPos={x:(t.x+i.x)/2,y:(t.y+i.y)/2},this.lastPinchDist=Math.hypot(t.x-i.x,t.y-i.y)}},{passive:!1}),this.stageEl.addEventListener("touchmove",e=>{e.preventDefault();for(const t of Array.from(e.changedTouches))this.activeTouches.set(t.identifier,{x:t.clientX,y:t.clientY});const s=Array.from(this.activeTouches.values());if(s.length===1&&this.lastTouchPos){const t=s[0].x-this.lastTouchPos.x,i=s[0].y-this.lastTouchPos.y;if(Math.hypot(t,i)>3&&(this.touchMoved=!0,this.clearLongPress()),this.lastTouchPos={...s[0]},this.mode==="direct"){const n=this.normalizedCoords(s[0].x,s[0].y);n&&this.emitInput({kind:"mouse_move_abs",x:n.x,y:n.y,display_id:this.displayId})}else{const n=(this.mediaEl()||this.stageEl).getBoundingClientRect(),a=Math.max(300,n.width),m=Math.max(200,n.height);this.cursorX=Math.max(0,Math.min(1,this.cursorX+t*this.sensitivity/a)),this.cursorY=Math.max(0,Math.min(1,this.cursorY+i*this.sensitivity/m)),this.updateCursorUi(),this.emitInput({kind:"mouse_move_abs",x:this.cursorX,y:this.cursorY,display_id:this.displayId})}}else if(s.length===2&&this.lastTouchPos){const t={x:(s[0].x+s[1].x)/2,y:(s[0].y+s[1].y)/2},i=Math.hypot(s[0].x-s[1].x,s[0].y-s[1].y),n=t.x-this.lastTouchPos.x,a=t.y-this.lastTouchPos.y;if((Math.hypot(n,a)>5||this.lastPinchDist&&Math.abs(i-this.lastPinchDist)>10)&&(this.twoFingerTap=!1,this.touchMoved=!0),this.lastPinchDist&&Math.abs(i-this.lastPinchDist)>6){const m=i/this.lastPinchDist;this.zoom=Math.max(1,Math.min(4,this.zoom*m)),this.zoom<=1.02&&(this.zoom=1,this.panX=0,this.panY=0),this.applyTransform()}else this.zoom>1.05?(this.panX+=n,this.panY+=a,this.applyTransform()):this.emitInput({kind:"mouse_scroll",dx:-n*1.8,dy:-a*1.8});this.lastTouchPos=t,this.lastPinchDist=i}},{passive:!1}),this.stageEl.addEventListener("touchend",e=>{for(const t of Array.from(e.changedTouches))this.activeTouches.delete(t.identifier);if(this.clearLongPress(),this.draggingLeft&&this.activeTouches.size===0){this.draggingLeft=!1,this.emitInput({kind:"mouse_button",button:"left",down:!1});return}const s=performance.now()-this.touchStartTime;if(this.twoFingerTap&&this.activeTouches.size===0&&s<350){this.twoFingerTap=!1,this.emitInput({kind:"mouse_button",button:"right",down:!0}),this.emitInput({kind:"mouse_button",button:"right",down:!1});return}!this.touchMoved&&this.activeTouches.size===0&&s<260&&(this.emitInput({kind:"mouse_button",button:"left",down:!0}),this.emitInput({kind:"mouse_button",button:"left",down:!1}))})}clearLongPress(){this.longPressTimer!==null&&(window.clearTimeout(this.longPressTimer),this.longPressTimer=null)}handleKeyEvent(e,s){if(!this.disposed){if(e.key==="HangulMode"||e.code==="HangulMode"||e.code==="AltRight"&&!e.ctrlKey&&!e.metaKey){s&&(e.preventDefault(),this.emitInput({kind:"ime_toggle"}));return}e.preventDefault(),this.emitInput({kind:"key",code:e.code,key:e.key,down:s,modifiers:{ctrl:e.ctrlKey,alt:e.altKey,shift:e.shiftKey,meta:e.metaKey}})}}sendShortcut(e){const s=e.split("+").map(a=>a.trim()),t={ctrl:s.some(a=>a.toLowerCase()==="ctrl"),alt:s.some(a=>a.toLowerCase()==="alt"),shift:s.some(a=>a.toLowerCase()==="shift"),meta:s.some(a=>["meta","win","cmd"].includes(a.toLowerCase()))},i=s.find(a=>!["ctrl","alt","shift","meta","win","cmd"].includes(a.toLowerCase())),n=[[t.ctrl,"ControlLeft","Control"],[t.alt,"AltLeft","Alt"],[t.shift,"ShiftLeft","Shift"],[t.meta,"MetaLeft","Meta"]];for(const[a,m,c]of n)a&&this.emitInput({kind:"key",code:m,key:c,down:!0,modifiers:t});if(i){const a=pe(i);this.emitInput({kind:"key",code:a,key:i,down:!0,modifiers:t}),this.emitInput({kind:"key",code:a,key:i,down:!1,modifiers:t})}for(const[a,m,c]of n.reverse())a&&this.emitInput({kind:"key",code:m,key:c,down:!1,modifiers:t})}dispose(){this.disposed=!0,this.clearLongPress()}}function pe(o){const e=o.toLowerCase();return e==="esc"||e==="escape"?"Escape":e==="tab"?"Tab":e==="enter"||e==="return"?"Enter":e==="space"?"Space":e==="del"||e==="delete"?"Delete":e==="backspace"?"Backspace":e==="up"||e==="arrowup"?"ArrowUp":e==="down"||e==="arrowdown"?"ArrowDown":e==="left"||e==="arrowleft"?"ArrowLeft":e==="right"||e==="arrowright"?"ArrowRight":e.startsWith("f")&&/^f\d{1,2}$/.test(e)?o.toUpperCase():o.length===1&&/[a-z]/i.test(o)?`Key${o.toUpperCase()}`:o.length===1&&/[0-9]/.test(o)?`Digit${o}`:o}class me{constructor(e,s,t){this.videoEl=e,this.canvasEl=s,this.callbacks=t}ws=null;pc=null;dc=null;audioCtx=null;nextAudioTime=0;audioEnabled=!1;transport="auto";closed=!1;rttTimer=null;lastRttMs;async connect(e="auto"){if(this.disconnect(),this.closed=!1,this.transport=e,this.callbacks.onState("connecting"),e==="ws-mjpeg"){this.connectWsFallback();return}try{await this.connectWebRtc()}catch(s){if(this.closed)return;e==="auto"?(console.warn("WebRTC setup failed, falling back to WS MJPEG:",s),this.connectWsFallback()):this.callbacks.onState("disconnected",String(s))}}async connectWebRtc(){const e=await fetch("/api/remote/ice-config",{headers:{Authorization:`Bearer ${localStorage.getItem("link_session_token")||""}`}}).catch(()=>null),s=e&&e.ok?await e.json():{iceServers:[]},t=new RTCPeerConnection({iceServers:s.iceServers||[]});this.pc=t,t.addTransceiver("video",{direction:"recvonly"});const i=t.createDataChannel("control",{ordered:!0});this.dc=i,i.onopen=()=>{this.callbacks.onState("connected","WebRTC H.264"),this.startPingLoop()},i.onmessage=c=>{typeof c.data=="string"&&this.handleControlJson(c.data)},t.ontrack=c=>{if(c.streams&&c.streams[0])this.videoEl.srcObject=c.streams[0];else{const h=new MediaStream([c.track]);this.videoEl.srcObject=h}this.videoEl.style.display="block",this.canvasEl.style.display="none",this.videoEl.play().catch(()=>{})},t.oniceconnectionstatechange=()=>{this.closed||(t.iceConnectionState==="failed"||t.iceConnectionState==="disconnected")&&this.transport==="auto"&&(this.pc?.close(),this.pc=null,this.connectWsFallback())};const n=await t.createOffer();await t.setLocalDescription(n),await he(t,1500);const a=await fetch("/api/remote/webrtc/offer",{method:"POST",headers:{"Content-Type":"application/json",Authorization:`Bearer ${localStorage.getItem("link_session_token")||""}`},body:JSON.stringify({viewer_id:G(),sdp:t.localDescription?.sdp||n.sdp})});if(!a.ok)throw new Error(`WebRTC offer failed (${a.status})`);const{sdp:m}=await a.json();await t.setRemoteDescription({type:"answer",sdp:m})}connectWsFallback(){const s=`${location.protocol==="https:"?"wss:":"ws:"}//${location.host}${H("/ws/remote")}`,t=new WebSocket(s);t.binaryType="arraybuffer",this.ws=t,this.videoEl.style.display="none",this.canvasEl.style.display="block",t.onopen=()=>{this.callbacks.onState("fallback","WS MJPEG"),this.startPingLoop(),this.audioEnabled&&this.sendControl({type:"set_audio",enabled:!0})},t.onmessage=i=>{typeof i.data=="string"?this.handleControlJson(i.data):i.data instanceof ArrayBuffer&&this.handleBinaryFrame(i.data)},t.onclose=()=>{this.closed||this.callbacks.onState("disconnected")}}handleControlJson(e){try{const s=JSON.parse(e);s.type==="stats"?this.callbacks.onStats({...s,rtt_ms:s.rtt_ms??this.lastRttMs}):s.type==="clipboard_data"?this.callbacks.onClipboard(s.text||""):s.type==="displays_updated"?this.callbacks.onDisplays(s.displays||[]):s.type==="pong"&&typeof s.ts=="number"&&(this.lastRttMs=Math.max(0,Math.round(performance.now()-s.ts)))}catch{}}handleBinaryFrame(e){const s=new DataView(e);if(e.byteLength<1)return;const t=s.getUint8(0);if(t===1&&e.byteLength>13){const i=new Uint8Array(e,13),n=new Blob([i],{type:"image/jpeg"});createImageBitmap(n).then(a=>{(this.canvasEl.width!==a.width||this.canvasEl.height!==a.height)&&(this.canvasEl.width=a.width,this.canvasEl.height=a.height),this.canvasEl.getContext("2d")?.drawImage(a,0,0),a.close()}).catch(()=>{})}else if(t===2&&e.byteLength>6&&this.audioEnabled){const i=s.getUint32(1,!1),n=s.getUint8(5);this.playPcm16(e.slice(6),i,n)}}playPcm16(e,s,t){this.audioCtx||(this.audioCtx=new AudioContext({sampleRate:s}),this.nextAudioTime=this.audioCtx.currentTime),this.audioCtx.state==="suspended"&&this.audioCtx.resume().catch(()=>{});const i=new Int16Array(e),n=Math.floor(i.length/t);if(n<=0)return;const a=this.audioCtx.createBuffer(t,n,s);for(let h=0;h<t;h++){const C=a.getChannelData(h);for(let x=0;x<n;x++)C[x]=i[x*t+h]/32768}const m=this.audioCtx.createBufferSource();m.buffer=a,m.connect(this.audioCtx.destination);const c=this.audioCtx.currentTime;(this.nextAudioTime<c||this.nextAudioTime>c+.25)&&(this.nextAudioTime=c+.02),m.start(this.nextAudioTime),this.nextAudioTime+=a.duration}setAudio(e){this.audioEnabled=e,!e&&this.audioCtx&&(this.audioCtx.close().catch(()=>{}),this.audioCtx=null),this.sendControl({type:"set_audio",enabled:e}),e&&this.pc&&!this.ws&&this.connectAudioWs()}connectAudioWs(){if(this.ws)return;const e=location.protocol==="https:"?"wss:":"ws:",s=new WebSocket(`${e}//${location.host}${H("/ws/remote")}`);s.binaryType="arraybuffer",this.ws=s,s.onopen=()=>{s.send(JSON.stringify({type:"switch_transport",mode:"web-rtc"})),s.send(JSON.stringify({type:"set_audio",enabled:!0}))},s.onmessage=t=>{if(t.data instanceof ArrayBuffer){const i=new DataView(t.data);t.data.byteLength>6&&i.getUint8(0)===2&&this.audioEnabled&&this.playPcm16(t.data.slice(6),i.getUint32(1,!1),i.getUint8(5))}}}sendControl=e=>{const s=JSON.stringify(e);this.dc&&this.dc.readyState==="open"?this.dc.send(s):this.ws&&this.ws.readyState===WebSocket.OPEN&&this.ws.send(s)};startPingLoop(){this.rttTimer!==null&&window.clearInterval(this.rttTimer),this.rttTimer=window.setInterval(()=>{this.sendControl({type:"ping",ts:Math.round(performance.now())})},2e3)}disconnect(){this.closed=!0,this.rttTimer!==null&&(window.clearInterval(this.rttTimer),this.rttTimer=null),this.dc&&(this.dc.close(),this.dc=null),this.pc&&(this.pc.close(),this.pc=null),this.ws&&(this.ws.close(),this.ws=null),this.audioCtx&&(this.audioCtx.close().catch(()=>{}),this.audioCtx=null),this.videoEl.srcObject=null}}function he(o,e){return o.iceGatheringState==="complete"?Promise.resolve():new Promise(s=>{const t=window.setTimeout(s,e);o.addEventListener("icegatheringstatechange",()=>{o.iceGatheringState==="complete"&&(window.clearTimeout(t),s())})})}const fe=["Esc","Tab","Ctrl+C","Ctrl+V","Alt+Tab","Meta+D","Up","Down","Left","Right"];function ve(o,e,s){const t=z(s);if(!e.permissions.allow_remote)return o.innerHTML=`<div class="card"><p>${t.remoteDisabled}</p></div>`,{dispose:()=>{}};let i=ye(),n=!1,a=!1;o.innerHTML=`
    <div class="remote-shell">
      <div class="remote-toolbar">
        <span class="badge warn" id="rm-status">${t.statusConnecting}</span>
        <span class="badge" id="rm-stats">-- fps</span>
        <select id="rm-display" aria-label="${t.displayLabel}">
          ${e.displays.map(d=>`<option value="${B(d.id)}" ${d.primary?"selected":""}>${B(d.name)} (${d.width}x${d.height})</option>`).join("")}
        </select>
        <select id="rm-transport">
          <option value="auto">${t.transportAuto}</option>
          <option value="webrtc">${t.transportWebrtc}</option>
          <option value="ws-mjpeg">${t.transportWs}</option>
        </select>
        <select id="rm-quality">
          <option value="auto">${t.qualityAuto}</option>
          <option value="crisp">${t.qualityCrisp}</option>
          <option value="balanced">${t.qualityBalanced}</option>
          <option value="low">${t.qualityLow}</option>
        </select>
        <select id="rm-mode">
          <option value="trackpad">${t.modeTrackpad}</option>
          <option value="direct">${t.modeDirect}</option>
          <option value="mouse">${t.modeMouse}</option>
        </select>
        <button class="btn sm" id="rm-ime">${t.imeToggle}</button>
        <button class="btn sm" id="rm-kb">${t.keyboardBtn}</button>
        <button class="btn sm" id="rm-clip">${t.clipboardBtn}</button>
        <button class="btn sm" id="rm-audio">${t.audioOff}</button>
        <button class="btn sm" id="rm-fs">${t.fullscreen}</button>
        <button class="btn sm primary" id="rm-reconnect">${t.reconnect}</button>
      </div>
      <div class="remote-stage" id="rm-stage">
        <video id="rm-video" autoplay playsinline muted></video>
        <canvas id="rm-canvas" style="display:none"></canvas>
        <div class="virtual-cursor" id="rm-cursor"></div>
      </div>
      <div class="shortcut-bar" id="rm-shortcuts"></div>
      <div class="remote-hint">${t.trackpadHint}</div>
      <input class="hidden-kb-input" id="rm-kb-input" type="text" autocomplete="off" autocapitalize="off" spellcheck="false">
      <div id="rm-clip-modal"></div>
    </div>
  `;const m=o.querySelector(".remote-shell"),c=o.querySelector("#rm-stage"),h=o.querySelector("#rm-video"),C=o.querySelector("#rm-canvas"),x=o.querySelector("#rm-cursor"),u=o.querySelector("#rm-status"),l=o.querySelector("#rm-stats"),f=o.querySelector("#rm-display"),$=o.querySelector("#rm-transport"),y=o.querySelector("#rm-quality"),N=o.querySelector("#rm-mode"),q=o.querySelector("#rm-kb-input"),E=o.querySelector("#rm-clip-modal"),T=localStorage.getItem("link_default_quality")||"auto";y.value=T;const M="ontouchstart"in window||navigator.maxTouchPoints>0;N.value=M?"trackpad":"mouse";let v;const _=new me(h,C,{onState:(d,r)=>{u.className="badge "+(d==="connected"?"ok":d==="disconnected"?"err":"warn");const g=d==="connected"?t.statusConnected:d==="fallback"?t.statusFallback:d==="connecting"?t.statusConnecting:t.statusDisconnected;u.textContent=r?`${g} (${r})`:g},onStats:d=>{const r=d.rtt_ms!==void 0?` · ${d.rtt_ms}ms`:"";l.textContent=`${d.width}x${d.height} · ${Math.round(d.fps)} fps · ${d.bitrate_kbps} kbps${r}`},onClipboard:d=>{const r=E.querySelector("#clip-text");r&&(r.value=d),navigator.clipboard?.writeText(d).catch(()=>{})},onDisplays:d=>{f.innerHTML=d.map(r=>`<option value="${B(r.id)}">${B(r.name)} (${r.width}x${r.height})</option>`).join("")}});v=new ue(c,()=>h.style.display!=="none"?h:C,x,_.sendControl),v.setMode(N.value),v.setSensitivity(Number(localStorage.getItem("link_trackpad_speed")||"1.4")),v.setDisplayId(f.value||void 0);const U=()=>{const d=o.querySelector("#rm-shortcuts");d.innerHTML=i.map(g=>`<button class="btn sm" data-sc="${B(g)}">${B(g)}</button>`).join("")+`<button class="btn sm" id="rm-add-sc">${t.shortcutAdd}</button>`,d.querySelectorAll("[data-sc]").forEach(g=>{g.onclick=()=>v.sendShortcut(g.dataset.sc||"")});const r=d.querySelector("#rm-add-sc");r&&(r.onclick=()=>{const g=prompt(t.shortcutCustomPrompt);g&&g.trim()&&(i.push(g.trim()),localStorage.setItem("link_shortcuts",JSON.stringify(i)),U())})};U(),f.onchange=()=>{v.setDisplayId(f.value),_.sendControl({type:"select_display",id:f.value})},$.onchange=()=>{_.connect($.value)},y.onchange=()=>{const d=y.value,r={auto:{fps:30,max_edge:1600,bitrate_kbps:3e3},crisp:{fps:60,max_edge:2560,bitrate_kbps:7500},balanced:{fps:30,max_edge:1280,bitrate_kbps:2200},low:{fps:15,max_edge:960,bitrate_kbps:900}},g=r[d]||r.auto;_.sendControl({type:"set_quality",preset:d,...g})},N.onchange=()=>v.setMode(N.value),o.querySelector("#rm-ime").onclick=()=>{_.sendControl({type:"toggle_ime"})},o.querySelector("#rm-kb").onclick=()=>{q.focus()},q.addEventListener("input",()=>{const d=q.value;d&&(_.sendControl({type:"input",kind:"text",text:d}),q.value="")});const p=d=>{a||document.activeElement&&["INPUT","TEXTAREA","SELECT"].includes(document.activeElement.tagName)&&document.activeElement!==q||v.handleKeyEvent(d,!0)},D=d=>{a||document.activeElement&&["INPUT","TEXTAREA","SELECT"].includes(document.activeElement.tagName)&&document.activeElement!==q||v.handleKeyEvent(d,!1)};window.addEventListener("keydown",p),window.addEventListener("keyup",D);const b=o.querySelector("#rm-audio");return b.onclick=()=>{n=!n,b.textContent=n?t.audioOn:t.audioOff,b.classList.toggle("primary",n),_.setAudio(n)},o.querySelector("#rm-fs").onclick=()=>{document.fullscreenElement?document.exitFullscreen().catch(()=>{}):m.requestFullscreen?.().catch(()=>{})},o.querySelector("#rm-reconnect").onclick=()=>{v.resetZoom(),_.connect($.value)},o.querySelector("#rm-clip").onclick=()=>{a=!0,E.innerHTML=`
      <div class="modal-backdrop">
        <div class="modal">
          <div class="row" style="justify-content:space-between;margin-bottom:10px">
            <strong>${t.clipboardTitle}</strong>
            <button class="btn sm" id="clip-close">${t.close}</button>
          </div>
          <div class="field">
            <textarea id="clip-text" rows="5" placeholder="${B(t.clipboardPlaceholder)}"></textarea>
          </div>
          <div class="row">
            <button class="btn" id="clip-get">${t.clipboardFetch}</button>
            <button class="btn primary" id="clip-send">${t.clipboardSend}</button>
          </div>
        </div>
      </div>
    `;const d=E.querySelector("#clip-text");E.querySelector("#clip-close").onclick=()=>{a=!1,E.innerHTML=""},E.querySelector("#clip-get").onclick=async()=>{_.sendControl({type:"clipboard_get"});try{const r=await w("/api/remote/clipboard");d.value=r.text}catch{}},E.querySelector("#clip-send").onclick=async()=>{_.sendControl({type:"clipboard_set",text:d.value}),await w("/api/remote/clipboard",{method:"POST",body:JSON.stringify({text:d.value})}).catch(()=>{}),a=!1,E.innerHTML=""}},_.connect($.value),{dispose:()=>{window.removeEventListener("keydown",p),window.removeEventListener("keyup",D),v.dispose(),_.disconnect()}}}function ye(){try{const o=localStorage.getItem("link_shortcuts");if(o){const e=JSON.parse(o);if(Array.isArray(e)&&e.length>0)return e}}catch{}return[...fe]}function B(o){return o.replace(/[&<>"']/g,e=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"})[e]||e)}function be(o,e,s,t,i){const n=z(s),a=localStorage.getItem("link_theme")||"auto",m=localStorage.getItem("link_trackpad_speed")||"1.4",c=localStorage.getItem("link_default_quality")||"auto";o.innerHTML=`
    <div class="grid-2">
      <div class="card">
        <h2 style="margin-top:0;font-size:18px">${n.settingsTitle}</h2>
        <div class="field">
          <label>${n.language}</label>
          <select id="s-lang">
            <option value="ko" ${s==="ko"?"selected":""}>한국어</option>
            <option value="en" ${s==="en"?"selected":""}>English</option>
          </select>
        </div>
        <div class="field">
          <label>${n.theme}</label>
          <select id="s-theme">
            <option value="auto" ${a==="auto"?"selected":""}>${n.themeAuto}</option>
            <option value="dark" ${a==="dark"?"selected":""}>${n.themeDark}</option>
            <option value="light" ${a==="light"?"selected":""}>${n.themeLight}</option>
          </select>
        </div>
        <div class="field">
          <label>${n.trackpadSpeed}: <span id="s-speed-val">${m}</span>x</label>
          <input type="range" id="s-speed" min="0.5" max="3.0" step="0.1" value="${m}">
        </div>
        <div class="field">
          <label>${n.defaultQuality}</label>
          <select id="s-quality">
            <option value="auto" ${c==="auto"?"selected":""}>${n.qualityAuto}</option>
            <option value="crisp" ${c==="crisp"?"selected":""}>${n.qualityCrisp}</option>
            <option value="balanced" ${c==="balanced"?"selected":""}>${n.qualityBalanced}</option>
            <option value="low" ${c==="low"?"selected":""}>${n.qualityLow}</option>
          </select>
        </div>
      </div>

      <div class="card">
        <h2 style="margin-top:0;font-size:18px">${n.hostPermissions}</h2>
        <div class="field"><label><input type="checkbox" id="p-remote" ${e.permissions.allow_remote?"checked":""}> ${n.permRemote}</label></div>
        <div class="field"><label><input type="checkbox" id="p-files" ${e.permissions.allow_files?"checked":""}> ${n.permFiles}</label></div>
        <div class="field"><label><input type="checkbox" id="p-write" ${e.permissions.allow_file_write?"checked":""}> ${n.permWrite}</label></div>
        <div class="field"><label><input type="checkbox" id="p-clip" ${e.permissions.allow_clipboard?"checked":""}> ${n.permClipboard}</label></div>
        <div class="field"><label><input type="checkbox" id="p-audio" ${e.permissions.allow_audio?"checked":""}> ${n.permAudio}</label></div>
        <div id="p-status" style="font-size:12px;color:var(--ok)"></div>
      </div>
    </div>
  `,o.querySelector("#s-lang").onchange=f=>{const $=f.target.value;ee($),t($)},o.querySelector("#s-theme").onchange=f=>{const $=f.target.value;localStorage.setItem("link_theme",$),document.documentElement.setAttribute("data-theme",$)};const h=o.querySelector("#s-speed"),C=o.querySelector("#s-speed-val");h.oninput=()=>{C.textContent=h.value,localStorage.setItem("link_trackpad_speed",h.value)},o.querySelector("#s-quality").onchange=f=>{localStorage.setItem("link_default_quality",f.target.value)};const x=["p-remote","p-files","p-write","p-clip","p-audio"],u=o.querySelector("#p-status"),l=async()=>{const f={allow_remote:o.querySelector("#p-remote").checked,allow_files:o.querySelector("#p-files").checked,allow_file_write:o.querySelector("#p-write").checked,allow_clipboard:o.querySelector("#p-clip").checked,allow_audio:o.querySelector("#p-audio").checked},$=await w("/api/settings/permissions",{method:"PUT",body:JSON.stringify(f)});i({...e,permissions:$}),u.textContent=n.saved,window.setTimeout(()=>{u.textContent=""},1800)};return x.forEach(f=>{o.querySelector(`#${f}`).onchange=l}),()=>{}}function ge(o,e,s){const t=z(s);if(!e.permissions.allow_files)return o.innerHTML=`<div class="card"><p>${t.filesDisabled}</p></div>`,()=>{};let i=null,n=null;o.innerHTML=`
    <div id="v-player-wrap" style="display:none;margin-bottom:16px"></div>
    <div class="card">
      <div class="row" style="justify-content:space-between;margin-bottom:12px">
        <h2 style="margin:0;font-size:18px">${t.videoTitle}</h2>
        <button class="btn sm" id="v-refresh">${t.scanLan}</button>
      </div>
      <div id="v-grid" class="video-grid"></div>
    </div>
  `;const a=o.querySelector("#v-player-wrap"),m=o.querySelector("#v-grid"),c=async(u,l,f)=>{!Number.isFinite(l)||l<1||await w("/api/video/resume",{method:"PUT",body:JSON.stringify({path:u.path,position_sec:l,duration_sec:Number.isFinite(f)?f:null})}).catch(()=>{})},h=()=>{i!==null&&(window.clearInterval(i),i=null);const u=a.querySelector("video");u&&n&&c(n,u.currentTime,u.duration),a.style.display="none",a.innerHTML="",n=null},C=(u,l=!1)=>{h(),n=u;const f=H(`/api/video/stream?path=${encodeURIComponent(u.path)}${l?"&transmux=1":""}`),$=H(`/api/files/download?path=${encodeURIComponent(u.path)}`);a.style.display="block",a.innerHTML=`
      <div class="card">
        <div class="row" style="justify-content:space-between;margin-bottom:10px">
          <strong>${F(u.name)}</strong>
          <button class="btn sm" id="v-close">${t.close}</button>
        </div>
        ${u.resume&&u.resume.position_sec>5?`<div class="row" id="v-resume-bar" style="margin-bottom:10px;padding:8px 12px;border-radius:10px;background:rgba(99,102,241,0.16)">
                <span>${t.videoResumePrompt} <strong>${Q(u.resume.position_sec)}</strong></span>
                <button class="btn sm primary" id="v-do-resume">${t.videoResumeBtn}</button>
                <button class="btn sm" id="v-do-restart">${t.videoRestartBtn}</button>
              </div>`:""}
        <video class="cinema-player" id="v-video" controls playsinline crossorigin="anonymous">
          <source src="${f}" type="${l?"video/mp4":we(u.extension)}">
          ${u.subtitles.map((T,M)=>`<track kind="subtitles" label="${F(T.label)}" srclang="${F(T.lang)}" src="${H(`/api/video/subtitle?path=${encodeURIComponent(T.path)}`)}" ${M===0?"default":""}>`).join("")}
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
            <option value="-1">${t.videoNoSubtitles}</option>
            ${u.subtitles.map((T,M)=>`<option value="${M}" ${M===0?"selected":""}>${t.videoSubtitles}: ${F(T.label)}</option>`).join("")}
          </select>
          <button class="btn sm" id="v-pip">${t.videoPip}</button>
          ${!u.native_playable&&!l&&u.transmux_available?`<button class="btn sm primary" id="v-transmux">${t.videoTransmuxTry}</button>`:""}
          <a class="btn sm" href="${$}" download="${F(u.name)}" style="text-decoration:none">${t.download}</a>
        </div>
        ${u.native_playable?"":`<p style="font-size:12px;color:var(--muted);margin:8px 0 0">${t.videoTransmuxNote}</p>`}
      </div>
    `;const y=a.querySelector("#v-video");a.querySelector("#v-close").onclick=()=>h(),a.querySelector("#v-back10").onclick=()=>{y.currentTime=Math.max(0,y.currentTime-10)},a.querySelector("#v-fwd10").onclick=()=>{y.currentTime+=10},a.querySelector("#v-speed").onchange=T=>{y.playbackRate=Number(T.target.value)},a.querySelector("#v-sub-sel").onchange=T=>{const M=Number(T.target.value);for(let v=0;v<y.textTracks.length;v++)y.textTracks[v].mode=v===M?"showing":"disabled"},a.querySelector("#v-pip").onclick=()=>{document.pictureInPictureElement?document.exitPictureInPicture().catch(()=>{}):y.requestPictureInPicture?.().catch(()=>{})};const N=a.querySelector("#v-transmux");N&&(N.onclick=()=>C(u,!0));const q=a.querySelector("#v-do-resume"),E=a.querySelector("#v-do-restart");if(q&&u.resume){const T=u.resume.position_sec;q.onclick=()=>{y.currentTime=T,y.play().catch(()=>{}),a.querySelector("#v-resume-bar")?.remove()}}E&&(E.onclick=()=>{y.currentTime=0,y.play().catch(()=>{}),a.querySelector("#v-resume-bar")?.remove()}),y.onpause=()=>c(u,y.currentTime,y.duration),i=window.setInterval(()=>{y.paused||c(u,y.currentTime,y.duration)},5e3)},x=async()=>{const u=await w("/api/video/library").catch(()=>[]);if(u.length===0){m.innerHTML=`<p style="color:var(--muted)">${t.videoEmpty}</p>`;return}m.innerHTML=u.map((l,f)=>`
        <div class="card video-card" data-vid-idx="${f}">
          <div style="font-weight:600;margin-bottom:6px;word-break:break-word">🎬 ${F(l.name)}</div>
          <div class="row" style="font-size:12px;color:var(--muted)">
            <span class="badge">${F(l.extension.toUpperCase())}</span>
            <span>${Z(l.size)}</span>
            ${l.subtitles.length>0?`<span class="badge ok">${t.videoSubtitles} ${l.subtitles.length}</span>`:""}
            ${l.resume?`<span class="badge warn">${Q(l.resume.position_sec)}</span>`:""}
          </div>
        </div>
      `).join(""),m.querySelectorAll("[data-vid-idx]").forEach(l=>{l.onclick=()=>{const f=Number(l.dataset.vidIdx);u[f]&&C(u[f])}})};return o.querySelector("#v-refresh").onclick=()=>x(),x(),()=>h()}function we(o){switch(o.toLowerCase()){case"mp4":case"m4v":return"video/mp4";case"mov":return"video/quicktime";case"webm":return"video/webm";case"mkv":return"video/x-matroska";case"avi":return"video/x-msvideo";default:return"video/mp4"}}function F(o){return o.replace(/[&<>"']/g,e=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"})[e]||e)}let I=le(),P="remote",A=null,R=null;document.documentElement.setAttribute("data-theme",localStorage.getItem("link_theme")||"auto");"serviceWorker"in navigator&&navigator.serviceWorker.register("./sw.js").catch(()=>{});const K=document.getElementById("app");async function $e(){if(location.hash.startsWith("#token=")){const o=decodeURIComponent(location.hash.slice(7));o&&O(o),history.replaceState(null,"",location.pathname+location.search)}if(Y())try{A=await X(),J();return}catch{O(null)}j()}function j(o=""){R&&(R(),R=null);const e=z(I),s=localStorage.getItem("link_device_name")||navigator.platform||"Browser Viewer";K.innerHTML=`
    <header class="topbar">
      <div class="brand"><img src="./icon.svg" alt=""><span>${e.appName}</span></div>
      <div class="topbar-actions">
        <select id="gate-lang" style="width:auto">
          <option value="ko" ${I==="ko"?"selected":""}>한국어</option>
          <option value="en" ${I==="en"?"selected":""}>English</option>
        </select>
      </div>
    </header>
    <main class="main-content">
      <div class="auth-wrap">
        <div class="card">
          <h1 style="margin:0 0 6px;font-size:22px">${e.pairTitle}</h1>
          <p style="margin:0 0 16px;color:var(--muted);font-size:14px">${e.pairSubtitle}</p>
          ${o?`<p class="badge err" style="margin-bottom:12px">${W(o)}</p>`:""}
          <form id="pair-form">
            <div class="field">
              <label>${e.pairingCode}</label>
              <input type="text" id="pair-code" inputmode="numeric" autocomplete="one-time-code" placeholder="${W(e.pairingPlaceholder)}" required>
            </div>
            <div class="field">
              <label>${e.deviceName}</label>
              <input type="text" id="pair-name" value="${W(s)}" placeholder="${W(e.deviceNamePlaceholder)}" required>
            </div>
            <button type="submit" class="btn primary" style="width:100%">${e.connectBtn}</button>
          </form>
          <div id="pair-wait" style="margin-top:12px;color:var(--accent-2);font-size:13px"></div>
        </div>
      </div>
    </main>
  `,document.getElementById("gate-lang").onchange=n=>{I=n.target.value,ee(I),j(o)};const t=document.getElementById("pair-form"),i=document.getElementById("pair-wait");t.onsubmit=async n=>{n.preventDefault();const a=document.getElementById("pair-code").value,m=document.getElementById("pair-name").value.trim()||"Viewer";localStorage.setItem("link_device_name",m);try{const c=await ie(a,m);c.status==="approved"&&c.token?(O(c.token),A=c.host||await X(),J()):c.status==="pending"&&c.request_id&&(i.textContent=e.waitingApproval,Se(c.request_id))}catch(c){j(c instanceof Error?c.message:String(c))}}}async function Se(o){for(let e=0;e<60;e++){await new Promise(s=>setTimeout(s,1500));try{const s=await ae(o);if(s.status==="approved"&&s.token){O(s.token),A=s.host||await X(),J();return}}catch(s){j(s instanceof Error?s.message:String(s));return}}}function J(){if(!A)return;const o=z(I);K.innerHTML=`
    <header class="topbar">
      <div class="brand">
        <img src="./icon.svg" alt="">
        <span>${W(A.name)}</span>
      </div>
      <nav class="nav-tabs">
        <button class="tab-btn ${P==="remote"?"active":""}" data-tab="remote">${o.tabRemote}</button>
        <button class="tab-btn ${P==="files"?"active":""}" data-tab="files">${o.tabFiles}</button>
        <button class="tab-btn ${P==="video"?"active":""}" data-tab="video">${o.tabVideo}</button>
        <button class="tab-btn ${P==="devices"?"active":""}" data-tab="devices">${o.tabDevices}</button>
        <button class="tab-btn ${P==="settings"?"active":""}" data-tab="settings">${o.tabSettings}</button>
      </nav>
      <div class="topbar-actions">
        <button class="btn sm danger" id="logout-btn">${o.disconnect}</button>
      </div>
    </header>
    <main id="tab-root" class="main-content ${P==="remote"?"remote-full":""}"></main>
  `,K.querySelectorAll("[data-tab]").forEach(s=>{s.onclick=()=>{P=s.dataset.tab,J()}}),document.getElementById("logout-btn").onclick=()=>{O(null),A=null,j()},R&&(R(),R=null);const e=document.getElementById("tab-root");P==="remote"?R=ve(e,A,I).dispose:P==="files"?R=de(e,A,I):P==="video"?R=ge(e,A,I):P==="devices"?R=ce(e,A,I):P==="settings"&&(R=be(e,A,I,s=>{I=s,J()},s=>{A=s}))}function W(o){return o.replace(/[&<>"']/g,e=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"})[e]||e)}$e();
