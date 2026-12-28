import type { HttpClient } from "./client";
import { errorFromRejection, HttpError } from "./errors";

export interface CacheControl {
  maxAgeMs: number | null;
  noStore: boolean;
  noCache: boolean;
  mustRevalidate: boolean;
}

export function cacheControl(headers: Headers | Record<string, string>): CacheControl {
  const raw = headers instanceof Headers ? headers.get("cache-control") : (headers["cache-control"] ?? null);
  const parsed: CacheControl = { maxAgeMs: null, noStore: false, noCache: false, mustRevalidate: false };
  if (raw === null) return parsed;
  for (const directive of raw.split(",")) {
    const [name, value] = directive.trim().split("=", 2);
    switch ((name ?? "").toLowerCase()) {
      case "no-store":
        parsed.noStore = true;
        break;
      case "no-cache":
        parsed.noCache = true;
        break;
      case "must-revalidate":
        parsed.mustRevalidate = true;
        break;
      case "max-age": {
        const seconds = Number(value);
        if (Number.isFinite(seconds) && seconds >= 0) parsed.maxAgeMs = seconds * 1000;
        break;
      }
    }
  }
  return parsed;
}

export interface EtagEntry {
  value: unknown;
  etag: string | null;
}

export class EtagStore {
  private entries = new Map<string, EtagEntry>();

  get(key: string): EtagEntry | undefined {
    return this.entries.get(key);
  }

  set(key: string, value: unknown, etag: string | null): void {
    this.entries.set(key, { value, etag });
  }

  delete(key: string): void {
    this.entries.delete(key);
  }
}

export interface EtagFetcherOptions {
  client: HttpClient;
  path: (key: string) => string;
  store?: EtagStore;
  headers?: Record<string, string>;
}

export interface EtagFetcherContext {
  key: string;
  signal?: AbortSignal;
}

export function createEtagFetcher<T>(options: EtagFetcherOptions) {
  const store = options.store ?? new EtagStore();
  return async ({ key, signal }: EtagFetcherContext): Promise<T> => {
    const entry = store.get(key);
    const headers: Record<string, string> = { ...options.headers };
    if (entry !== undefined && entry.etag !== null) headers["if-none-match"] = entry.etag;
    const response = await options.client.send(
      { method: "GET", url: options.client.url(options.path(key)), headers },
      { signal },
    );
    if (response.status === 304) {
      if (entry === undefined) {
        throw new HttpError("http-status", "HTTP 304 with nothing cached", { status: 304 });
      }
      return entry.value as T;
    }
    let text: string;
    try {
      text = await response.text();
    } catch (cause) {
      throw errorFromRejection(cause);
    }
    if (!response.ok) {
      throw new HttpError("http-status", `HTTP ${response.status}`, {
        status: response.status,
        body: text === "" ? null : text,
      });
    }
    let value: T;
    try {
      value = JSON.parse(text) as T;
    } catch {
      throw new HttpError("decode", `decode failure: ${text.slice(0, 120)}`);
    }
    if (cacheControl(response.headers).noStore) store.delete(key);
    else store.set(key, value, response.headers.get("etag"));
    return value;
  };
}
