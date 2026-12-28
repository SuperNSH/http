import type { HttpClient } from "./client";
import { errorFromRejection, HttpError } from "./errors";
import { noRetries, retryDelayMs, type RetryPolicy } from "./retry";
import { pause } from "./wait";

const DEFAULT_IDLE_TIMEOUT_MS = 45_000;
const LONGEST_TIMER_MS = 2_147_483_647;

export interface SseEvent {
  id: string | null;
  event: string;
  data: string;
}

export type SseReconnect = RetryPolicy;

const defaultReconnect: RetryPolicy = {
  maxRetries: Number.POSITIVE_INFINITY,
  delayMs: 1000,
  exponentialBackoff: true,
  maxDelayMs: 30_000,
  jitter: 0.1,
};

export interface SseOptions {
  headers?: Record<string, string>;
  signal?: AbortSignal;
  reconnect?: RetryPolicy;
  idleTimeoutMs?: number;
  onOpen?: (connection: SseConnection) => void;
  onError?: (error: HttpError) => void;
  onRetry?: (retryMs: number) => void;
}

export interface SseConnection {
  lastEventId(): string | null;
  close(): void;
}

export function connectEventSource(
  client: HttpClient,
  path: string,
  onEvent: (event: SseEvent) => void,
  options: SseOptions = {},
): SseConnection {
  const url = client.url(path);
  const policy = options.reconnect ?? defaultReconnect;
  let closed = options.signal?.aborted ?? false;
  let lastEventId: string | null = null;
  let retryOverrideMs: number | null = null;
  let attempt = 0;
  const internal = new AbortController();
  const composed =
    options.signal === undefined ? internal.signal : AbortSignal.any([options.signal, internal.signal]);
  options.signal?.addEventListener("abort", () => {
    closed = true;
  }, { once: true });

  const idleTimeoutMs = options.idleTimeoutMs ?? DEFAULT_IDLE_TIMEOUT_MS;

  const discardBody = async (response: Response): Promise<void> => {
    try {
      await response.body?.cancel();
    } catch {
    }
  };

  const consume = async (response: Response, signal: AbortSignal, heard: () => void): Promise<void> => {
    const reader = response.body?.getReader();
    if (reader === undefined) return;
    const stop = (): void => {
      reader.cancel().catch(() => {});
    };
    signal.addEventListener("abort", stop, { once: true });
    const parser = new SseParser(lastEventId);
    try {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        heard();
        for (const event of parser.push(value)) {
          lastEventId = parser.lastEventId;
          if (closed) return;
          onEvent(event);
        }
        lastEventId = parser.lastEventId;
        if (parser.retryMs !== null && parser.retryMs !== retryOverrideMs) {
          retryOverrideMs = parser.retryMs;
          options.onRetry?.(parser.retryMs);
        }
      }
      for (const event of parser.end()) onEvent(event);
    } finally {
      lastEventId = parser.lastEventId;
      signal.removeEventListener("abort", stop);
      stop();
    }
  };

  const connect = async (): Promise<boolean> => {
    const headers: Record<string, string> = { accept: "text/event-stream", ...options.headers };
    if (lastEventId !== null && lastEventId !== "") headers["last-event-id"] = lastEventId;
    const watchdog = new AbortController();
    const signal = AbortSignal.any([composed, watchdog.signal]);
    let idle = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const heard = (): void => {
      clearTimeout(timer);
      if (!(idleTimeoutMs > 0) || idleTimeoutMs === Number.POSITIVE_INFINITY) return;
      timer = setTimeout(() => {
        idle = true;
        watchdog.abort();
      }, Math.min(idleTimeoutMs, LONGEST_TIMER_MS));
    };
    const silent = (): HttpError => new HttpError("timeout", `timed out: the event stream sent nothing for ${idleTimeoutMs} ms`);
    try {
      heard();
      const response = await client.send({ method: "GET", url, headers }, { signal, timeoutMs: null, retry: noRetries });
      if (closed) return false;
      if (!response.ok) {
        await discardBody(response);
        options.onError?.(new HttpError("http-status", `HTTP ${response.status}`, { status: response.status }));
        return false;
      }
      const contentType = response.headers.get("content-type") ?? "";
      if (!contentType.includes("text/event-stream")) {
        await discardBody(response);
        options.onError?.(
          new HttpError("network", `the SSE connect answered ${response.status} without a text/event-stream body`),
        );
        return false;
      }
      attempt = 0;
      options.onOpen?.(handle);
      heard();
      await consume(response, signal, heard);
      if (idle) throw silent();
    } catch (cause) {
      throw idle ? silent() : cause;
    } finally {
      clearTimeout(timer);
    }
    return true;
  };

  const run = async (): Promise<void> => {
    while (!closed) {
      try {
        if (!(await connect())) return;
      } catch (cause) {
        if (closed) return;
        const error = errorFromRejection(cause);
        options.onError?.(error);
        if (error.kind === "refused") return;
        attempt += 1;
        if (attempt >= policy.maxRetries) {
          options.onError?.(new HttpError("network", `gave up after ${attempt} failed connections`));
          return;
        }
      }
      if (closed) return;
      try {
        await pause(retryOverrideMs ?? retryDelayMs(policy, attempt), composed);
      } catch {
        return;
      }
    }
  };

  const handle: SseConnection = {
    lastEventId: () => lastEventId,
    close(): void {
      closed = true;
      internal.abort();
    },
  };
  void run();
  return handle;
}

class SseParser {
  lastEventId: string | null;
  retryMs: number | null = null;
  private pendingId: string | null;
  private buffer = "";
  private data = "";
  private eventType = "message";
  private decoder = new TextDecoder();
  private started = false;

  constructor(lastEventId: string | null) {
    this.lastEventId = lastEventId;
    this.pendingId = lastEventId;
  }

  push(chunk: Uint8Array): SseEvent[] {
    let text = this.decoder.decode(chunk, { stream: true });
    if (!this.started) {
      this.started = true;
      if (text.startsWith("\uFEFF")) text = text.slice(1);
    }
    this.buffer += text;
    const events: SseEvent[] = [];
    for (const line of this.takeLines(false)) {
      const event = this.line(line);
      if (event !== null) events.push(event);
    }
    return events;
  }

  end(): SseEvent[] {
    this.buffer += this.decoder.decode();
    const events: SseEvent[] = [];
    for (const line of this.takeLines(true)) {
      const event = this.line(line);
      if (event !== null) events.push(event);
    }
    this.data = "";
    this.eventType = "message";
    return events;
  }

  private takeLines(final: boolean): string[] {
    const lines: string[] = [];
    for (;;) {
      const lf = this.buffer.indexOf("\n");
      const cr = this.buffer.indexOf("\r");
      if (lf < 0 && cr < 0) break;
      let index: number;
      let skip: number;
      if (lf >= 0 && (cr < 0 || lf < cr)) {
        index = lf;
        skip = 1;
      } else if (cr === this.buffer.length - 1 && !final) {
        break;
      } else {
        index = cr;
        skip = this.buffer.charCodeAt(cr + 1) === 10 ? 2 : 1;
      }
      lines.push(this.buffer.slice(0, index));
      this.buffer = this.buffer.slice(index + skip);
    }
    if (final && this.buffer !== "") {
      lines.push(this.buffer);
      this.buffer = "";
    }
    return lines;
  }

  private line(line: string): SseEvent | null {
    if (line === "") return this.dispatch();
    if (line.startsWith(":")) return null;
    const colon = line.indexOf(":");
    const field = colon < 0 ? line : line.slice(0, colon);
    let value = colon < 0 ? "" : line.slice(colon + 1);
    if (value.startsWith(" ")) value = value.slice(1);
    switch (field) {
      case "data":
        this.data += `${value}\n`;
        return null;
      case "event":
        this.eventType = value;
        return null;
      case "id":
        if (!value.includes("\0")) this.pendingId = value;
        return null;
      case "retry": {
        const ms = Number(value);
        if (/^\d+$/.test(value) && Number.isFinite(ms) && ms <= U64_MAX_MS) this.retryMs = ms;
        return null;
      }
      default:
        return null;
    }
  }

  private dispatch(): SseEvent | null {
    this.lastEventId = this.pendingId;
    if (this.data === "") {
      this.eventType = "message";
      return null;
    }
    const event: SseEvent = {
      id: this.lastEventId,
      event: this.eventType === "" ? "message" : this.eventType,
      data: this.data.slice(0, -1),
    };
    this.data = "";
    this.eventType = "message";
    return event;
  }
}

const U64_MAX_MS = 18_446_744_073_709_551_615;
