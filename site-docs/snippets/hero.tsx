import { signal, Text, View } from "nsh";
import { createClient } from "nsh-http";

const client = createClient({ baseUrl: "https://api.example.com", timeoutMs: 10_000 });

export function Todos() {
  const titles = signal<string[]>([]);
  client.get<{ title: string }[]>("/todos", { query: { done: false } }).then(
    (todos) => titles.set(todos.map((todo) => todo.title)),
    (error) => titles.set([String(error)]),
  );
  return (
    <View class="gap-2">
      <Each of={titles()}>{(title) => <Text>{title()}</Text>}</Each>
    </View>
  );
}
