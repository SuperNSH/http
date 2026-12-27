import type { TokenProvider } from "./auth";
import { errorFromRejection, HttpError } from "./errors";
import type { Transport } from "./mock";
import { composeMiddleware, type HttpRequest, type Middleware } from "./middleware";
import type { Observer } from "./monitor";
import { retryAfterMs, retryDelayMs, type RetryPolicy } from "./retry";

const textEncoder = new TextEncoder();
const IDEMPOTENT = new Set(["GET", "HEAD", "OPTIONS", "PUT", "DELETE", "TRACE"]);
let nextEventId = 1;

export interface ClientOptions {
  baseUrl?: string;
  headers?: Record<string, string>;
  timeoutMs?: number;
  retry?: RetryPolicy;
  middleware?: Middleware[];
  tokenProvider?: TokenProvider;
  observe?: Observer;
  transport?: Transport;
}

export type QueryParamValue = string | number | boolean | null | undefined | (string | number | boolean)[];

export type QueryParams = Record<string, QueryParamValue>;

export interface RequestOptions {
  query?: QueryParams;
  path?: Record<string, string | number>;
  headers?: Record<string, string>;
  timeoutMs?: number | null;
  signal?: AbortSignal;
  body?: BodyInit | null;
  json?: unknown;
  retry?: RetryPolicy;
}

export interface SendOptions {
  signal?: AbortSignal;
  timeoutMs?: number | null;
  retry?: RetryPolicy;
}

export class HttpClient {
  readonly baseUrl: string;

  private readonly headers: Record<string, string>;
  private readonly timeoutMs: number | undefined;
  private readonly retry: RetryPolicy | undefined;
  private readonly tokenProvider: TokenProvider | undefined;
  private readonly observe: Observer | undefined;
  private readonly composed: (request: HttpRequest) => Promise<Response>;
  private refreshing: Promise<void> | null = null;
  private refreshes = 0;
  private latestToken: string | null = null;

  constructor(options: ClientOptions) {
    this.baseUrl = options.baseUrl ?? "";
    this.headers = options.headers ?? {};
    this.timeoutMs = options.timeoutMs;
    this.retry = options.retry;
    this.tokenProvider = options.tokenProvider;
    this.observe = options.observe;
    this.composed = composeMiddleware(options.middleware ?? [], options.transport ?? fetchTransport);
  }

  url(path: string, options?: Pick<RequestOptions, "query" | "path">): string {
    let expanded = path;
    const params = options?.path;
    if (params !== undefined) {
      expanded = expanded.replace(/\{(\w+)\}/g, (_match, name: string) => {
        if (!(name in params)) throw new Error(`missing path parameter {${name}}`);
        return encodeURIComponent(String(params[name]));
      });
    }
    const joined = /^[a-z][a-z0-9+.-]*:\/\//i.test(expanded)
      ? expanded
      : `${this.baseUrl.replace(/\/+$/, "")}/${expanded.replace(/^\/+/, "")}`;
    const query = options?.query === undefined ? "" : encodeQuery(options.query);
    return query === "" ? joined : `${joined}${joined.includes("?") ? "&" : "?"}${query}`;
  }

  get<T>(path: string, options?: RequestOptions): Promise<T> {
    return this.decode<T>(this.request("GET", path, options), options);
  }

  post<T>(path: string, options?: RequestOptions): Promise<T> {
    return this.decode<T>(this.request("POST", path, options), options);
  }

  put<T>(path: string, options?: RequestOptions): Promise<T> {
    return this.decode<T>(this.request("PUT", path, options), options);
  }

  patch<T>(path: string, options?: RequestOptions): Promise<T> {
    return this.decode<T>(this.request("PATCH", path, options), options);
  }

  delete<T>(path: string, options?: RequestOptions): Promise<T> {
    return this.decode<T>(this.request("DELETE", path, options), options);
  }

  send(
    request: { method: string; url: string; headers?: Record<string, string>; body?: BodyInit | null },
    options: SendOptions = {},
  ): Promise<Response> {
    return this.execute(
      { method: request.method, url: request.url, headers: request.headers ?? {}, body: request.body ?? null },
      options,
      true,
    ).then(({ response }) => response);
  }

  private request(method: string, path: string, options: RequestOptions = {}): HttpRequest {
    let body = options.body ?? null;
    const headers: Record<string, string> = {};
    if (options.json !== undefined) {
      body = JSON.stringify(options.json);
      headers["content-type"] = "application/json";
    }
    return {
      method,
      url: this.url(path, options),
      headers: { ...headers, ...options.headers },
      body,
    };
  }

  private decode<T>(request: HttpRequest, options: RequestOptions = {}): Promise<T> {
    return this.execute(request, options, false).then(({ response, value }) => {
      if (response.status === 204) return undefined as T;
      return value as T;
    });
  }

  private async execute(
    request: HttpRequest,
    call: SendOptions,
    stream: boolean,
  ): Promise<{ response: Response; text: string | null; value: unknown }> {
    const policy = call.retry ?? this.retry;
    const replayable = !(request.body instanceof ReadableStream);
    const canRetry = policy !== undefined && policy.maxRetries > 0 && replayable && IDEMPOTENT.has(request.method);
    const timeout = call.timeoutMs === undefined ? this.timeoutMs : call.timeoutMs;
    let attempt = 0;
    let replayToken: string | null = null;
    let refreshed = false;
    for (;;) {
      const headers: Record<string, string> = { ...this.headers, ...request.headers };
      const refreshesSeen = this.refreshes;
      if (this.tokenProvider !== undefined && headers.authorization === undefined) {
        const token = replayToken ?? (await this.tokenProvider.token());
        if (token !== null) headers.authorization = `Bearer ${token}`;
      }
      const attemptRequest: HttpRequest = { ...request, headers, signal: composeSignal(call.signal, timeout) };
      const started = performance.now();
      const startedAtMs = Date.now();
      const requestBytes = requestBytesOf(request.body);
      let response: Response;
      try {
        response = await this.composed(attemptRequest);
      } catch (cause) {
        const error = this.classify(cause, call.signal);
        this.emit(attemptRequest, startedAtMs, requestBytes, {
          status: null,
          ttfbMs: null,
          durationMs: Math.round(performance.now() - started),
          responseBytes: null,
          error: error.message,
        });
        if (canRetry && attempt < policy.maxRetries && error.kind === "network") {
          await sleep(retryDelayMs(policy, attempt));
          attempt += 1;
          continue;
        }
        throw error;
      }
      const ttfbMs = Math.round(performance.now() - started);
      if (response.status === 401 && this.tokenProvider !== undefined && !refreshed && replayable) {
        refreshed = true;
        if (refreshesSeen === this.refreshes) await this.refreshToken();
        replayToken = this.latestToken;
        await response.text();
        continue;
      }
      const retrying = canRetry && attempt < policy.maxRetries && (response.status === 429 || response.status >= 500);
      const wait = retrying
        ? Math.max(retryDelayMs(policy, attempt), retryAfterMs(response.headers.get("retry-after"), Date.now()) ?? 0)
        : 0;
      if (stream) {
        this.emit(attemptRequest, startedAtMs, requestBytes, {
          status: response.status,
          ttfbMs,
          durationMs: ttfbMs,
          responseBytes: contentLength(response),
          error: response.ok ? null : `HTTP ${response.status}`,
        });
        if (retrying) {
          await response.text();
          if (wait > 0) await sleep(wait);
          attempt += 1;
          continue;
        }
        return { response, text: null, value: undefined };
      }
      const text = await response.text();
      const durationMs = Math.round(performance.now() - started);
      let value: unknown = undefined;
      let errorMessage: string | null = null;
      if (response.ok) {
        try {
          value = text === "" ? undefined : JSON.parse(text);
        } catch {
          errorMessage = `decode failure: ${text.slice(0, 120)}`;
        }
      } else {
        errorMessage = `HTTP ${response.status}`;
      }
      this.emit(attemptRequest, startedAtMs, requestBytes, {
        status: response.status,
        ttfbMs,
        durationMs,
        responseBytes: contentLength(response) ?? byteLengthOf(text),
        error: errorMessage,
      });
      if (retrying) {
        if (wait > 0) await sleep(wait);
        attempt += 1;
        continue;
      }
      if (errorMessage !== null) {
        throw response.ok
          ? new HttpError("decode", errorMessage)
          : new HttpError("http-status", errorMessage, { status: response.status, body: parseMaybeJson(text) });
      }
      return { response, text, value };
    }
  }

  private classify(cause: unknown, caller: AbortSignal | undefined): HttpError {
    const message = (cause as { message?: string } | null | undefined)?.message ?? String(cause);
    if (caller?.aborted) return new HttpError("cancelled", `cancelled: ${message}`);
    if ((cause as { name?: string } | null | undefined)?.name === "TimeoutError") {
      return new HttpError("timeout", `timed out: ${message}`);
    }
    return errorFromRejection(cause);
  }

  private refreshToken(): Promise<void> {
    this.refreshing ??= Promise.resolve(this.tokenProvider!.refresh()).then((token) => {
      this.refreshing = null;
      this.refreshes += 1;
      this.latestToken = typeof token === "string" ? token : null;
    }, (cause) => {
      this.refreshing = null;
      throw cause;
    });
    return this.refreshing;
  }

  private emit(
    request: HttpRequest,
    startedAtMs: number,
    requestBytes: number | null,
    values: { status: number | null; ttfbMs: number | null; durationMs: number; responseBytes: number | null; error: string | null },
  ): void {
    if (this.observe === undefined) return;
    let host = "";
    let path = request.url;
    try {
      const url = new URL(request.url);
      host = url.hostname;
      path = `${url.pathname}${url.search}`;
    } catch {
    }
    this.observe({
      id: `${nextEventId}`,
      method: request.method,
      url: request.url,
      host,
      path,
      status: values.status,
      startedAtMs,
      durationMs: values.durationMs,
      ttfbMs: values.ttfbMs,
      requestBytes,
      responseBytes: values.responseBytes,
      error: values.error,
      initiator: null,
    });
    nextEventId += 1;
  }
}

const fetchTransport: Transport = (request) => {
  const init: RequestInit = {
    method: request.method,
    headers: request.headers,
    body: request.body ?? null,
    signal: request.signal,
  };
  if (request.body instanceof ReadableStream) init.duplex = "half";
  return fetch(request.url, init);
};

export function createClient(options: ClientOptions): HttpClient {
  return new HttpClient(options);
}

function composeSignal(caller: AbortSignal | undefined, timeoutMs: number | undefined | null): AbortSignal | undefined {
  const signals: AbortSignal[] = [];
  if (caller !== undefined) signals.push(caller);
  if (timeoutMs !== undefined && timeoutMs !== null && timeoutMs > 0) signals.push(AbortSignal.timeout(timeoutMs));
  return signals.length === 0 ? undefined : signals.length === 1 ? signals[0] : AbortSignal.any(signals);
}

function encodeQuery(query: QueryParams): string {
  const pairs: string[] = [];
  for (const [key, value] of Object.entries(query)) {
    if (value === null || value === undefined) continue;
    for (const item of Array.isArray(value) ? value : [value]) {
      pairs.push(`${encodeURIComponent(key)}=${encodeURIComponent(String(item))}`);
    }
  }
  return pairs.join("&");
}

function requestBytesOf(body: BodyInit | null | undefined): number | null {
  if (typeof body === "string") return byteLengthOf(body);
  if (body instanceof ArrayBuffer) return body.byteLength;
  if (ArrayBuffer.isView(body)) return body.byteLength;
  return null;
}

function byteLengthOf(text: string): number {
  return textEncoder.encode(text).length;
}

function contentLength(response: Response): number | null {
  const header = response.headers.get("content-length");
  if (header === null) return null;
  const bytes = Number(header);
  return Number.isInteger(bytes) && bytes >= 0 ? bytes : null;
}

function parseMaybeJson(text: string): unknown {
  if (text === "") return null;
  try {
    return JSON.parse(text);
  } catch {
    return text;
  }
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}
