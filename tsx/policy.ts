import { pause } from "./wait";

const VIOLATION_WAIT_MS = 100;

interface Violation {
  effectiveDirective?: string;
  violatedDirective?: string;
  blockedURI?: string;
}

interface PolicedPage {
  baseURI: string;
  addEventListener(type: "securitypolicyviolation", listener: (violation: Violation) => void): void;
  removeEventListener(type: "securitypolicyviolation", listener: (violation: Violation) => void): void;
}

function originOf(url: string, base: string): string | null {
  try {
    return new URL(url, base).origin;
  } catch {
    return null;
  }
}

export async function policedFetch(url: string, init: RequestInit): Promise<Response> {
  const page = (globalThis as unknown as { document?: PolicedPage }).document;
  if (page === undefined) return fetch(url, init);
  const origin = originOf(url, page.baseURI);
  let blocked = false;
  let report = (): void => {};
  const reported = new Promise<void>((resolve) => {
    report = resolve;
  });
  const listen = (violation: Violation): void => {
    const directive = violation.effectiveDirective ?? violation.violatedDirective ?? "";
    if (!directive.startsWith("connect-src") || originOf(violation.blockedURI ?? "", page.baseURI) !== origin) return;
    blocked = true;
    report();
  };
  page.addEventListener("securitypolicyviolation", listen);
  try {
    return await fetch(url, init);
  } catch (cause) {
    if (!blocked && (cause as { name?: string } | null)?.name === "TypeError") {
      await Promise.race([reported, pause(VIOLATION_WAIT_MS, undefined)]);
    }
    if (!blocked) throw cause;
    throw Object.assign(new TypeError(`Network request failed: the page's connect-src does not allow ${origin}`), {
      code: "ERR_ACCESS_DENIED",
    });
  } finally {
    page.removeEventListener("securitypolicyviolation", listen);
  }
}
