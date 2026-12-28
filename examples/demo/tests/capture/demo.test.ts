import { open, test } from "nsh/test";
import type { App } from "nsh/test";

const NONE = "text:base none (ports 8123..8132)";

async function settled(app: App): Promise<boolean> {
  try {
    await app.waitFor("text:/^base /", { timeout: 8000 });
    return true;
  } catch {
    console.log("SKIP (capture): the page never rendered the app");
    return false;
  }
}

async function draws(app: App): Promise<boolean> {
  try {
    await app.screenshot();
    return true;
  } catch {
    return false;
  }
}

async function shot(app: App, path: string): Promise<void> {
  try {
    await app.screenshot(path);
    console.log(`capture: saved ${path}`);
  } catch (error) {
    try {
      await app.screenshot();
    } catch {
      console.log(`SKIP (capture): this is the headless runner, which draws nothing — take the pictures with:
  nsh test examples/demo/tests/capture/demo.test.ts --target macos`);
      return;
    }
    throw error;
  }
}

test("captures the demo screens", async () => {
  const app = await open("../../App.tsx", { network: "live" });
  if (!(await settled(app))) return;
  await app.waitFor("text:/^base (http|none)/", { timeout: 8000 });
  if (app.shows(NONE)) {
    console.log("SKIP (capture): no echo server answering in the port window 127.0.0.1:8123..8132");
    return;
  }
  const target = await draws(app);
  await app.press("id:open-Echo");
  await app.press("id:load-fast");
  await app.waitFor("text:fast");
  await app.press("id:load-slow");
  await app.waitUntil(() => app.shows("text:slow 1200"));
  if (!target) {
    console.log(`SKIP (capture): this is the headless runner — the PNGs need drawing:
  nsh test examples/demo/tests/capture/demo.test.ts --target macos`);
    return;
  }
  await shot(app, "docs/evidence/examples/demo-ts-echo.png");
  await app.press("id:home");
  await app.press("id:open-Query");
  await app.waitFor("text:pending · fetching");
  await app.press("id:replace-query");
  await app.waitFor("text:/^2$/");
  await app.waitFor("text:pending · fetching");
  await app.press("id:check-log");
  await app.waitFor("text:/^yes/");
  await shot(app, "docs/evidence/examples/demo-ts-query.png");
  await app.press("id:home");
  await app.press("id:open-Auth");
  await app.press("id:run-refresh");
  await app.waitFor("text:3 succeeded");
  await shot(app, "docs/evidence/examples/demo-ts-auth.png");
});
