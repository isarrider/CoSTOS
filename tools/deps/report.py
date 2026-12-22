#!/usr/bin/env python3
"""Monthly dependency report (ARCHITECTURE 8.9): what is behind, as
Markdown, for the job summary and an issue. No pull requests: updating
stays a deliberate commit (CONTRIBUTING: one per topic, the full checks).

    python3 tools/deps/report.py > report.md

Run from the repository root with cargo on the PATH. What it looks at:

| Part | Source | 🟢 / 🟡 / 🔴 |
|---|---|---|
| Rust | `rust-toolchain.toml` against the newest stable release | same / newer patch or one or two minors / three or more minors behind |
| Direct dependencies | every crate's `Cargo.toml`, `Cargo.lock`, `cargo update --dry-run --verbose`, crates.io | newest / `cargo update` would take a newer one / the newest is outside the requirement (a `Cargo.toml` change) |
| Indirect dependencies | `cargo update --dry-run --verbose` | counts, the list folded |
| GitHub Actions | `uses:` in `.github/workflows`, their latest releases | same major / newer major |
| Docker base image | `FROM` in the `Dockerfile`, Debian's current stable | the image's Debian is stable / an older release |

Each source that can't be reached (no network, an API limit) gives a
"couldn't check" line instead of failing the report: a missing answer
mustn't hide the others. Security advisories are the weekly cargo deny
run's job (workflow Dependencies), not this report's.
"""

import json
import os
import re
import subprocess
import sys
import time
import tomllib
import urllib.request

UA = "CoSTOS-dependency-report (https://github.com/isarrider/CoSTOS)"


def fetch(url, headers=None):
    """GET a URL as text; None on any failure (the report goes on)."""
    req = urllib.request.Request(url, headers={"User-Agent": UA, **(headers or {})})
    try:
        with urllib.request.urlopen(req, timeout=20) as r:
            return r.read().decode("utf-8", "replace")
    except Exception as e:  # noqa: BLE001 - any failure is "couldn't check"
        print(f"note: {url}: {e}", file=sys.stderr)
        return None


def github(path):
    """The GitHub API (with the workflow's token if there is one)."""
    h = {"Accept": "application/vnd.github+json"}
    tok = os.environ.get("GITHUB_TOKEN") or os.environ.get("GH_TOKEN")
    if tok:
        h["Authorization"] = f"Bearer {tok}"
    t = fetch(f"https://api.github.com/{path}", h)
    return json.loads(t) if t else None


def ver(s):
    """'1.97.1' -> (1, 97, 1); pre-release suffixes dropped."""
    nums = re.findall(r"\d+", s.split("-")[0].split("+")[0])
    return tuple(int(n) for n in nums[:3]) + (0,) * (3 - len(nums[:3]))


def compatible(req_version, newest):
    """Is `newest` inside a caret requirement like '1', '0.27', '1.0.3'?
    Cargo's rule: the left-most non-zero part must stay the same."""
    r = ver(req_version)
    n = ver(newest)
    parts = len(re.findall(r"\d+", req_version))
    if r[0] != 0 or parts == 1:
        return n[0] == r[0]
    if r[1] != 0 or parts == 2:
        return n[0] == 0 and n[1] == r[1]
    return n[:3] == r[:3]


# ---------------------------------------------------------------- Rust


def rust_part():
    with open("rust-toolchain.toml", "rb") as f:
        pinned = tomllib.load(f)["toolchain"]["channel"]
    newest = None
    t = fetch("https://static.rust-lang.org/dist/channel-rust-stable.toml")
    if t:
        m = re.search(r'\[pkg\.rust\]\s*\nversion = "([0-9.]+)', t)
        newest = m.group(1) if m else None
    if not newest:
        rel = github("repos/rust-lang/rust/releases/latest")
        newest = rel.get("tag_name") if isinstance(rel, dict) else None
    out = ["## Rust", ""]
    if not newest:
        return out + [f"Pinned **{pinned}**; couldn't check the newest release.", ""]
    p, n = ver(pinned), ver(newest)
    behind = n[1] - p[1] if n[0] == p[0] else 99
    if n <= p:
        rating = "🟢"
    elif behind <= 2:
        rating = "🟡"
    else:
        rating = "🔴"
    out += [
        "| Pinned | Newest stable | Rating |",
        "|---|---|---|",
        f"| {pinned} | {newest} | {rating} |",
        "",
    ]
    if n > p:
        out += [
            "To update: `channel` in `rust-toolchain.toml` and `rust-version` in "
            "`Cargo.toml` in one commit, then the new clippy lints in the commits "
            "after it (ARCHITECTURE 6.3, \"Rust version\").",
            "",
        ]
    return out


# -------------------------------------------------------- dependencies


def cargo_update_dry_run():
    """`cargo update --dry-run --verbose`: {name: (old, new)} it would
    update, {name: (locked, available)} it holds back."""
    p = subprocess.run(
        ["cargo", "update", "--dry-run", "--verbose"],
        capture_output=True, text=True,
    )
    updates, held = {}, {}
    for line in (p.stderr + p.stdout).splitlines():
        m = re.match(r"\s*Updating (\S+) v(\S+) -> v(\S+)", line)
        if m:
            updates[m.group(1)] = (m.group(2), m.group(3))
        m = re.match(r"\s*Unchanged (\S+) v(\S+) \(available: v(\S+)\)", line)
        if m:
            held[m.group(1)] = (m.group(2), m.group(3))
    return updates, held, p.returncode


def direct_dependencies():
    """{name: requirement} of every non-path dependency of the
    workspace's crates (the newest requirement if crates differ)."""
    meta = json.loads(subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"],
        capture_output=True, text=True, check=True,
    ).stdout)
    deps = {}
    for pkg in meta["packages"]:
        for d in pkg["dependencies"]:
            if d.get("path"):
                continue
            req = d["req"].lstrip("^=~ ")
            if d["name"] not in deps or ver(req) > ver(deps[d["name"]]):
                deps[d["name"]] = req
    return deps


def locked_versions():
    with open("Cargo.lock", "rb") as f:
        lock = tomllib.load(f)
    out = {}
    for p in lock.get("package", []):
        # Two versions of one crate: the newest is the one we choose.
        if p["name"] not in out or ver(p["version"]) > ver(out[p["name"]]):
            out[p["name"]] = p["version"]
    return out


def crates_io_newest(name):
    t = fetch(f"https://crates.io/api/v1/crates/{name}")
    time.sleep(1)  # crates.io's crawler policy: at most one request a second
    if not t:
        return None
    try:
        return json.loads(t)["crate"]["max_stable_version"]
    except (KeyError, ValueError):
        return None


def dependency_part():
    deps = direct_dependencies()
    locked = locked_versions()
    updates, held, rc = cargo_update_dry_run()
    out = ["## Direct dependencies", ""]
    if rc != 0:
        out += ["`cargo update --dry-run` failed; the compatible updates are missing below.", ""]
    out += [
        "| Crate | Requirement | Locked | `cargo update` takes | Newest | Rating |",
        "|---|---|---|---|---|---|",
    ]
    counts = {"🟢": 0, "🟡": 0, "🔴": 0, "❔": 0}
    for name in sorted(deps):
        req, have = deps[name], locked.get(name, "?")
        takes = updates.get(name, (None, None))[1] or "—"
        newest = crates_io_newest(name)
        if newest is None:
            rating = "❔"
        elif not compatible(req, newest):
            rating = "🔴"
        elif ver(newest) > ver(have):
            rating = "🟡"
        else:
            rating = "🟢"
        counts[rating] += 1
        out.append(f"| {name} | {req} | {have} | {takes} | {newest or 'couldn’t check'} | {rating} |")
    out += [
        "",
        f"{counts['🟢']} up to date, {counts['🟡']} with a compatible update "
        f"(`cargo update -p <crate>`), {counts['🔴']} with a newer version outside "
        f"the requirement (a `Cargo.toml` change, read its changelog)"
        + (f", {counts['❔']} not checked" if counts["❔"] else "") + ".",
        "",
        "## Indirect dependencies",
        "",
    ]
    indirect_up = {k: v for k, v in updates.items() if k not in deps}
    indirect_held = {k: v for k, v in held.items() if k not in deps}
    out.append(
        f"`cargo update` would update **{len(indirect_up)}** and holds back "
        f"**{len(indirect_held)}** (a dependency's requirement, or the minimum Rust "
        f"version, keeps them)."
    )
    if indirect_up or indirect_held:
        out += ["", "<details><summary>List</summary>", "",
                "| Crate | Locked | Newer | |", "|---|---|---|---|"]
        for k, (a, b) in sorted(indirect_up.items()):
            out.append(f"| {k} | {a} | {b} | compatible |")
        for k, (a, b) in sorted(indirect_held.items()):
            out.append(f"| {k} | {a} | {b} | held back |")
        out += ["", "</details>"]
    out.append("")
    return out, counts


# ------------------------------------------------------- GitHub Actions


def actions_part():
    uses = {}
    for fn in sorted(os.listdir(".github/workflows")):
        if not fn.endswith((".yml", ".yaml")):
            continue
        with open(os.path.join(".github/workflows", fn)) as f:
            for m in re.finditer(r"uses:\s*([\w.-]+/[\w.-]+)@(v?[\w.]+)", f.read()):
                uses.setdefault((m.group(1), m.group(2)), set()).add(fn)
    out = ["## GitHub Actions", "", "| Action | Used | Newest release | Workflows | Rating |",
           "|---|---|---|---|---|"]
    behind, unchecked = 0, 0
    for (action, tag), files in sorted(uses.items()):
        rel = github(f"repos/{action}/releases/latest")
        newest = rel.get("tag_name") if isinstance(rel, dict) else None
        if not newest:
            rating, shown = "❔", "couldn’t check"
            unchecked += 1
        else:
            shown = newest
            rating = "🟢" if ver(newest)[0] <= ver(tag)[0] else "🔴"
            behind += rating == "🔴"
        out.append(f"| {action} | {tag} | {shown} | {', '.join(sorted(files))} | {rating} |")
    out += ["", "A newer major version may change inputs: read its release notes first.", ""]
    return out, behind, unchecked


# --------------------------------------------------------- Docker image


def docker_part():
    with open("Dockerfile") as f:
        froms = re.findall(r"^FROM\s+(?:--\S+\s+)*(\S+)", f.read(), re.M)
    images = [i for i in froms if i != "scratch"]
    stable = None
    t = fetch("https://deb.debian.org/debian/dists/stable/Release")
    if t:
        m = re.search(r"^Codename:\s*(\S+)", t, re.M)
        stable = m.group(1) if m else None
    out = ["## Docker base image", "", "| Image | Debian | Debian stable | Rating |",
           "|---|---|---|---|"]
    for img in images:
        codename = next((c for c in ("bookworm", "trixie", "forky", "duke", "bullseye")
                         if c in img), "—")
        if stable is None or codename == "—":
            rating = "❔"
        else:
            rating = "🟢" if codename == stable else "🟡"
        out.append(f"| {img} | {codename} | {stable or 'couldn’t check'} | {rating} |")
    out += ["", "Only the build stage uses it (the image is `FROM scratch`); the Rust "
            "inside it is the pinned one from `rust-toolchain.toml`.", ""]
    return out


def main():
    month = time.strftime("%Y-%m", time.gmtime())
    rust = rust_part()
    deps, counts = dependency_part()
    acts, acts_behind, acts_unchecked = actions_part()
    docker = docker_part()
    head = [
        f"# Dependency report {month}",
        "",
        f"Direct dependencies: {counts['🟢']} 🟢, {counts['🟡']} 🟡, {counts['🔴']} 🔴; "
        f"GitHub Actions behind a major version: {acts_behind}"
        + (f" ({acts_unchecked} not checked)" if acts_unchecked else "")
        + ". "
        "Nothing is updated automatically: each update is a commit of its own "
        "with the full checks (CONTRIBUTING). Advisories: the weekly cargo deny run.",
        "",
    ]
    print("\n".join(head + rust + deps + acts + docker))


if __name__ == "__main__":
    main()
