---
title: Load and add todos
summary: One screen that lists items and posts a new one.
---

```tsx
import { mount, signal, Text, View } from "nsh";
import { Button } from "nsh/base";
import { createClient } from "nsh-http";

type Todo = { id: number; title: string };

const client = createClient({
  baseUrl: "https://api.example.com",
  timeoutMs: 10_000,
  retry: { maxRetries: 2 },
});

const titles = signal<string[]>([]);
const failure = signal("");

async function load() {
  try {
    const todos = await client.get<Todo[]>("/todos");
    titles.set(todos.map((todo) => todo.title));
    failure.set("");
  } catch (error) {
    failure.set(String(error));
  }
}

async function add() {
  try {
    await client.post<Todo>("/todos", { json: { title: "New item" } });
    await load();
  } catch (error) {
    failure.set(String(error));
  }
}

function App() {
  load();
  return (
    <View class="flex-1 gap-3 p-4">
      <Button onPress={add}>Add todo</Button>
      <Text>{failure()}</Text>
      <Each of={titles()}>{(title) => <Text>{title()}</Text>}</Each>
    </View>
  );
}

mount(App);
```

If your `nsh.json` has a `capabilities` block, add `api.example.com` under `capabilities.network`. The repository's [demo](https://github.com/SuperNSH/http/blob/master/examples/demo/App.tsx) runs against a local echo server.
