import { expect, open, test } from "nsh/test";

test("capability refusal on a real macos target (rust root)", async () => {
  const app = await open(".", { network: "live" });
  await app.waitFor("CAPABILITY-RS-DONE", { timeout: 30000 });
  const texts = app.texts();
  for (const line of texts) console.log(`RESULT ${line}`);

  expect(texts.some((t) => t.startsWith("D1 declared:") && t.includes("route=fast"))).toBe(true);
  expect(texts.some((t) => t.startsWith("D2 undeclared-host: REFUSED") && t.includes("localhost"))).toBe(true);
  expect(texts.some((t) => t.startsWith("D3 redirect-hop: REFUSED") && t.includes("refused.invalid"))).toBe(true);
}, 60000);
