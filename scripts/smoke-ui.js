/*
 * End-to-end smoke test for the desktop UI (WebView2 + Rust host + engine).
 *
 * Launches the real app with WebView2 remote debugging, drives the renderer
 * through the Chrome DevTools Protocol, selects a clip, checks the in-app
 * source preview, drags both trim handles, sets exact trim times, clicks
 * "Shrink & save", waits for the result page and verifies the real output
 * file is at or below 20,000,000 bytes and previews in the app. Uses Node
 * built-ins only. Example:
 *
 *   node scripts/smoke-ui.js --path "recovery\demo.mp4" --shot docs\screenshots
 *
 * Set DISCORD_VIDEO_EXE to test a specific build (default: target/release).
 */
const { spawn } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");

const APP_DIR = path.resolve(__dirname, "..");
const EXE =
  process.env.DISCORD_VIDEO_EXE ||
  path.join(APP_DIR, "target", "release", process.platform === "win32" ? "discord-video-desktop.exe" : "discord-video-desktop");
const PORT = Number(process.env.DISCORD_VIDEO_CDP_PORT || 9345);
const HARD_CAP = 20000000;
const TASKKILL = path.join(process.env.SystemRoot ?? String.raw`C:\Windows`, "System32", "taskkill.exe");

function arg(name, fallback) {
  const index = process.argv.indexOf(`--${name}`);
  return index >= 0 && process.argv[index + 1] ? process.argv[index + 1] : fallback;
}

const videoPath = arg("path", "") ? path.resolve(arg("path", "")) : "";
const timeoutMs = Number(arg("timeout", "600000"));
const shotDir = arg("shot", "");
const startedAt = Date.now();
if (!videoPath) {
  console.error("Usage: node scripts/smoke-ui.js --path <video> [--timeout ms] [--shot dir]");
  process.exit(2);
}
if (!fs.existsSync(videoPath)) {
  console.error(`Video fixture not found: ${videoPath}`);
  process.exit(2);
}
if (!fs.existsSync(EXE)) {
  console.error(`Desktop executable not found: ${EXE}\nBuild it with: cargo build --release --bin discord-video-desktop`);
  process.exit(2);
}

const child = spawn(EXE, [], {
  cwd: APP_DIR,
  env: {
    ...process.env,
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT} --remote-allow-origins=*`,
  },
  stdio: ["ignore", "pipe", "pipe"],
  windowsHide: true,
});

let stderr = "";
child.stderr.on("data", (chunk) => {
  stderr = (stderr + chunk.toString()).slice(-8000);
});
child.stdout.on("data", () => {});
child.on("exit", (code) => {
  if (code && stderr) console.error(stderr);
});

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function poll(check, options) {
  const deadline = Date.now() + options.timeoutMs;
  let last = null;
  return new Promise((resolve, reject) => {
    const attempt = () => {
      Promise.resolve()
        .then(check)
        .then((value) => {
          last = value;
          if (value) {
            resolve(value);
            return;
          }
          if (Date.now() >= deadline) {
            const detail = options.detail ? options.detail(last) : "";
            reject(new Error(options.timeoutMessage + detail));
            return;
          }
          setTimeout(attempt, options.intervalMs);
        }, reject);
    };
    attempt();
  });
}

async function findTarget() {
  return poll(
    async () => {
      try {
        const response = await fetch(`http://127.0.0.1:${PORT}/json/list`);
        const targets = await response.json();
        const page = targets.find(
          (target) => target.type === "page" && String(target.url).includes("index.html")
        );
        return page?.webSocketDebuggerUrl ? page : null;
      } catch {
        // WebView2 is still starting.
        return null;
      }
    },
    { timeoutMs: 30000, intervalMs: 400, timeoutMessage: "The desktop window never exposed a debugging target." }
  );
}

function connect(url) {
  return new Promise((resolve, reject) => {
    const socket = new WebSocket(url);
    const pending = new Map();
    const listeners = [];
    let nextId = 1;

    function send(method, params = {}) {
      const id = nextId++;
      socket.send(JSON.stringify({ id, method, params }));
      return new Promise((res, rej) => pending.set(id, { res, rej }));
    }

    socket.addEventListener("open", () => {
      resolve({
        send,
        evaluate(expression) {
          return send("Runtime.evaluate", {
            expression,
            returnByValue: true,
            awaitPromise: true,
          }).then((message) => {
            if (message.exceptionDetails) {
              throw new Error(
                message.exceptionDetails.exception?.description ||
                  message.exceptionDetails.text ||
                  "Renderer exception"
              );
            }
            return message.result?.value;
          });
        },
        onEvent(listener) {
          listeners.push(listener);
        },
        close: () => socket.close(),
      });
    });

    socket.addEventListener("message", (event) => {
      let message;
      try {
        message = JSON.parse(String(event.data));
      } catch {
        return;
      }
      if (!message.id) {
        for (const listener of listeners) listener(message);
        return;
      }
      const waiter = pending.get(message.id);
      if (!waiter) return;
      pending.delete(message.id);
      if (message.error) waiter.rej(new Error(message.error.message));
      else waiter.res(message.result);
    });

    socket.addEventListener("error", () => reject(new Error("CDP socket error")));
  });
}

function killTree() {
  if (process.platform === "win32" && child.pid) {
    spawn(TASKKILL, ["/pid", String(child.pid), "/T", "/F"], {
      stdio: "ignore",
      windowsHide: true,
    });
  } else {
    child.kill("SIGTERM");
  }
}

function reportRendererEvent(message) {
  if (message.method === "Runtime.exceptionThrown") {
    const details = message.params?.exceptionDetails;
    console.error(
      "renderer exception:",
      details?.exception?.description || details?.text || "(unknown)"
    );
  } else if (message.method === "Log.entryAdded") {
    const entry = message.params?.entry;
    if (entry && ["error", "warning"].includes(entry.level)) {
      console.error(`renderer ${entry.level}:`, entry.text);
    }
  }
}

async function openSession() {
  const target = await findTarget();
  const cdp = await connect(target.webSocketDebuggerUrl);
  await cdp.send("Runtime.enable");
  await cdp.send("Log.enable");
  await cdp.send("Page.enable");
  cdp.onEvent(reportRendererEvent);
  return cdp;
}

const HOME_STATE = `({
  ready: document.readyState,
  api: typeof window.discordVideo,
  input: Boolean(document.getElementById('video_path')),
  title: document.title,
  href: location.href,
  version: document.getElementById('version')?.textContent,
  body: document.body ? document.body.innerText.slice(0, 400) : '',
})`;

async function waitForHome(cdp) {
  let last = null;
  const diagnostics = await poll(
    async () => {
      last = await cdp.evaluate(HOME_STATE);
      return last.ready === "complete" && last.input ? last : null;
    },
    {
      timeoutMs: 15000,
      intervalMs: 200,
      timeoutMessage: "Renderer did not expose the expected UI/API.",
      detail: () => ` last state: ${JSON.stringify(last)}`,
    }
  );
  console.log("renderer diagnostics:", JSON.stringify(diagnostics));
  if (diagnostics.api !== "object") {
    throw new Error("Renderer did not expose window.discordVideo.");
  }
  return diagnostics;
}

async function capture(cdp, name) {
  if (!shotDir) return;
  fs.mkdirSync(shotDir, { recursive: true });
  const shot = await cdp.send("Page.captureScreenshot", { format: "png" });
  const file = path.join(shotDir, name);
  fs.writeFileSync(file, Buffer.from(shot.data, "base64"));
  console.log(`screenshot: ${file}`);
}

const HOME_PREVIEW_STATE = `(() => {
  const wrap = document.getElementById('home-preview');
  const video = document.getElementById('home-video');
  const editor = document.getElementById('trim-editor');
  const go = document.getElementById('go');
  return {
    shown: Boolean(wrap && !wrap.hidden),
    src: video ? video.currentSrc || video.src || '' : '',
    readyState: video ? video.readyState : 0,
    networkState: video ? video.networkState : 0,
    error: video && video.error ? video.error.code + ': ' + video.error.message : '',
    width: video ? video.videoWidth : 0,
    height: video ? video.videoHeight : 0,
    duration: video ? video.duration : 0,
    editorShown: Boolean(editor && !editor.hidden),
    goDisabled: go ? go.disabled : true,
    meta: document.getElementById('meta')?.textContent || '',
    note: document.getElementById('note')?.hidden ? '' : document.getElementById('note')?.textContent || '',
  };
})()`;

async function selectVideo(cdp) {
  await cdp.evaluate(`(() => {
    const input = document.getElementById('video_path');
    input.value = ${JSON.stringify(videoPath)};
    input.dispatchEvent(new Event('input', { bubbles: true }));
    return true;
  })()`);
  let last = null;
  const state = await poll(
    async () => {
      const current = await cdp.evaluate(HOME_PREVIEW_STATE);
      last = current;
      if (current.note) throw new Error(`home screen error: ${current.note}`);
      return current.shown && current.readyState >= 2 && current.width > 0 && current.editorShown && !current.goDisabled
        ? current
        : null;
    },
    {
      timeoutMs: 30000,
      intervalMs: 250,
      timeoutMessage: "The selected video never previewed or the trim editor never became ready.",
      detail: () => ` last state: ${JSON.stringify(last)}`,
    }
  );
  console.log(
    `home preview OK: ${state.width}x${state.height}, readyState ${state.readyState} — ${state.meta}`
  );
  return state;
}

async function dragHandle(cdp, handleId, fraction) {
  const geo = await cdp.evaluate(`(() => {
    const h = document.getElementById(${JSON.stringify(handleId)}).getBoundingClientRect();
    const t = document.getElementById('timeline').getBoundingClientRect();
    return {
      hx: h.left + h.width / 2,
      hy: h.top + h.height / 2,
      tx: t.left,
      tw: t.width,
      ty: t.top + t.height / 2,
    };
  })()`);
  const targetX = geo.tx + geo.tw * fraction;
  await cdp.send("Input.dispatchMouseEvent", {
    type: "mousePressed", x: geo.hx, y: geo.hy, button: "left", buttons: 1, clickCount: 1,
  });
  for (let step = 1; step <= 6; step++) {
    const x = geo.hx + ((targetX - geo.hx) * step) / 6;
    await cdp.send("Input.dispatchMouseEvent", {
      type: "mouseMoved", x, y: geo.ty, button: "left", buttons: 1,
    });
    await sleep(20);
  }
  await cdp.send("Input.dispatchMouseEvent", {
    type: "mouseReleased", x: targetX, y: geo.ty, button: "left", buttons: 0, clickCount: 1,
  });
  await sleep(80);
}

const TRIM_STATE = `(() => ({
  start: document.getElementById('start-time').value,
  end: document.getElementById('end-time').value,
  keep: document.getElementById('keep-duration').textContent,
  startLeft: document.getElementById('handle-start').style.left,
  endLeft: document.getElementById('handle-end').style.left,
}))()`;

async function exerciseTrim(cdp) {
  const before = await cdp.evaluate(TRIM_STATE);
  await dragHandle(cdp, "handle-start", 0.25);
  const afterStart = await cdp.evaluate(TRIM_STATE);
  if (afterStart.start === before.start || afterStart.startLeft === before.startLeft) {
    throw new Error(`Dragging the start handle did not move the trim: ${JSON.stringify(afterStart)}`);
  }
  await dragHandle(cdp, "handle-end", 0.75);
  const afterEnd = await cdp.evaluate(TRIM_STATE);
  if (afterEnd.end === afterStart.end || afterEnd.endLeft === afterStart.endLeft) {
    throw new Error(`Dragging the end handle did not move the trim: ${JSON.stringify(afterEnd)}`);
  }
  console.log(`drag handles OK: start ${afterEnd.start}, end ${afterEnd.end}, keep ${afterEnd.keep}`);

  // Type exact times like a user: 2s to 8s of the 12s clip.
  await cdp.evaluate(`(() => {
    const start = document.getElementById('start-time');
    const end = document.getElementById('end-time');
    start.value = '2';
    start.dispatchEvent(new Event('change', { bubbles: true }));
    end.value = '8';
    end.dispatchEvent(new Event('change', { bubbles: true }));
    return true;
  })()`);
  const exact = await cdp.evaluate(TRIM_STATE);
  if (exact.start !== "0:02.00" || exact.end !== "0:08.00" || exact.keep !== "0:06.0") {
    throw new Error(`Typed trim times were not applied: ${JSON.stringify(exact)}`);
  }
  console.log(`typed trim OK: ${exact.start} -> ${exact.end} (keep ${exact.keep})`);
}

async function startShrink(cdp) {
  return cdp.evaluate(`(() => {
    const go = document.getElementById('go');
    if (go.disabled) throw new Error('Shrink & save stayed disabled.');
    go.click();
    return true;
  })()`);
}

const RESULT_STATE = `(() => {
  const result = document.getElementById('result');
  const error = document.getElementById('note');
  return {
    done: Boolean(result && !result.hidden),
    working: document.getElementById('zone')?.dataset.state === 'working',
    pct: document.getElementById('work-pct')?.textContent || '',
    msg: document.getElementById('work-msg')?.textContent || '',
    error: Boolean(error && !error.hidden),
    text: error && !error.hidden ? error.textContent : '',
    page: document.body.innerText,
  };
})()`;

async function waitForResult(cdp) {
  let lastMsg = "";
  return poll(
    async () => {
      const state = await cdp.evaluate(RESULT_STATE);
      if (state.msg && state.msg !== lastMsg) {
        lastMsg = state.msg;
        console.log(`  · ${state.pct} ${state.msg}`);
      }
      if (state.error) throw new Error(state.text || "The UI reported an error.");
      return state.done ? state : null;
    },
    { timeoutMs, intervalMs: 600, timeoutMessage: "Timed out waiting for the shrink result." }
  );
}

const RESULT_PREVIEW_STATE = `(() => {
  const wrap = document.getElementById('res-preview-wrap');
  const video = document.getElementById('res-video');
  const pathInput = document.querySelector('#res-files .path');
  return {
    shown: Boolean(wrap && !wrap.hidden),
    readyState: video ? video.readyState : 0,
    networkState: video ? video.networkState : 0,
    error: video && video.error ? video.error.code + ': ' + video.error.message : '',
    width: video ? video.videoWidth : 0,
    height: video ? video.videoHeight : 0,
    duration: video ? video.duration : 0,
    files: document.querySelectorAll('#res-files .file').length,
    labels: Array.from(document.querySelectorAll('#res-files .file-label')).map((el) => el.textContent),
    outputPath: pathInput ? pathInput.value : '',
    sizeText: document.getElementById('res-size')?.textContent || '',
    keep: document.getElementById('res-kept')?.textContent || '',
    trimmed: document.getElementById('res-trimmed')?.textContent || '',
  };
})()`;

async function waitForResultPreview(cdp) {
  let last = null;
  const state = await poll(
    async () => {
      const current = await cdp.evaluate(RESULT_PREVIEW_STATE);
      last = current;
      return current.shown && current.readyState >= 2 && current.width > 0 ? current : null;
    },
    {
      timeoutMs: 30000,
      intervalMs: 300,
      timeoutMessage: "The saved MP4 never previewed on the result page.",
      detail: () => ` last state: ${JSON.stringify(last)}`,
    }
  );
  console.log(
    `result preview OK: ${state.width}x${state.height}, ${state.files} saved file(s): ${state.labels.join(", ")}`
  );
  return state;
}

async function main() {
  const cdp = await openSession();
  await waitForHome(cdp);
  console.log(`launch: home UI ready ${Date.now() - startedAt} ms after process start`);
  await selectVideo(cdp);
  await exerciseTrim(cdp);
  await capture(cdp, "home.png");

  await startShrink(cdp);
  const state = await waitForResult(cdp);
  const text = state.page || "";
  if (!/Discord-ready video saved/i.test(text) || !/Under 20 MB/i.test(text)) {
    throw new Error("The result page did not confirm the saved video is under 20 MB.");
  }
  const preview = await waitForResultPreview(cdp);
  if (preview.files !== 1 || preview.labels[0] !== "Final video") {
    throw new Error(`Expected one Final video card, got: ${preview.labels.join(", ")}`);
  }
  if (!preview.outputPath || !/\.discord\.mp4$/i.test(preview.outputPath)) {
    throw new Error(`Unexpected output path: ${preview.outputPath}`);
  }
  const stats = fs.statSync(preview.outputPath);
  if (stats.size <= 0 || stats.size > HARD_CAP) {
    throw new Error(`Saved output is ${stats.size} bytes, outside 1..${HARD_CAP}`);
  }
  if (preview.keep !== "0:06.0" || preview.trimmed !== "0:06.0") {
    throw new Error(`Result trim readout mismatch: kept ${preview.keep}, trimmed ${preview.trimmed}`);
  }
  console.log(
    `output measured: ${stats.size} bytes (${preview.sizeText}), kept ${preview.keep}, trimmed ${preview.trimmed}`
  );
  console.log("\n--- result page ---");
  console.log(text.replace(/\n{2,}/g, "\n").trim());
  await capture(cdp, "result.png");
  console.log("\nSMOKE TEST PASSED");
  cdp.close();
  killTree();
  process.exit(0);
}

void main().catch((error) => {
  console.error(`SMOKE TEST FAILED: ${error.message}`);
  killTree();
  process.exit(1);
});
