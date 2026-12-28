import { platform } from "nsh";
import type { TokenProvider } from "./auth";
import { errorFromRejection, HttpError } from "./errors";
import type { Transport } from "./mock";
import { composeMiddleware, type HttpRequest, type Middleware } from "./middleware";
import type { Observer } from "./monitor";
import { policedFetch } from "./policy";
import { defaultRetry, isRetryableStatus, retriesMethod, retryAfterMs, retryWaitMs, type RetryPolicy } from "./retry";
import { abortable, pause } from "./wait";

export const DEFAULT_TIMEOUT_MS = 300_000;
const REFRESH_TIMEOUT_MS = 60_000;

const textEncoder = new TextEncoder();
const NULL_BODY_STATUSES = new Set([101, 103, 204, 205, 304]);
let nextEventId = 1;

export interface ClientOptions {
  baseUrl?: string;
  headers?: Record<string, string>;
  timeoutMs?: number | null;
  retry?: RetryPolicy;
  middleware?: Middleware[];
  tokenProvider?: TokenProvider;
  observe?: Observer;
  transport?: Transport;
  initiator?: string;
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
  initiator?: string;
}

export interface SendOptions {
  signal?: AbortSignal;
  timeoutMs?: number | null;
  retry?: RetryPolicy;
  initiator?: string;
  transfer?: boolean;
  replayBody?: () => BodyInit;
}

interface Attempt {
  request: HttpRequest;
  initiator: string | null;
  startedAtMs: number;
  started: number;
  requestBytes: number | null;
}

export class HttpClient {
  readonly baseUrl: string;

  private readonly headers: Record<string, string>;
  private readonly timeoutMs: number | null;
  private readonly appTimeoutMs: number | null;
  private readonly retry: RetryPolicy;
  private readonly initiator: string | null;
  private readonly tokenProvider: TokenProvider | undefined;
  private readonly observe: Observer | undefined;
  private readonly composed: (request: HttpRequest) => Promise<Response>;
  private refreshing: Promise<void> | null = null;
  private refreshes = 0;
  private latestToken: string | null = null;

  constructor(options: ClientOptions) {
    this.baseUrl = options.baseUrl ?? "";
    this.headers = options.headers ?? {};
    this.timeoutMs = options.timeoutMs === undefined ? DEFAULT_TIMEOUT_MS : options.timeoutMs;
    this.appTimeoutMs = options.timeoutMs ?? null;
    this.retry = options.retry ?? defaultRetry;
    this.initiator = options.initiator ?? null;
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
        const value = String(params[name]);
        if (value === "." || value === "..") {
          throw new HttpError("network", `the path parameter {${name}} cannot be "." or ".."`);
        }
        return encodeURIComponent(value);
      });
    }
    const joined = /^[a-z][a-z0-9+.-]*:\/\//i.test(expanded)
      ? expanded
      : `${this.baseUrl.replace(/\/+$/, "")}/${expanded.replace(/^\/+/, "")}`;
    const query = options?.query === undefined ? "" : encodeQuery(options.query);
    return query === "" ? joined : `${joined}${joined.includes("?") ? "&" : "?"}${query}`;
  }

  get<T>(path: string, options?: RequestOptions): Promise<T> {
    return this.decode<T>("GET", path, options);
  }

  post<T>(path: string, options?: RequestOptions): Promise<T> {
    return this.decode<T>("POST", path, options);
  }

  put<T>(path: string, options?: RequestOptions): Promise<T> {
    return this.decode<T>("PUT", path, options);
  }

  patch<T>(path: string, options?: RequestOptions): Promise<T> {
    return this.decode<T>("PATCH", path, options);
  }

  delete<T>(path: string, options?: RequestOptions): Promise<T> {
    return this.decode<T>("DELETE", path, options);
  }

  send(
    request: { method: string; url: string; headers?: Record<string, string>; body?: BodyInit | null },
    options: SendOptions = {},
  ): Promise<Response> {
    const scheme = /^[a-z][a-z0-9+.-]*:/i;
    const url = scheme.test(this.baseUrl) && !scheme.test(request.url) ? this.url(request.url) : request.url;
    return this.execute(
      { method: request.method, url, headers: request.headers ?? {}, body: request.body ?? null },
      options,
      true,
    ).then(({ response }) => response);
  }

  private request(method: string, path: string, options: RequestOptions): HttpRequest {
    let body = options.body ?? null;
    const headers: Record<string, string> = {};
    if (options.json !== undefined) {
      body = JSON.stringify(options.json);
      headers["content-type"] = "application/json";
    }
    return {
      method,
      url: this.url(path, options),
      headers: mergeHeaders(headers, options.headers ?? {}),
      body,
    };
  }

  private async decode<T>(method: string, path: string, options: RequestOptions = {}): Promise<T> {
    const { response, value } = await this.execute(this.request(method, path, options), options, false);
    if (response.status === 204) return undefined as T;
    return value as T;
  }

  private async execute(
    request: HttpRequest,
    call: SendOptions,
    stream: boolean,
  ): Promise<{ response: Response; value: unknown }> {
    const policy = call.retry ?? this.retry;
    const replayable = call.replayBody !== undefined || !(request.body instanceof ReadableStream);
    const canRetry = replayable && retriesMethod(policy, request.method);
    const defaultTimeout = call.transfer ? this.appTimeoutMs : this.timeoutMs;
    const timeout = call.timeoutMs === undefined ? defaultTimeout : call.timeoutMs;
    const initiator = call.initiator ?? this.initiator;
    const requestBytes = requestBytesOf(request.body);
    let attempt = 0;
    let replayToken: string | null = null;
    let refreshed = false;
    let bodySent = false;
    const retries = (error: HttpError): boolean =>
      canRetry && attempt < policy.maxRetries && (error.kind === "network" || error.kind === "timeout");
    const backOff = async (ms: number): Promise<void> => {
      try {
        await pause(ms, call.signal);
      } catch (cause) {
        throw this.classify(cause, call.signal);
      }
      attempt += 1;
    };
    for (;;) {
      const headers = mergeHeaders(this.headers, request.headers);
      const refreshesSeen = this.refreshes;
      const signal = composeSignal(call.signal, timeout);
      let authorized = false;
      if (this.tokenProvider !== undefined && !hasHeader(headers, "authorization")) {
        authorized = true;
        const tokenSignal = call.transfer ? composeSignal(call.signal, timeout ?? this.timeoutMs) : signal;
        let token: string | null;
        try {
          token = replayToken ?? (await abortable(Promise.resolve(this.tokenProvider.token()), tokenSignal));
        } catch (cause) {
          const error = this.classify(cause, call.signal);
          if (!retries(error)) throw error;
          await backOff(retryWaitMs(policy, attempt, null));
          continue;
        }
        if (token !== null) headers.authorization = `Bearer ${token}`;
      }
      const body = bodySent && call.replayBody !== undefined ? call.replayBody() : request.body;
      bodySent = true;
      const current: Attempt = {
        request: { ...request, body, headers, signal },
        initiator,
        startedAtMs: Date.now(),
        started: performance.now(),
        requestBytes,
      };
      let response: Response;
      try {
        response = await abortable(this.composed(current.request), signal);
      } catch (cause) {
        const error = this.classify(cause, call.signal);
        this.emit(current, { status: null, ttfbMs: null, responseBytes: null, error: error.message });
        if (!retries(error)) throw error;
        await backOff(retryWaitMs(policy, attempt, null));
        continue;
      }
      const ttfbMs = elapsedMs(current);
      const status = response.status;
      const statusError = response.ok || status === 304 ? null : `HTTP ${status}`;
      const replaying = status === 401 && authorized && !refreshed && replayable;
      const retrying = !replaying && canRetry && attempt < policy.maxRetries && isRetryableStatus(status);
      if (replaying || (stream && retrying)) {
        this.emit(current, { status, ttfbMs, responseBytes: contentLength(response), error: statusError });
        const wait = retryWaitMs(policy, attempt, retryAfterMs(response.headers.get("retry-after"), Date.now()));
        await discard(response);
        if (replaying) {
          refreshed = true;
          if (refreshesSeen === this.refreshes) await this.awaitRefresh(timeout, call.signal);
          replayToken = this.latestToken;
          attempt = 0;
        } else {
          await backOff(wait);
        }
        continue;
      }
      if (stream) {
        return { response: this.observed(response, current, ttfbMs, statusError, call.signal), value: undefined };
      }
      let text: string;
      try {
        text = await abortable(response.text(), signal);
      } catch (cause) {
        const error = this.classify(cause, call.signal);
        this.emit(current, { status, ttfbMs, responseBytes: null, error: error.message });
        if (!retries(error)) throw error;
        await backOff(retryWaitMs(policy, attempt, null));
        continue;
      }
      let value: unknown = undefined;
      let failure: string | null = null;
      if (response.ok) {
        try {
          value = text === "" ? undefined : JSON.parse(text);
        } catch {
          failure = `decode failure: ${text.slice(0, 120)}`;
        }
      } else {
        failure = `HTTP ${status}`;
      }
      this.emit(current, {
        status,
        ttfbMs,
        responseBytes: contentLength(response) ?? byteLengthOf(text),
        error: status === 304 ? null : failure,
      });
      if (retrying) {
        await backOff(retryWaitMs(policy, attempt, retryAfterMs(response.headers.get("retry-after"), Date.now())));
        continue;
      }
      if (failure !== null) {
        throw response.ok
          ? new HttpError("decode", failure)
          : new HttpError("http-status", failure, { status, body: parseMaybeJson(text) });
      }
      return { response, value };
    }
  }

  private classify(cause: unknown, caller: AbortSignal | undefined): HttpError {
    if (caller?.aborted) {
      const message = (cause as { message?: string } | null | undefined)?.message ?? String(cause);
      return new HttpError("cancelled", `cancelled: ${message}`);
    }
    return errorFromRejection(cause);
  }

  private async awaitRefresh(timeout: number | null | undefined, caller: AbortSignal | undefined): Promise<void> {
    const flight = (this.refreshing ??= this.startRefresh());
    try {
      await abortable(flight, composeSignal(caller, timeout));
    } catch (cause) {
      throw this.classify(cause, caller);
    }
  }

  private startRefresh(): Promise<void> {
    const answer = Promise.resolve().then(() => this.tokenProvider!.refresh());
    const flight = abortable(answer, AbortSignal.timeout(REFRESH_TIMEOUT_MS)).then(
      (token) => {
        this.refreshing = null;
        this.refreshes += 1;
        this.latestToken = typeof token === "string" ? token : null;
      },
      (cause) => {
        this.refreshing = null;
        throw cause;
      },
    );
    flight.catch(() => {});
    return flight;
  }

  private observed(
    response: Response,
    attempt: Attempt,
    ttfbMs: number,
    statusError: string | null,
    caller: AbortSignal | undefined,
  ): Response {
    if (this.observe === undefined) return response;
    const status = response.status;
    const body = response.body;
    const endless = (response.headers.get("content-type") ?? "").includes("text/event-stream");
    if (body === null || endless || statusError !== null || status < 200 || status > 599 || NULL_BODY_STATUSES.has(status)) {
      this.emit(attempt, { status, ttfbMs, responseBytes: contentLength(response), error: statusError });
      return response;
    }
    const reader = body.getReader();
    let received = 0;
    let finished = false;
    const finish = (error: string | null): void => {
      if (finished) return;
      finished = true;
      this.emit(attempt, { status, ttfbMs, responseBytes: received, error });
    };
    const counted = new ReadableStream<Uint8Array>({
      pull: async (controller) => {
        try {
          const next = await reader.read();
          if (next.done) {
            finish(null);
            controller.close();
            return;
          }
          received += next.value.byteLength;
          controller.enqueue(next.value);
        } catch (cause) {
          finish(this.classify(cause, caller).message);
          controller.error(cause);
        }
      },
      cancel: (reason) => {
        finish(null);
        return reader.cancel(reason);
      },
    });
    const wrapped = new Response(counted, { status, statusText: response.statusText, headers: response.headers });
    Object.defineProperty(wrapped, "url", { value: response.url, configurable: true });
    return wrapped;
  }

  private emit(
    attempt: Attempt,
    values: { status: number | null; ttfbMs: number | null; responseBytes: number | null; error: string | null },
  ): void {
    if (this.observe === undefined) return;
    const { request } = attempt;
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
      startedAtMs: attempt.startedAtMs,
      durationMs: elapsedMs(attempt),
      ttfbMs: values.ttfbMs,
      requestBytes: attempt.requestBytes,
      responseBytes: values.responseBytes,
      error: values.error,
      initiator: attempt.initiator,
    });
    nextEventId += 1;
  }
}

const fetchTransport: Transport = async (request) => {
  const init: RequestInit = {
    method: request.method,
    headers: request.headers,
    body: request.body ?? null,
    signal: request.signal,
  };
  const web = platform.os === "web";
  if (request.body instanceof ReadableStream) {
    if (web) init.body = await new Response(request.body).arrayBuffer();
    else init.duplex = "half";
  }
  return web ? policedFetch(request.url, init) : fetch(request.url, init);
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

function elapsedMs(attempt: Attempt): number {
  return Math.round(performance.now() - attempt.started);
}

function mergeHeaders(base: Record<string, string>, extra: Record<string, string>): Record<string, string> {
  const merged = { ...base };
  for (const [name, value] of Object.entries(extra)) {
    const lower = name.toLowerCase();
    for (const existing of Object.keys(merged)) {
      if (existing.toLowerCase() === lower) delete merged[existing];
    }
    merged[name] = value;
  }
  return merged;
}

function hasHeader(headers: Record<string, string>, name: string): boolean {
  return Object.keys(headers).some((candidate) => candidate.toLowerCase() === name);
}

async function discard(response: Response): Promise<void> {
  try {
    await response.body?.cancel();
  } catch {
  }
}
