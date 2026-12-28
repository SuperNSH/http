import { mount, signal, Text, View } from "nsh";
import { createClient, type HttpError, streamRequest } from "nsh-http";

const BASE = "http://127.0.0.1:8123";

function kindOf(error: unknown): string {
  return (error as HttpError).kind ?? (error as Error).message;
}

async function outcome(work: Promise<unknown>): Promise<string> {
  try {
    await work;
    return "answered";
  } catch (error) {
    return kindOf(error);
  }
}

async function run(): Promise<Record<string, string>> {
  const client = createClient({ baseUrl: BASE, timeoutMs: 15_000 });
  const report: Record<string, string> = {};
  report.plain = await outcome(client.get("/fast", { retry: { maxRetries: 0 } }));
  report.refused = await outcome(client.get("http://refused.invalid/x", { retry: { maxRetries: 0 } }));
  report.refusedHop = await outcome(client.get("/redirect/refused", { retry: { maxRetries: 0 } }));
  try {
    const echoed = await streamRequest<{ body: unknown }>(client, "POST", "/echo", ["hel", "lo"], {
      headers: { "content-type": "text/plain" },
    });
    report.streamed = String(echoed.body);
  } catch (error) {
    report.streamed = kindOf(error);
  }
  return report;
}

function App() {
  const report = signal("running");
  run().then(
    (values) => report.set(`WEB-REPORT ${JSON.stringify(values)} END`),
    (error) => report.set(`WEB-REPORT ${JSON.stringify({ crashed: String(error) })} END`),
  );
  return (
    <View class="flex-1 p-4">
      <Text>{report()}</Text>
    </View>
  );
}

mount(App);
