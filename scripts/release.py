"""Publishes the installers as a GitHub Release for the auto-update. Run by the "Release" action (.github/workflows/release.yml).
First, for the same commit: `sh scripts/mac-build.sh --publish` on the Mac, which leaves the Mac app in a draft release, and the
"Windows" action, which starts by itself at the push.
Usage: python scripts/release.py "short notes"   -- outward-facing: only when the user said yes."""
import datetime, json, pathlib, shutil, subprocess, sys

repo = "Assistenza-Serenergy/phrasex"
root = pathlib.Path(__file__).resolve().parent.parent
version = json.loads((root / "app/src-tauri/tauri.conf.json").read_text())["version"]
tag = f"v{version}"
notes = sys.argv[1] if len(sys.argv) > 1 else ""
key = pathlib.Path.home() / ".tauri/phrasex-updater.key"  # signs the updates
folder = root / "target/publish"


def run(*cmd):
    return subprocess.run(cmd, check=True, stdout=subprocess.PIPE, text=True, cwd=root).stdout.strip()


def windows():  # what GitHub built from this very commit
    runs = run("gh", "run", "list", "--repo", repo, "--workflow", "windows.yml", "--commit", commit, "--status", "success", "--json", "databaseId")
    for one in json.loads(runs):
        run("gh", "run", "download", str(one["databaseId"]), "--repo", repo, "--name", "phrasex-windows", "--dir", str(folder))
        # gh keeps the file's own name: no spaces in the download URL
        return (folder / f"Phrase X_{version}_x64-setup.exe").rename(folder / f"PhraseX_{version}_x64-setup.exe")
    sys.exit(f"No finished Windows build of {commit[:7]}. Push it and wait for the action")


def mac():  # what the user's Mac built from this very commit
    try:
        draft = json.loads(run("gh", "release", "view", tag, "--repo", repo, "--json", "isDraft,targetCommitish"))
    except subprocess.CalledProcessError:
        sys.exit(f"No Mac app for {version}. On the Mac: sh scripts/mac-build.sh --publish")
    if not draft["isDraft"]:
        sys.exit(f"{version} is already published")
    if draft["targetCommitish"] != commit:
        sys.exit(f"The Mac app is of {draft['targetCommitish'][:7]}, not of {commit[:7]}. On the Mac: git pull, then sh scripts/mac-build.sh --publish")
    app = f"PhraseX_{version}_universal.app.tar.gz"
    names = run("gh", "release", "view", tag, "--repo", repo, "--json", "assets", "--jq", ".assets[].name").split()
    if missing := {app, f"PhraseX_{version}_universal.dmg"} - set(names):
        sys.exit(f"Missing from the draft: {', '.join(sorted(missing))}. On the Mac: sh scripts/mac-build.sh --publish")
    run("gh", "release", "download", tag, "--repo", repo, "--pattern", app, "--dir", str(folder))
    return folder / app


def update(file):  # what the app needs to update itself
    run("node", "app/node_modules/@tauri-apps/cli/tauri.js", "signer", "sign", "--private-key-path", str(key), "--password", "", "--app-version", version, str(file))
    return {"signature": file.with_name(file.name + ".sig").read_text().strip(), "url": f"https://github.com/{repo}/releases/download/{tag}/{file.name}"}


if not key.exists():
    sys.exit(f"Missing {key}")
commit = run("git", "rev-parse", "HEAD")
shutil.rmtree(folder, ignore_errors=True)
folder.mkdir(parents=True)
app, exe = mac(), windows()
latest = folder / "latest.json"
latest.write_text(json.dumps({
    "version": version,
    "notes": notes,
    "pub_date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "platforms": {"windows-x86_64": update(exe), **dict.fromkeys(["darwin-aarch64", "darwin-x86_64"], update(app))},
}, indent=2))
run("gh", "release", "upload", tag, str(exe), str(latest), "--repo", repo, "--clobber")
# only now the others see it
run("gh", "release", "edit", tag, "--repo", repo, "--draft=false", "--latest", "--notes", notes)
