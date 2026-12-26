"""Release checks for real desktop compositing, masking, selection, and brush output."""

import sys
import time
from pathlib import Path

from craft_regression.manifest import Invalid, require

from document_smoke import (
    check, desktop, main, observe, prepare_workspace, wait_for_document, write_json, write_marker_png,
)


def pixels(control, name, fixture, points, path):
    return observe(control, wait_for_document(control, name), fixture, points, path)


def opaque(pixel, channel):
    others = [value for index, value in enumerate(pixel[:3]) if index != channel]
    require(pixel[3] > 0.95 and pixel[channel] > max(others) + 0.15,
            f"expected opaque channel {channel} to dominate: {pixel}")


def transparent(pixel):
    require(pixel[3] < 0.05, f"expected transparent pixels: {pixel}")


def wait_for_mask_preview(control, refine):
    # The workspace enqueues previews when it draws. Let a full frame run after
    # the request so waitPreview can join the new job.
    requested_frame = control.call("ui.inspect")["frame"]
    deadline = time.monotonic() + 12
    while time.monotonic() < deadline:
        if control.call("ui.inspect")["frame"] >= requested_frame + 2:
            return refine(waitPreview=True)
        time.sleep(0.04)
    raise Invalid("Select and Mask did not draw a frame for the requested preview")


def exercise(executable, fixture, work, evidence, verdict):
    documents = prepare_workspace(work)
    comp, select, paint = "composite.png", "selection.png", "symmetry.png"
    for name in (comp, select, paint):
        write_marker_png(documents / name, fixture)
    left, top, right, bottom = fixture["marker"]
    mid_x, y = (left + right) // 2, (top + bottom) // 2
    comp_points = [(mid_x, y), (right + 8, y)]
    selection_points = [(mid_x - 8, y), (mid_x + 8, y)]

    with desktop(executable, work, documents, evidence / "editor.log") as control:
        command = control.engine
        control.call("app.open", path=comp)
        baseline, _ = pixels(control, comp, fixture, comp_points, evidence / "base-composite.json")
        layer = command("shape.create", kind="rect", rect=[left, top, right - left + 16, bottom - top],
                        name="Shading", fill="#808080")["layer"]

        with check(verdict, "multiply-darkens-the-underlying-color"):
            command("layer.setProps", layer=layer, blend="Multiply")
            shaded, outside = pixels(control, comp, fixture, comp_points, evidence / "multiply.json")
            opaque(shaded, 0)
            require(shaded[0] < baseline[0] - 0.15 and outside[3] > 0.95,
                    f"multiply failed to darken the red base: {baseline} -> {shaded}")

        with check(verdict, "clipping-confines-composite-to-base"):
            command("layer.createClippingMask", layer=layer)
            clipped, outside = pixels(control, comp, fixture, comp_points, evidence / "clipped.json")
            require(clipped == shaded, "clipping changed the blend inside the base")
            transparent(outside)

        with check(verdict, "clipped-fill-opacity-exposes-the-base"):
            command("layer.setProps", layer=layer, fill=0.4)
            softened, outside = pixels(control, comp, fixture, comp_points, evidence / "clipped-fill.json")
            require(shaded[0] < softened[0] < baseline[0], "reducing fill did not expose the base color")
            transparent(outside)

        with check(verdict, "clipped-multiply-survives-psd-reload"):
            psd = "clipped-multiply.psd"
            control.call("app.save", path=psd)
            control.call("ui.menu.invoke", id="file.close")
            wait_for_document(control)
            control.call("app.open", path=psd)
            state = wait_for_document(control, psd)
            layers = [item for item in state["document"]["layers"] if item["name"] == "Shading"]
            require(len(layers) == 1 and layers[0]["clipped"] and layers[0]["blend"] == "Multiply",
                    "PSD lost the shading layer's clipping or blend mode")
            reopened, outside = observe(control, state, fixture, comp_points, evidence / "clipped-reopened.json")
            require(reopened == softened, "PSD changed the clipped composite")
            transparent(outside)
            control.call("ui.menu.invoke", id="file.close")
            wait_for_document(control)

        control.call("app.open", path=select)
        wait_for_document(control, select)
        command("select.rect", x=left, y=top, width=mid_x-left, height=bottom-top)
        with check(verdict, "fill-respects-marquee-boundary"):
            command("edit.fill", contents="color", color="#2040e0")
            inside, outside = pixels(control, select, fixture, selection_points, evidence / "selection-fill.json")
            opaque(inside, 2)
            opaque(outside, 0)
        with check(verdict, "undo-redo-restores-selected-pixels"):
            command("edit.undo")
            undone, untouched = pixels(control, select, fixture, selection_points, evidence / "selection-undo.json")
            require(undone == untouched == outside, "undo changed the unselected region")
            command("edit.redo")
            restored = pixels(control, select, fixture, selection_points, evidence / "selection-redo.json")
            require(restored == [inside, outside], "redo did not restore the selective fill")
        with check(verdict, "selection-mask-preserves-pixels-underneath"):
            command("layer.layerMask.revealSelection")
            masked, hidden = pixels(control, select, fixture, selection_points, evidence / "selection-mask.json")
            require(masked == inside, "mask changed the selected pixels")
            transparent(hidden)
            command("layer.layerMask.enabled", enabled=False)
            revealed = pixels(control, select, fixture, selection_points, evidence / "mask-disabled.json")
            require(revealed == [inside, outside], "disabling the mask did not reveal the intact pixels")

            # Undo the toggle first so the next undo still tests the original Reveal Selection.
            command("edit.undo")
            remasked = pixels(control, select, fixture, selection_points, evidence / "mask-reenabled.json")
            require(remasked == [masked, hidden], "undoing the disable did not restore the mask")
            command("edit.undo")
            restored = pixels(control, select, fixture, selection_points, evidence / "mask-undo.json")
            require(restored == [inside, outside], "removing the mask did not reveal the original pixels")

        def refine(**options):
            return control.call("ui.menu.invoke", id="select.selectAndMask", params={"ui": options})

        with check(verdict, "select-and-mask-previews-at-both-qualities"):
            control.call("ui.menu.invoke", id="select.selectAndMask")
            refine(refine={"feather": 2.0, "output": "selection"}, highQuality=False)
            fast = wait_for_mask_preview(control, refine)
            refine(highQuality=True)
            detailed = wait_for_mask_preview(control, refine)
            write_json(evidence / "mask-previews.json", {"fast": fast, "detailed": detailed})
            require(fast["previewError"] is None and detailed["previewError"] is None,
                    f"Select and Mask preview error: fast={fast['previewError']!r}, detailed={detailed['previewError']!r}")
            require(fast.get("previewReady") and detailed.get("previewReady")
                    and fast["highQuality"] is False and detailed["highQuality"] is True,
                    "Select and Mask did not finish both previews")
        with check(verdict, "select-and-mask-commits-a-feathered-selection"):
            refine(commit=True)
            command("edit.fill", contents="color", color="#14b432")
            boundary = [(mid_x - 8, y), (mid_x, y), (mid_x + 8, y)]
            selected, edge, untouched = pixels(control, select, fixture, boundary, evidence / "mask-feather.json")
            opaque(selected, 1)
            require(untouched == outside and untouched[1] < edge[1] < selected[1],
                    f"committed feather did not blend the boundary: {selected}, {edge}, {untouched}")

        control.call("app.open", path=paint)
        wait_for_document(control, paint)
        command("layer.new.layer", name="Symmetry ink")
        axis = fixture["width"] // 2
        x = left - 8
        row = top - 12
        stroke = [[x, y_pos, 1.0] for y_pos in range(row - 8, row + 9, 4)]
        reflection = 2 * axis - x
        with check(verdict, "symmetry-renders-both-brush-strokes"):
            command("paint.setSymmetry", mode="vertical", center=[axis, row])
            command("paint.stroke", points=stroke, size=8, color="#20b440")
            primary, mirrored = pixels(control, paint, fixture, [(x, row), (reflection, row)],
                                       evidence / "symmetric-stroke.json")
            opaque(primary, 1)
            opaque(mirrored, 1)
            require(primary == mirrored, "the mirrored stroke differs from the original")
        with check(verdict, "disabling-symmetry-stops-mirroring"):
            command("paint.symmetryDisable")
            shifted = [[px, py + 56, pressure] for px, py, pressure in stroke]
            command("paint.stroke", points=shifted, size=8, color="#20b440")
            primary, other = pixels(control, paint, fixture, [(x, row + 56), (reflection, row + 56)],
                                    evidence / "asymmetric-stroke.json")
            opaque(primary, 1)
            transparent(other)


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1]).resolve(strict=True), exercise))
