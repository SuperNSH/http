export interface NetworkEvent {
  id: string;
  method: string;
  url: string;
  host: string;
  path: string;
  status: number | null;
  startedAtMs: number;
  durationMs: number;
  ttfbMs: number | null;
  requestBytes: number | null;
  responseBytes: number | null;
  error: string | null;
  initiator: string | null;
}

export type Observer = (event: NetworkEvent) => void;

export const REDACTED = "[redacted]";

export const DEFAULT_CAPACITY = 200;

export interface MonitorOptions {
  capacity?: number;
  redact?: boolean;
  sampleRate?: number;
  random?: () => number;
}

export interface Aggregate {
  count: number;
  errorRate: number;
  p50Ms: number;
  p95Ms: number;
}

export class Monitor {
  readonly capacity: number;

  private readonly redact: boolean;
  private readonly sampleRate: number | undefined;
  private readonly random: () => number;
  private buffer: NetworkEvent[] = [];

  constructor(options: MonitorOptions = {}) {
    this.capacity = Math.max(1, Math.floor(options.capacity ?? DEFAULT_CAPACITY));
    this.redact = options.redact ?? true;
    this.sampleRate = options.sampleRate;
    this.random = options.random ?? Math.random;
  }

  readonly record = (event: NetworkEvent): void => {
    if (this.sampleRate !== undefined && !(this.random() < this.sampleRate)) return;
    let kept = event;
    if (this.redact) {
      const freeText = (text: string | null): string | null => (text === null ? null : maskSecretHeaders(maskQuery(text)));
      kept = {
        ...event,
        url: maskSecretHeaders(maskQuery(event.url)),
        path: maskQuery(event.path),
        error: freeText(event.error),
        initiator: freeText(event.initiator),
      };
    }
    this.buffer.push(kept);
    if (this.buffer.length > this.capacity) this.buffer = this.buffer.slice(-this.capacity);
  };

  events(): NetworkEvent[] {
    return [...this.buffer];
  }

  byHost(): Record<string, Aggregate> {
    return aggregateBy(this.buffer, (event) => event.host);
  }

  byPath(): Record<string, Aggregate> {
    return aggregateBy(this.buffer, (event) => event.path.split("?")[0]);
  }

  clear(): void {
    this.buffer = [];
  }
}

function aggregateBy(events: NetworkEvent[], keyOf: (event: NetworkEvent) => string): Record<string, Aggregate> {
  const groups: Record<string, NetworkEvent[]> = {};
  for (const event of events) (groups[keyOf(event)] ??= []).push(event);
  const result: Record<string, Aggregate> = {};
  for (const [key, group] of Object.entries(groups)) {
    const errors = group.filter((event) => event.error !== null).length;
    const durations = group.map((event) => event.durationMs).sort((a, b) => a - b);
    result[key] = {
      count: group.length,
      errorRate: errors / group.length,
      p50Ms: percentile(durations, 0.5),
      p95Ms: percentile(durations, 0.95),
    };
  }
  return result;
}

function percentile(sorted: number[], fraction: number): number {
  const rank = Math.ceil(fraction * sorted.length);
  return sorted[Math.min(sorted.length - 1, Math.max(0, rank - 1))];
}

const SECRET_QUERY_KEYS = [
  "token",
  "accesstoken",
  "refreshtoken",
  "idtoken",
  "authtoken",
  "auth",
  "authorization",
  "apikey",
  "key",
  "secret",
  "clientsecret",
  "password",
  "passwd",
  "pwd",
  "session",
  "sessionid",
  "jwt",
  "signature",
  "sig",
  "credential",
  "privatekey",
];

const SECRET_HEADER_NAMES = [
  "authorization",
  "proxy-authorization",
  "cookie",
  "set-cookie",
  "api-key",
  "x-api-key",
  "auth-token",
  "x-auth-token",
  "access-token",
  "x-access-token",
  "csrf-token",
  "x-csrf-token",
  "refresh-token",
  "id-token",
  "session-token",
  "x-session-token",
  "token",
  "password",
  "secret",
];

function normalizeName(name: string): string {
  return name.toLowerCase().replace(/[-_]/g, "");
}

export function isSecretName(name: string): boolean {
  const normalized = normalizeName(name);
  return SECRET_QUERY_KEYS.includes(normalized) || SECRET_HEADER_NAMES.includes(normalized);
}

const SECRET_HEADER_NAMES_NORMALIZED = SECRET_HEADER_NAMES.map(normalizeName);

function isSecretHeaderName(name: string): boolean {
  return SECRET_HEADER_NAMES_NORMALIZED.includes(normalizeName(name));
}

function maskQuery(text: string): string {
  const queryAt = text.indexOf("?");
  if (queryAt === -1) return text;
  const head = text.slice(0, queryAt + 1);
  const rest = text.slice(queryAt + 1);
  const fragmentAt = rest.indexOf("#");
  const query = fragmentAt === -1 ? rest : rest.slice(0, fragmentAt);
  const fragment = fragmentAt === -1 ? "" : rest.slice(fragmentAt);
  const pairs = query.split("&").map((pair) => {
    const valueAt = pair.indexOf("=");
    if (valueAt === -1) return pair;
    const name = pair.slice(0, valueAt);
    let decoded = name;
    try {
      decoded = decodeURIComponent(name);
    } catch {
    }
    return SECRET_QUERY_KEYS.includes(normalizeName(decoded)) ? `${name}=${REDACTED}` : pair;
  });
  return head + pairs.join("&") + fragment;
}

const HEADER_VALUE_STOPS = new Set(["\n", "\r", '"', "'", "`", ",", ";", "&"]);

function maskSecretHeaders(text: string): string {
  const lower = text.replace(/[A-Z]/g, (c) => c.toLowerCase());
  const isNameChar = (at: number): boolean => /[a-z0-9_-]/.test(lower[at] ?? "");
  const spans: [number, number][] = [];
  for (const name of SECRET_HEADER_NAMES) {
    let from = 0;
    for (;;) {
      const start = lower.indexOf(name, from);
      if (start === -1) break;
      from = start + name.length;
      const end = start + name.length;
      if ((start > 0 && isNameChar(start - 1)) || (end < lower.length && isNameChar(end))) continue;
      let cursor = end;
      const quotedName = lower[cursor] === '"' || lower[cursor] === "'";
      if (quotedName) cursor += 1;
      while (lower[cursor] === " " || lower[cursor] === "\t") cursor += 1;
      const separator = lower[cursor];
      const separates = separator === ":" || separator === "=" || (quotedName && separator === ",");
      if (!separates) continue;
      cursor += 1;
      while (lower[cursor] === " " || lower[cursor] === "\t") cursor += 1;
      const opener = lower[cursor];
      const hasOpener = opener === '"' || opener === "'" || opener === "`";
      if (hasOpener) cursor += 1;
      const value = cursor;
      while (lower[cursor] !== undefined && !HEADER_VALUE_STOPS.has(lower[cursor])) cursor += 1;
      if (hasOpener) {
        const closing = lower.indexOf(opener, value);
        if (closing !== -1) cursor = closing;
      }
      if (cursor > value) spans.push([value, cursor]);
    }
  }
  spans.sort((a, b) => a[0] - b[0]);
  const merged: [number, number][] = [];
  for (const [start, end] of spans) {
    const last = merged[merged.length - 1];
    if (last !== undefined && start <= last[1]) last[1] = Math.max(last[1], end);
    else merged.push([start, end]);
  }
  let out = text;
  for (let i = merged.length - 1; i >= 0; i -= 1) {
    const [start, end] = merged[i];
    out = out.slice(0, start) + REDACTED + out.slice(end);
  }
  return out;
}

export function redactUrl(url: string): string {
  return maskSecretHeaders(maskQuery(url));
}

export function redactPath(path: string): string {
  return maskQuery(path);
}

export function redactHeaders(headers: Record<string, string>): Record<string, string> {
  return Object.fromEntries(
    Object.entries(headers).map(([name, value]) => [name, isSecretHeaderName(name) ? REDACTED : value]),
  );
}

export interface InstrumentedFetchOptions {
  onEvent: Observer;
  initiator?: string | null;
  fetch?: typeof fetch;
}

export function instrumentedFetch(options: InstrumentedFetchOptions): typeof fetch {
  const base = options.fetch ?? fetch;
  const textEncoder = new TextEncoder();
  return async (input, init) => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    const method = init?.method ?? (typeof input === "object" && input !== null && "method" in input ? input.method : "GET");
    const body = init?.body;
    const requestBytes =
      typeof body === "string"
        ? textEncoder.encode(body).length
        : body instanceof ArrayBuffer
          ? body.byteLength
          : ArrayBuffer.isView(body)
            ? body.byteLength
            : null;
    const started = performance.now();
    const startedAtMs = Date.now();
    let response: Response;
    try {
      response = await base(input, init);
    } catch (cause) {
      options.onEvent({
        id: nextId(),
        method,
        url,
        host: hostOf(url),
        path: pathOf(url),
        status: null,
        startedAtMs,
        durationMs: Math.round(performance.now() - started),
        ttfbMs: null,
        requestBytes,
        responseBytes: null,
        error: (cause as { message?: string } | null)?.message ?? String(cause),
        initiator: options.initiator ?? null,
      });
      throw cause;
    }
    const ttfbMs = Math.round(performance.now() - started);
    const lengthHeader = response.headers.get("content-length");
    const length = lengthHeader === null ? NaN : Number(lengthHeader);
    const responseBytes = Number.isInteger(length) && length >= 0 ? length : null;
    options.onEvent({
      id: nextId(),
      method,
      url,
      host: hostOf(url),
      path: pathOf(url),
      status: response.status,
      startedAtMs,
      durationMs: ttfbMs,
      ttfbMs,
      requestBytes,
      responseBytes,
      error: response.ok ? null : `HTTP ${response.status}`,
      initiator: options.initiator ?? null,
    });
    return response;
  };
}

let nextEventId = 1;
function nextId(): string {
  return `fetch-${nextEventId++}`;
}

function hostOf(url: string): string {
  try {
    return new URL(url).hostname;
  } catch {
    return "";
  }
}

function pathOf(url: string): string {
  try {
    const parsed = new URL(url);
    return `${parsed.pathname}${parsed.search}`;
  } catch {
    return url;
  }
}
