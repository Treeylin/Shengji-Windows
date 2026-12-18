// Minimal WebView2 / Chrome DevTools Protocol helper used for QA.
// Usage:
//   node scripts/cdp.mjs --list
//   node scripts/cdp.mjs --match "win=hud" --eval "document.title"
//   node scripts/cdp.mjs --match "/" --shot scripts/shot.png
//   node scripts/cdp.mjs --match "/" --reload
//   node scripts/cdp.mjs --match "/" --navigate http://localhost:1420/
import { writeFileSync } from 'node:fs';

const args = process.argv.slice(2);
function arg(name, fallback = null) {
  const i = args.indexOf(name);
  return i >= 0 && i + 1 < args.length ? args[i + 1] : fallback;
}
const port = Number(arg('--port', '9223'));
const base = `http://127.0.0.1:${port}`;

async function pages() {
  const r = await fetch(`${base}/json`);
  if (!r.ok) throw new Error(`CDP HTTP ${r.status}`);
  return r.json();
}

if (args.includes('--list')) {
  const list = await pages();
  for (const p of list) console.log(`${p.url}\t${p.title}\t${p.id}`);
  process.exit(0);
}

const match = arg('--match', '/');
const list = await pages();
const exact = args.includes('--exact');
const target = exact
  ? list.find((p) => p.url === match)
  : list.find((p) => p.url.includes(match));
if (!target) {
  console.error(`no target matching ${match}`);
  process.exit(2);
}
if (args.includes('--reload')) {
  // Use a very small independent websocket for reload, then exit.
}
const ws = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((resolve, reject) => {
  ws.addEventListener('open', resolve, { once: true });
  ws.addEventListener('error', () => reject(new Error('websocket error')), { once: true });
});
let seq = 0;
const waiting = new Map();
ws.addEventListener('message', (ev) => {
  let msg;
  try {
    msg = JSON.parse(ev.data);
  } catch {
    return;
  }
  if (msg.id && waiting.has(msg.id)) {
    const { resolve, reject } = waiting.get(msg.id);
    waiting.delete(msg.id);
    if (msg.error) reject(new Error(JSON.stringify(msg.error)));
    else resolve(msg.result);
  }
});
function send(method, params = {}) {
  return new Promise((resolve, reject) => {
    const id = ++seq;
    waiting.set(id, { resolve, reject });
    ws.send(JSON.stringify({ id, method, params }));
  });
}

// Optional media emulation for dark / high-contrast / reduced-motion QA.
const emulatedFeatures = [];
if (args.includes('--dark')) emulatedFeatures.push({ name: 'prefers-color-scheme', value: 'dark' });
if (args.includes('--forced-colors')) emulatedFeatures.push({ name: 'forced-colors', value: 'active' });
if (args.includes('--reduced-motion')) emulatedFeatures.push({ name: 'prefers-reduced-motion', value: 'reduce' });
if (emulatedFeatures.length) {
  await send('Emulation.setEmulatedMedia', { features: emulatedFeatures });
}

// Optional real key dispatch for UI capture widgets: --key "k|KeyK|3|75"
// (key|code|modifiers bitmask Alt=1 Ctrl=2 Meta=4 Shift=8|virtual key code).
if (arg('--key')) {
  const [key, code, mods, vk] = arg('--key').split('|');
  const base = {
    key,
    code,
    modifiers: Number(mods || 0),
    windowsVirtualKeyCode: Number(vk || 0),
    nativeVirtualKeyCode: Number(vk || 0),
  };
  await send('Input.dispatchKeyEvent', { type: 'rawKeyDown', ...base });
  await send('Input.dispatchKeyEvent', { type: 'keyUp', ...base });
  console.log('key dispatched');
}

if (args.includes('--reload')) {
  await send('Page.enable');
  await send('Page.reload', { ignoreCache: true });
  console.log('reloaded');
}
if (arg('--navigate')) {
  await send('Page.enable');
  await send('Page.navigate', { url: arg('--navigate') });
  console.log('navigated');
}
if (arg('--eval-file')) {
  const fs = await import('node:fs');
  const expression = fs.readFileSync(arg('--eval-file'), 'utf8');
  const res = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true, userGesture: true });
  if (res.exceptionDetails) {
    console.error(JSON.stringify(res.exceptionDetails, null, 2));
    process.exitCode = 1;
  } else {
    const value = res.result?.value;
    console.log(typeof value === 'string' ? value : JSON.stringify(value, null, 2));
  }
}
if (arg('--eval')) {
  const res = await send('Runtime.evaluate', { expression: arg('--eval'), awaitPromise: true, returnByValue: true, userGesture: true });
  if (res.exceptionDetails) {
    console.error(JSON.stringify(res.exceptionDetails, null, 2));
    process.exitCode = 1;
  } else {
    const value = res.result?.value;
    console.log(typeof value === 'string' ? value : JSON.stringify(value, null, 2));
  }
}
if (arg('--shot')) {
  await send('Page.enable');
  const res = await send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: false });
  writeFileSync(arg('--shot'), Buffer.from(res.data, 'base64'));
  console.log(`screenshot ${arg('--shot')}`);
}
if (arg('--click')) {
  const [x, y] = arg('--click').split(',').map(Number);
  await send('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', clickCount: 1 });
  await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', clickCount: 1 });
  console.log('clicked');
}
if (arg('--move')) {
  const [x, y] = arg('--move').split(',').map(Number);
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y });
  console.log('moved');
}
if (arg('--drag')) {
  const [x1, y1, x2, y2] = arg('--drag').split(',').map(Number);
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: x1, y: y1 });
  await send('Input.dispatchMouseEvent', { type: 'mousePressed', x: x1, y: y1, button: 'left', clickCount: 1 });
  for (let i = 1; i <= 6; i++) {
    await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: x1 + ((x2 - x1) * i) / 6, y: y1 + ((y2 - y1) * i) / 6, button: 'left', buttons: 1 });
    await new Promise((r) => setTimeout(r, 35));
  }
  await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: x2, y: y2, button: 'left', clickCount: 1 });
  console.log('dragged');
}
if (arg('--viewport')) {
  const [width, height] = arg('--viewport').split(',').map(Number);
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 0, mobile: false });
  console.log('viewport set');
}
if (arg('--clear-viewport')) {
  await send('Emulation.clearDeviceMetricsOverride', {});
  console.log('viewport cleared');
}
ws.close();
await new Promise((resolve) => setTimeout(resolve, 80));
