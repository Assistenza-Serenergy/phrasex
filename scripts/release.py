"""Publishes the installers as a GitHub Release for the auto-update. Run by the "Release" action (.github/workflows/release.yml).
First: push, and wait for the "Mac" and "Windows" actions of that commit (they start by themselves).
If it changes something for the Mac, also: gh workflow run mac.yml   -- the trials on GitHub's Macs; read their results.
Usage: python scripts/release.py "short notes" [--windows-only]   -- outward-facing: only when the user said yes."""
import datetime, json, pathlib, shutil, subprocess, sys

repo = "Assistenza-Serenergy/phrasex"
root = pathlib.Path(__file__).resolve().parent.parent
version = json.loads((root / "app/src-tauri/tauri.conf.json").read_text())["version"]
notes = next((a for a in sys.argv[1:] if a != "--windows-only"), "")
key = pathlib.Path.home() / ".tauri/phrasex-updater.key"  # signs the updates
folder = root / "target/publish"


def run(*cmd):
    return subprocess.run(cmd, check=True, stdout=subprocess.PIPE, text=True, cwd=root).stdout.strip()


def built(workflow, artifact):  # what GitHub built from this very commit
    for one in json.loads(run("gh", "run", "list", "--repo", repo, "--workflow", workflow, "--commit", commit, "--json", "databaseId")):
        jobs = json.loads(run("gh", "run", "view", str(one["databaseId"]), "--repo", repo, "--json", "jobs"))["jobs"]
        # the trials ("try") on GitHub's Macs don't block, it often has none free: read their results before publishing
        needed = [j["conclusion"] for j in jobs if not j["name"].startswith("try")]
        if needed and set(needed) == {"success"}:
            run("gh", "run", "download", str(one["databaseId"]), "--repo", repo, "--name", artifact, "--dir", str(folder))
            return
    sys.exit(f"{workflow}: no finished build of {commit[:7]}. Push it and wait for the action")


def update(file):  # what the app needs to update itself
    run("node", "app/node_modules/@tauri-apps/cli/tauri.js", "signer", "sign", "--private-key-path", str(key), "--password", "", "--app-version", version, str(file))
    return {"signature": file.with_name(file.name + ".sig").read_text().strip(), "url": f"https://github.com/{repo}/releases/download/v{version}/{file.name}"}


if not key.exists():
    sys.exit(f"Missing {key}")
commit = run("git", "rev-parse", "HEAD")
shutil.rmtree(folder, ignore_errors=True)
built("windows.yml", "phrasex-windows")
# gh keeps the file's own name: no spaces in the download URL
exe = (folder / f"Phrase X_{version}_x64-setup.exe").rename(folder / f"PhraseX_{version}_x64-setup.exe")
files = [exe]
platforms = {"windows-x86_64": update(exe)}

if "--windows-only" not in sys.argv:
    built("mac.yml", "phrasex-mac")
    dmg, app = (folder / f"PhraseX_{version}_universal.{ext}" for ext in ("dmg", "app.tar.gz"))
    if not app.exists():
        sys.exit("That Mac build is only a trial, without the real certificate: run scripts/mac-secrets.sh, then the Mac action again")
    files += [dmg, app]
    platforms |= dict.fromkeys(["darwin-aarch64", "darwin-x86_64"], update(app))

latest = folder / "latest.json"
latest.write_text(json.dumps({
    "version": version,
    "notes": notes,
    "pub_date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "platforms": platforms,
}, indent=2))
run("gh", "release", "create", f"v{version}", *map(str, files), str(latest), "--repo", repo, "--target", commit, "--title", f"Phrase X {version}", "--notes", notes)
