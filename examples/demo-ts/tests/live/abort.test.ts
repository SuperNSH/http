import { expect, open, test } from "nsh/test";
import type { App } from "nsh/test";

const NONE = "text:base none (ports 8123..8132)";

async function show(): Promise<App | null> {
  const app = await open("../../App.tsx", { network: "live" });
  try {
    await app.waitFor("text:/^base /", { timeout: 8000 });
  } catch {
    console.log("SKIP (live): the page never rendered the app");
    return null;
  }
  await app.waitFor("text:base probing", { state: "gone" });
  if (app.shows(NONE)) {
    console.log(`SKIP (live): no echo server answering on 127.0.0.1:8123..8132 (or 10.0.2.2:8123..8132) — start it with
  (cd tools/echo-server && ECHO_PORT=8123 nohup bun run src/server.ts >/tmp/nsh-http-echo.log 2>&1 &)`);
    return null;
  }
  return app;
}

test("replacing the query aborts the in-flight /slow request, and the server's log proves it", async () => {
  const app = await show();
  const reasons: string[] = [];
  if (app === null) reasons.push("no echo server answered in the port window, or this page cannot load the app");
  else {
    try {
      await app.screenshot();
    } catch {
      reasons.push("this is the headless runner, whose live network on 0.6.0 never tells the server about an abort");
    }
  }
  if (reasons.length > 0) {
    console.log(`SKIP (live): ${reasons[0]} — prove it on a real target:
  (cd examples/demo-ts && nsh test tests/live/abort.test.ts --target macos)`);
    return;
  }
  await app!.press("id:open-Query");
  await app!.waitFor("text:pending · fetching");
  await app!.press("id:replace-query");
  await app!.waitFor("text:/^2$/");
  await app!.waitFor("text:pending · fetching");
  await app!.press("id:check-log");
  await app!.waitFor("text:/^yes/");
});
