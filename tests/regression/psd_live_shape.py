"""Round-trip an authored rectangle through PSD and edit its geometry after reopening."""

import shutil
import sys
from pathlib import Path

from craft_regression.manifest import require

from document_smoke import (
    check, desktop, main, observe, prepare_workspace, wait_for_document, write_json, write_marker_png,
)


def expect_green(pixel):
    red, green, blue, alpha = pixel
    require(alpha > 0.95 and green > red + 0.4 and green > blue + 0.4,
            f"expected the live shape's green fill, got {pixel}")


def exercise(executable, fixture, work, evidence, verdict):
    documents = prepare_workspace(work)
    png, psd = "shape-source.png", "live-rectangle.psd"
    write_marker_png(documents / png, fixture)
    left, top, right, bottom = fixture["marker"]
    width, height = right - left, bottom - top
    shape_x = left + fixture["horizontal_offset"]
    y = (top + bottom) // 2
    centers = [(shape_x + width // 4, y), (shape_x + width * 3 // 4, y)]
    shape_name = "Editable rectangle"

    with desktop(executable, work, documents, evidence / "desktop.log") as control:
        control.call("app.open", path=png)
        state = wait_for_document(control, png)
        original = observe(control, state, fixture, centers, evidence / "before-shape.json")
        require(all(pixel[3] < 0.05 for pixel in original), "the shape area must start transparent")
        shape = control.engine("shape.create", kind="rect", name=shape_name,
                               rect=[shape_x, top, width, height], fill="#14b432")
        live = shape.get("live")
        require(shape["kind"] == "rect" and isinstance(live, dict) and live.get("kind") == "rect",
                "fixture did not create a live rectangle")
        write_json(evidence / "created-shape.json", shape)
        control.call("app.save", path=psd)
        control.call("ui.menu.invoke", id="file.close")
        wait_for_document(control)
        shutil.copyfile(documents / psd, evidence / psd)

        with check(verdict, "psd-reopens-with-live-rectangle"):
            control.call("app.open", path=psd)
            state = wait_for_document(control, psd)
            matches = [layer for layer in state["document"]["layers"] if layer["name"] == shape_name]
            require(len(matches) == 1, "PSD did not preserve the rectangle layer")
            layer = matches[0]["id"]
            reopened = control.engine("shape.info", layer=layer)
            write_json(evidence / "reopened-shape.json", reopened)
            require(reopened["kind"] == "rect" and reopened["live"] == shape["live"]
                    and reopened["bounds"] == shape["bounds"], "PSD did not preserve live geometry")
            for pixel in observe(control, state, fixture, centers, evidence / "reopened-pixels.json"):
                expect_green(pixel)

        with check(verdict, "reopened-rectangle-remains-editable"):
            control.engine("shape.edit", layer=layer, rect=[shape_x, top, width // 2, height])
            state = wait_for_document(control, psd)
            inside, outside = observe(control, state, fixture, centers, evidence / "resized-pixels.json")
            expect_green(inside)
            require(outside[3] < 0.05, f"resize left pixels inside the old rectangle: {outside}")


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1]).resolve(strict=True), exercise))
