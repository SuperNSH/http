import { platform } from "nsh";
import type { HttpClient } from "./client";
import { concatBytes, decodeJson } from "./streaming";

export interface UploadPart {
  name: string;
  value: string | Blob;
  filename?: string;
  contentType?: string;
}

export interface UploadProgress {
  phase: "encoded" | "sending" | "sent";
  sentBytes: number | null;
  totalBytes: number | null;
}

export interface UploadOptions {
  method?: string;
  headers?: Record<string, string>;
  signal?: AbortSignal;
  timeoutMs?: number | null;
  onProgress?: (progress: UploadProgress) => void;
  chunkBytes?: number;
}

export function formDataOf(parts: UploadPart[]): FormData {
  const form = new FormData();
  for (const part of parts) {
    const { name, value, filename, contentType } = part;
    if (typeof value === "string" && filename === undefined && contentType === undefined) {
      form.append(name, value);
    } else if (typeof value === "string") {
      form.append(name, new Blob([value], contentType === undefined ? undefined : { type: contentType }), filename ?? "blob");
    } else if (filename !== undefined) {
      form.append(name, value, filename);
    } else {
      form.append(name, value);
    }
  }
  return form;
}

export interface MultipartEncoding {
  contentType: string;
  boundary: string;
  bytes: Uint8Array;
}

function boundaryError(boundary: string): string | null {
  if (boundary.length === 0 || boundary.length > 70) {
    return `must be 1-70 characters, got ${boundary.length}`;
  }
  if (!/^[\x00-\x7F]+$/.test(boundary)) return "must be ASCII";
  for (let index = 0; index < boundary.length; index += 1) {
    const character = boundary[index];
    const allowed =
      /[A-Za-z0-9]/.test(character) || "'()+_,-./:=?".includes(character) || (character === " " && index + 1 !== boundary.length);
    if (!allowed) return `"${character}" is outside the RFC 2046 set`;
  }
  return null;
}

interface EncodedPart {
  name: string;
  filename: string | null;
  contentType: string | null;
  bytes: Uint8Array;
}

async function encodedPartsOf(parts: UploadPart[]): Promise<EncodedPart[]> {
  const encoder = new TextEncoder();
  return Promise.all(
    parts.map(async (part) => {
      if (typeof part.value === "string" && part.filename === undefined) {
        return { name: part.name, filename: null, contentType: null, bytes: encoder.encode(part.value) };
      }
      const filename = part.filename ?? (typeof part.value === "string" || !(part.value instanceof File) ? "blob" : part.value.name);
      const contentType =
        part.contentType ??
        (typeof part.value === "string" || part.value.type === "" ? "application/octet-stream" : part.value.type);
      const bytes = typeof part.value === "string" ? encoder.encode(part.value) : await part.value.bytes();
      return { name: part.name, filename, contentType, bytes };
    }),
  );
}

function partsContain(parts: EncodedPart[], boundary: string): boolean {
  const encoder = new TextEncoder();
  const needle = encoder.encode(boundary);
  const contains = (haystack: Uint8Array): boolean => {
    search: for (let start = 0; start + needle.length <= haystack.length; start += 1) {
      for (let offset = 0; offset < needle.length; offset += 1) {
        if (haystack[start + offset] !== needle[offset]) continue search;
      }
      return true;
    }
    return false;
  };
  return parts.some(
    (part) =>
      contains(encoder.encode(part.name)) ||
      (part.filename !== null && contains(encoder.encode(part.filename))) ||
      contains(part.bytes),
  );
}

function generateBoundary(): string {
  return `----nsh-http-${crypto.randomUUID().replace(/-/g, "")}`;
}

export async function encodeMultipart(parts: UploadPart[], boundary?: string): Promise<MultipartEncoding> {
  const generated = boundary === undefined;
  let chosen = boundary ?? generateBoundary();
  if (!generated) {
    const reason = boundaryError(chosen);
    if (reason !== null) throw new Error(`invalid multipart boundary: ${reason}`);
  }
  const encoded = await encodedPartsOf(parts);
  for (let candidate = 0; ; candidate += 1) {
    if (!partsContain(encoded, chosen)) break;
    if (!generated) throw new Error("multipart boundary collides with a part's name, filename or content");
    if (candidate + 1 >= 8) throw new Error("the boundary occurs inside a part's content after 8 candidates");
    chosen = generateBoundary();
  }
  const escape = (text: string) => text.replace(/"/g, "%22").replace(/\r/g, "%0D").replace(/\n/g, "%0A");
  const chunks: (Uint8Array | string)[] = [];
  for (const part of encoded) {
    chunks.push(`--${chosen}\r\n`);
    if (part.filename === null) {
      chunks.push(`Content-Disposition: form-data; name="${escape(part.name)}"\r\n\r\n`);
    } else {
      chunks.push(`Content-Disposition: form-data; name="${escape(part.name)}"; filename="${escape(part.filename)}"\r\n`);
      chunks.push(`Content-Type: ${part.contentType}\r\n\r\n`);
    }
    chunks.push(part.bytes);
    chunks.push("\r\n");
  }
  chunks.push(`--${chosen}--\r\n`);
  return { contentType: `multipart/form-data; boundary=${chosen}`, boundary: chosen, bytes: concatBytes(chunks) };
}

export async function uploadBytes<T = unknown>(
  client: HttpClient,
  path: string,
  encoding: MultipartEncoding,
  options: UploadOptions = {},
): Promise<T> {
  const total = encoding.bytes.byteLength;
  const replayBody = chunked(options) ? () => countedChunks(encoding.bytes, options) : undefined;
  const body = replayBody?.() ?? encoding.bytes;
  const headers = { "content-type": encoding.contentType };
  return uploadBody<T>(client, path, body, headers, total, options, replayBody);
}

export async function uploadMultipart<T = unknown>(
  client: HttpClient,
  path: string,
  parts: UploadPart[],
  options: UploadOptions = {},
): Promise<T> {
  if (chunked(options)) return uploadBytes<T>(client, path, await encodeMultipart(parts), options);
  return uploadBody<T>(client, path, formDataOf(parts), {}, null, options);
}

function chunked(options: UploadOptions): boolean {
  return (options.chunkBytes ?? 0) >= 1 && platform.os !== "web";
}

function countedChunks(bytes: Uint8Array, options: UploadOptions): ReadableStream<Uint8Array> {
  const size = Math.floor(options.chunkBytes!);
  const onProgress = options.onProgress ?? noProgress;
  let offset = 0;
  return new ReadableStream<Uint8Array>(
    {
      pull(controller) {
        if (offset > 0) onProgress({ phase: "sending", sentBytes: offset, totalBytes: bytes.byteLength });
        if (offset >= bytes.byteLength) {
          controller.close();
          return;
        }
        const chunk = bytes.slice(offset, offset + size);
        offset += chunk.byteLength;
        controller.enqueue(chunk);
      },
    },
    { highWaterMark: 0 },
  );
}

async function uploadBody<T>(
  client: HttpClient,
  path: string,
  body: BodyInit,
  headers: Record<string, string>,
  encodedBytes: number | null,
  options: UploadOptions,
  replayBody?: () => BodyInit,
): Promise<T> {
  const onProgress = options.onProgress ?? noProgress;
  onProgress({ phase: "encoded", sentBytes: encodedBytes, totalBytes: encodedBytes });
  const response = await client.send(
    { method: options.method ?? "POST", url: client.url(path), headers: { ...headers, ...options.headers }, body },
    { signal: options.signal, timeoutMs: options.timeoutMs, transfer: true, replayBody },
  );
  if (response.ok) onProgress({ phase: "sent", sentBytes: encodedBytes, totalBytes: encodedBytes });
  return decodeJson<T>(response);
}

function noProgress(): void {}
