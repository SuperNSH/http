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

const REFUSALS = ["is not granted", "capabilities.network", "err_access_denied"];
const CANCEL_PHRASES = ["aborted by the caller", "aborted by the user", "user aborted", "aborterror", "operation was aborted"];

export function errorFromRejection(cause: unknown): HttpError {
  if (cause instanceof HttpError) return cause;
  const reason = cause as { name?: string; code?: unknown; message?: string } | null | undefined;
  const message = reason?.message ?? String(cause);
  const lowered = message.toLowerCase();
  if (reason?.code === "ERR_ACCESS_DENIED" || REFUSALS.some((phrase) => lowered.includes(phrase))) {
    return new HttpError("refused", `refused by capabilities.network: ${reason?.message ?? "not allowed"}`);
  }
  const detail = lowered.replace(/^network request failed: /, "").replace(/\.+$/, "");
  if (reason?.name === "TimeoutError" || isTimeout(detail)) {
    return new HttpError("timeout", `timed out: ${reason?.message ?? "signal"}`);
  }
  if (reason?.name === "AbortError" || isCancel(detail)) {
    return new HttpError("cancelled", `cancelled: ${reason?.message ?? "signal"}`);
  }
  return new HttpError("network", `network failure: ${message}`);
}

function isCancel(detail: string): boolean {
  return detail === "cancelled" || detail === "canceled" || CANCEL_PHRASES.some((phrase) => detail.includes(phrase));
}

function isTimeout(detail: string): boolean {
  return (
    detail === "timeout" ||
    detail.startsWith("timeout: ") ||
    detail.includes("timed out") ||
    detail.includes("etimedout") ||
    detail.includes("os error 10060") ||
    (detail.startsWith("failed to connect to ") && detail.includes(" after ") && detail.endsWith("ms"))
  );
}
