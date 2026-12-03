import { expect, open, test } from "nsh/test";

const WINDOW_START = 8123;
const WINDOW_END = 8132;

test("the ready screen shows live slow and fast calls, slow on top, and captures per target", async () => {
  const app = await open("../../App.tsx", { network: "live" });
  await app.waitFor("text:/Recording calls|No echo server answered/");
  if (app.shows(`text:/none \\(ports ${WINDOW_START}\\.\\.${WINDOW_END}\\)/`)) {
    console.log(`SKIP (live): no echo server answered (none (ports ${WINDOW_START}..${WINDOW_END}))`);
    return;
  }
  await app.waitFor("text:/slow\\?delay=1200/", { timeout: 20_000 });
  await app.waitFor("text:/fast/");
  const texts = app.texts();
  expect(texts.indexOf("/slow?delay=1200")).toBeLessThan(texts.indexOf("/fast"));
  await app.waitUntil(() => app.storage().platform !== undefined);
  try {
    await app.screenshot(`/Users/hmziq/fo/nsh-http/docs/evidence/monitor/${app.storage().platform}-ready.png`);
  } catch (cause) {
    console.log(`PNG not saved here: ${(cause as Error).message}`);
  }
});
