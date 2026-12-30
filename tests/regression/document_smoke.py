"""Exercise document open, Free Transform, and PSD save in a packaged desktop app."""

import json
import os
import plistlib
import secrets
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time
import zlib
from contextlib import contextmanager
from pathlib import Path

from craft_regression.desktop import Control, free_loopback_port, wait_for_listener
from craft_regression.manifest import Invalid, file_within, require


def write_json(path, data):
    path.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")


def write_marker_png(path, fixture):
    width, height = fixture["width"], fixture["height"]
    left, top, right, bottom = fixture["marker"]
    transparent = bytes(4)
    marker = transparent * left + bytes(fixture["rgba"]) * (right - left) + transparent * (width - right)
    blank_row = b"\0" + transparent * width
    marker_row = b"\0" + marker
    rows = blank_row * top + marker_row * (bottom - top) + blank_row * (height - bottom)

    def chunk(kind, data):
        payload = kind + data
        return struct.pack(">I", len(data)) + payload + struct.pack(">I", zlib.crc32(payload))

    header = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
                     + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


@contextmanager
def desktop(executable, work, documents, log_path, *, crash_on_exit=False):
    port = free_loopback_port()
    settings = dict(os.environ, PHOTOCRAFT_CONFIG_DIR=str(work / "settings"),
                    PHOTOCRAFT_LOCALE="en", CRAFT_MCP_DIR=str(work / "mcp"),
                    CRAFT_FLAGS_FILE=str(work / "flags.json"))
    # The port can accept a connection before the app publishes its own token file.
    with tempfile.NamedTemporaryFile(dir=work, prefix="control-") as token_file, log_path.open("wb") as log:
        token = secrets.token_hex(32).encode("ascii")
        token_file.write(token)
        token_file.flush()
        argv = [executable, "--new-instance", "--control", str(port), "--control-token-file", token_file.name,
                "--automation-read-root", documents, "--automation-write-root", documents]
        with subprocess.Popen(argv, env=settings, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT) as process:
            try:
                with wait_for_listener(port, process) as connection, connection.makefile("rwb") as stream:
                    control = Control(stream)
                    control.authenticate(token, "photocraft-control-v1")
                    yield control
                    if crash_on_exit:
                        require(process.poll() is None, "PhotoCraft exited before the simulated crash")
                        process.kill()
                        require(process.wait(timeout=8) == -signal.SIGKILL, "PhotoCraft was not force-stopped")
                    else:
                        control.call("app.quit")
                        require(process.wait(timeout=8) == 0, "PhotoCraft did not exit cleanly")
            finally:
                if process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait()


def wait_for_document(control, name=None):
    deadline = time.monotonic() + 12
    while time.monotonic() < deadline:
        state = control.call("ui.inspect")
        document = state["document"]
        if not state["dialogs"]:
            if name is None and document is None:
                return state
            canvas = f"canvas.{state['session']['active']}"
            if (document and document["historySource"]["name"] == name
                    and state["rects"].get(canvas)):
                return state
        time.sleep(0.08)
    raise Invalid(f"desktop did not show {name or 'an empty workspace'}")


def observe(control, state, fixture, centers, evidence_path):
    document = state["document"]
    pixels = [control.engine("document.pixel", x=x, y=y) for x, y in centers]
    size = [document["width"], document["height"]]
    write_json(evidence_path, {"size": size, "sample_points": centers, "rgba": pixels,
                               "canvas": state["rects"][f"canvas.{state['session']['active']}"],
                               "history": document["history"]})
    require(size == [fixture["width"], fixture["height"]], "document size changed")
    return pixels


def expect_marker(marked, empty):
    red, green, blue, alpha = marked
    require(alpha > 0.95 and red > green + 0.4 and red > blue + 0.4 and empty[3] < 0.05,
            f"expected an opaque red marker and transparent background, got {marked} and {empty}")


def wait_for_transform_commit(control, centers):
    deadline = time.monotonic() + 12
    while time.monotonic() < deadline:
        old, new = [control.engine("document.pixel", x=x, y=y) for x, y in centers]
        if old[3] < 0.05 and new[3] > 0.95:
            expect_marker(new, old)
            return
        time.sleep(0.04)
    raise Invalid("the Free Transform job did not commit the moved marker")


@contextmanager
def check(verdict, name):
    try:
        yield
    except Exception as error:
        verdict["checks"][name] = {"status": "failed", "message": str(error) or type(error).__name__}
        raise
    else:
        verdict["checks"][name] = {"status": "passed"}


def prepare_workspace(work, extra_config=""):
    documents, settings = work / "documents", work / "settings"
    documents.mkdir()
    settings.mkdir()
    # Keep the older package's update prompt out of the test session.
    (settings / "config.toml").write_text(
        "[general]\nautomaticallyCheckUpdates = false\n" + extra_config, encoding="utf-8"
    )
    return documents


@contextmanager
def stdio_session(executable, work, documents, log_path, *args):
    """Run an isolated, bounded JSON-lines session over a child process's stdio."""
    env = dict(os.environ, PHOTOCRAFT_CONFIG_DIR=str(work / "settings"),
               CRAFT_FLAGS_FILE=str(work / "flags.json"), CRAFT_MCP_DIR=str(work / "mcp"))
    env.pop("PHOTOCRAFT_CONTROL_PORT", None)
    argv = [executable, *args, "--no-gpu", "--automation-read-root", documents,
            "--automation-write-root", documents]
    with log_path.open("wb") as log:
        client, child = socket.socketpair()
        with client, child, subprocess.Popen(argv, stdin=child, stdout=child, stderr=log, env=env) as process:
            child.close()
            client.settimeout(12)
            try:
                with client.makefile("rwb") as stream:
                    yield stream
                client.shutdown(socket.SHUT_WR)
                require(process.wait(timeout=5) == 0, f"PhotoCraft {args[0]} did not exit cleanly after EOF")
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait()


def exercise(executable, fixture, work, evidence, verdict):
    documents = prepare_workspace(work)
    png, psd = "marker.png", "marker.psd"
    write_marker_png(documents / png, fixture)
    left, top, right, bottom = fixture["marker"]
    center_x, center_y = (left + right) // 2, (top + bottom) // 2
    offset = fixture["horizontal_offset"]
    centers = [(center_x, center_y), (center_x + offset, center_y)]

    with desktop(executable, work, documents, evidence / "desktop.log") as control:
        with check(verdict, "packaged-image-opens"):
            wait_for_document(control)
            control.call("app.open", path=png)
            state = wait_for_document(control, png)
            expect_marker(*observe(control, state, fixture, centers, evidence / "opened.json"))

        with check(verdict, "free-transform-moves-marker"):
            # Start with a file-backed document so Save writes to its existing PSD path.
            control.call("app.save", path=psd)
            control.call("ui.menu.invoke", id="file.close")
            wait_for_document(control)
            control.call("app.open", path=psd)
            wait_for_document(control, psd)
            control.call("ui.set", zoom=3.0)
            control.call("ui.menu.invoke", id="edit.freeTransform")
            # Grab the interior, away from the transform handles and reference point.
            grab_x = (left + center_x) // 2
            events = [("down", grab_x), ("move", grab_x + offset // 2),
                      ("move", grab_x + offset), ("up", grab_x + offset)]
            control.call("ui.pointer", events=[
                {"kind": kind, "x": x, "y": center_y, "wait": 0.05} for kind, x in events
            ])
            # The pointer RPC enqueues input. Allow the paced gesture to reach the canvas.
            time.sleep(0.35)
            # A click on the pasteboard confirms the transform without taking OS keyboard focus.
            control.call("ui.pointer", events=[
                {"kind": kind, "x": -4, "y": center_y, "wait": 0.05} for kind in ("down", "up")
            ])
            # The commit is a background job. Save as soon as its pixels are committed.
            wait_for_transform_commit(control, centers)
            control.call("app.save")
            state = wait_for_document(control, psd)
            old, new = observe(control, state, fixture, centers, evidence / "transformed.json")
            expect_marker(new, old)

    shutil.copyfile(documents / psd, evidence / psd)
    with check(verdict, "saved-transform-survives-reopen"):
        with desktop(executable, work, documents, evidence / "relaunch.log") as control:
            control.call("app.open", path=psd)
            state = wait_for_document(control, psd)
            old, new = observe(control, state, fixture, centers, evidence / "reopened.json")
            expect_marker(new, old)


def interrupted(_signal, _frame):
    raise InterruptedError("PhotoCraft document smoke was interrupted")


def main(work, scenario=exercise, *, executable_name=None):
    evidence = Path(os.environ["CRAFT_REGRESSION_EVIDENCE"])
    result = Path(os.environ["CRAFT_REGRESSION_RESULT"])
    verdict = {"version": 1, "status": "passed", "checks": {}}
    signal.signal(signal.SIGTERM, interrupted)
    try:
        bundle = Path(os.environ["CRAFT_REGRESSION_BUNDLE"]).resolve(strict=True)
        name = executable_name
        if name is None:
            plist = file_within(bundle, bundle / "Contents/Info.plist", "bundle metadata")
            name = plistlib.loads(plist.read_bytes())["CFBundleExecutable"]
        require(isinstance(name, str) and name == Path(name).name, "invalid bundle executable name")
        executable = file_within(bundle, bundle / "Contents/MacOS" / name, "desktop executable")
        source = Path(os.environ["CRAFT_REGRESSION_FIXTURE"])
        scenario(executable, json.loads(source.read_bytes()), work, evidence, verdict)
    except (IndexError, KeyError, OSError, TypeError, ValueError, subprocess.SubprocessError) as error:
        verdict.update(status="failed", message=str(error) or type(error).__name__)
    write_json(result, verdict)
    return int(verdict["status"] != "passed")


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1]).resolve(strict=True)))
