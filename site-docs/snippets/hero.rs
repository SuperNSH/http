use nsh_core::prelude::*;
use nsh_http::{CallOptions, HttpClient};

#[derive(serde::Deserialize)]
struct Todo {
    title: String,
}

#[component]
pub fn Todos() -> impl IntoElement {
    let titles = signal(Vec::<String>::new());
    let client = HttpClient::builder()
        .base_url("https://api.example.com")
        .timeout_ms(10_000)
        .build();
    spawn(async move {
        let options = CallOptions::new().query("done", "false");
        match client.get_with::<Vec<Todo>>("/todos", &options).await {
            Ok(todos) => titles.set(todos.into_iter().map(|todo| todo.title).collect()),
            Err(error) => titles.set(vec![error.to_string()]),
        }
    });
    view().child(each(
        titles,
        |title| title.clone(),
        |title, _| text(move || title.get()),
    ))
}
