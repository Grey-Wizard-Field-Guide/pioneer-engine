#!/usr/bin/env python3
"""The licence audit, run at every release.

For one part of Pioneer Engine it reads what ships, from the source being cut:
  --cargo DIR       a Cargo workspace: every crate linked into its programs (`cargo metadata --locked`, normal
                    dependencies for the release target; build tools and test-only crates are not shipped)
  --external DIR    the same for another project's workspace that we build: its own crates are third-party too, and
                    the notice names them as its makers' work, not ours (say what was built in --title)
  --python DIR      a Python environment's site-packages: every installed package's metadata
and writes, into --out:
  THIRD-PARTY.md    every third-party part by name, version and the licence it declares
  licences/<name>-<version>/   the licence and NOTICE files each part ships
  NOTICE            the part's notice: ours, then every upstream NOTICE file (Apache-2.0 §4(d)), then where to get
                    the source of each MPL-2.0 part (MPL-2.0 §3.2(a))

It stops the cut (exit 2) when a part's licence is not on the allowed list, naming GPL and AGPL hits first. A part
whose metadata names no licence stops it too, unless tools/licence-overrides.toml records what its project states
and why.

    tools/licence_audit.py --part installer --cargo . --target x86_64-unknown-linux-musl --out dist/third-party
"""
import argparse, json, re, shutil, subprocess, sys, tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
# Licences a part may carry under an Apache-2.0 product. MPL-2.0 only for files shipped unchanged.
ALLOWED = {
    "MIT", "MIT-0", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause", "0BSD", "ISC",
    "Zlib", "Unicode-3.0", "Unicode-DFS-2016", "CDLA-Permissive-2.0", "BSL-1.0", "Unlicense", "CC0-1.0", "WTFPL",
    "MPL-2.0", "PSF-2.0", "Python-2.0",
}
STOP_FIRST = re.compile(r"\b(A?GPL|LGPL)", re.I)  # named first in a stop (LGPL only when it is not one choice of several)
# Common non-SPDX spellings in package metadata.
SPELLINGS = {"apache 2": "Apache-2.0", "apache 2.0": "Apache-2.0", "apache-2": "Apache-2.0", "apache license 2.0": "Apache-2.0",
             "apache software license": "Apache-2.0", "mit license": "MIT", "bsd": "BSD-3-Clause", "bsd license": "BSD-3-Clause",
             "new bsd": "BSD-3-Clause", "bsd-3": "BSD-3-Clause", "isc license": "ISC", "mpl 2.0": "MPL-2.0",
             "mozilla public license 2.0 (mpl 2.0)": "MPL-2.0", "psf": "PSF-2.0", "python software foundation license": "PSF-2.0"}
CLASSIFIERS = {"MIT License": "MIT", "Apache Software License": "Apache-2.0", "BSD License": "BSD-3-Clause",
               "ISC License (ISCL)": "ISC", "Mozilla Public License 2.0 (MPL 2.0)": "MPL-2.0",
               "Python Software Foundation License": "PSF-2.0", "The Unlicense (Unlicense)": "Unlicense"}
LICENCE_FILE = re.compile(r"^(LICEN[CS]E|COPYING|NOTICE|UNLICENSE|COPYRIGHT|AUTHORS)([-._].*)?$", re.I)


def allowed(expr):
    """An SPDX expression is allowed if every AND term is, and an OR has at least one allowed choice."""
    e = expr.replace("/", " OR ").strip()
    if not e:
        return False
    e = re.sub(r"\s+", " ", e)
    # Split on top-level OR (parentheses taken as groups).
    def split(s, op):
        out, depth, cur = [], 0, ""
        for tok in re.split(r"(\(|\)| )", s):
            if tok == "(":
                depth += 1
            elif tok == ")":
                depth -= 1
            if depth == 0 and tok == op:
                out.append(cur.strip()); cur = ""
            else:
                cur += tok
        out.append(cur.strip())
        return [x for x in out if x]
    def ok(s):
        s = s.strip()
        while s.startswith("(") and s.endswith(")"):
            s = s[1:-1].strip()
        ors = split(s, "OR")
        if len(ors) > 1:
            return any(ok(x) for x in ors)
        ands = split(s, "AND")
        if len(ands) > 1:
            return all(ok(x) for x in ands)
        return s in ALLOWED
    return ok(e)


def normalise(lic):
    l = (lic or "").strip()
    return SPELLINGS.get(l.lower(), l)


def repo_key(url):
    """github.com/<owner>/<repo> as a folder name, in lower case: github.com__<owner>__<repo>."""
    m = re.match(r"(?:https?://|git\+https?://)?(?:www\.)?([^/]+)/([^/]+)/([^/#?]+)", url or "")
    return "__".join([m[1], m[2], m[3].removesuffix(".git")]).lower() if m else "-"  # owners differ in case


def copy_licence_files(src_dir, dest):
    found = []
    if not src_dir.is_dir():
        return found
    for f in sorted(src_dir.iterdir()):
        if f.is_file() and LICENCE_FILE.match(f.name):
            dest.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(f, dest / f.name)
            found.append(f.name)
    return found


def cargo_parts(ws, target, external=False):
    args = ["cargo", "metadata", "--format-version", "1", "--locked"]
    if target:
        args += ["--filter-platform", target]
    m = json.loads(subprocess.run(args, cwd=ws, check=True, capture_output=True, text=True).stdout)
    members = set(m["workspace_members"])
    nodes = {n["id"]: n for n in m["resolve"]["nodes"]}
    seen, stack = set(), list(members)
    while stack:
        i = stack.pop()
        if i in seen:
            continue
        seen.add(i)
        for d in nodes[i]["deps"]:
            if any(k["kind"] is None for k in d["dep_kinds"]):  # normal dependencies: what is linked in
                stack.append(d["pkg"])
    pk = {p["id"]: p for p in m["packages"]}
    out, ours = [], []
    for i in seen:
        p = pk[i]
        if i in members and not external:
            ours.append((p["name"], p.get("license")))
            continue
        out.append({"name": p["name"], "version": p["version"], "licence": p.get("license") or "",
                    "source": p.get("repository") or "", "dir": Path(p["manifest_path"]).parent, "kind": "Rust crate"})
    return out, ours, {Path(pk[i]["manifest_path"]).parent.resolve() for i in members}


def python_parts(site):
    out = []
    for info in sorted(Path(site).glob("*.dist-info")):
        meta = (info / "METADATA").read_text(errors="replace") if (info / "METADATA").exists() else ""
        head = meta.split("\n\n", 1)[0]
        field = lambda k: next((l.split(":", 1)[1].strip() for l in head.splitlines() if l.lower().startswith(k.lower() + ":")), "")
        name, version = field("Name"), field("Version")
        lic = field("License-Expression") or field("License")
        if not lic or len(lic) > 80:  # a pasted licence text, not a name
            cls = [l.split("::")[-1].strip() for l in head.splitlines() if l.startswith("Classifier: License ::")]
            lic = " OR ".join(CLASSIFIERS.get(c, c) for c in cls) if cls else ""
        src = ""
        for l in head.splitlines():
            if l.startswith("Project-URL:") and any(k in l.lower() for k in ("source", "repository", "code")):
                src = l.split(",", 1)[-1].strip(); break
        if not src:
            src = field("Home-page")
        dirs = [info, info / "licenses", info / "licenses" / "LICENSES"]
        out.append({"name": name, "version": version, "licence": normalise(lic), "source": src, "dirs": dirs,
                    "kind": "Python package"})
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--part", required=True)
    ap.add_argument("--title", default="", help="the name its NOTICE and THIRD-PARTY.md give it (default: Pioneer Engine: PART)")
    ap.add_argument("--cargo", action="append", default=[])
    ap.add_argument("--external", action="append", default=[])
    ap.add_argument("--target", default="")
    ap.add_argument("--python", action="append", default=[])
    ap.add_argument("--out", required=True)
    ap.add_argument("--overrides", default=str(HERE / "licence-overrides.toml"))
    a = ap.parse_args()
    if a.external and (a.cargo or a.python):
        ap.error("--external is a part of its own: its notice is not ours")
    if a.external and not a.title:
        ap.error("--external needs --title: the project, its version and where its source is")

    overrides = {}
    if Path(a.overrides).is_file():
        for o in tomllib.loads(Path(a.overrides).read_text()).get("override", []):
            overrides[o["name"].lower()] = o
    out = Path(a.out)
    if out.exists():
        shutil.rmtree(out)
    (out / "licences").mkdir(parents=True)

    parts, ours, members = [], [], set()
    for ws in a.cargo:  # FOLDER, or FOLDER=TARGET when it is built for another target than --target
        folder, _, target = ws.partition("=")
        p, o, m = cargo_parts(folder, target or a.target)
        parts += p; ours += [x for x in o if x not in ours]; members |= m
    # One workspace here can use a crate of another: that crate is ours, not a third party's.
    parts = [p for p in parts if p["dir"].resolve() not in members]
    for ws in a.external:
        parts += cargo_parts(ws, a.target, external=True)[0]
    for site in a.python:
        parts += python_parts(site)
    # One row per name and version.
    uniq = {}
    for p in parts:
        uniq.setdefault((p["name"].lower(), p["version"]), p)
    parts = sorted(uniq.values(), key=lambda p: (p["kind"], p["name"].lower(), p["version"]))

    stops, notices, mpl, missing_files = [], [], [], []
    for p in parts:
        o = overrides.get(p["name"].lower())
        if not p["licence"] and o and o.get("licence"):
            p["licence"], p["note"] = o["licence"], f"metadata names none; {o['why']}"
        if not p["source"] and o and o.get("source"):  # where its project's licence text is kept
            p["source"] = o["source"]
        if not allowed(p["licence"]):
            stops.append(p)
        dest = out / "licences" / f"{p['name']}-{p['version']}"
        found = []
        for d in ([p["dir"]] if "dir" in p else p["dirs"]):
            found += copy_licence_files(Path(d), dest)
        if not found:  # the project's own text, recorded by hand (tools/licence-texts/README.md)
            found = copy_licence_files(HERE / "licence-texts" / repo_key(p["source"]), dest)
        p["files"] = found
        if not found:
            missing_files.append(p)
        for f in found:
            if f.upper().startswith("NOTICE"):
                notices.append((p, dest / f))
        if "MPL-2.0" in p["licence"]:
            mpl.append(p)

    # THIRD-PARTY.md
    title = a.title or f"Pioneer Engine: {a.part}"
    rows = [f"# Third-party parts in {a.title or a.part}\n",
            "Every part linked into or installed with this part, by name, version and the licence it declares.",
            "Each part's own licence files are in `licences/<name>-<version>/` where it ships them.\n",
            "| Part | Kind | Version | Licence | Source | Licence file |", "|--|--|--|--|--|--|"]
    for p in parts:
        rows.append(f"| {p['name']} | {p['kind']} | {p['version']} | {p['licence'] or 'not stated'}"
                    f"{' (' + p['note'] + ')' if p.get('note') else ''} | {p['source']} | "
                    f"{'yes' if p['files'] else 'no file in the package'} |")
    (out / "THIRD-PARTY.md").write_text("\n".join(rows) + "\n")

    # NOTICE
    whose = (["Built by Pioneer Engine from its makers' source, unchanged. The work and its copyright are theirs."]
             if a.external else ["Copyright 2026 the Pioneer Engine authors.",
                                 "Licensed under the Apache License, Version 2.0 (see LICENSE)."])
    n = [title, *whose, "",
         "This part includes third-party software, listed with its licences in THIRD-PARTY.md.", ""]
    for p, f in notices:
        n += ["-" * 78, f"{p['name']} {p['version']} — its NOTICE file:", "", f.read_text(errors="replace").rstrip(), ""]
    if mpl:
        n += ["-" * 78, "Parts under the Mozilla Public License 2.0, shipped unchanged. Their source is available at:", ""]
        n += [f"  {p['name']} {p['version']}: {p['source'] or 'https://crates.io/crates/' + p['name']}" for p in mpl]
        n += [""]
    (out / "NOTICE").write_text("\n".join(n) + "\n")

    # Report
    print(f"{a.part}: {len(parts)} third-party parts; {len(notices)} upstream NOTICE files carried; "
          f"{len(mpl)} MPL-2.0 parts with source pointers; {len(missing_files)} ship no licence file")
    unlicensed = [(n_, l) for n_, l in ours if l != "Apache-2.0"]
    if unlicensed:
        print("  our own crates not declaring license = \"Apache-2.0\": " + ", ".join(f"{n_} ({l})" for n_, l in unlicensed))
    if missing_files:
        print("STOP: no licence file shipped (add the project's text to tools/licence-texts/): "
              + ", ".join(f"{p['name']} {p['version']}" for p in missing_files))
    if stops:
        stops.sort(key=lambda p: not STOP_FIRST.search(p["licence"]))
        print("STOP: licences not on the allowed list:")
        for p in stops:
            print(f"  {p['name']} {p['version']}: {p['licence'] or 'not stated'}")
        sys.exit(2)
    if unlicensed or missing_files:
        sys.exit(2)


if __name__ == "__main__":
    main()
