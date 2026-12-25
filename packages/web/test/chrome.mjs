// Headless Chrome for the browser checks: load a page and return what it wrote into
// <pre id="result"> as JSON, once it says it is done (`data-done` on it).
// CHROME=/path/to/chrome overrides where Chrome is looked for.
import { spawn } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, join } from 'node:path';

export { isDeepStrictEqual as same } from 'node:util';

const onPath = (name) => (process.env.PATH ?? '').split(delimiter).map((dir) => join(dir, name));
const chrome = [
  process.env.CHROME,
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  ...['google-chrome', 'chromium', 'chromium-browser'].flatMap(onPath),
  'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
].find((path) => path && existsSync(path));

// What Chrome said on stderr: usually the reason a check fails (no GPU, sandbox, a page error).
let said = '';
const tail = () => `--- Chrome stderr (last lines) ---\n${said.split('\n').slice(-25).join('\n')}`;

/** What the page at `url` measured. Exits the process when there is no Chrome to ask. */
export async function measure(url) {
  if (!chrome) {
    // A gate that skips silently is not a gate: skipping has to be asked for.
    if (process.env.ZURI_SKIP_BROWSER) {
      console.log('browser checks skipped (ZURI_SKIP_BROWSER is set)');
      process.exit(0);
    }
    console.error('Chrome not found: set CHROME=/path/to/chrome, or ZURI_SKIP_BROWSER=1 to skip the browser checks on purpose');
    process.exit(1);
  }
  const profile = mkdtempSync(join(tmpdir(), 'zuri-chrome-'));
  // --enable-unsafe-swiftshader lets WebGL fall back to software where there is no GPU (CI).
  // --autoplay-policy lets a page play sound without a person having touched it (no one will).
  const flags = ['--headless=new', '--no-first-run', '--window-size=900,1400', '--enable-unsafe-swiftshader', '--autoplay-policy=no-user-gesture-required'];
  const browser = spawn(chrome, [...flags, `--user-data-dir=${profile}`, '--remote-debugging-port=0', 'about:blank'], { stdio: ['ignore', 'ignore', 'pipe'] });
  const gone = new Promise((done) => browser.once('close', done));
  let failed = '';
  browser.once('error', (e) => (failed = e.message));
  browser.stderr.setEncoding('utf8').on('data', (text) => (said += text));
  // (In the page's own time, and asked until it has its result: with a budget of virtual time,
  // as --dump-dom takes, a slow machine's page was at times cut off before it.)
  const until = Date.now() + 120_000;
  const wait = async (what, get) => {
    for (;;) {
      const got = await get();
      if (got) return got;
      if (failed || browser.exitCode !== null) throw new Error(`Chrome ended before ${what}: ${failed || browser.exitCode}\n${tail()}`);
      if (Date.now() > until) throw new Error(`the page produced no result: two minutes, and not ${what}\n${tail()}`);
      await new Promise((done) => setTimeout(done, 50));
    }
  };
  try {
    const socket = new WebSocket(await wait('its address', () => /DevTools listening on (ws:\S+)/.exec(said)?.[1]));
    const answers = new Map();
    socket.onmessage = ({ data }) => {
      const { id, result, method, params } = JSON.parse(data);
      if (id) answers.set(id, result ?? {});
      // (What the page itself says of an error is in the report too.)
      else if (method === 'Runtime.exceptionThrown') said += `\npage: ${params.exceptionDetails.exception?.description ?? params.exceptionDetails.text}`;
    };
    await wait('its connection', () => socket.readyState === WebSocket.OPEN);
    let last = 0;
    const ask = async (method, params = {}, sessionId) => {
      const id = ++last;
      socket.send(JSON.stringify({ id, method, params, sessionId }));
      return wait(`an answer to ${method}`, () => answers.get(id));
    };
    const page = await wait('its page', async () => (await ask('Target.getTargets')).targetInfos.find((target) => target.type === 'page'));
    const { sessionId } = await ask('Target.attachToTarget', { targetId: page.targetId, flatten: true });
    await ask('Runtime.enable', {}, sessionId);
    // (As a page someone is at: a field loses the focus, and says so.)
    await ask('Emulation.setFocusEmulationEnabled', { enabled: true }, sessionId);
    await ask('Page.navigate', { url }, sessionId);
    const read = async (which) => (await ask('Runtime.evaluate', { expression: `document.querySelector('${which}')?.textContent` }, sessionId)).result?.value;
    // (One that is not done in time gives what it has so far, where it writes as it goes.)
    const late = Date.now() + 100_000;
    return JSON.parse(await wait('its result', async () => (await read('#result[data-done]')) || (Date.now() > late && (await read('#result')))));
  } finally {
    browser.kill();
    await gone;
    // Allowed to fail: on Windows Chrome's helpers can still hold files for a moment.
    try {
      rmSync(profile, { recursive: true, force: true, maxRetries: 5 });
    } catch {}
  }
}

/** Check `condition`, saying what was checked; `r` is printed when it does not hold. */
export function checker(r) {
  return (condition, what) => {
    if (!condition) {
      // No stack: what failed, what the page measured and what Chrome said are the report.
      console.error(`FAILED: ${what}\n${JSON.stringify(r, null, 1)}\n${tail()}`);
      process.exit(1);
    }
    console.log('ok  ', what);
  };
}
