import { open, test } from "nsh/test";

const CANDIDATES = ["http://127.0.0.1:8123", "http://10.0.2.2:8123"];

test("captures the running rust demo", async () => {
  const app = await open("../..", { network: "live" });
  await app.waitFor("text:DEMO-RS-DONE");
  let draws: boolean;
  try {
    await app.screenshot();
    draws = true;
  } catch {
    draws = false;
  }
  if (!draws) {
    console.log(`SKIP (capture): this is the headless runner, which draws nothing — take the picture with:
  nsh test examples/rust-app/tests/capture/demo.test.ts --target macos`);
    return;
  }
  try {
    await app.screenshot("docs/evidence/examples/demo-rs-macos.png");
    console.log("capture: saved docs/evidence/examples/demo-rs-macos.png");
  } catch (error) {
    throw new Error(`the screenshot could not be written: ${String(error)}`);
  }
});
