"""Collect notices for dependencies enabled in the WebAssembly package."""
import json
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

LICENSE = re.compile(r"^(copying|copyright|licen[cs]e|notice|ofl|unlicense)", re.I)
SUPPLEMENTAL = {
    ("accesskit", "0.25.2"): "accesskit.txt",
    ("alloc-stdlib", "0.2.4"): "alloc-stdlib.txt",
    ("alloc-stdlib", "0.3.0"): "alloc-stdlib.txt",
    ("zune-inflate", "0.2.54"): "zune-inflate.txt",
}


def command(*args):
    return subprocess.check_output(args, text=True)


def repository_files(root):
    for filename in command("git", "-C", str(root), "ls-files", "-z").split("\0"):
        file = root / filename
        if file.suffix.lower() in {"", ".txt", ".md"} and LICENSE.match(file.name) and file.is_file():
            yield file


def main(crate, target):
    packages = json.loads(command("cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target))
    tree = command("cargo", "tree", "--locked", "-p", crate, "--target", target,
                   "--edges", "normal,no-proc-macro", "--prefix", "none", "--no-dedupe", "--format", "{p}")
    compiled = {tuple(line.split()[:2]) for line in tree.splitlines()}
    notices = defaultdict(set)
    repositories = {Path.cwd(): "PhotoCraft"}
    for package in packages["packages"]:
        name, version = package["name"], package["version"]
        if (name, f"v{version}") not in compiled:
            continue
        source = package["source"] or ""
        root = Path(package["manifest_path"]).parent
        if source.startswith("git+"):
            repository = command("git", "-C", str(root), "rev-parse", "--show-toplevel")
            repositories[Path(repository.strip())] = source.removeprefix("git+")
        if not source.startswith("registry+"):
            continue
        component = f"{name} {version}"
        supplemental = SUPPLEMENTAL.get((name, version))
        if supplemental:
            files = [Path(__file__).with_name("notices") / supplemental]
        else:
            files = sorted(file for file in root.iterdir() if LICENSE.match(file.name) and file.is_file())
        if files:
            for file in files:
                notices[file.read_text(errors="replace").strip()].add(component)
        else:
            terms = package["license"] or "terms given in the source repository"
            repository = package["repository"] or "https://crates.io/crates/" + name
            notices[f"Licensed under {terms}.\n{repository}"].add(component)

    for root, component in repositories.items():
        for file in repository_files(root):
            notices[file.read_text(errors="replace").strip()].add(component)

    line = "=" * 80
    print("PhotoCraft and dependency notices. See rust-notices.html for the Rust standard library.")
    for notice, components in sorted(notices.items(), key=lambda entry: (sorted(entry[1]), entry[0])):
        print(f"\n{line}\n{', '.join(sorted(components))}\n{line}\n{notice}")


if __name__ == "__main__":
    main(*sys.argv[1:])
