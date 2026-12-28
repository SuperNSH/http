export interface RetryPolicy {
  maxRetries: number;
  delayMs?: number;
  exponentialBackoff?: boolean;
  maxDelayMs?: number;
  jitter?: number;
  random?: () => number;
  forAllMethods?: boolean;
}

export const noRetries: RetryPolicy = { maxRetries: 0 };

export const defaultRetry: RetryPolicy = { maxRetries: 2, delayMs: 250, exponentialBackoff: true, maxDelayMs: 4_000, jitter: 0.25 };

const IDEMPOTENT = new Set(["GET", "HEAD", "OPTIONS", "PUT", "DELETE", "TRACE"]);
const RETRYABLE_STATUSES = new Set([408, 429, 500, 502, 503, 504]);

export function retriesMethod(policy: RetryPolicy, method: string): boolean {
  return policy.forAllMethods === true || IDEMPOTENT.has(method.toUpperCase());
}

export function isRetryableStatus(status: number): boolean {
  return RETRYABLE_STATUSES.has(status);
}

export function retryDelayMs(policy: RetryPolicy, attempt: number): number {
  const base = policy.delayMs ?? 1000;
  let delay = policy.exponentialBackoff
    ? Math.min(base * 2 ** Math.min(attempt, 30), policy.maxDelayMs ?? 30_000)
    : base;
  const jitter = policy.jitter ?? 0.1;
  if (jitter > 0) delay += delay * jitter * ((policy.random ?? Math.random)() * 2 - 1);
  return delay;
}

export function retryWaitMs(policy: RetryPolicy, attempt: number, retryAfter: number | null): number {
  if (retryAfter !== null) return Math.min(retryAfter, policy.maxDelayMs ?? 30_000);
  return retryDelayMs(policy, attempt);
}

export function retryAfterMs(header: string | null, now: number): number | null {
  if (header === null) return null;
  const seconds = /^\s*(\d+)\s*$/.exec(header);
  if (seconds) return Number(seconds[1]) * 1000;
  const date = Date.parse(header);
  return Number.isNaN(date) ? null : Math.max(date - now, 0);
}
