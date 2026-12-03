import { appendFile } from "node:fs/promises";

export interface JsonLog {
  readonly path: string;
  write(record: Record<string, unknown>): Promise<void>;
  flush(): Promise<void>;
}

export function createJsonLog(path: string): JsonLog {
  let tail: Promise<unknown> = Promise.resolve();
  return {
    path,
    write(record) {
      tail = tail
        .catch(() => {})
        .then(() => appendFile(path, JSON.stringify(record) + "\n"))
        .catch((err) => {
          console.error(`echo-server: log write to ${path} failed:`, err);
        });
      return tail;
    },
    flush() {
      return tail.then(() => {});
    },
  };
}
