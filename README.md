<p align="center"><img src="assets/logo.svg" width="112" alt=""></p>
<h1 align="center">Graphlo</h1>
<p align="center">The tabs of a Google Doc as pages that nest inside each other, point at each other, and move.</p>

![Graphlo showing the page tree, a page, and the graph of all pages](assets/screenshot.png)

Graphlo is a desktop app written in Rust. You open a Google Doc, and each of its
tabs is a page, in the same hierarchy. Nothing is kept anywhere else, so people
who never open Graphlo keep working in Google Docs as usual.

- **Nested pages.** Drag pages in the sidebar to nest and reorder them. Right-click one
  to rename (`F2`), delete or add a page inside it.
- **References.** Type `@` or `[[` to point at another page, or to make a new one.
  Each page lists the pages that point at it.
- **A graph with weight.** Nodes push, links pull, and you can grab a node and throw it.
  Switch the lines between **Hierarchy** and **References** and the same nodes rearrange.
  Drag the line between the page and the graph to resize them.
- **Editing that leaves the rest alone.** Only what you change is sent to Google, so
  colours, comments and layout made in Google Docs stay. If someone else edits
  the same doc, both sets of changes are kept.

It starts with a sample doc, so you can try it before connecting anything.

## How it maps to Google Docs

There is no Graphlo markup. What you see in Google Docs is plain Google Docs.

| In Graphlo | In Google Docs |
| --- | --- |
| Workspace | A doc. New ones go in a Drive folder called `Graphlo` |
| Page | A tab |
| Page title | The tab's name |
| Nesting and order | The nesting and order of the tabs |
| Reference to a page | An ordinary link to that tab, with its title as the text |

It works the other way too. All of these count as references when someone adds
them in Google Docs: a link to a tab on any words, a link to a heading or bookmark in
another tab, and a pasted address of a tab, linked or not.

## Connect Google Docs

Graphlo talks to Google with an OAuth client that you own. Making one is free.

1. In the [Google Cloud console](https://console.cloud.google.com/), create a project.
2. Enable the [Google Docs API](https://console.cloud.google.com/apis/library/docs.googleapis.com)
   and the [Google Drive API](https://console.cloud.google.com/apis/library/drive.googleapis.com) for it.
3. Set up the [consent screen](https://console.cloud.google.com/auth/overview). Pick **External**
   and add your own address under **Audience → Test users**.
4. Under [Clients](https://console.cloud.google.com/auth/clients), create a client of type **Desktop app**.
5. In Graphlo, choose **Connect Google Docs** and paste the client ID and secret.

You then choose what Graphlo may use:

- **Only docs made in Graphlo** (`drive.file`). It cannot see anything else in your Drive.
- **All my Google Drive files** (`drive`). Needed to open docs you already have.

While the consent screen is in testing, Google ends each sign-in after seven days.
Publishing it stops that. With the wider permission, Google will warn that the app is unverified.

The client and the sign-in are kept in the system's credential store. Graphlo has
no server and talks only to Google.

## Build it

You need [Rust](https://rustup.rs), [Trunk](https://trunkrs.dev), Node for the Tauri
command line, and on Windows the WebView2 runtime (part of Windows 11).

```sh
rustup target add wasm32-unknown-unknown
cargo install trunk --locked

cargo test                        # the core
cargo test -p graphlo             # the desktop shell, after one build
npx @tauri-apps/cli@2 dev         # run it
npx @tauri-apps/cli@2 build       # make an installer
```

`cd ui && trunk serve` runs the interface in a browser with the sample doc.
[`ui/tests/fake-google.js`](ui/tests/fake-google.js) stands in for Google there.

| Folder | What is in it |
| --- | --- |
| `core` | Document model, sync, merging, page tree, graph physics. No browser, no network |
| `ui` | The interface: Leptos, compiled to WebAssembly |
| `src-tauri` | The desktop window and Google sign-in |

The part to be careful with is [`core/src/sync.rs`](core/src/sync.rs), which turns an edit into
Google Docs requests. Its tests run tens of thousands of random edits against a
stand-in that enforces the rules Google documents.

## Limits

- Tables, images and other objects are shown but edited in Google Docs. Graphlo never deletes them from a doc.
- Google does not tell apps whether a checklist item is ticked, so Graphlo cannot show it.
- Deleting a page deletes the pages inside it, as in Google Docs. Tabs have no trash,
  but the doc's version history has them.
- Google documents changing a tab's position only loosely. If it does not follow a move,
  Graphlo says so and shows the tab where it really is.
- Renaming a page does not change the text of links to it. The links keep working.

## License

[MIT](LICENSE)
