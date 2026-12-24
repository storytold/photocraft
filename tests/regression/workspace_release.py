"""Release checks for editable text, recorded actions, and desktop window routing."""

import sys
import time
from pathlib import Path

from craft_regression.manifest import require

from document_smoke import check, desktop, main, observe, prepare_workspace, wait_for_document, write_json, write_marker_png


def exercise(executable, fixture, work, evidence, verdict):
    documents = prepare_workspace(work)
    names = ("record.png", "replay.png", "disabled.png", "text.png")
    for name in names:
        write_marker_png(documents / name, fixture)
    left, top, right, bottom = fixture["marker"]
    x, y = (left + right) // 2, (top + bottom) // 2
    sample = [(x - 8, y), (x + 8, y)]

    with desktop(executable, work, documents, evidence / "workspace.log") as control:
        command = control.engine
        control.call("app.open", path=names[0])
        state = wait_for_document(control, names[0])
        base = observe(control, state, fixture, sample, evidence / "action-before.json")

        action = "Fill selected half"
        with check(verdict, "recording-keeps-selection-and-fill"):
            command("actions.record", name=action)
            command("select.rect", x=left, y=top, width=x-left, height=bottom-top)
            command("edit.fill", contents="color", color="#2040e0")
            command("actions.stop")
            saved = command("actions.get", action=action)
            write_json(evidence / "action.json", saved)
            require([step[0] for step in saved["steps"]] == ["select.rect", "edit.fill"],
                    "the recording lost or reordered the selection and fill")
            changed = [command("document.pixel", x=px, y=py) for px, py in sample]
            require(changed[0] != base[0] and changed[1] == base[1], "recorded edit affected the wrong pixels")

        with check(verdict, "action-replays-on-a-fresh-document"):
            control.call("app.open", path=names[1])
            playback = command("actions.play", action=action)
            output = [command("document.pixel", x=px, y=py) for px, py in sample]
            write_json(evidence / "action-replay.json", {"result": playback, "pixels": output})
            require(not playback.get("failed") and output == changed, "replay did not reproduce the recorded edit")

        with check(verdict, "disabled-action-step-leaves-pixels-intact"):
            control.call("app.open", path=names[2])
            command("actions.toggle", action=action, step=1, enabled=False)
            playback = command("actions.play", action=action)
            output = [command("document.pixel", x=px, y=py) for px, py in sample]
            require(not playback.get("failed") and output == base
                    and command("document.inspect")["hasSelection"], "disabled fill ran or selection was lost")

        with check(verdict, "window-menu-activates-the-named-document"):
            control.call("ui.menu.invoke", id="window.document.0")
            state = control.call("ui.inspect")
            require(state["session"]["active"] == 0
                    and state["session"]["documents"][0]["name"] == names[0],
                    "Window menu activated the wrong document")
            require([command("document.pixel", x=px, y=py) for px, py in sample] == changed,
                    "the newly active window shows a different document")

        with check(verdict, "floating-and-redocking-keep-the-active-document"):
            require(not cascade_enabled(control), "a document was already floating before Float in Window")
            floated = control.call("ui.menu.invoke", id="window.arrange.floatInWindow",
                                   params={"position": [140, 120]})
            require(type(floated.get("window")) is int, "Float in Window did not create a window")
            floating = control.call("ui.inspect")
            floating_menu = cascade_enabled(control)
            require(floating_menu, "Float in Window left all documents docked")
            require(floating["session"]["active"] == 0
                    and [command("document.pixel", x=px, y=py) for px, py in sample] == changed,
                    "the floating window did not host the selected document")
            control.call("ui.menu.invoke", id="window.arrange.consolidateAllToTabs")
            redocked_menu = cascade_enabled(control)
            write_json(evidence / "redock-layout.json", {
                "window": floated["window"],
                "cascade_while_floating": floating_menu,
                "cascade_after_consolidation": redocked_menu,
            })
            require(not redocked_menu, "a floating window remained after consolidation")
            state = control.call("ui.inspect")
            write_json(evidence / "redocked-documents.json", state["session"])
            require(sorted(row["name"] for row in state["session"]["documents"]) == sorted(names[:3]),
                    "redocking changed which documents are open")
            active = state["session"]["active"]
            documents_now = state["session"]["documents"]
            require(type(active) is int and 0 <= active < len(documents_now)
                    and documents_now[active]["name"] == names[0], "redocking changed the active document")
            redocked = observe(control, wait_for_document(control, names[0]), fixture,
                               sample, evidence / "redocked-pixels.json")
            require(redocked == changed, "redocking changed the active document's pixels")

        control.call("app.open", path=names[3])
        initial, edited = "Point sample", "New point text"
        layer = command("type.create", text=initial, x=10, y=24, size=14)["layer"]
        with check(verdict, "inline-point-type-commits-entered-text"):
            command("type.editText", layer=layer)
            control.call("ui.type", text=edited)
            # Input is queued for a later UI frame. Commit only after the typed text is visible.
            wait_for_inline_text(control, layer, edited, evidence, editing=True)
            control.call("ui.key", key="Enter", command=True)
            wait_for_inline_text(control, layer, edited, evidence, editing=False)
        with check(verdict, "undo-redo-keeps-the-point-type-edit"):
            command("edit.undo")
            require(command("type.info", layer=layer)["text"] == initial, "undo did not restore the original text")
            command("edit.redo")
            require(command("type.info", layer=layer)["text"] == edited, "redo did not restore the edited text")

        with check(verdict, "paragraph-text-survives-psd-reopen"):
            paragraph_text = "First line\nSecond line"
            paragraph = command("type.create", name="Paragraph fixture", text=paragraph_text,
                                box=[12, 35, 96, 55], size=12)["layer"]
            expected = command("type.info", layer=paragraph)
            require(len(expected["lines"]) >= 2, "paragraph fixture did not lay out multiple lines")
            psd = "editable-paragraph.psd"
            control.call("app.save", path=psd)
            control.call("ui.menu.invoke", id="file.close")
            control.call("app.open", path=psd)
            opened = command("document.inspect")
            matches = [item for item in opened["layers"] if item["name"] == "Paragraph fixture"]
            require(len(matches) == 1, "the PSD dropped the paragraph layer")
            reopened = command("type.info", layer=matches[0]["id"])
            write_json(evidence / "paragraph-reopened.json", reopened)
            require(reopened["text"] == paragraph_text and reopened["shape"] == expected["shape"],
                    "PSD changed paragraph text or its editable text box")


def cascade_enabled(control):
    # Cascade is available only while at least one document window is floating.
    menu = control.call("ui.menu.list")
    item = next((row for row in menu if row.get("id") == "window.arrange.cascade"), {})
    enabled = item.get("enabled")
    require(type(enabled) is bool, "the Window menu did not report whether Cascade is enabled")
    return enabled


def wait_for_inline_text(control, layer, expected, evidence, *, editing):
    deadline = time.monotonic() + 12
    while True:
        text_edit = control.call("ui.inspect")["textEdit"]
        text = control.engine("type.info", layer=layer)["text"]
        editor_ready = isinstance(text_edit, dict) and text_edit.get("layer") == layer if editing else text_edit is None
        ready = editor_ready and text == expected
        if ready or time.monotonic() >= deadline:
            filename = "inline-type-entered.json" if editing else "inline-type-committed.json"
            write_json(evidence / filename, {"text": text, "text_edit": text_edit})
            action = "show" if editing else "commit"
            require(ready, f"inline Type did not {action} the expected text: {text!r}")
            return
        time.sleep(0.04)


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1]).resolve(strict=True), exercise))
