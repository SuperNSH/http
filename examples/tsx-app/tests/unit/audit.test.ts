import { open, test } from "nsh/test";

async function result(name: string, expected: string, advanceMs: number): Promise<void> {
  const app = await open("./audit.app.tsx", { clock: {}, network: {} });
  await app.press(`id:case-${name}`);
  if (advanceMs > 0) await app.clock!.runFor(advanceMs);
  await app.waitFor(`text:result ${expected}`);
}

test("a 401 that arrives after the refresh replays without refreshing again", () =>
  result("lateUnauthorized", "refreshes 1", 500));

test("the replay carries the value refresh returned", () => result("refreshedValue", "replayed", 500));

test("Last-Event-ID survives a connection that sends no id", () => result("keptEventId", "ids none,41,41", 1000));

test("a refused event stream stops instead of reconnecting", () => result("refusedStream", "calls 1 refused", 2000));

test("an abort ends the backoff wait at once", () => result("cancelledBackoff", "cancelled", 500));

test("Retry-After is capped at maxDelayMs", () => result("cappedRetryAfter", "answered", 2500));

test("a body that times out is a timeout, not a raw error", () => result("brokenBody", "timeout", 500));

test("a client with no timeout set still gives up", () => result("silentServer", "timeout", 300_001));

test("a platform timeout is a timeout", () => result("platformTimeout", "timeout", 0));

test("an idle event stream reconnects", () => result("idleStream", "reconnected", 302_000));

test("a get retries by default", () => result("defaultRetries", "answered after 2", 1000));

test("send joins the base url", () => result("joinedSend", "url http://127.0.0.1:8123/relative", 0));

test("a failed upload is never reported as sent", () => result("failedUpload", "phases encoded", 0));

test("a downloaded response is timed and counted to the end of its body", () =>
  result("slowDownload", "event true 30", 2500));

test("a 304 is not an error in the monitor", () => result("notModified", "error null", 0));

test("a no-store response is not cached", () => result("noStore", "sent none,none true", 0));

test("a mocked delay honours the timeout", () => result("delayedMock", "timeout", 1500));

test("a post retries when the policy covers all methods", () => result("allMethods", "answered after 2", 500));

test("a status outside the retry table is not retried", () => result("unlistedStatus", "http-status 1", 1000));

test("an upload sent in chunks reports what was handed on", () =>
  result("chunkedUpload", "phases encoded,4,8,10,sent got 10", 0));

test("the client's initiator marks its events", () => result("namedInitiator", "by sync", 0));

test("a path parameter cannot climb the route", () => result("dotSegment", "network", 0));

test("a refresh that never ends times out", () => result("hungRefresh", "timeout", 1100));

test("a caller that times out leaves the refresh running for the next 401", () =>
  result("sharedRefresh", "timeout answered refreshes 1", 4000));

test("a refresh past its own limit cannot replace the newer token", () =>
  result("lateRefresh", "timeout answered answered refreshes 2", 90_000));

test("the default time limit does not end a transfer", () =>
  result("longTransfers", "answered,answered,answered,answered", 401_000));

test("a time limit set on the client still ends a transfer", () =>
  result("clientLimitedTransfers", "timeout,timeout,timeout,timeout", 1100));

test("a time limit set on a call still ends a transfer", () =>
  result("callLimitedTransfers", "timeout,timeout,timeout,timeout", 1100));

test("an upload sent in chunks is sent again after a refresh", () => result("replayedChunks", "sent 10,10", 0));

test("a listener that throws closes the stream", () => result("throwingListener", "cancelled", 0));
