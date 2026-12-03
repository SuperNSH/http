export interface RetryPolicy {
  maxRetries: number;
  delayMs?: number;
  exponentialBackoff?: boolean;
  maxDelayMs?: number;
  jitter?: number;
  random?: () => number;
}

export const noRetries: RetryPolicy = { maxRetries: 0 };

export const defaultRetry: RetryPolicy = { maxRetries: 3, delayMs: 1000, exponentialBackoff: true, maxDelayMs: 30_000, jitter: 0.1 };

export function retryDelayMs(policy: RetryPolicy, attempt: number): number {
  const base = policy.delayMs ?? 1000;
  let delay = policy.exponentialBackoff
    ? Math.min(base * 2 ** Math.min(attempt, 30), policy.maxDelayMs ?? 30_000)
    : base;
  const jitter = policy.jitter ?? 0.1;
  if (jitter > 0) delay += delay * jitter * ((policy.random ?? Math.random)() * 2 - 1);
  return delay;
}

export function retryAfterMs(header: string | null, now: number): number | null {
  if (header === null) return null;
  const seconds = /^\s*(\d+)\s*$/.exec(header);
  if (seconds) return Number(seconds[1]) * 1000;
  const date = Date.parse(header);
  return Number.isNaN(date) ? null : Math.max(date - now, 0);
}
