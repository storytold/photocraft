"""Run the packaged CLI and MCP server against an authored document on local stdio."""

import base64
import json
import struct
import subprocess
import sys
from pathlib import Path

from craft_regression.desktop import Control
from craft_regression.manifest import require

from document_smoke import check, expect_marker, main, prepare_workspace, stdio_session, write_json, write_marker_png


class Mcp:
    def __init__(self, stream):
        self.stream = stream
        self.sequence = 0

    def send(self, method, params, sequence=None):
        request = {"jsonrpc": "2.0", "method": method, "params": params}
        if sequence is not None:
            request["id"] = sequence
        self.stream.write(json.dumps(request).encode() + b"\n")
        self.stream.flush()

    def call(self, method, **params):
        self.sequence += 1
        self.send(method, params, self.sequence)
        while True:
            line = self.stream.readline(2 * 1024 * 1024)
            require(line.endswith(b"\n"), f"MCP did not return a complete reply to {method}")
            reply = json.loads(line)
            if "id" not in reply and "method" in reply:
                continue
            require(reply.get("id") == self.sequence and "result" in reply, f"MCP {method}: {reply}")
            return reply["result"]

    def tool(self, name, **arguments):
        result = self.call("tools/call", name=name, arguments=arguments)
        require(not result.get("isError"), f"MCP tool {name}: {result}")
        return result["content"][0]


def exercise(cli, fixture, work, evidence, verdict):
    documents = prepare_workspace(work)
    source = documents / "agent-marker.png"
    write_marker_png(source, fixture)
    original = source.read_bytes()
    size = [fixture["width"], fixture["height"]]

    with check(verdict, "bundled-cli-identifies-the-packaged-build"):
        result = subprocess.run([cli, "--version"], check=True, capture_output=True, text=True, timeout=10)
        release = result.stdout.strip()
        write_json(evidence / "cli-version.json", {"version": release})
        require(release.startswith("photocraft-cli ") and len(release.split()) >= 2, "CLI version missing")

    with stdio_session(cli, work, documents, evidence / "mcp.log", "mcp", "--headless") as stream:
        mcp = Mcp(stream)
        with check(verdict, "mcp-discovers-the-document-resource-and-tools"):
            initialize = mcp.call("initialize", protocolVersion="2024-11-05", capabilities={},
                                  clientInfo={"name": "photocraft-release-regression", "version": "1"})
            require(initialize["serverInfo"]["version"] == release.split()[1],
                    "MCP and the bundled CLI report different versions")
            mcp.send("notifications/initialized", {})
            resources = {row["uri"] for row in mcp.call("resources/list")["resources"]}
            tools = {row["name"] for row in mcp.call("tools/list")["tools"]}
            require("photocraft://document" in resources, "active document resource is missing")
            require({"doc_open", "doc_export", "render_preview"} <= tools, "document tools are missing")

        with check(verdict, "mcp-open-updates-the-live-document-resource"):
            opened = json.loads(mcp.tool("doc_open", path=source.name)["text"])
            require([opened["width"], opened["height"]] == size and opened["name"] == source.name,
                    "MCP opened the wrong document")
            resource = mcp.call("resources/read", uri="photocraft://document")["contents"][0]
            document = json.loads(resource["text"])
            write_json(evidence / "mcp-document.json", document)
            active = document.get("document", document)
            require([active["width"], active["height"]] == size and active["name"] == source.name,
                    "document resource did not update after opening the fixture")

        with check(verdict, "mcp-preview-honors-requested-size"):
            max_side = 48
            preview = mcp.tool("render_preview", max_side=max_side)
            verify_preview(cli, fixture, work, evidence, preview, max_side)

        with check(verdict, "mcp-quality-settings-change-export-bytes"):
            for name, quality in [("low.jpg", 15), ("high.jpg", 95)]:
                mcp.tool("doc_export", path=name, quality=quality)
            low, high = [(documents / name).read_bytes() for name in ("low.jpg", "high.jpg")]
            require(low.startswith(b"\xff\xd8") and high.startswith(b"\xff\xd8") and low != high,
                    "low and high quality did not produce distinct JPEGs")
            require(source.read_bytes() == original, "JPEG exports changed the source PNG")
            write_json(evidence / "jpeg-exports.json", {"low_bytes": len(low), "high_bytes": len(high)})

        with check(verdict, "mcp-rejects-invalid-parameters-without-losing-the-document"):
            failed = mcp.call("tools/call", name="doc_open", arguments={"path": 17})
            require(failed.get("isError") is True and "string" in failed["content"][0]["text"].lower(),
                    "invalid path type did not return a useful input error")
            inspected = json.loads(mcp.tool("doc_inspect")["text"])
            require(inspected.get("document", inspected)["name"] == source.name,
                    "invalid request displaced the open document")


def verify_preview(cli, fixture, work, evidence, preview, max_side):
    png = base64.b64decode(preview["data"], validate=True)
    require(preview["mimeType"] == "image/png" and png[:8] == b"\x89PNG\r\n\x1a\n",
            "MCP did not return a PNG preview")
    require(len(png) >= 33 and png[8:16] == b"\x00\x00\x00\rIHDR",
            "MCP PNG preview did not contain a complete IHDR header")
    width, height = fixture["width"], fixture["height"]
    longest = max(width, height)
    expected = tuple((edge * max_side + longest // 2) // longest for edge in (width, height))
    dimensions = struct.unpack(">II", png[16:24])
    require(dimensions == expected, f"preview dimensions were {dimensions}, expected {expected}")
    (evidence / "mcp-preview.png").write_bytes(png)

    # Use a separate CLI session so decoding the preview cannot replace the MCP document.
    decode_work = work / "preview-decode"
    decode_work.mkdir()
    documents = prepare_workspace(decode_work)
    path = documents / "mcp-preview.png"
    path.write_bytes(png)
    left, top, right, bottom = fixture["marker"]
    x = (left + right) * expected[0] // (2 * width)
    y = (top + bottom) * expected[1] // (2 * height)
    with stdio_session(cli, decode_work, documents, evidence / "preview-decode.log", "serve") as stream:
        control = Control(stream)
        control.call("doc.open", path=str(path))
        decoded = control.engine("document.inspect")
        require((decoded["width"], decoded["height"]) == expected, "decoded preview dimensions changed")
        marked = control.engine("document.pixel", x=x, y=y)
        empty = control.engine("document.pixel", x=0, y=0)
        write_json(evidence / "mcp-preview-pixels.json", {
            "dimensions": expected, "marker": marked, "background": empty,
        })
        expect_marker(marked, empty)


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1]).resolve(strict=True), exercise, executable_name="photocraft-cli"))
