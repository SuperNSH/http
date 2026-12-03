export type HttpErrorKind = "network" | "timeout" | "cancelled" | "refused" | "http-status" | "decode";

export class HttpError extends Error {
  readonly kind: HttpErrorKind;
  readonly status: number | null;
  readonly body: unknown;

  constructor(kind: HttpErrorKind, message: string, details?: { status?: number; body?: unknown }) {
    super(message);
    this.kind = kind;
    this.status = details?.status ?? null;
    this.body = details?.body ?? null;
  }
}

export function errorFromRejection(cause: unknown): HttpError {
  const reason = cause as { name?: string; code?: unknown; message?: string } | null | undefined;
  if (reason?.code === "ERR_ACCESS_DENIED") {
    return new HttpError("refused", `refused by capabilities.network: ${reason?.message ?? "not allowed"}`);
  }
  if (reason?.name === "TimeoutError") {
    return new HttpError("timeout", `timed out: ${reason?.message ?? "signal"}`);
  }
  if (reason?.name === "AbortError") {
    return new HttpError("cancelled", `cancelled: ${reason?.message ?? "signal"}`);
  }
  return new HttpError("network", `network failure: ${reason?.message ?? String(cause)}`);
}
