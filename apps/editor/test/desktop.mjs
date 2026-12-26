// The desktop app, closed by the system with unsaved work and without: that it asks, stays or
// ends by the answer. The real app (its debug build, which loads the page from Tauri's devUrl:
// served here, the built editor) is closed as a person does: on macOS as by Quit in the Dock and
// logging out, on Windows and Linux as by the window's button.
// Needs: the editor built (pnpm --filter ./apps/editor build), and its shell (cargo build in
// src-tauri). On Linux a display with a window manager, and wmctrl.
//   node apps/editor/test/desktop.mjs
import { execFileSync, spawn } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { extname, join } from 'node:path';

const editor = join(import.meta.dirname, '..');
const app = join(editor, 'src-tauri/target/debug', process.platform === 'win32' ? 'zuri-editor.exe' : 'zuri-editor');
const { port } = new URL(JSON.parse(readFileSync(join(editor, 'src-tauri/tauri.conf.json'), 'utf8')).build.devUrl);

// What the page does past the editor's own: an edit by the toolbar's Layout button, if it is to
// have one, and the answers to its question (none: the system's own dialog is left to ask).
const drive = ({ edit, answers }) => `
  const say = (what) => fetch('/say', { method: 'POST', body: what });
  addEventListener('error', (e) => say('error ' + e.message));
  addEventListener('unhandledrejection', (e) => say('error ' + e.reason));
  const answers = ${JSON.stringify(answers)}, ask = window.confirm;
  window.confirm = async (question) => {
    say('asked');
    return answers.length ? answers.shift() : ask(question);
  };
  const look = setInterval(() => {
    const layout = [...document.querySelectorAll('button')].find((b) => (b.getAttribute('aria-label') ?? b.textContent).trim() === 'Layout');
    if (!layout) return;
    clearInterval(look);
    if (${edit}) layout.click();
    setTimeout(() => say('ready ' + document.title), 300);
  }, 50);`;

let page = { edit: false, answers: [] };
let said = [];
const types = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm', '.svg': 'image/svg+xml' };
const server = createServer(async (request, response) => {
  const path = new URL(request.url, 'http://localhost').pathname;
  if (path === '/say') {
    let what = '';
    for await (const part of request) what += part;
    said.push(what);
    return response.writeHead(204).end();
  }
  try {
    const file = path === '/' ? '/index.html' : path;
    let body = readFileSync(join(editor, 'dist', file));
    if (file === '/index.html') body = String(body).replace('<head>', () => `<head><script>${drive(page)}</script>`);
    response.writeHead(200, { 'content-type': types[extname(file)] ?? 'application/octet-stream', 'cache-control': 'no-store' }).end(body);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise((done, failed) => server.once('error', failed).listen(Number(port), 'localhost', done));

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
const until = async (what, met, ms = 60_000) => {
  for (const end = Date.now() + ms; !met(); await sleep(50)) if (Date.now() > end) throw new Error(`waited in vain for ${what}; the page said ${JSON.stringify(said)}`);
};
const close = (pid) => {
  if (process.platform === 'darwin') {
    execFileSync('osascript', ['-l', 'JavaScript', '-e', `ObjC.import('AppKit'); $.NSRunningApplication.runningApplicationWithProcessIdentifier(${pid}).terminate`]);
  } else if (process.platform === 'win32') execFileSync('taskkill', ['/PID', String(pid)]);
  else execFileSync('wmctrl', ['-c', 'Zuri']);
};

/** Runs the app with `how` its page is to be; `then` is given how to close it and whether it has ended. */
const run = async (how, then) => {
  [page, said] = [how, []];
  const child = spawn(app, [], { stdio: 'inherit' });
  let ended = false;
  child.once('exit', () => (ended = true));
  try {
    await until('the editor to start', () => ended || said.some((what) => what.startsWith('ready')));
    const title = said.find((what) => what.startsWith('ready'));
    if (title !== `ready ${how.edit ? '• ' : ''}Untitled.json · Zuri`) throw new Error(`the editor started as ${JSON.stringify(said)}`);
    await then(() => close(child.pid), () => ended);
    if (said.some((what) => what.startsWith('error'))) throw new Error(`the page complains: ${JSON.stringify(said)}`);
  } finally {
    child.kill('SIGKILL');
    await until('the app to be gone', () => ended);
  }
};
const asked = () => said.filter((what) => what === 'asked').length;

try {
  await run({ edit: false, answers: [] }, async (end, ended) => {
    end();
    await until('the app to end with nothing unsaved', ended, 10_000);
    if (asked()) throw new Error('it asked with nothing unsaved');
  });
  console.log('ok  nothing unsaved: it ends, and asks nothing');
  await run({ edit: true, answers: [false, true] }, async (end, ended) => {
    end();
    await until('the question', () => asked() === 1 || ended(), 10_000);
    if (!asked()) throw new Error('it ended without asking');
    await sleep(1500);
    if (ended()) throw new Error('it ended though the answer was to stay');
    console.log('ok  unsaved, and the answer is to stay: it stays');
    end();
    await until('the app to end once the work may go', ended, 10_000);
    if (asked() !== 2) throw new Error(`it asked ${asked()} times`);
  });
  console.log('ok  unsaved, and the answer is to let it go: it ends');
  await run({ edit: true, answers: [] }, async (end, ended) => {
    end();
    await until('the question', () => asked() === 1 || ended(), 10_000);
    if (!asked()) throw new Error('it ended without asking');
    await sleep(1500);
    if (ended()) throw new Error('it ended before the dialog was answered');
  });
  console.log("ok  unsaved, and the system's dialog open: it waits");
} finally {
  server.close();
  server.closeAllConnections();
}
