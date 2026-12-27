import { type JSX, mount, signal, Text, View } from "nsh";
import {
  cacheControl,
  connectEventSource,
  createClient,
  createEtagFetcher,
  download,
  type HttpClient,
  type HttpError,
  type HttpRequest,
  mockTransport,
  streamRequest,
  type Transport,
  uploadBytes,
  uploadMultipart,
} from "nsh-http";

const BASE = "http://127.0.0.1:8123";
const EVENT_STREAM = { "content-type": "text/event-stream" };

function Row(props: { id: string; label: string; onPress?: () => void }) {
  return (
    <Text testID={props.id} role={props.onPress ? "button" : undefined} onPress={props.onPress}>
      {props.label}
    </Text>
  );
}

function kindOf(error: unknown): string {
  return (error as HttpError).kind ?? (error as Error).name;
}

function later<T>(ms: number, value: T): Promise<T> {
  return new Promise((resolve) => setTimeout(() => resolve(value), ms));
}

function never(request: HttpRequest): Promise<Response> {
  return new Promise((_, reject) => {
    request.signal?.addEventListener("abort", () => reject(request.signal!.reason), { once: true });
  });
}

function lateUnauthorized(report: (line: string) => void): void {
  let generation = 0;
  let refreshes = 0;
  const client = createClient({
    baseUrl: BASE,
    tokenProvider: {
      token: () => `token-${generation}`,
      refresh: () => {
        refreshes += 1;
        generation += 1;
        return `token-${generation}`;
      },
    },
    transport: (request) => {
      const stale = request.headers.authorization === "Bearer token-0";
      const status = stale ? 401 : 200;
      return later(stale ? (request.url.endsWith("/slow") ? 100 : 10) : 0, new Response("null", { status }));
    },
  });
  Promise.all([client.get("/fast"), client.get("/slow")]).then(
    () => report(`refreshes ${refreshes}`),
    (error) => report(`failed ${kindOf(error)}`),
  );
}

function refreshedValue(report: (line: string) => void): void {
  const client = createClient({
    baseUrl: BASE,
    tokenProvider: { token: () => "old", refresh: () => "new" },
    transport: (request) =>
      Promise.resolve(new Response("null", { status: request.headers.authorization === "Bearer new" ? 200 : 401 })),
  });
  client.get("/private").then(
    () => report("replayed"),
    (error) => report(`failed ${kindOf(error)}`),
  );
}

function keptEventId(report: (line: string) => void): void {
  const bodies = ["id: 41\ndata: a\n\n", ": keep-alive\n\n"];
  const sent: string[] = [];
  const client = createClient({
    transport: (request) => {
      sent.push(request.headers["last-event-id"] ?? "none");
      if (sent.length > bodies.length) {
        report(`ids ${sent.join(",")}`);
        return never(request);
      }
      return Promise.resolve(new Response(bodies[sent.length - 1], { headers: EVENT_STREAM }));
    },
  });
  connectEventSource(client, BASE, () => {}, { reconnect: { maxRetries: 5, delayMs: 100, jitter: 0 } });
}

function refusedStream(report: (line: string) => void): void {
  let calls = 0;
  const client = createClient({
    transport: () => {
      calls += 1;
      return Promise.reject(Object.assign(new Error("not granted"), { code: "ERR_ACCESS_DENIED" }));
    },
  });
  const seen: string[] = [];
  connectEventSource(client, BASE, () => {}, {
    reconnect: { maxRetries: 3, delayMs: 100, jitter: 0 },
    onError: (error) => seen.push(error.kind),
  });
  setTimeout(() => report(`calls ${calls} ${seen.join(",")}`), 1000);
}

function cancelledBackoff(report: (line: string) => void): void {
  const controller = new AbortController();
  const client = createClient({
    transport: () => Promise.resolve(new Response(null, { status: 503, headers: { "retry-after": "3600" } })),
  });
  client
    .get(BASE, { signal: controller.signal, retry: { maxRetries: 1, maxDelayMs: 3_600_000 } })
    .then(() => report("answered"), (error) => report(kindOf(error)));
  setTimeout(() => controller.abort(), 50);
}

function cappedRetryAfter(report: (line: string) => void): void {
  let calls = 0;
  const client = createClient({
    transport: () => {
      calls += 1;
      return Promise.resolve(
        calls === 1 ? new Response(null, { status: 503, headers: { "retry-after": "3600" } }) : new Response("null"),
      );
    },
  });
  client
    .get(BASE, { retry: { maxRetries: 1, maxDelayMs: 2000, jitter: 0 } })
    .then(() => report("answered"), (error) => report(kindOf(error)));
}

function brokenBody(report: (line: string) => void): void {
  const client = createClient({
    transport: () =>
      Promise.resolve(
        new Response(
          new ReadableStream<Uint8Array>({
            start(controller) {
              controller.error(new DOMException("the deadline passed", "TimeoutError"));
            },
          }),
        ),
      ),
  });
  client.get(BASE, { retry: { maxRetries: 0 } }).then(() => report("answered"), (error) => report(kindOf(error)));
}

function silentServer(report: (line: string) => void): void {
  const client = createClient({ transport: never });
  client.get(BASE, { retry: { maxRetries: 0 } }).then(() => report("answered"), (error) => report(kindOf(error)));
}

function platformTimeout(report: (line: string) => void): void {
  const client = createClient({
    transport: () => Promise.reject(new TypeError("Network request failed: The request timed out.")),
  });
  client.get(BASE, { retry: { maxRetries: 0 } }).then(() => report("answered"), (error) => report(kindOf(error)));
}

function idleStream(report: (line: string) => void): void {
  let calls = 0;
  const client = createClient({
    transport: (request) => {
      calls += 1;
      if (calls === 2) report("reconnected");
      return Promise.resolve(
        new Response(
          new ReadableStream<Uint8Array>({
            start(controller) {
              request.signal?.addEventListener("abort", () => controller.error(request.signal!.reason), { once: true });
            },
          }),
          { headers: EVENT_STREAM },
        ),
      );
    },
  });
  connectEventSource(client, BASE, () => {});
}

function defaultRetries(report: (line: string) => void): void {
  let calls = 0;
  const client = createClient({
    transport: () => {
      calls += 1;
      return Promise.resolve(calls === 1 ? new Response(null, { status: 503 }) : new Response("null"));
    },
  });
  client.get(BASE).then(() => report(`answered after ${calls}`), (error) => report(kindOf(error)));
}

function joinedSend(report: (line: string) => void): void {
  const client = createClient({
    baseUrl: BASE,
    transport: (request) => {
      report(`url ${request.url}`);
      return Promise.resolve(new Response("null"));
    },
  });
  client.send({ method: "GET", url: "/relative" }).catch((error) => report(kindOf(error)));
}

function failedUpload(report: (line: string) => void): void {
  const phases: string[] = [];
  const client = createClient({ transport: () => Promise.resolve(new Response(null, { status: 500 })) });
  uploadBytes(
    client,
    BASE,
    { contentType: "application/octet-stream", boundary: "b", bytes: new Uint8Array([1, 2, 3]) },
    { onProgress: (progress) => phases.push(progress.phase) },
  ).then(() => report("answered"), () => report(`phases ${phases.join(",")}`));
}

function slowDownload(report: (line: string) => void): void {
  const client = createClient({
    transport: () => {
      let sent = 0;
      return Promise.resolve(
        new Response(
          new ReadableStream<Uint8Array>({
            async pull(controller) {
              if (sent === 3) return controller.close();
              sent += 1;
              await later(500, null);
              controller.enqueue(new Uint8Array(10));
            },
          }),
        ),
      );
    },
    observe: (event) => report(`event ${event.durationMs >= 1500} ${event.responseBytes}`),
  });
  download(client, BASE).catch((error) => report(kindOf(error)));
}

function notModified(report: (line: string) => void): void {
  const client = createClient({
    transport: () => Promise.resolve(new Response(null, { status: 304 })),
    observe: (event) => report(`error ${event.error}`),
  });
  client.send({ method: "GET", url: BASE }).catch((error) => report(kindOf(error)));
}

function noStore(report: (line: string) => void): void {
  const seen: string[] = [];
  const client = createClient({
    transport: (request) => {
      seen.push(request.headers["if-none-match"] ?? "none");
      return Promise.resolve(new Response('"v"', { headers: { etag: '"a"', "cache-control": "no-store" } }));
    },
  });
  const fetcher = createEtagFetcher<string>({ client, path: () => BASE });
  fetcher({ key: "k" })
    .then(() => fetcher({ key: "k" }))
    .then(
      () => report(`sent ${seen.join(",")} ${cacheControl({ "cache-control": "no-store" }).noStore}`),
      (error) => report(kindOf(error)),
    );
}

function delayedMock(report: (line: string) => void): void {
  const client = createClient({
    transport: mockTransport({ [`GET ${BASE}`]: { body: { ok: true }, delay: 1000 } }) as Transport,
  });
  client
    .get(BASE, { timeoutMs: 100, retry: { maxRetries: 0 } })
    .then(() => report("answered"), (error) => report(kindOf(error)));
}

function allMethods(report: (line: string) => void): void {
  let calls = 0;
  const client = createClient({
    retry: { maxRetries: 1, delayMs: 100, jitter: 0, forAllMethods: true },
    transport: () => {
      calls += 1;
      return Promise.resolve(calls === 1 ? new Response(null, { status: 503 }) : new Response("null"));
    },
  });
  client.post(BASE).then(() => report(`answered after ${calls}`), (error) => report(kindOf(error)));
}

function unlistedStatus(report: (line: string) => void): void {
  let calls = 0;
  const client = createClient({
    transport: () => {
      calls += 1;
      return Promise.resolve(new Response(null, { status: 501 }));
    },
  });
  client.get(BASE).then(() => report("answered"), (error) => report(`${kindOf(error)} ${calls}`));
}

function chunkedUpload(report: (line: string) => void): void {
  const phases: string[] = [];
  let received = 0;
  const client = createClient({
    transport: async (request) => {
      received = (await new Response(request.body).arrayBuffer()).byteLength;
      return new Response("null");
    },
  });
  uploadBytes(
    client,
    BASE,
    { contentType: "application/octet-stream", boundary: "b", bytes: new Uint8Array(10) },
    { chunkBytes: 4, onProgress: (p) => phases.push(p.phase === "sending" ? String(p.sentBytes) : p.phase) },
  ).then(() => report(`phases ${phases.join(",")} got ${received}`), (error) => report(kindOf(error)));
}

function namedInitiator(report: (line: string) => void): void {
  const client = createClient({
    initiator: "sync",
    transport: () => Promise.resolve(new Response("null")),
    observe: (event) => report(`by ${event.initiator}`),
  });
  client.get(BASE).catch((error) => report(kindOf(error)));
}

function dotSegment(report: (line: string) => void): void {
  const client = createClient({ baseUrl: BASE, transport: () => Promise.resolve(new Response("null")) });
  client.get("/a/{id}", { path: { id: ".." } }).then(() => report("answered"), (error) => report(kindOf(error)));
}

function hungRefresh(report: (line: string) => void): void {
  const client = createClient({
    timeoutMs: 1000,
    tokenProvider: { token: () => "old", refresh: () => new Promise<string>(() => {}) },
    transport: () => Promise.resolve(new Response(null, { status: 401 })),
  });
  client.get(BASE).then(() => report("answered"), (error) => report(kindOf(error)));
}

function sharedRefresh(report: (line: string) => void): void {
  let refreshes = 0;
  let current = "old";
  const client = createClient({
    tokenProvider: {
      token: () => current,
      refresh: async () => {
        refreshes += 1;
        current = await later(3000, "new");
        return current;
      },
    },
    transport: (request) =>
      Promise.resolve(new Response("null", { status: request.headers.authorization === "Bearer new" ? 200 : 401 })),
  });
  const first = client.get(BASE, { timeoutMs: 1000 }).then(() => "answered", kindOf);
  const second = later(1500, null).then(() => client.get(BASE).then(() => "answered", kindOf));
  Promise.all([first, second]).then(([a, b]) => report(`${a} ${b} refreshes ${refreshes}`));
}

function lateRefresh(report: (line: string) => void): void {
  let refreshes = 0;
  const client = createClient({
    timeoutMs: null,
    tokenProvider: {
      token: () => "old",
      refresh: () => {
        refreshes += 1;
        return refreshes === 1 ? later(70_000, "late") : "new";
      },
    },
    transport: (request) => {
      const status = request.headers.authorization === "Bearer new" ? 200 : 401;
      const delay = request.url.endsWith("/slow") && status === 401 ? 20_000 : 0;
      return later(delay, new Response("null", { status }));
    },
  });
  const outcome = (path: string) => client.get(`${BASE}${path}`).then(() => "answered", kindOf);
  const first = outcome("/first");
  const rest = later(61_000, null).then(() => Promise.all([outcome("/slow"), outcome("/next")]));
  Promise.all([first, rest]).then(([a, [slow, next]]) => report(`${a} ${slow} ${next} refreshes ${refreshes}`));
}

function transfers(client: HttpClient, timeoutMs: number | undefined): Promise<string[]> {
  const bytes = { contentType: "application/octet-stream", boundary: "b", bytes: new Uint8Array([1, 2, 3]) };
  return Promise.all(
    [
      download(client, BASE, { timeoutMs }),
      uploadBytes(client, BASE, bytes, { timeoutMs }),
      uploadMultipart(client, BASE, [{ name: "note", value: "hello" }], { timeoutMs }),
      streamRequest(client, "POST", BASE, ["a", "b"], { timeoutMs }),
    ].map((call) => call.then(() => "answered", kindOf)),
  );
}

function slowServer(timeoutMs?: number): HttpClient {
  return createClient({
    timeoutMs,
    retry: { maxRetries: 0 },
    transport: () => later(400_000, new Response("null")),
  });
}

function longTransfers(report: (line: string) => void): void {
  transfers(slowServer(), undefined).then((all) => report(all.join(",")));
}

function clientLimitedTransfers(report: (line: string) => void): void {
  transfers(slowServer(1000), undefined).then((all) => report(all.join(",")));
}

function callLimitedTransfers(report: (line: string) => void): void {
  transfers(slowServer(), 1000).then((all) => report(all.join(",")));
}

function replayedChunks(report: (line: string) => void): void {
  const received: number[] = [];
  const client = createClient({
    tokenProvider: { token: () => "old", refresh: () => "new" },
    transport: async (request) => {
      received.push((await new Response(request.body).arrayBuffer()).byteLength);
      return new Response("null", { status: request.headers.authorization === "Bearer new" ? 200 : 401 });
    },
  });
  uploadBytes(
    client,
    BASE,
    { contentType: "application/octet-stream", boundary: "b", bytes: new Uint8Array(10) },
    { chunkBytes: 4 },
  ).then(() => report(`sent ${received.join(",")}`), (error) => report(kindOf(error)));
}

function throwingListener(report: (line: string) => void): void {
  const client = createClient({
    transport: () =>
      Promise.resolve(
        new Response(
          new ReadableStream<Uint8Array>({
            start(controller) {
              controller.enqueue(new TextEncoder().encode("data: a\n\n"));
            },
            cancel() {
              report("cancelled");
            },
          }),
          { headers: EVENT_STREAM },
        ),
      ),
  });
  connectEventSource(
    client,
    BASE,
    () => {
      throw new Error("listener");
    },
    { reconnect: { maxRetries: 1 } },
  );
}

const cases: Record<string, (report: (line: string) => void) => void> = {
  sharedRefresh,
  lateRefresh,
  longTransfers,
  clientLimitedTransfers,
  callLimitedTransfers,
  replayedChunks,
  throwingListener,
  allMethods,
  unlistedStatus,
  chunkedUpload,
  namedInitiator,
  dotSegment,
  hungRefresh,
  lateUnauthorized,
  refreshedValue,
  keptEventId,
  refusedStream,
  cancelledBackoff,
  cappedRetryAfter,
  brokenBody,
  silentServer,
  platformTimeout,
  idleStream,
  defaultRetries,
  joinedSend,
  failedUpload,
  slowDownload,
  notModified,
  noStore,
  delayedMock,
};

function Case(props: { name: string }): JSX.Element {
  const line = signal("waiting");
  cases[props.name]((text) => line.set(text));
  return <Row id="result" label={`result ${line()}`} />;
}

function App() {
  const chosen = signal<string | null>(null);
  return (
    <View class="flex-1 gap-2 p-4">
      <If
        when={chosen()}
        else={
          <Each of={Object.keys(cases)}>
            {(name) => <Row id={`case-${name()}`} label={name()} onPress={() => chosen.set(name())} />}
          </Each>
        }
      >
        {(name) => <Case name={name()} />}
      </If>
    </View>
  );
}

mount(App);
