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
- **Images you can pick up.** Drag an image and the text makes room for it on the way; `Esc` puts it back.
  Right-click the text to insert one from your computer, or drop or paste it in.
- **Comments.** The doc's own Google Docs comments, next to the words they are about.
  Write, answer, resolve and delete them in the panel on the right.
- **Chat with Claude about the doc** (`Ctrl+J`). Ask questions, or ask for changes: each one shows
  what goes out and what comes in, and nothing changes until you accept it. Earlier chats are kept,
  and you can go on with them.
- **Google Docs' shortcuts.** `Ctrl+/` lists them. The mouse's side buttons go back and forward
  through the pages you visited.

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

### Images from your computer

They end up in the doc for good, as if you had dropped them into Google Docs. But Google only lets apps insert an
image from a web address, so Graphlo takes a detour: it uploads the image inside a private temporary doc, hands Google
the address that Google itself made for it, and then deletes that doc. Nothing is shared, though anyone who
had that unguessable address could open the image for about half an hour. You may briefly see
"Graphlo image (temporary)" in your Drive. If one is left behind, Graphlo deletes it at a later start.

Google has no way to move an image either, so moving one inserts it again and deletes the old one, in a single step.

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
no server. It talks to Google, to GitHub when it looks for updates, and to the AI service
when you use the chat.

## Chat

The chat runs [Claude Code](https://claude.com/claude-code) on your computer, with your own
sign-in and plan. Install it and sign in once, and the chat finds it. Model and effort are
set under the message field.

With a question, Graphlo sends the text of all pages of the open doc, what you have selected, and the
open comments on the current page. Claude Code gets no tools here, so it can only answer. It cannot
reach your files, or change the doc by itself.

Chats are saved on your computer only, one file each, in the `chats` folder of Graphlo's local app data
(`%LOCALAPPDATA%\com.claymstamper.graphlo` on Windows). They are not encrypted, and contain text from the doc.
Later versions of Graphlo open chats from earlier ones; `core/tests/chats` has a file of each format to make sure.
Deleting a chat in the list deletes its file.

To add another service, implement the `Service` trait in
[`src-tauri/src/ai.rs`](src-tauri/src/ai.rs) and add it to `SERVICES`. The interface needs no change.

## Install and update

Installers for Windows, macOS and Linux are under
[Releases](https://github.com/ClayMStamper/Graphlo/releases). They are not signed, so Windows and macOS
warn about an unknown publisher the first time.

**Settings → Check for updates** looks for a newer release. On Windows it installs it too, after
comparing the download with the checksum GitHub lists. On a Mac it opens the download, and on Linux
the download page. It checks by itself at startup only if you turn that on.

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
| `src-tauri` | The desktop window, Google sign-in, AI services and updates |

The part to be careful with is [`core/src/sync.rs`](core/src/sync.rs), which turns an edit into
Google Docs requests. Its tests run tens of thousands of random edits against a
stand-in that enforces the rules Google documents.

### Release a version

Set `version` in [`Cargo.toml`](Cargo.toml), commit, and push a tag that matches it:

```sh
git tag v0.3.0
git push origin v0.3.0
```

[GitHub Actions](.github/workflows/release.yml) builds the installers and publishes them once all of
them are done.

## Limits

- Tables, floating images and other objects are shown but edited in Google Docs. Graphlo never deletes them from a doc.
- Images in the text that are cropped, rotated, recoloured, linked, or have a border or alt text stay where they are,
  because moving them would lose that. Pointing at one says why. Graphlo does not resize images.
- Page breaks, footnotes, suggestions, font sizes and paragraph indents have no controls
  here, and so no shortcuts.
- Google does not tell apps whether a checklist item is ticked, so Graphlo cannot show it.
- Deleting a page deletes the pages inside it, as in Google Docs. Tabs have no trash,
  but the doc's version history has them.
- Google documents changing a tab's position only loosely. If it does not follow a move,
  Graphlo says so and shows the tab where it really is.
- Renaming a page does not change the text of links to it. The links keep working.

## License

[MIT](LICENSE)
