import type { HttpClient } from "./client";
import { errorFromRejection, HttpError } from "./errors";
import type { RetryPolicy } from "./retry";

export interface DownloadProgress {
  receivedBytes: number;
  totalBytes: number | null;
  chunks: number;
  done: boolean;
}

export interface DownloadOptions {
  headers?: Record<string, string>;
  signal?: AbortSignal;
  timeoutMs?: number | null;
  retry?: RetryPolicy;
  onProgress?: (progress: DownloadProgress) => void;
}

export interface DownloadResult {
  status: number;
  ok: boolean;
  headers: Headers;
  bytes: Uint8Array;
  text: string;
}

export async function download(client: HttpClient, path: string, options: DownloadOptions = {}): Promise<DownloadResult> {
  const response = await client.send(
    { method: "GET", url: client.url(path), headers: options.headers ?? {} },
    { signal: options.signal, timeoutMs: options.timeoutMs, retry: options.retry, transfer: true },
  );
  const totalBytes = contentLengthOf(response);
  const onProgress = options.onProgress ?? noProgress;
  const reader = response.body?.getReader();
  const chunks: Uint8Array[] = [];
  let receivedBytes = 0;
  let chunksSeen = 0;
  try {
    if (reader === undefined) {
      onProgress({ receivedBytes: 0, totalBytes, chunks: 0, done: true });
    } else {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        chunks.push(value);
        receivedBytes += value.byteLength;
        chunksSeen += 1;
        onProgress({ receivedBytes, totalBytes, chunks: chunksSeen, done: false });
      }
      onProgress({ receivedBytes, totalBytes, chunks: chunksSeen, done: true });
    }
  } catch (cause) {
    throw errorFromRejection(cause);
  }
  const bytes = concatBytes(chunks);
  return {
    status: response.status,
    ok: response.ok,
    headers: response.headers,
    bytes,
    text: new TextDecoder().decode(bytes),
  };
}

export function byteStream(source: Iterable<Uint8Array | string>): ReadableStream<Uint8Array> {
  const encoder = new TextEncoder();
  const iterator = source[Symbol.iterator]();
  return new ReadableStream<Uint8Array>({
    pull(controller) {
      const next = iterator.next();
      if (next.done) controller.close();
      else controller.enqueue(typeof next.value === "string" ? encoder.encode(next.value) : next.value);
    },
    cancel() {
      iterator.return?.();
    },
  });
}

export interface StreamRequestOptions {
  headers?: Record<string, string>;
  signal?: AbortSignal;
  timeoutMs?: number | null;
}

export async function streamRequest<T = unknown>(
  client: HttpClient,
  method: string,
  path: string,
  source: Iterable<Uint8Array | string> | ReadableStream<Uint8Array>,
  options: StreamRequestOptions = {},
): Promise<T> {
  const body = source instanceof ReadableStream ? source : byteStream(source);
  const response = await client.send(
    { method, url: client.url(path), headers: options.headers ?? {}, body },
    { signal: options.signal, timeoutMs: options.timeoutMs, transfer: true },
  );
  return decodeJson<T>(response);
}

export async function decodeJson<T>(response: Response): Promise<T> {
  let text: string;
  try {
    text = await response.text();
  } catch (cause) {
    throw errorFromRejection(cause);
  }
  if (!response.ok) {
    throw new HttpError("http-status", `HTTP ${response.status}`, { status: response.status, body: parseMaybeJson(text) });
  }
  if (text === "") return undefined as T;
  try {
    return JSON.parse(text) as T;
  } catch {
    throw new HttpError("decode", `decode failure: ${text.slice(0, 120)}`);
  }
}

export function concatBytes(chunks: (Uint8Array | string)[]): Uint8Array {
  const encoder = new TextEncoder();
  const parts = chunks.map((chunk) => (typeof chunk === "string" ? encoder.encode(chunk) : chunk));
  let length = 0;
  for (const part of parts) length += part.byteLength;
  const out = new Uint8Array(length);
  let offset = 0;
  for (const part of parts) {
    out.set(part, offset);
    offset += part.byteLength;
  }
  return out;
}

function noProgress(): void {}

function contentLengthOf(response: Response): number | null {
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
