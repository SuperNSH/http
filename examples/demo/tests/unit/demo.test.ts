import { describe, expect, open, test } from "nsh/test";
import type { App, StubRequest, StubResponse } from "nsh/test";

const BASE = "http://127.0.0.1:8123";

type Routes = Record<string, StubResponse | ((request: StubRequest) => StubResponse | Promise<StubResponse>)>;

const tokenRoute = (request: StubRequest): StubResponse =>
  request.headers.authorization === "Bearer refreshed"
    ? { status: 200, body: { ok: true } }
    : { status: 401, body: { error: "expired" } };

const slowRoute = (request: StubRequest): StubResponse => {
  const delay = Number(new URL(request.url).searchParams.get("delay") ?? 1000);
  return { body: { route: "slow", delay }, delay };
};

function demoRoutes(extra: Routes = {}): Routes {
  return {
    [`GET ${BASE}/health`]: { body: { ok: true } },
    [`GET ${BASE}/fast`]: { body: { route: "fast" } },
    [`GET ${BASE}/slow*`]: slowRoute,
    [`POST ${BASE}/token`]: tokenRoute,
    ...extra,
  };
}

async function appWith(routes: Routes): Promise<App> {
  const app = await open("../../App.tsx", { clock: {}, network: routes });
  await app.waitFor("text:base http://127.0.0.1:8123");
  return app;
}

describe("base discovery", () => {
  test("when nothing in the port window answers, the screen says so", async () => {
    const app = await open("../../App.tsx", { clock: {}, network: {} });
    await app.waitFor("text:base none (ports 8123..8132)");
    await app.waitFor("id:base-wait");
  });

  test("the demo waits for a server that is slow to answer", async () => {
    const app = await open("../../App.tsx", {
      clock: {},
      network: { "GET http://127.0.0.1:8123/health": { body: { ok: true }, delay: 1500 } },
    });
    await app.waitFor("text:base http://127.0.0.1:8123");
  });

  test("the demo tries again until a server answers, and says why it is waiting", async () => {
    let calls = 0;
    const app = await open("../../App.tsx", {
      clock: {},
      network: {
        "GET http://127.0.0.1:8123/health": () => {
          calls += 1;
          return calls === 1 ? { error: "network is unreachable" } : { body: { ok: true } };
        },
      },
    });
    await app.waitFor("text:/127\\.0\\.0\\.1:8123: .*network is unreachable/");
    await app.waitFor("text:base http://127.0.0.1:8123");
  });

  test("the demo finds a server deeper in the window — the 8123-already-taken case", async () => {
    const app = await open("../../App.tsx", {
      clock: {},
      network: {
        "GET http://127.0.0.1:8123/health": { error: "held by a foreign server" },
        "GET http://127.0.0.1:8125/health": { body: { ok: true } },
      },
    });
    await app.waitFor("text:base http://127.0.0.1:8125");
  });
});

describe("echo screen", () => {
  test("fast and slow calls show their status and timings", async () => {
    const app = await appWith(demoRoutes());
    await app.press("id:open-Echo");
    await app.press("id:load-fast");
    await app.waitFor("text:fast");
    expect(app.texts().some((line) => line.startsWith("fast · status 200 "))).toBe(true);
    await app.press("id:load-slow");
    await app.waitUntil(() => app.shows("text:slow 1200"));
    expect(app.texts().some((line) => line.startsWith("slow · status 200 "))).toBe(true);
  });
});

describe("query screen", () => {
  test("replacing the query drops the in-flight load and starts the new key", async () => {
    const app = await appWith(
      demoRoutes({
        [`GET ${BASE}/log?tail=50`]: {
          body: {
            lines: [
              { event: "start", id: "lost-one", path: "/slow" },
              { event: "aborted", id: "lost-one", path: "/slow" },
            ],
          },
        },
      }),
    );
    await app.press("id:open-Query");
    await app.waitFor("text:pending · fetching");
    await app.press("id:replace-query");
    await app.waitFor("text:/^2$/");
    await app.waitFor("text:pending · fetching");
    await app.waitUntil(() => app.shows("text:/^success/"));
    await app.waitFor("text:/^slow$/");
    await app.press("id:check-log");
    await app.waitFor("text:/^yes/");
  });
});

describe("auth screen", () => {
  test("three parallel 401s share one refresh and all three succeed", async () => {
    const app = await appWith(demoRoutes());
    await app.press("id:open-Auth");
    await app.press("id:run-refresh");
    await app.waitFor("text:1 refresh");
    await app.waitFor("text:3 succeeded");
    await app.waitFor("text:0 failed");
    const tokenCalls = app.requests().filter((request) => request.url === `${BASE}/token`);
    expect(tokenCalls.map((request) => request.url)).toEqual(
      Array.from({ length: 6 }, () => `${BASE}/token`),
    );
  });
});
