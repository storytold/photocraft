"""Dossier and helpers for the local review (SKILL.md).

Usage (from the repo root, always with python -I):
  review.py prep <out> <PR>|local [--head SHA] [--base SHA]   build the dossier in <out>; --base = only the diff since
                                                  that commit (the re-review of a fix)
  review.py show <out> <path> [<from> <to>]       numbered lines of <path> at the reviewed head
  review.py show <out> <path> 10-80,200-260       several windows in one call
  review.py outline <out> <path> [<regex>]        ast-grep outline of <path> at the reviewed head (items matching regex)
  review.py dep <out> <crate>                     pinned version (Cargo.lock at head) + local source dir of a dependency
  review.py grep <out> <git-grep args...>         git grep -n at the reviewed head (rg-like: -F -e X -e Y -A3 -- paths)
  review.py diff <out> [paths...]                 merge-base..head diff of some files
  review.py cr <out> <PR>                         CodeRabbit's and AutoCraft's findings on that PR

Read-only on GitHub. Writes only into <out>.
"""
import datetime
import html
import json
import os
import re
import shutil
import subprocess
import sys
import time

REPO = "storytold/photocraft"
GENERATED = (
    "docs/parity-checklist.md",
    "docs/scorecard.md",
    "Cargo.lock",
    "contributors/contributors.json",
)


def run(*args, check=True):
    for wait in (2, 6, 15, 0):  # GitHub drops connections under load
        p = subprocess.run(list(args), capture_output=True, text=True, encoding="utf-8", errors="replace")
        if p.returncode == 0 or args[0] != "gh" or not wait or "HTTP 404" in p.stderr:
            break
        time.sleep(wait)
    if check and p.returncode != 0:
        sys.stderr.write(f"failed: {' '.join(args)}\n{p.stderr}\n")
        sys.exit(2)
    return p.stdout


def load(out):
    with open(os.path.join(out, "meta.json"), encoding="utf-8") as f:
        return json.load(f)


def write(out, name, text):
    with open(os.path.join(out, name), "w", encoding="utf-8", newline="\n") as f:
        f.write(text)


def area(f, deep):
    parts = f.split("/")
    if f.endswith(".tsv"):
        return "translation catalogs"
    if parts[0] in ("crates", "apps") and len(parts) > 2:
        key = "/".join(parts[:2])
        if deep and len(parts) > 4 and parts[2] == "src":
            key += "/" + re.sub(r"(_tests?|\.rs)$", "", parts[3])
        elif deep and len(parts) > 3 and parts[2] == "src":
            key += "/" + re.sub(r"(_tests?)?\.rs$", "", parts[3])
        return key
    return parts[0] if len(parts) > 1 else "(root)"


def clusters(files, sizes):
    """Group changed files so one reviewer gets one area: by crate, a crate over 900 diff lines by module."""
    total = {}
    for f in files:
        k = area(f, False)
        total[k] = total.get(k, 0) + sizes.get(f, 0)
    groups = {}
    for f in files:
        k = area(f, False)
        if total[k] > 900 and k != "translation catalogs":
            k = area(f, True)
        groups.setdefault(k, []).append(f)
    def size(kv):
        return sum(sizes.get(f, 0) for f in kv[1])

    items = sorted(groups.items(), key=lambda kv: -size(kv))
    # merge small groups (by diff lines) into a neighbour of the same crate, then cap at 8 groups
    while len(items) > 8 or (len(items) > 1 and min(size(kv) for kv in items) < 120):
        items.sort(key=size)
        a = items[0]
        if len(items) <= 8 and size(a) >= 120:
            break
        # a partner of the same crate if any, else the smallest; never grow a group past 900 lines unless over the cap
        same = [kv for kv in items[1:] if kv[0].split("/")[:2] == a[0].split("/")[:2]]
        fits = [kv for kv in (same or items[1:]) if size(kv) + size(a) <= 900]
        if not fits and len(items) <= 8:
            break
        b = (fits or same or items[1:])[0]
        items.remove(a)
        items.remove(b)
        items.append((a[0] + " + " + b[0], a[1] + b[1]))
    return items


def body_at(n, head):
    """The PR body as it was when commit `head` got its first review (else 30 min after the commit): today's body often
    names the later fixes, which would give the answers away in a calibration."""
    q = ("query($n:Int!){repository(owner:\"storytold\",name:\"photocraft\"){pullRequest(number:$n){"
         "userContentEdits(first:100){nodes{editedAt diff}} reviews(first:100){nodes{submittedAt commit{oid} "
         "author{login}}}}}}")
    pr = json.loads(run("gh", "api", "graphql", "-F", f"n={n}", "-f", "query=" + q))["data"]["repository"]["pullRequest"]
    seen = sorted(v["submittedAt"] for v in pr["reviews"]["nodes"]
                  if (v["commit"] or {}).get("oid") == head and v["submittedAt"])
    if seen:
        until = seen[0]
    else:
        ts = int(run("git", "show", "-s", "--format=%ct", head)) + 1800
        until = datetime.datetime.fromtimestamp(ts, datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    edits = sorted((e for e in (pr["userContentEdits"] or {"nodes": []})["nodes"] if e["diff"] is not None),
                   key=lambda e: e["editedAt"])
    if not edits:
        return None  # never edited: today's body is the original
    old = [e for e in edits if e["editedAt"] <= until]
    return (old[-1] if old else edits[0])["diff"]


def linked_issues(text):
    """Issue numbers the text closes, in order."""
    rx = r"(?i)\b(?:close[sd]?|fix(?:e[sd])?|resolve[sd]?):?\s+(?:https://github\.com/" + REPO + r"/issues/|#)(\d+)"
    return list(dict.fromkeys(re.findall(rx, text)))


def issue(n):
    i = json.loads(run("gh", "api", f"repos/{REPO}/issues/{n}"))
    return {"number": i["number"], "title": i["title"], "body": i["body"] or "", "state": i["state"]}


def remote():
    """The remote that is storytold/photocraft: in a fork's clone `origin` is the fork, whose main can be weeks old."""
    if not hasattr(remote, "name"):
        rows = [x.split() for x in run("git", "remote", "-v", check=False).splitlines()]
        ours = [x[0] for x in rows if len(x) > 1 and re.search(r"[/:]" + REPO + r"(\.git)?/?$", x[1], re.I)]
        remote.name = "origin" if "origin" in ours or not ours else ours[0]
    return remote.name


def main_ref():
    return remote() + "/main"


def fresh_main():
    """The upstream main at most 15 minutes old. A fetch takes one to three minutes in a repository with 30,000 refs, and every agent does
    it: one per quarter of an hour is enough, and when it fails or hangs the last known main will do."""
    stamp = os.path.join(run("git", "rev-parse", "--path-format=absolute", "--git-common-dir").strip(), "reviewpr-fetch")
    if os.path.isfile(stamp) and time.time() - os.path.getmtime(stamp) < 900:
        return
    with open(stamp, "w"):  # before the fetch, so that others starting now do not fetch too
        pass
    try:
        subprocess.run(["git", "fetch", "-q", "--no-tags", "--no-auto-maintenance", "--no-write-fetch-head", remote(),
                        f"+refs/heads/main:refs/remotes/{main_ref()}"], capture_output=True, timeout=240)
    except subprocess.TimeoutExpired:
        pass


def snapshot(out):
    """The working tree as a git tree object, new files in the source folders included. The review reads this and not the files, so
    edits made while it runs change nothing, and the next round can tell what was written after it."""
    index = run("git", "rev-parse", "--path-format=absolute", "--git-path", "index").strip()
    tmp = os.path.join(out, "index.tmp")
    shutil.copyfile(index, tmp)
    env = {**os.environ, "GIT_INDEX_FILE": tmp}
    top = run("git", "rev-parse", "--show-toplevel").strip()
    dirs = [d for d in ("crates", "apps", "docs", "xtask") if os.path.isdir(os.path.join(top, d))]
    for a in (["add", "-u"], ["add", "-A", "--", *dirs] if dirs else ["status"]):
        p = subprocess.run(["git", "-C", top, *a], env=env, capture_output=True, text=True, encoding="utf-8", errors="replace")
        if p.returncode:
            sys.exit(f"could not read the working tree: {p.stderr[-300:]}")
    p = subprocess.run(["git", "-C", top, "write-tree"], env=env, capture_output=True, text=True)
    os.unlink(tmp)
    if p.returncode:
        sys.exit(f"could not read the working tree (a merge in progress?): {p.stderr[-300:]}")
    return p.stdout.strip()


def prep(out, target, head_override, base_override=None):
    os.makedirs(out, exist_ok=True)
    fresh_main()
    main = run("git", "rev-parse", main_ref()).strip()
    meta = {"target": target, "main": main, "issues": []}
    if target == "local":
        meta["head"] = snapshot(out)
        meta["local"] = True
        meta["merge_base"] = (run("git", "rev-parse", "--verify", base_override + "^{commit}") if base_override
                              else run("git", "merge-base", main_ref(), "HEAD")).strip()
        meta["title"] = run("git", "log", "-1", "--format=%s").strip()
        meta["body"] = run("git", "log", f"{meta['merge_base']}..HEAD", "--format=%B")
        diff_ref = [meta["merge_base"], meta["head"]]
    else:
        n = int(target)
        # REST, not `gh pr view`: the GraphQL quota is shared with every other agent and often used up
        pr = json.loads(run("gh", "api", f"repos/{REPO}/pulls/{n}"))
        head = head_override or pr["head"]["sha"]
        for last in (False, True):  # once more when another agent's fetch was in the way
            run("git", "fetch", "-q", remote(), f"pull/{n}/head:refs/reviewpr/{n}", check=last)
        if head_override:
            run("git", "cat-file", "-e", head_override)
        base_ref = main_ref()
        merged = subprocess.run(["git", "merge-base", "--is-ancestor", head, main_ref()]).returncode == 0
        if merged:
            # already merged: diff against main as it was just before the merge commit that brought it in
            # (search main's first-parent line for its oldest commit that contains the head; also right for a PR that
            # came in through a batch branch)
            line = run("git", "rev-list", "--first-parent", main_ref()).split()
            lo, hi = 0, len(line) - 1  # line[lo] contains the head
            while lo < hi:
                mid = (lo + hi + 1) // 2
                if subprocess.run(["git", "merge-base", "--is-ancestor", head, line[mid]]).returncode == 0:
                    lo = mid
                else:
                    hi = mid - 1
            base_ref = line[lo] + "^1"
        mb = base_override or run("git", "merge-base", base_ref, head).strip()
        if mb == head:
            # rebased or fast-forwarded onto main's first-parent line: the parent of the PR's first commit
            commits = json.loads(run("gh", "api", f"repos/{REPO}/pulls/{n}/commits?per_page=1"))
            if commits:
                mb = run("git", "rev-parse", commits[0]["sha"] + "^").strip()
        meta.update(head=head, title=pr["title"], body=pr["body"] or "", author=pr["user"]["login"],
                    merge_base=mb)
        if head_override:
            old = body_at(n, head)
            if old is not None:
                meta["body"] = old
        for ref in linked_issues(pr["body"] or ""):
            meta["issues"].append(issue(ref))
        diff_ref = [meta["merge_base"], head]
    stat = run("git", "diff", "--numstat", *diff_ref)
    files = []
    for line in stat.splitlines():
        a, d, path = line.split("\t", 2)
        files.append({"path": path, "add": a, "del": d, "generated": path in GENERATED})
    meta["files"] = files
    reviewable = [f["path"] for f in files if not f["generated"]]
    sizes = {}
    for f in files:
        try:
            sizes[f["path"]] = int(f["add"]) + int(f["del"])
        except ValueError:  # binary
            sizes[f["path"]] = 1
    meta["clusters"] = []
    for i, (name, paths) in enumerate(clusters(reviewable, sizes), 1):
        d = run("git", "diff", "-U8", *diff_ref, "--", *paths)
        write(out, f"cluster-{i}.diff", d)
        meta["clusters"].append({"id": i, "name": name, "files": paths, "diff": f"cluster-{i}.diff",
                                 "diff_lines": d.count("\n")})
    write(out, "meta.json", json.dumps(meta, indent=1, ensure_ascii=False))
    # human summary
    lines = [f"target: {target}  head: {meta['head']}  merge-base: {meta['merge_base']}  main: {main}",
             f"title: {meta['title']}", ""]
    lines.append("linked issues: " + (", ".join(f"#{i['number']} {i['title']}" for i in meta["issues"]) or "none"))
    lines.append(f"files: {len(files)} ({len(files) - len(reviewable)} generated, not reviewed line by line)")
    for c in meta["clusters"]:
        lines.append(f"  cluster {c['id']}: {c['name']}  ({len(c['files'])} files, {c['diff_lines']} diff lines)")
    # applicable instruction files: every AGENTS.md / CLAUDE.md from the root down to each changed file's folder
    # (CodeRabbit's first script on most findings prints "--- Applicable instruction files ---")
    head_ref = None if meta["head"] == "WORKTREE" else meta["head"]
    dirs = {""}
    for f in files:
        parts = f["path"].split("/")[:-1]
        for k in range(1, len(parts) + 1):
            dirs.add("/".join(parts[:k]))
    found = []
    for dname in sorted(dirs):
        for name in ("AGENTS.md", "CLAUDE.md"):
            path = f"{dname}/{name}" if dname else name
            if head_ref:
                ok = subprocess.run(["git", "cat-file", "-e", f"{head_ref}:{path}"],
                                    capture_output=True).returncode == 0
            else:
                ok = os.path.isfile(path)
            if ok:
                found.append(path)
    meta["instructions"] = found
    write(out, "meta.json", json.dumps(meta, indent=1, ensure_ascii=False))
    lines.append("instruction files: " + (", ".join(found) or "none"))
    write(out, "summary.txt", "\n".join(lines) + "\n")
    write(out, "pr.md", f"# {meta['title']}\n\n{meta['body']}\n\n" + "".join(
        f"\n---\n## Linked issue #{i['number']}: {i['title']} ({i['state']})\n\n{i['body']}\n" for i in meta["issues"]))
    print("\n".join(lines))


def head_text(meta, path):
    if meta["head"] == "WORKTREE":
        with open(path, encoding="utf-8", errors="replace") as f:
            return f.read()
    return run("git", "show", f"{meta['head']}:{path}")


def show(out, path, lo=None, hi=None):
    meta = load(out)
    rows = head_text(meta, path).splitlines()
    if lo and hi is None and re.fullmatch(r"\d+-\d+(,\d+-\d+)*", lo):
        windows = [tuple(int(x) for x in w.split("-")) for w in lo.split(",")]
    else:
        windows = [(int(lo or 1), int(hi or len(rows)))]
    for n, (a, b) in enumerate(windows):
        if n:
            sys.stdout.write("   ...\n")
        for i in range(max(1, a) - 1, min(len(rows), b)):
            sys.stdout.write(f"{i + 1:6}\t{rows[i]}\n")


def outline(out, path, match=None):
    """ast-grep outline of path at the reviewed head (the blob goes to <out>/blobs, keeping its extension)."""
    meta = load(out)
    src = path
    if meta["head"] != "WORKTREE":
        src = os.path.join(out, "blobs", path.replace("/", "__"))
        os.makedirs(os.path.dirname(src), exist_ok=True)
        with open(src, "w", encoding="utf-8", newline="\n") as f:
            f.write(head_text(meta, path))
    cmd = ["ast-grep", "outline", src, "--items", "all"] + (["--match", match] if match else [])
    # ast-grep is an npm shim on Windows (ast-grep.cmd), which needs the shell to start
    p = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace",
                       shell=os.name == "nt")
    sys.stdout.write((p.stdout or p.stderr).replace(src, path))


def dep(out, name):
    """Pinned version of a dependency at the reviewed head, and where its source is on this machine."""
    meta = load(out)
    lock = head_text(meta, "Cargo.lock")
    home = os.environ.get("CARGO_HOME") or os.path.join(os.path.expanduser("~"), ".cargo")
    hits = re.findall(r'\[\[package\]\]\nname = "' + re.escape(name)
                      + r'"\nversion = "([^"]+)"\n(?:source = "([^"]+)")?', lock)
    if not hits:
        print(f"{name}: not in Cargo.lock at the head (not a dependency)")
        return
    for version, source in hits:
        print(f"{name} {version}  {source or '(workspace path)'}")
        dirs = []
        if source.startswith("registry+"):
            reg = os.path.join(home, "registry", "src")
            for idx in sorted(os.listdir(reg)) if os.path.isdir(reg) else []:
                d = os.path.join(reg, idx, f"{name}-{version}")
                if os.path.isdir(d):
                    dirs.append(d)
            print(f"  docs.rs source: https://docs.rs/crate/{name}/{version}/source/")
        elif source.startswith("git+"):
            m = re.search(r"/([^/?#]+?)(?:\.git)?(?:\?[^#]*)?#([0-9a-f]{7,40})$", source)
            co = os.path.join(home, "git", "checkouts")
            if m and os.path.isdir(co):
                repo, rev = m.groups()
                for r in sorted(os.listdir(co)):
                    if r.rsplit("-", 1)[0] == repo:
                        d = os.path.join(co, r, rev[:7])
                        if os.path.isdir(d):
                            dirs.append(d)
        for d in dirs:
            print(f"  local source: {d}")
        if source and not dirs:
            print("  no local source (run cargo fetch, or read docs.rs / the git rev at exactly this version)")


def grep(out, args):
    meta = load(out)
    if "--" in args:
        k = args.index("--")
        opts, paths = args[:k], args[k + 1:]
    else:
        opts, paths = args, []
    cmd = ["git", "grep", "-n", "-I", *opts]
    if meta["head"] != "WORKTREE":
        cmd.append(meta["head"])
    cmd += ["--", *paths] if paths else []
    p = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace")
    text = p.stdout
    if meta["head"] != "WORKTREE":
        text = text.replace(meta["head"] + ":", "")
    sys.stdout.write(text)


def diff(out, paths):
    meta = load(out)
    ref = [meta["merge_base"]] if meta["head"] == "WORKTREE" else [meta["merge_base"], meta["head"]]
    sys.stdout.write(run("git", "diff", "-U8", *ref, "--", *paths))


def badge(b):
    """Severity, category, effort and title of one CodeRabbit finding, in either badge format:
    new: **<img> Major** · **Functional Correctness** · **Quick win**
    old: **<emoji> Functional Correctness** | **<emoji> Major** | **<emoji> Quick win**"""
    m = re.search(r'alt=""></picture> (\w+)\*\* · \*\*([^*]+)\*\*(?: · \*\*([^*]+)\*\*)?', b)
    if m:
        sev, cat, eff = m.group(1), m.group(2), m.group(3) or ""
    else:
        m = re.search(r"^\*\*\W*([A-Z][^*|]+?)\*\* \| \*\*\W*(Critical|Major|Minor|Trivial|Info)\*\*"
                      r"(?: \| \*\*\W*([^*]+?)\*\*)?\s*$", b, re.M)
        if not m:
            return None
        cat, sev, eff = m.group(1), m.group(2), m.group(3) or ""
    t = re.findall(r"^\*\*([^<*][^*]+)\*\*\s*$", b[m.end():], re.M)
    return {"severity": sev, "category": cat.strip(), "effort": eff.strip(), "title": t[0].strip() if t else "?"}


def cr(out, n):
    """CodeRabbit's inline findings on PR n, plus the commit range of its first review."""
    os.makedirs(out, exist_ok=True)
    raw = run("gh", "api", f"repos/{REPO}/pulls/{n}/comments", "--paginate", "--jq",
              '.[]|select(.user.login=="coderabbitai[bot]")|{path,line,original_line,commit_id,original_commit_id,body}|@json')
    revs = run("gh", "api", f"repos/{REPO}/pulls/{n}/reviews", "--paginate", "--jq",
               '.[]|select(.user.login=="coderabbitai[bot]")|{commit_id,body}|@json')
    rows = []
    for line in raw.splitlines():
        c = json.loads(line)
        b = c["body"]
        f = badge(b)
        if not f:
            continue
        rows.append({"path": c["path"], "line": c["line"] or c["original_line"], "commit": c["original_commit_id"],
                     **f, "addressed": "Addressed in commit" in b or "addressed by" in b})
    # AutoCraft: "**1. Medium** title" under an "AI-generated review" line
    auto = run("gh", "api", f"repos/{REPO}/pulls/{n}/comments", "--paginate", "--jq",
               '.[]|select(.user.login|startswith("autocraft"))|{path,line,original_line,original_commit_id,body}|@json')
    for line in auto.splitlines():
        c = json.loads(line)
        m = re.search(r"^\*\*\d+\. ([^*]+)\*\* (.+)$", c["body"], re.M)
        if m:
            rows.append({"path": c["path"], "line": c["line"] or c["original_line"] or 0,
                         "commit": c["original_commit_id"], "severity": m.group(1).strip(), "category": "AutoCraft",
                         "effort": "", "title": m.group(2).strip(), "addressed": False})
    first = None
    for line in revs.splitlines():
        r = json.loads(line)
        # "Outside diff range comments (N)" live in the review body, not in the inline comments
        body = re.sub(r"^> ?", "", r["body"] or "", flags=re.M)
        k = body.find("Outside diff range comments")
        if k >= 0:
            seg = body[k:]
            end = re.search(r"<summary>[^<]*(?:Nitpick|Duplicate|Review info|Comments suppressed)", seg)
            seg = seg[:end.start()] if end else seg
            locs = list(re.finditer(r"^`([^`\s]+):(\d+)(?:-\d+)?`\s*$", seg, re.M))
            for i, loc in enumerate(locs):
                f = badge(seg[loc.end():locs[i + 1].start() if i + 1 < len(locs) else len(seg)])
                if f:
                    rows.append({"path": loc.group(1), "line": int(loc.group(2)), "commit": r["commit_id"],
                                 **f, "addressed": False, "outside_diff": True})
        # the body's other two lists (since December 2026): "Additional comments" the bot could not settle, and
        # "Architecture findings", a paragraph without a place about how two parts hand work to each other
        for path, line, title in re.findall(
                r"<li><div><code>([^<]+)</code>, lines? <code>(\d+)[^<]*</code>.*?</div>.*?"
                r"<strong>(?!Unverified|Functional|Minor|Major)([^<]{15,})</strong>", r["body"] or "", re.S):
            rows.append({"path": path, "line": int(line), "commit": r["commit_id"], "severity": "Open", "category": "additional comment",
                         "effort": "", "title": html.unescape(title), "addressed": False})
        for text in re.findall(r"actionable-architecture-row:start -->(.*?)<!-- actionable-architecture-row:end", r["body"] or "", re.S):
            text = html.unescape(re.sub(r"\s+", " ", re.sub(r"<!--.*?-->|<[^>]+>", " ", text, flags=re.S))).strip()
            rows.append({"path": "(architecture)", "line": 0, "commit": r["commit_id"], "severity": "Arch", "category": "hand-off",
                         "effort": "", "title": text, "addressed": False})
        m = re.search(r"between ([0-9a-f]{40}) and ([0-9a-f]{40})", r["body"])
        if first is None and (m or "Actionable comments posted" in r["body"]):
            first = {"commit": r["commit_id"], "range": m.groups() if m else None}
    data = {"pr": n, "first_review": first, "findings": rows}
    write(out, f"cr-{n}.json", json.dumps(data, indent=1, ensure_ascii=False))
    print(f"first reviewed commit: {first['commit'] if first else '?'}")
    for r in rows:
        tag = "  (outside diff)" if r.get("outside_diff") else ""
        print(f"{r['commit'][:9]} {r['severity']:5} {r['category'][:22]:22} {r['path']}:{r['line']}  {r['title']}{tag}")


def main():
    # python -I ignores PYTHONIOENCODING; source has glyphs like the Shift/Option signs that cp1252 cannot print
    for s in (sys.stdout, sys.stderr):
        try:
            s.reconfigure(encoding="utf-8", errors="replace")
        except (AttributeError, ValueError):
            pass
    a = sys.argv[1:]
    if len(a) < 2:
        sys.stderr.write(__doc__)
        sys.exit(1)
    cmd, out = a[0], a[1]
    if cmd == "prep":
        head = a[a.index("--head") + 1] if "--head" in a else None
        base = a[a.index("--base") + 1] if "--base" in a else None
        prep(out, a[2], head, base)
    elif cmd == "show":
        show(out, *a[2:5])
    elif cmd == "grep":
        grep(out, a[2:])
    elif cmd == "outline":
        outline(out, a[2], a[3] if len(a) > 3 else None)
    elif cmd == "dep":
        dep(out, a[2])
    elif cmd == "diff":
        diff(out, a[2:])
    elif cmd == "cr":
        cr(out, int(a[2]))
    else:
        sys.stderr.write(__doc__)
        sys.exit(1)


if __name__ == "__main__":
    main()
