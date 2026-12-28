"""Measure rendered brush pressure and save/reopen the document with the packaged CLI."""

import sys
import time
from pathlib import Path

from craft_regression.desktop import Control
from craft_regression.manifest import Invalid, require

from document_smoke import check, main, stdio_session, write_json


CANVAS_WIDTH, CANVAS_HEIGHT = 640, 128
STROKE_ROWS = {"low": 32, "high": 94}
SCAN_RADIUS = 11
WARMUP_PAIRS, MEASURED_PAIRS = 2, 20


def stroke(fixture, label, y):
    pressure = fixture[label]
    require(type(pressure) in (float, int) and 0 <= pressure <= 1,
            f"invalid {label} pressure sample")
    return {
        "points": [[x, y, pressure] for x in range(24, CANVAS_WIDTH - 24, 6)],
        "size": 18,
        "hardness": 1,
        "brush": {"pressureSize": True, "pressureOpacity": False, "spacing": 0.25},
        "color": "#18d050",
        "seed": 8,
    }


def widths(control):
    measured = {}
    for label, y in STROKE_ROWS.items():
        painted = [
            control.engine("document.pixel", x=CANVAS_WIDTH // 2, y=sample_y)[3] > 0.5
            for sample_y in range(y - SCAN_RADIUS, y + SCAN_RADIUS + 1)
        ]
        require(painted[SCAN_RADIUS] and not painted[0] and not painted[-1],
                f"the {label}-pressure stroke must cover its center with clear pixels on both sides")
        first = painted.index(True)
        last = len(painted) - 1 - painted[::-1].index(True)
        width = last - first + 1
        require(sum(painted) == width,
                f"the {label}-pressure stroke has disconnected pixels in its cross-section")
        measured[label] = width
    return measured


def check_widths(control, fixture, evidence, verdict):
    before = None
    pressure_error = None
    try:
        with check(verdict, "pressure-changes-width"):
            before = widths(control)
            low, high = before["low"], before["high"]
            require(low < high, f"expected a visible low-pressure stroke narrower than high pressure; measured {low} px and {high} px")
    except Invalid as error:
        if before is None:
            raise
        # Keep the save/reopen verdict and artifacts even when the pressure check fails.
        pressure_error = error

    with check(verdict, "width-survives-reopen"):
        path = str(evidence / "pressure.pcraft")
        control.call("doc.save", path=path)
        control.call("doc.close")
        control.call("doc.open", path=path)
        after = widths(control)
        write_json(evidence / "pressure.json", {
            "pressure": fixture,
            "before_save_width_px": before,
            "painted_width_px": after,
        })
        require(before == after, f"stroke widths changed after reopening: {before} became {after}")
    if pressure_error is not None:
        raise pressure_error


def exercise(cli, fixture, work, evidence, verdict):
    strokes = [stroke(fixture, label, y) for label, y in STROKE_ROWS.items()]
    samples = []
    try:
        with stdio_session(cli, work, evidence, evidence / "brush-cli.log", "serve") as stream:
            control = Control(stream)
            for pair in range(WARMUP_PAIRS + MEASURED_PAIRS):
                if pair:
                    control.call("doc.close")
                control.call("doc.new", width=CANVAS_WIDTH, height=CANVAS_HEIGHT, background="transparent")
                control.engine("layer.new.layer", name="Pressure samples")
                for params in strokes:
                    started = time.perf_counter()
                    control.engine("paint.stroke", **params)
                    if pair >= WARMUP_PAIRS:
                        samples.append((time.perf_counter() - started) * 1000)
            check_widths(control, fixture, evidence, verdict)
    finally:
        if samples:
            verdict["environment"] = {
                "renderer": "cpu",
                "entry_point": "headless-stdio",
                "timing_scope": "stroke-request-write-to-reply-read",
            }
            verdict["measurements"] = {"paint-stroke-round-trip": {"unit": "ms", "samples": samples}}


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1]).resolve(strict=True), exercise, executable_name="photocraft-cli"))
