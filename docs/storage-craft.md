# Storage Craft

File › Storage Craft… opens documents stored in Storage Craft and sends every save back as a new version.

## How it works

* **Opening** downloads the file to a linked copy in `Storage Craft/files` in the settings folder and records which
  version it came from (`links.json`).
* **Saving** writes the linked copy as for any other file, then uploads it, naming the version it started from.
* **Conflicts.** If someone else saved first, both versions are kept in Storage Craft, and the window asks which one is
  current. Nothing is overwritten.
* **Offline or signed out.** Saves stay on this computer and are sent after the next connection.
* **A server without versioning.** The client compares the current version before it uploads and again before it finishes,
  and refuses to replace a version it has not seen.

The client is `crates/storage`. All network and file work runs on its own thread (`Worker`); the window only sends
requests and reads events. LightCraft and PhotoCraft carry the same client: craft-libs is where shared protocols belong,
but an app's craft-libs pin moves on its own schedule. Change both copies together until it moves there.

## Connecting

Connect opens the browser, where the person signs in with their Craft ID and allows the app. The answer returns to a
listener on this computer (OAuth-style code with PKCE). The access token stays in memory, lasts at most an hour, and is
never written to disk or logged. Storage Craft allows one connection per app and person, so connecting PhotoCraft
on a second computer ends the connection on the first.

An app sees only its own files until the person picks others with **Choose Files from Other Apps…**, which the server
offers when versioning is on.

## Server setup

The server must list the app in `STORAGE_APPS`:

```json
"photocraft": {"name": "PhotoCraft", "clientType": "native", "callbackPath": "/storage/callback"}
```

For development, `STORAGE_CRAFT_ORIGIN` names another server. Plain HTTP is accepted only for `127.0.0.1`.

## Tests

The tests that need a server start one from a storytold/storagecraft checkout where `npm ci` has run, and skip without it:

```sh
STORAGE_CRAFT_REPO=../storagecraft cargo test -p photocraft-storage
STORAGE_CRAFT_REPO=../storagecraft cargo test -p photocraft-ui-egui --lib storage_craft
```

## Limits

* The web build and `photocraft-cli` have no Storage Craft connection.
* An agent's saves are not uploaded, and its input does nothing in the window. The next save by a person is sent.
* A newer version is never loaded over unsaved edits: save or revert first.
