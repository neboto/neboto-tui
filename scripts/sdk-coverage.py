#!/usr/bin/env python3
"""Report the read-only SDK operations neboto never calls, per aws-sdk crate.

A gap finder, not a guard: an unused `describe_*` / `list_*` / `get_*` is
often a resource type or detail we don't show (FSx File Caches went
unnoticed this way). Many are unused on purpose; this only lists them.

How "used" is decided: a crate's operation counts as called when `.<op>()`
appears in a src/ file that touches that crate — it names `aws_sdk_<crate>`
or calls one of its `*_client()` accessors from src/aws/client.rs. Files
using two crates can credit an op name both have (list_tags_for_resource)
to both, so a shared name can read "used" when only one crate calls it.

Usage: scripts/sdk-coverage.py [--json] [--all] [crate ...]
       scripts/sdk-coverage.py --since <git-ref> [--all]
  --all    also list the ops NOT_GAPS hides (catalog, secret-returning, tags)
  --since  only the read ops the SDK crates gained between the Cargo.lock at
           <git-ref> and the current one. Run it on the monthly crates PR
           (`--since origin/main`): a new op is often a new resource type.
           Needs both versions in the cargo registry; building each side once
           fetches them.

Not run in CI, on purpose: as a gate it would fail the grouped Dependabot PR
most months, and the decision (#421) was a report, not a check.
"""
import json, os, re, subprocess, sys, pathlib

ROOT = pathlib.Path(__file__).resolve().parent.parent
READ = re.compile(r"^(describe|list|get|lookup|search|batch_get)_")

# Ops that are never a gap, hidden unless --all. Each pattern says why.
NOT_GAPS = [
    # AWS's catalog, not the account: what you *could* buy or pick.
    (r"offerings?$|orderable|_engine_versions$|default_.*parameters|engine_default|"
     r"event_categories$|_options$|instance_type_(limits|details)|compatible_versions|"
     r"cluster_tracks|cluster_versions|major_engine|platform_versions|source_regions|"
     r"valid_db_instance_modifications|allowed_node_type", "catalog"),
    # Returns a credential, token or secret: never called (CLAUDE.md, Secrets).
    # (list_*_credentials lists metadata only, so it stays a candidate.)
    (r"^(get|batch_get)_.*(credentials|token|password|secret_value)|^get_random_password$", "secret"),
    # Tags already arrive with the resource or through ListTimeTags.
    (r"^(list_tags|describe_tags|list_tags_for_resource|get_tags)$", "tags"),
]


def not_a_gap(op):
    for pat, why in NOT_GAPS:
        if re.search(pat, op):
            return why
    return None


def crates():
    meta = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked"], cwd=ROOT))
    out = {}
    for pkg in meta["packages"]:
        if not pkg["name"].startswith("aws-sdk-"):
            continue
        opdir = pathlib.Path(pkg["manifest_path"]).parent / "src" / "operation"
        if not opdir.is_dir():
            continue
        ops = {e.name[:-3] if e.suffix == ".rs" else e.name for e in opdir.iterdir()}
        out[pkg["name"].removeprefix("aws-sdk-")] = sorted(o for o in ops if READ.match(o))
    return out


def accessors():
    text = (ROOT / "src/aws/client.rs").read_text()
    acc = {}
    for m in re.finditer(r"fn ([a-z0-9_]+_client)\(&self\) -> aws_sdk_([a-z0-9]+)::Client", text):
        acc.setdefault(m.group(2), []).append(m.group(1))
    return acc


def lock_versions(text):
    """{crate suffix: version} for the aws-sdk-* packages in a Cargo.lock."""
    out = {}
    for m in re.finditer(r'name = "aws-sdk-([a-z0-9]+)"\nversion = "([^"]+)"', text):
        out[m.group(1)] = m.group(2)
    return out


def registry_ops(crate, version):
    """Read ops of one crate version from the cargo registry, or None."""
    home = pathlib.Path(os.environ.get("CARGO_HOME", pathlib.Path.home() / ".cargo"))
    for src in (home / "registry" / "src").glob(f"*/aws-sdk-{crate}-{version}/src/operation"):
        names = {e.name[:-3] if e.suffix == ".rs" else e.name for e in src.iterdir()}
        return {o for o in names if READ.match(o)}
    return None


def since(ref, show_all):
    old = lock_versions(subprocess.check_output(["git", "show", f"{ref}:Cargo.lock"], cwd=ROOT, text=True))
    new = lock_versions((ROOT / "Cargo.lock").read_text())
    missing, hidden, found = [], 0, False
    for crate, ver in sorted(new.items()):
        was = old.get(crate)
        if was is None or was == ver:
            continue  # a newly added crate is a feature, not an update
        before, after = registry_ops(crate, was), registry_ops(crate, ver)
        if before is None or after is None:
            missing.append(f"aws-sdk-{crate} {was if before is None else ver}")
            continue
        added = sorted(after - before)
        if not show_all:
            hidden += sum(1 for o in added if not_a_gap(o))
            added = [o for o in added if not not_a_gap(o)]
        if added:
            found = True
            print(f"{crate} {was} -> {ver}: {', '.join(added)}")
    if not found:
        print(f"no new read operations since {ref}")
    if hidden:
        print(f"({hidden} more hidden as not gaps; --all shows them)")
    if missing:
        print("not in the cargo registry, so not compared (build that lock once to fetch them):\n  "
              + "\n  ".join(missing))


def main():
    as_json = "--json" in sys.argv
    show_all = "--all" in sys.argv
    if "--since" in sys.argv:
        i = sys.argv.index("--since")
        if i + 1 >= len(sys.argv):
            sys.exit("--since needs a git ref, e.g. origin/main")
        return since(sys.argv[i + 1], show_all)
    only = [a for a in sys.argv[1:] if not a.startswith("--")]
    universe, acc = crates(), accessors()
    files = []
    for p in sorted((ROOT / "src").rglob("*.rs")):
        if "harness_tests" in p.parts or p.name == "client.rs":
            continue
        text = re.sub(r"(?m)//[^\n]*$", "", p.read_text(encoding="utf-8"))
        files.append((p.relative_to(ROOT), text))

    report = {}
    for crate, ops in sorted(universe.items()):
        if only and crate not in only:
            continue
        marks = [f"aws_sdk_{crate}"] + [f".{a}()" for a in acc.get(crate, [])]
        touching = [(p, t) for p, t in files if any(m in t for m in marks)]
        used = {op for op in ops for _, t in touching
                if re.search(rf"\.{op}\(\s*\)", t)}
        unused = [o for o in ops if o not in used]
        report[crate] = {
            "files": sorted({str(p) for p, t in touching if p.parts[:3] == ("src", "aws", "services")}),
            "used": sorted(used),
            "unused": unused if show_all else [o for o in unused if not not_a_gap(o)],
            "filtered": {} if show_all else {o: not_a_gap(o) for o in unused if not_a_gap(o)},
        }

    if as_json:
        print(json.dumps(report, indent=1))
        return
    for crate, r in sorted(report.items(), key=lambda kv: -len(kv[1]["unused"])):
        n = len(r["used"]) + len(r["unused"]) + len(r["filtered"])
        hidden = f", {len(r['filtered'])} hidden as not gaps" if r["filtered"] else ""
        print(f"\n## {crate}  {len(r['used'])}/{n} read ops used{hidden}  ({', '.join(r['files']) or 'no service file'})")
        for op in r["unused"]:
            print(f"   - {op}")


if __name__ == "__main__":
    main()
