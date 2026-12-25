// Uses the app on a running Android emulator like a person would, with a real host that shares the
// stand-in desktop (desktop.py) on $DISPLAY. Prints one PASS or FAIL line per step and keeps pictures.
//
// usage: node check.mjs <debug.apk> <release.apk> <link-anything> <output folder>
import { execFileSync, spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

const [apk, releaseApk, binary, out] = process.argv.slice(2).map((p) => path.resolve(p));
const RELEASE_APP = 'com.sayahlee.linkanything';
const APP = `${RELEASE_APP}.debug`;
const VIEWER = 'app.linkanything.android.ViewerActivity';
const HOST_LIST = 'app.linkanything.android.HostListActivity';
/** This computer, seen from the emulator. */
const PC = '10.0.2.2';
/** The name of this computer: `sudo hostname studio-pc`. */
const PC_NAME = 'studio-pc';
const PHONE_NAME = 'Test phone';
const DESKTOP = { width: 1920, height: 1080 };
/** Colors in the bar at the bottom of desktop.py, and where they are. */
const ICONS = [['red', [229, 72, 77]], ['green', [48, 164, 108]], ['blue', [62, 99, 221]], ['yellow', [245, 217, 10]]]
  .map(([name, rgb], i) => ({ name, rgb, x: 44 + i * 64, y: DESKTOP.height - 32 }));

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
class Fail extends Error {}
const must = (ok, why) => {
  if (!ok) throw new Fail(why);
  return ok;
};
/** Asks again and again until the answer is truthy. */
async function until(ask, ms = 15000, pause = 200) {
  const end = Date.now() + ms;
  for (;;) {
    const answer = await ask();
    if (answer || Date.now() > end) return answer;
    await sleep(pause);
  }
}

// --- The phone ------------------------------------------------------------------------------------

const adbRaw = (...args) => execFileSync('adb', args, { maxBuffer: 64 << 20, stdio: ['ignore', 'pipe', 'pipe'] });
const adb = (...args) => adbRaw(...args).toString().replaceAll('\r', '');
const sh = (command) => adb('shell', command);

let pictures = 0;
function shot(name) {
  fs.writeFileSync(path.join(out, `${String(++pictures).padStart(2, '0')}-${name}.png`), adbRaw('exec-out', 'screencap', '-p'));
}

/** What the accessibility service sees in the window on top. Fails while the screen keeps changing. */
function screen() {
  for (let i = 0; i < 4; i++) {
    const xml = sh('rm -f /sdcard/ui.xml; uiautomator dump /sdcard/ui.xml >/dev/null 2>&1; cat /sdcard/ui.xml 2>/dev/null; true');
    if (!xml.includes('<hierarchy')) continue;
    return [...xml.matchAll(/<node [^>]*>/g)].map(([node]) => {
      const get = (name) => (new RegExp(` ${name}="([^"]*)"`).exec(node)?.[1] ?? '')
        .replace(/&#(\d+);/g, (_, code) => String.fromCodePoint(code)).replaceAll('&quot;', '"').replaceAll('&amp;', '&');
      const [left, top, right, bottom] = (get('bounds').match(/\d+/g) ?? [0, 0, 0, 0]).map(Number);
      return { text: get('text') || get('content-desc'), id: get('resource-id').split('/').pop(), x: (left + right) / 2, y: (top + bottom) / 2, left, top, right, bottom };
    });
  }
  throw new Fail('the screen does not come to rest');
}
const texts = () => screen().map((n) => n.text).filter(Boolean).join(' | ');
async function sees(pattern, ms = 10000) {
  let last = '';
  const node = await until(() => {
    const nodes = screen();
    last = nodes.map((n) => n.text).filter(Boolean).join(' | ');
    return nodes.find((n) => pattern.test(n.text));
  }, ms);
  return must(node, `${pattern} is not on the screen: ${last.slice(0, 400)}`);
}
const tap = (x, y) => sh(`input tap ${Math.round(x)} ${Math.round(y)}`);
async function tapOn(pattern) {
  const node = await sees(pattern);
  tap(node.x, node.y);
  await sleep(500);
}
/** Replaces the address in the start screen and confirms it. */
async function enterAddress(address) {
  const field = must(await until(() => screen().find((n) => n.id === 'address_input')), 'no field for the address');
  tap(field.x, field.y);
  await sleep(1000);
  sh(`input keyevent KEYCODE_MOVE_END; input keyevent ${'KEYCODE_DEL '.repeat(40)}`);
  sh(`input text '${address}'; input keyevent KEYCODE_ENTER`);
}
const back = async () => {
  sh('input keyevent KEYCODE_BACK');
  await sleep(700);
};
const onTop = () => /ResumedActivity[^\n]*? ([\w.]+)\/([\w.$]+)/.exec(sh('dumpsys activity activities | grep ResumedActivity || true'))?.slice(1, 3) ?? [];
const isOnTop = (activity) => Boolean(onTop()[1]?.endsWith(activity.split('.').pop()));
/** Dialogs are windows of their own. */
const windowsOf = (activity) => sh('dumpsys window windows').split('\n').filter((l) => /^\s*Window #/.test(l) && l.includes(activity)).length;
const windowText = (activity) => must(sh('dumpsys window windows').split(/^\s*Window #/m).find((w) => w.split('\n')[0].includes(activity)), `no window of ${activity}`);
const keyboardShown = () => /mInputShown=true/.test(sh('dumpsys input_method'));
const open = (url, app = APP) => sh(`am start -W -a android.intent.action.VIEW -d 'linkanything://connect?url=${encodeURIComponent(url)}' ${app}`);
/** What the launcher does when the icon of the app is tapped. */
const launch = (app = APP) => sh(`am start -W -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -f 0x10200000 -n ${app}/${HOST_LIST}`);
/** Where the page starts on the screen. The list of views has positions relative to the parent. */
function pageOffset() {
  const parents = [];
  for (const line of sh(`dumpsys activity ${APP}/${VIEWER}`).split('\n')) {
    const view = /^(\s*)([\w.$]+)\{.*? (-?\d+),(-?\d+)-(-?\d+),(-?\d+)/.exec(line);
    if (!view) continue;
    const depth = view[1].length;
    while (parents.length && parents.at(-1).depth >= depth) parents.pop();
    const above = parents.at(-1) ?? { x: 0, y: 0 };
    const at = { depth, x: above.x + Number(view[3]), y: above.y + Number(view[4]) };
    if (/WebView$/.test(view[2])) return at;
    parents.push(at);
  }
  throw new Fail('the app has no page');
}

// --- The page inside the app ----------------------------------------------------------------------

/** The page of the app that shows `address`, driven like the developer tools do. */
async function openPage(address) {
  let seen = '';
  const url = await until(async () => {
    const pid = sh(`pidof ${APP} || true`).trim();
    if (!pid) return null;
    adb('forward', 'tcp:9333', `localabstract:webview_devtools_remote_${pid}`);
    const pages = await fetch('http://127.0.0.1:9333/json').then((r) => r.json(), () => []);
    seen = pages.map((p) => p.url).join(' ');
    return pages.find((p) => p.type === 'page' && p.url.startsWith(address))?.webSocketDebuggerUrl;
  }, 30000);
  must(url, `the app does not show ${address}, but: ${seen}`);
  const socket = new WebSocket(url);
  await new Promise((done, failed) => ((socket.onopen = done), (socket.onerror = failed)));
  const waiting = new Map();
  const errors = [];
  /** Gets every binary packet of the PC once it is set. */
  let onPacket = null;
  let id = 0;
  socket.onmessage = ({ data }) => {
    const message = JSON.parse(data);
    waiting.get(message.id)?.(message);
    waiting.delete(message.id);
    if (message.method === 'Runtime.exceptionThrown') {
      const { exception, text } = message.params.exceptionDetails;
      errors.push(exception?.description?.split('\n').slice(0, 2).join(' ') ?? text);
    }
    if (message.method === 'Network.webSocketFrameReceived' && message.params.response.opcode === 2) {
      onPacket?.(Buffer.from(message.params.response.payloadData, 'base64'));
    }
  };
  const command = (method, params = {}) => new Promise((done, failed) => {
    waiting.set(++id, done);
    socket.send(JSON.stringify({ id, method, params }));
    setTimeout(() => failed(new Fail(`${method}: no answer`)), 20000).unref();
  });
  await command('Runtime.enable');
  const page = {
    errors,
    command,
    async ev(expression) {
      const { result } = await command('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true, userGesture: true });
      if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
      return result.result.value;
    },
    until: (expression, ms) => until(() => page.ev(expression).catch(() => null), ms),
    /** The middle of an element, in pixels of the phone. */
    async place(selector) {
      const at = await page.ev(`(() => {
        const e = [...document.querySelectorAll(${JSON.stringify(selector)})].find((e) => e.checkVisibility());
        if (!e) return null;
        e.scrollIntoViewIfNeeded();
        const r = e.getBoundingClientRect();
        return [(r.x + r.width / 2) * devicePixelRatio, (r.y + r.height / 2) * devicePixelRatio];
      })()`);
      must(at, `${selector} is not on the page`);
      const { x, y } = pageOffset();
      return [x + at[0], y + at[1]];
    },
    /** Taps with a finger, not with the developer tools. */
    async tap(selector) {
      tap(...(await page.place(selector)));
      await sleep(500);
    },
    async watchPackets(handler) {
      onPacket = handler;
      await command(handler ? 'Network.enable' : 'Network.disable');
    },
    text: () => page.ev(`document.body.innerText.replace(/\\s+/g, ' ')`),
    async sees(pattern, ms) {
      must(await page.until(`${pattern}.test(document.body.innerText)`, ms), `${pattern} is not on the page: ${(await page.text()).slice(0, 300)}`);
    },
    close: () => socket.close(),
  };
  return page;
}
async function openTab(page, tab) {
  if (await page.ev(`!document.querySelector('.nav-tabs [data-tab=${tab}]')?.checkVisibility()`)) {
    await page.tap('#mp-menu');
    await page.tap(`[data-ms-tab=${tab}]`);
  } else await page.tap(`.nav-tabs [data-tab=${tab}]`);
}

/** Makes a copy of the picture of the PC as the page shows it. */
const COPY = `
  const video = document.querySelector('#rm-video');
  const source = video.checkVisibility() && video.videoWidth ? video : document.querySelector('#rm-canvas');
  const [w, h] = [source.videoWidth || source.width, source.videoHeight || source.height];
  const copy = Object.assign(document.createElement('canvas'), { width: w, height: h });
  const context = copy.getContext('2d');
  context.imageSmoothingEnabled = false;
  context.drawImage(source, 0, 0);`;
/** Its color at a place of the desktop. */
const colorAt = (page, x, y) => page.ev(`(() => {${COPY}
  return [...context.getImageData(Math.round(${x} * w / ${DESKTOP.width}), Math.round(${y} * h / ${DESKTOP.height}), 1, 1).data.slice(0, 3)];
})()`);
async function live(page, ms = 40000) {
  const ok = await page.until(`(() => {
    const video = document.querySelector('#rm-video');
    const shown = video?.checkVisibility() ? video.videoWidth : document.querySelector('#rm-canvas')?.width;
    return shown >= 640 && !document.querySelector('#rm-overlay').classList.contains('is-on') && document.querySelector('#mp-dot').classList.contains('ok');
  })()`, ms);
  must(ok, `no live picture: ${(await page.text()).slice(0, 300)}`);
}
/** Where the whole desktop is painted on the page: in the middle of its frame, with its own shape. */
const painted = (page) => page.ev(`(() => {
  const r = document.querySelector('#rm-picture').getBoundingClientRect();
  const k = Math.min(r.width / ${DESKTOP.width}, r.height / ${DESKTOP.height});
  const [w, h] = [${DESKTOP.width} * k, ${DESKTOP.height} * k];
  return { x: r.x + (r.width - w) / 2, y: r.y + (r.height - h) / 2, w, h, pixels: devicePixelRatio, pageW: innerWidth, pageH: innerHeight };
})()`);
/** Where a place of the desktop is on the screen of the phone. */
async function phonePlace(page, x, y) {
  const at = await painted(page);
  const start = pageOffset();
  return [
    Math.round(start.x + (at.x + (x / DESKTOP.width) * at.w) * at.pixels),
    Math.round(start.y + (at.y + (y / DESKTOP.height) * at.h) * at.pixels),
  ];
}

// --- The PC ---------------------------------------------------------------------------------------

const desk = path.join(out, 'desktop');
const share = path.join(out, 'share');
const hosts = [];
class Host {
  constructor(name, port, ...options) {
    Object.assign(this, { name, port, options, folder: path.join(out, 'host', name), process: null });
    hosts.push(this);
  }
  async start() {
    fs.mkdirSync(path.join(this.folder, 'xdg'), { recursive: true });
    const log = fs.openSync(path.join(this.folder, 'log.txt'), 'a');
    const env = { ...process.env, XDG_CONFIG_HOME: path.join(this.folder, 'xdg') };
    delete env.WAYLAND_DISPLAY;
    this.process = spawn(binary, ['host', '--bind', `0.0.0.0:${this.port}`, '--backend', 'x11', '--config-dir', this.folder, '--share', share, ...this.options], { env, stdio: ['ignore', log, log] });
    // A host with TLS sends plain requests on, which is an answer too.
    const answers = () => fetch(`http://127.0.0.1:${this.port}/api/health`, { redirect: 'manual' }).then(() => true, () => false);
    must(await until(answers, 20000), `the host ${this.name} did not start`);
  }
  async stop() {
    const ended = new Promise((done) => this.process.once('exit', done));
    this.process.kill('SIGTERM');
    await ended;
  }
  devices(...args) {
    return execFileSync(binary, ['devices', '--config-dir', this.folder, ...args], { encoding: 'utf8' });
  }
  code() {
    return this.devices('--code').replace(/[^\d]/g, '').match(/\d{10}/)[0];
  }
  /** Lets the waiting device in, like the button of the window does. */
  async approve(name) {
    const waits = await until(() => this.devices().includes(name), 5000);
    this.devices('--approve', 'last');
    must(waits, `the PC does not show the name of the phone: ${this.devices()}`);
  }
}
const events = () => fs.readFileSync(path.join(desk, 'events.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
/** What arrived on the PC while `act` ran. */
async function arrived(act, enough, ms = 8000) {
  const before = events().length;
  await act();
  let list = [];
  await until(() => enough((list = events().slice(before))), ms);
  return list;
}
const note = () => fs.readFileSync(path.join(desk, 'note.txt'), 'utf8');
const sha256 = (data) => createHash('sha256').update(data).digest('hex');

// --- Steps ----------------------------------------------------------------------------------------

let failed = 0;
async function step(title, run) {
  const began = Date.now();
  let why = '';
  try {
    await Promise.race([run(), sleep(120000).then(() => { throw new Fail('takes too long'); })]);
  } catch (e) {
    why = e instanceof Fail ? e.message : `${e.message.split('\n')[0]} ${e.stack.split('\n')[1]?.trim() ?? ''}`;
    failed++;
    try { shot('FAIL'); } catch { /* the first reason counts */ }
  }
  console.log(`${why ? 'FAIL' : 'PASS'}  ${title}  (${((Date.now() - began) / 1000).toFixed(1)} s)${why ? `\n      ${why}` : ''}`);
}

fs.mkdirSync(desk, { recursive: true });
fs.mkdirSync(path.join(share, 'Photos'), { recursive: true });
fs.writeFileSync(path.join(share, 'Shopping list.txt'), 'Milk\nBread\nApples\n');
fs.writeFileSync(path.join(share, 'Travel plan.txt'), 'Friday: train at 9:40\n');
fs.writeFileSync(path.join(share, 'Backup.zip'), Buffer.alloc(3 << 20, 'link-anything '));
const desktop = spawn('/usr/bin/python3', [path.join(import.meta.dirname, 'desktop.py'), desk], { stdio: ['ignore', 'inherit', 'inherit'] });
process.on('exit', () => {
  desktop.kill();
  hosts.forEach((h) => h.process?.kill());
});
await until(() => fs.existsSync(path.join(desk, 'note.txt')));

const plain = new Host('plain', 8484);
const secure = new Host('secure', 8443, '--tls');
const HTTP = `http://${PC}:${plain.port}`;
const HTTPS = `https://${PC}:${secure.port}`;
let page;

sh('settings put global window_animation_scale 0; settings put global transition_animation_scale 0; settings put global animator_duration_scale 0');
sh('settings put system accelerometer_rotation 0; settings put system user_rotation 0');
sh(`settings put global device_name '${PHONE_NAME}'; settings put global hide_error_dialogs 1; settings put secure show_ime_with_hard_keyboard 1`);
// The phone explains full screen once, on top of everything.
sh('settings put secure immersive_mode_confirmations confirmed');
sh('logcat -c');
adb('install', '-r', apk);

await step('First start: says what to do, in three languages', async () => {
  for (const [locale, pattern] of [['zh-CN', /第一次使用/], ['ko-KR', /처음 사용하시나요/], ['en-US', /First time here/i]]) {
    sh(`cmd locale set-app-locales ${APP} --locales ${locale}`);
    launch();
    await sees(pattern);
    await sleep(500);
    shot(`start-${locale}`);
  }
  await sees(/Scan QR code/);
  must(!windowText(HOST_LIST).includes('LIGHT_STATUS_BARS'), 'the clock is dark on a dark screen');
  await tapOn(/Send the download link/);
  must(await until(() => !isOnTop(HOST_LIST), 8000), 'nothing to share with');
  await sleep(1500);
  shot('share');
  await back();
  must(await until(() => isOnTop(HOST_LIST), 5000), `on top: ${onTop()}`);
});

await step('Address field: explains a pairing code and a wrong address', async () => {
  await enterAddress('12345-67890');
  await sees(/This is the pairing code/);
  shot('address');
  await enterAddress('two%swords');
  await sees(/Enter the address of the PC, e\.g\./);
});

await step('PC is off: says so, and connects by itself once it is on', async () => {
  open(HTTP);
  await sees(/reach the PC/, 30000);
  shot('pc-off');
  await sleep(3000);
  await plain.start();
  page = await openPage(HTTP);
  await page.sees(/10-digit code/);
  must(isOnTop(VIEWER), `on top: ${onTop()}`);
  shot('pairing');
});

await step('Not paired yet: Back leaves without a question', async () => {
  await back();
  must(await until(() => isOnTop(HOST_LIST), 4000), `on top: ${onTop()}`);
  must(windowsOf(VIEWER) === 0, 'the viewer is still there');
});

await step('Pairing: code from the QR code, approval on the PC, then the guide', async () => {
  open(`${HTTP}/#pair=${plain.code()}`);
  page = await openPage(HTTP);
  await page.sees(/Choose Approve/);
  shot('approval');
  await plain.approve(PHONE_NAME);
  must(await page.until(`!!document.querySelector('.guide-list')`, 40000), `no guide: ${(await page.text()).slice(0, 300)}`);
  await sleep(1000);
  shot('guide');
  must((await page.ev('document.title')) === `${PC_NAME} – Link Anything`, `title: ${await page.ev('document.title')}`);
});

await step('Back closes the guide first', async () => {
  await back();
  must(await page.until(`!document.querySelector('.modal-backdrop')`, 3000), 'the guide is still open');
  must(isOnTop(VIEWER) && windowsOf(VIEWER) === 1, 'a question appeared');
});

await step('Picture: the desktop with its own colors', async () => {
  await live(page);
  await sleep(1500);
  shot('remote');
  const wrong = [];
  for (const { name, rgb, x, y } of ICONS) {
    const seen = await colorAt(page, x, y);
    const off = Math.max(...rgb.map((v, i) => Math.abs(v - seen[i])));
    console.log(`      ${name}: ${rgb} -> ${seen} (off by ${off})`);
    if (off > 24) wrong.push(name);
  }
  console.log(`      ${(await page.ev(`document.querySelector('#rm-video').checkVisibility() ? 'video' : 'canvas'`))}, ${await page.ev('navigator.userAgent')}`);
  must(!wrong.length, `other colors: ${wrong}`);
});

await step('Finger: moves the pointer, taps and drags on the PC', async () => {
  const [x, y] = await phonePlace(page, 700, 500);
  const moves = await arrived(() => sh(`input swipe ${x} ${y} ${x - 200} ${y - 60} 300`), (l) => l.filter((e) => e.kind === 'move').length > 2);
  const pointer = moves.filter((e) => e.kind === 'move');
  must(pointer.length > 2 && pointer.at(-1).x < pointer[0].x, `the pointer did not follow: ${JSON.stringify(pointer.slice(-3))}`);
  must(!moves.some((e) => e.kind === 'press'), 'a swipe pressed a button');
  await sleep(600);
  const click = await arrived(() => tap(x, y), (l) => l.some((e) => e.kind === 'release'));
  must(click.map((e) => e.kind).filter((k) => k !== 'move').join() === 'press,release' && click.find((e) => e.kind === 'press').button === 1, `tap: ${JSON.stringify(click)}`);
  await sleep(600);
  const finger = (action, dx, dy) => `input motionevent ${action} ${x + dx} ${y + dy}`;
  const hold = [finger('DOWN', 0, 0), 'sleep 0.8', ...[1, 2, 3, 4, 5].map((i) => finger('MOVE', i * 30, i * 8)), finger('UP', 150, 40)];
  const drag = await arrived(() => sh(hold.join('; ')), (l) => l.some((e) => e.kind === 'release'));
  const pressed = drag.findIndex((e) => e.kind === 'press');
  must(pressed >= 0 && drag.slice(pressed).filter((e) => e.kind === 'move').length > 1 && drag.at(-1).kind === 'release', `drag: ${JSON.stringify(drag).slice(0, 300)}`);
});

await step('Keyboard: what is typed arrives on the PC', async () => {
  // First puts the caret of the PC into the note.
  await page.ev(`(() => { const s = document.querySelector('#ms-mode'); s.value = 'direct'; s.onchange(); })()`);
  const place = await phonePlace(page, 400, 500);
  const press = (await arrived(() => tap(...place), (l) => l.some((e) => e.kind === 'release'))).find((e) => e.kind === 'press');
  // One pixel of the phone covers almost two of the PC.
  must(press && Math.hypot(press.x - 400, press.y - 500) < 6, `the finger pressed 400,500, but the PC got ${JSON.stringify(press)}`);
  await sleep(800);
  await page.tap('#mp-kb');
  must(await until(keyboardShown, 5000), 'the keyboard of the phone does not open');
  await sleep(1500);
  shot('keyboard');
  must(await page.until(`document.querySelector('#rm-keyrow').checkVisibility()`, 2000), 'no row with the keys of the PC');
  fs.writeFileSync(path.join(out, 'ime.txt'), `${sh('ime list -s')}\n${sh('dumpsys input_method').slice(0, 6000)}`);
  sh(`input text 'Hello%sPC'`);
  must(await until(() => note() === 'Hello PC', 8000), `on the PC: ${JSON.stringify(note())}`);
  sh('input keyevent KEYCODE_DEL');
  must(await until(() => note() === 'Hello P', 5000), `after Backspace: ${JSON.stringify(note())}`);
  shot('typed');
});

await step('Back closes the keyboard, then the menu', async () => {
  await back();
  must(await until(() => !keyboardShown(), 3000), 'the keyboard is still open');
  must(await page.until(`!document.querySelector('#rm-keyrow').checkVisibility()`, 3000), 'the row of keys stays');
  await page.tap('#mp-menu');
  must(await page.until(`document.querySelector('#rm-mobile-sheet').checkVisibility()`, 3000), 'the menu does not open');
  shot('menu');
  await back();
  must(await page.until(`!document.querySelector('#rm-mobile-sheet').checkVisibility()`, 3000), 'the menu is still open');
  must(isOnTop(VIEWER) && windowsOf(VIEWER) === 1, 'a question appeared');
});

await step('Two fingers scroll the PC, and the phone shows exactly the same picture', async () => {
  const words = ['quiet', 'garden', 'winter', 'paper', 'bridge', 'letter'];
  const lines = Array.from({ length: 150 }, (_, i) => `${i + 1}. ${words.map((w, k) => w.slice((i * 7 + k * 3) % 4)).join(' ')}`);
  fs.writeFileSync(path.join(desk, 'fill.tmp'), `\n${lines.join('\n')}`);
  fs.renameSync(path.join(desk, 'fill.tmp'), path.join(desk, 'fill.txt'));
  must(await until(() => note().includes('\n150. '), 5000), 'the note stays empty');
  const at = await painted(page);
  const touch = (type, up) => page.command('Input.dispatchTouchEvent', {
    type,
    touchPoints: type === 'touchEnd' ? [] : [0.1, 0.25].map((part, id) => ({ id, x: at.x + part * at.w, y: at.y + 0.6 * at.h - up })),
  });
  let pictures = 0;
  let moved = 0;
  await page.watchPackets((packet) => {
    if (packet[0] !== 4) return;
    pictures++;
    if (packet.readUInt16BE(22) > 0 && packet[24 + 8] === 3) moved++;
  });
  const wheel = await arrived(async () => {
    await touch('touchStart', 0);
    for (let i = 1; i <= 40; i++) await touch('touchMove', i * 4);
    await touch('touchEnd');
  }, (l) => l.some((e) => e.kind === 'press' && e.button === 5));
  await sleep(1500);
  await page.watchPackets(null);
  must(wheel.some((e) => e.button === 5), `no wheel: ${JSON.stringify(wheel).slice(0, 300)}`);
  // The caret of the note blinks, so the two pictures may be taken at different moments.
  const raw = { maxBuffer: 64 << 20 };
  let off = 0;
  let worst = 0;
  const same = await until(async () => {
    const png = Buffer.from(await page.ev(`(() => {${COPY}
      return copy.toDataURL('image/png').split(',')[1]; })()`), 'base64');
    const pc = execFileSync('import', ['-window', 'root', '-depth', '8', 'rgb:-'], raw);
    const phone = execFileSync('convert', ['png:-', '-depth', '8', 'rgb:-'], { ...raw, input: png });
    must(phone.length === pc.length, `${phone.length / 3} pixels instead of ${pc.length / 3}`);
    off = worst = 0;
    for (let i = 0; i < pc.length; i++) {
      if (pc[i] !== phone[i]) off++;
      worst = Math.max(worst, Math.abs(pc[i] - phone[i]));
    }
    if (off) fs.writeFileSync(path.join(out, 'scrolled-phone.png'), png);
    return off === 0;
  }, 10000);
  shot('scrolled');
  console.log(`      ${pictures} pictures, ${moved} of them moved what was there`);
  must(same, `${off} values differ from the screen of the PC, by up to ${worst}`);
  must(moved > 0, 'everything was sent again');
});

await step('On its side: the whole desktop is visible', async () => {
  sh('settings put system user_rotation 1');
  await sleep(2500);
  await live(page);
  const at = await painted(page);
  const fits = at.x >= -1 && at.y >= -1 && at.x + at.w <= at.pageW + 1 && at.y + at.h <= at.pageH + 1 && at.h > at.pageH * 0.9;
  shot('landscape');
  sh('settings put system user_rotation 0');
  await sleep(2000);
  must(fits, `the picture does not fill the height, or is cut off: ${JSON.stringify(at)}`);
});

await step('Files: list, preview, download; Back goes up step by step', async () => {
  await openTab(page, 'files');
  await page.sees(/Shopping list\.txt/);
  await sleep(500);
  shot('files');
  await page.ev(`document.querySelector('[data-path$="Shopping list.txt"] [data-do=open]').click()`);
  await page.sees(/Bread/);
  shot('preview');
  await back();
  must(await page.until(`!document.querySelector('.modal-backdrop')`, 3000), 'the preview is still open');
  await page.tap('[data-path$="Backup.zip"] a[download]');
  const wanted = sha256(fs.readFileSync(path.join(share, 'Backup.zip')));
  const got = () => sh('sha256sum /sdcard/Download/Backup.zip 2>/dev/null || true').split(' ')[0];
  must(await until(() => got() === wanted, 30000, 1000), `not downloaded: ${sh('ls -l /sdcard/Download')}`);
  await page.ev(`document.querySelector('[data-path$="/Photos"] [data-do=open]').click()`);
  must(await page.until(`!document.querySelector('[data-path$="Backup.zip"]')`, 3000), 'the folder does not open');
  await back();
  must(await page.until(`!!document.querySelector('[data-path$="Backup.zip"]')`, 4000), 'Back does not go up');
  await back();
  await live(page);
});

await step('Upload: a file of the phone arrives on the PC', async () => {
  sh(`echo 'written on the phone' > /sdcard/Download/from-phone.txt; content call --uri content://media --method scan_volume --arg external_primary >/dev/null 2>&1 || true`);
  await openTab(page, 'settings');
  await page.ev(`document.querySelector('[data-permission=allow_file_write]').click()`);
  await sleep(1000);
  shot('settings');
  await openTab(page, 'files');
  must(await page.until(`document.querySelector('#f-upload')?.checkVisibility()`, 5000), 'no button for uploads');
  await page.tap('#f-upload');
  must(await until(() => !isOnTop(VIEWER), 8000), 'no window to choose files');
  await sleep(2500);
  shot('picker');
  await tapOn(/from-phone\.txt/);
  const target = path.join(share, 'from-phone.txt');
  must(await until(() => fs.existsSync(target) && fs.readFileSync(target, 'utf8') === 'written on the phone\n', 20000), 'the file did not arrive');
  await sleep(800);
  shot('uploaded');
  await back();
});

await step('The PC restarts: the app says so and goes on without pairing again', async () => {
  await live(page);
  await plain.stop();
  await page.sees(/not answering|Reconnecting|interrupted/i, 15000);
  await sleep(1000);
  shot('lost');
  await plain.start();
  await live(page, 60000);
});

await step('In the background and back: the picture is there again', async () => {
  sh('input keyevent KEYCODE_HOME');
  await sleep(8000);
  launch();
  must(await until(() => isOnTop(VIEWER), 5000), `on top: ${onTop()}`);
  await live(page, 30000);
});

await step('Leaving: asks first; the list shows the PC by its name', async () => {
  await back();
  must(await until(() => windowsOf(VIEWER) === 2, 4000), 'no question');
  shot('leave');
  await back();
  must(windowsOf(VIEWER) === 1 && isOnTop(VIEWER), 'Back must only close the question');
  must(!page.errors.length, `errors on the page: ${page.errors.join(' / ')}`);
  await back();
  must(await until(() => windowsOf(VIEWER) === 2, 4000), 'no question');
  // The list of buttons only comes while nothing changes, so the page below stands still for a moment.
  await page.command('Debugger.enable');
  await page.command('Debugger.pause');
  await tapOn(/^Disconnect$/i);
  must(await until(() => isOnTop(HOST_LIST), 4000), `on top: ${onTop()}`);
  page.close();
  await sees(new RegExp(PC_NAME));
  await sees(/· On/);
  must(!/First time here/i.test(texts()), 'still explains the first steps');
  shot('list');
});

await step('Encrypted PC, address typed without https: asks about the certificate, then connects', async () => {
  await secure.start();
  await enterAddress(`${PC}:${secure.port}`);
  await sees(/Is this your PC/, 30000);
  shot('certificate');
  await tapOn(/Yes, connect/i);
  page = await openPage(HTTPS);
  await page.sees(/10-digit code/);
  await page.tap('#pair-code');
  sh(`input text ${secure.code()}; input keyevent KEYCODE_ENTER`);
  await page.sees(/Choose Approve/);
  await secure.approve(PHONE_NAME);
  must(await page.until(`!!document.querySelector('.guide-list')`, 40000), 'no guide');
  await back();
  await live(page, 60000);
  shot('encrypted');
  await openTab(page, 'files');
  await page.sees(/Travel plan\.txt/);
  sh('rm -f "/sdcard/Download/Travel plan.txt"');
  await page.tap('[data-path$="Travel plan.txt"] a[download]');
  const wanted = sha256(fs.readFileSync(path.join(share, 'Travel plan.txt')));
  const got = () => sh('sha256sum "/sdcard/Download/Travel plan.txt" 2>/dev/null || true').split(' ')[0];
  must(await until(() => got() === wanted, 20000, 1000), `not downloaded: ${sh('ls -l /sdcard/Download')}`);
  must(!page.errors.length, `errors on the page: ${page.errors.join(' / ')}`);
  page.close();
});

await step('QR code: the camera opens', async () => {
  sh(`pm grant ${APP} android.permission.CAMERA; am force-stop ${APP}`);
  launch();
  await sees(/https:\/\/10\.0\.2\.2:8443/);
  shot('list-encrypted');
  await tapOn(/Scan QR code/);
  must(await until(() => isOnTop('CaptureActivity'), 8000), `on top: ${onTop()}`);
  await sleep(2500);
  shot('scanner');
  await back();
  must(await until(() => isOnTop(HOST_LIST), 4000), `on top: ${onTop()}`);
});

await step('The build for the store, which is made smaller: page, list and scanner', async () => {
  adb('install', '-r', releaseApk);
  sh(`pm grant ${RELEASE_APP} android.permission.CAMERA`);
  open(HTTP, RELEASE_APP);
  await sees(/10-digit code/, 30000);
  shot('store-build');
  await back();
  await sees(/10\.0\.2\.2:8484 · On/);
  await tapOn(/Scan QR code/);
  must(await until(() => isOnTop('CaptureActivity'), 8000), `on top: ${onTop()}`);
  await back();
  must(await until(() => isOnTop(HOST_LIST), 4000), `on top: ${onTop()}`);
});

await step('No crash and no hang', async () => {
  const log = sh('logcat -d -v brief');
  fs.writeFileSync(path.join(out, 'logcat.txt'), log);
  const bad = log.split('\n').filter((l) => /FATAL EXCEPTION|ANR in|Fatal signal/.test(l));
  const ours = sh('logcat -d -b crash').split('\n').filter((l) => l.includes('linkanything'));
  must(!ours.length && !bad.some((l) => l.includes('linkanything')), [...ours, ...bad].slice(0, 5).join(' / '));
});

console.log(failed ? `\n${failed} failed` : '\nall passed');
process.exit(failed ? 1 : 0);
