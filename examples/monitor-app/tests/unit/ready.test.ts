import { expect, open, test } from "nsh/test";

const BASE = "http://127.0.0.1:8123";

const STUBS = {
  [`GET ${BASE}/health`]: { body: { ok: true } },
  [`GET ${BASE}/slow?delay=1200`]: { body: { route: "slow" }, delay: 1200 },
  [`GET ${BASE}/fast`]: { body: { route: "fast" } },
};

test("start records slow and fast, slow on top, with per-host aggregates", async () => {
  const app = await open("../../App.tsx", { clock: {}, network: STUBS });
  await app.waitFor("text:Recording calls on http://127.0.0.1:8123");
  await app.clock!.runFor(1500);
  await app.waitFor("text:/slow\\?delay=1200/");

  const texts = app.texts();
  const slow = texts.indexOf("/slow?delay=1200");
  const fast = texts.indexOf("/fast");
  expect(slow).toBeGreaterThan(-1);
  expect(fast).toBeGreaterThan(-1);
  expect(slow).toBeLessThan(fast);
  expect(app.shows("text:1200 ms")).toBe(true);
  expect(app.shows("text:/ttfb /")).toBe(true);
  expect(app.shows("text:/127.0.0.1/")).toBe(true);
  expect(app.shows("text:/3 calls/")).toBe(true);
  expect(app.shows("text:/0% errors/")).toBe(true);
  expect(app.shows("text:/p95 1200 ms/")).toBe(true);
});

test("the filter narrows the calls by host or path", async () => {
  const app = await open("../../App.tsx", { clock: {}, network: STUBS });
  await app.waitFor("text:Recording calls on http://127.0.0.1:8123");
  await app.clock!.runFor(1500);
  await app.waitFor("text:/fast/");

  await app.type("id:filter", "fast");
  expect(app.shows("text:/fast")).toBe(true);
  expect(app.shows("text:/slow\\?delay=1200/")).toBe(false);
  expect(app.shows("text:/3 calls/")).toBe(true);
  expect(app.shows("text:No calls match")).toBe(false);

  await app.clear("id:filter");
  await app.type("id:filter", "zzz");
  expect(app.shows("text:No calls match \"zzz\"")).toBe(true);
});

test("the monitor tries again until a server answers", async () => {
  let calls = 0;
  const app = await open("../../App.tsx", {
    clock: {},
    network: {
      ...STUBS,
      [`GET ${BASE}/health`]: () => {
        calls += 1;
        return calls === 1 ? { error: "network is unreachable" } : { body: { ok: true } };
      },
    },
  });
  await app.waitFor("text:/No echo server answered/");
  await app.waitFor(`text:Recording calls on ${BASE}`);
});

test("when no echo server answers, the screen says so and records the failed probes", async () => {
  const app = await open("../../App.tsx", { clock: {}, network: {} });
  await app.waitFor("text:/No echo server answered/");
  expect(app.shows("text:/none \\(ports 8123\\.\\.8132\\)/")).toBe(true);
  expect(app.count("id:host-agg")).toBe(2);
  expect(app.shows("text:/10 calls · 100% errors/")).toBe(true);
});
