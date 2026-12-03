import type { HttpRequest } from "./middleware";

export type Transport = (request: HttpRequest) => Promise<Response>;

export interface MockAnswer {
  status?: number;
  headers?: Record<string, string>;
  body?: unknown;
  delay?: number;
  error?: string;
}

export type MockRoute = MockAnswer | ((request: HttpRequest) => MockAnswer | Promise<MockAnswer>);

async function sleep(ms: number): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, ms));
}

function toResponse(route: { status?: number; headers?: Record<string, string>; body?: unknown }): Response {
  const body = route.body;
  if (body === undefined || body === null || typeof body === "string") {
    return new Response(body ?? null, { status: route.status ?? 200, headers: route.headers });
  }
  return new Response(JSON.stringify(body), {
    status: route.status ?? 200,
    headers: { "content-type": "application/json", ...route.headers },
  });
}

export function mockTransport(routes: Record<string, MockRoute>): Transport {
  return async (request: HttpRequest): Promise<Response> => {
    const key = `${request.method} ${request.url}`;
    const entry = Object.keys(routes).find((candidate) => {
      const splitAt = candidate.indexOf(" ");
      const method = splitAt < 0 ? "GET" : candidate.slice(0, splitAt);
      const pattern = splitAt < 0 ? candidate : candidate.slice(splitAt + 1);
      return method === request.method && (pattern === request.url || wildcard(pattern, request.url));
    });
    if (entry === undefined) {
      throw new TypeError(`no mock route for ${key}`);
    }
    const route = routes[entry];
    const answer = typeof route === "function" ? await route(request) : route;
    if (answer.error !== undefined) {
      throw new TypeError(answer.error);
    }
    if (answer.delay) await sleep(answer.delay);
    return toResponse(answer);
  };
}

function wildcard(pattern: string, key: string): boolean {
  const source = pattern
    .split("*")
    .map((part) => part.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"))
    .join(".*");
  return new RegExp(`^${source}$`).test(key);
}
