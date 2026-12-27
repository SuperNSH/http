import { readdirSync, statSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, normalize } from "node:path";

const [packaged, expectedFile] = process.argv.slice(2);
if (!packaged || !expectedFile) throw new Error("usage: web-check.ts <packaged-dir> <expected.json>");

function siteRoot(dir: string): string {
  if (readdirSync(dir).includes("index.html")) return dir;
  for (const name of readdirSync(dir)) {
    const child = join(dir, name);
    if (statSync(child).isDirectory() && readdirSync(child).includes("index.html")) return child;
  }
  throw new Error(`no index.html under ${dir}`);
}

const root = siteRoot(packaged);
const server = Bun.serve({
  hostname: "127.0.0.1",
  port: 0,
  async fetch(request) {
    const path = normalize(decodeURIComponent(new URL(request.url).pathname));
    const file = Bun.file(join(root, path === "/" ? "index.html" : path));
    return (await file.exists()) ? new Response(file) : new Response("not found", { status: 404 });
  },
});

const userData = mkdtempSync(join(tmpdir(), "chrome-"));
const chrome = Bun.spawn(
  [
    process.env.CHROME ?? "google-chrome",
    "--headless=new",
    "--no-first-run",
    "--use-mock-keychain",
    "--password-store=basic",
    "--remote-debugging-port=0",
    `--user-data-dir=${userData}`,
    `http://127.0.0.1:${server.port}/`,
  ],
  { stdout: "ignore", stderr: "ignore" },
);

async function pageSocket(): Promise<string> {
  for (let attempt = 0; attempt < 100; attempt += 1) {
    try {
      const active = await Bun.file(join(userData, "DevToolsActivePort")).text();
      const port = /^(\d+)\n/.exec(active)?.[1];
      const targets = (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()) as {
        type: string;
        webSocketDebuggerUrl: string;
      }[];
      const page = targets.find((target) => target.type === "page");
      if (page) return page.webSocketDebuggerUrl;
    } catch {}
    await Bun.sleep(200);
  }
  throw new Error("Chrome never opened a page");
}

async function pageText(): Promise<string> {
  const socket = new WebSocket(await pageSocket());
  await new Promise((resolve, reject) => {
    socket.onopen = resolve;
    socket.onerror = reject;
  });
  let id = 0;
  const evaluate = (expression: string): Promise<string> =>
    new Promise((resolve) => {
      id += 1;
      const wanted = id;
      socket.addEventListener("message", function listen(event) {
        const message = JSON.parse(String(event.data));
        if (message.id !== wanted) return;
        socket.removeEventListener("message", listen);
        resolve(String(message.result?.result?.value ?? ""));
      });
      socket.send(JSON.stringify({ id: wanted, method: "Runtime.evaluate", params: { expression, returnByValue: true } }));
    });
  let text = "";
  for (let attempt = 0; attempt < 300; attempt += 1) {
    text = await evaluate("document.body.innerText");
    if (/WEB-REPORT .* END/s.test(text)) break;
    await Bun.sleep(200);
  }
  socket.close();
  return text;
}

const exited = chrome.exited.then((code) => {
  throw new Error(`Chrome exited with code ${code} before the page reported`);
});

let failed = false;
try {
  const text = await Promise.race([pageText(), exited]);
  const found = /WEB-REPORT (\{.*\}) END/s.exec(text);
  if (!found) throw new Error(`the page never reported: ${text}`);
  const report = JSON.parse(found[1].replaceAll("\n", "")) as Record<string, string>;
  console.log(report);
  const expected = (await Bun.file(expectedFile).json()) as Record<string, string>;
  for (const [key, value] of Object.entries(expected)) {
    if (report[key] !== value) {
      console.error(`${key}: expected ${value}, got ${report[key]}`);
      failed = true;
    }
  }
} finally {
  chrome.kill();
  server.stop(true);
}
process.exit(failed ? 1 : 0);
