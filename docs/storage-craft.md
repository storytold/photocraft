# Storage Craft

File › Storage Craft… opens documents stored in Storage Craft and sends the saves a person makes back as new versions.

## How it works

* **Opening** downloads the file to a linked copy in `Storage Craft/files` in the settings folder and records which
  version it came from (`links.json`).
* **Saving** writes the linked copy as for any other file, then uploads it, naming the version it started from.
* **Conflicts.** If someone else saved first, both versions are kept in Storage Craft, and the window asks which one is
  current. Nothing is overwritten.
* **Offline or signed out.** Saves stay on this computer and are sent after the next connection, or with **Send Now**.
  Saves made while offline, or while an earlier one is still being sent, arrive as one version with the newest contents.
  Quitting during an upload leaves the save for the next connection.
* **A server without versioning.** The client compares the current version before it uploads and again before it finishes,
  and refuses to replace a version it has not seen. Such a server has no atomic check, so a version that finishes between
  the second comparison and the end of the upload is still replaced. After a refusal, **Add as a Separate File** sends the
  save as a file of its own.

The client is `crates/storage`. All network and file work runs on its own thread (`Worker`); the window only sends
requests, which first note a save in `links.json`, and reads events. LightCraft and PhotoCraft carry the same client: craft-libs is where shared protocols belong,
but an app's craft-libs pin moves on its own schedule. Change both copies together until it moves there.

## Connecting

Connect opens the browser, where the person signs in with their Craft ID and allows the app. The answer returns to a
listener on this computer (OAuth-style code with PKCE). The access token stays in memory, lasts at most an hour, and is
never written to disk or logged. Storage Craft allows one connection per app and person, so connecting PhotoCraft
on a second computer ends the connection on the first. **Disconnect** forgets the token here; the server has no call for an
app to end it, so it stays valid there until it expires.

An app sees only its own files until the person picks others with **Choose Files from Other Apps…**, which the server
offers when versioning is on.

## Server setup

The server must list the app in `STORAGE_APPS`:

```json
"photocraft": {"name": "PhotoCraft", "clientType": "native", "callbackPath": "/storage/callback"}
```

Keeping both versions of a conflict and choosing files from other apps also need a server that has file versioning and
runs with `STORAGE_VERSIONING_ENABLED=true`. Without it, a save that meets a newer version is refused and stays on this
computer.

For development, `STORAGE_CRAFT_ORIGIN` names another server. Plain HTTP is accepted only for `127.0.0.1`.

## Tests

The tests that need a server start one from a storytold/storagecraft checkout where `npm ci` has run, and skip without it:

```sh
STORAGE_CRAFT_REPO="$PWD/../storagecraft" cargo test -p photocraft-storage
STORAGE_CRAFT_REPO="$PWD/../storagecraft" cargo test -p photocraft-ui-egui --lib storage_craft
```

## Limits

* The web build and `photocraft-cli` have no Storage Craft connection.
* An agent's saves are not uploaded, and its input does nothing in the window. A notice says so, and the next save by a
  person is sent. If an agent saves over a copy whose earlier save by a person is still waiting, the file is sent as it is then.
* A newer version is never loaded over unsaved edits: save or revert first. If a document is edited while a newer version
  downloads, File › Save asks before it replaces that version, which stays in the file's history.
* A view-only file opens, but its saves stay on this computer.
* Save As and Export start outside the folder of linked copies. A document saved to another file is no longer linked.
