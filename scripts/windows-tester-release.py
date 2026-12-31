#!/usr/bin/env python3
"""Build and stage a Windows x64 tester release without GitHub Actions."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib
from urllib.parse import quote
import zipfile


ROOT = Path(__file__).resolve().parent.parent
TARGET = "x86_64-pc-windows-msvc"
PROJECT_LICENSES = ("LICENSE-MIT", "LICENSE-APACHE", "NOTICE")
NOTICES = (
    "licenses/egui-default-fonts/Hack-Regular.txt",
    "licenses/egui-default-fonts/OFL.txt",
    "licenses/egui-default-fonts/UFL.txt",
    "licenses/egui-default-fonts/emoji-icon-font-mit-license.txt",
    "resources/fonts/NotoEmoji-OFL.txt",
    "resources/icons/lucide/LICENSE.txt",
    "vendor/eframe/LICENSE-APACHE",
    "vendor/eframe/LICENSE-MIT",
    "vendor/egui/LICENSE-APACHE",
    "vendor/egui/LICENSE-MIT",
    "vendor/epaint/LICENSE-APACHE",
    "vendor/epaint/LICENSE-MIT",
    "vendor/unicode-bidi/LICENSE-APACHE",
    "vendor/unicode-bidi/LICENSE-MIT",
)


def run(*args, cwd=ROOT, capture=False, env=None):
    result = subprocess.run(
        args, cwd=cwd, check=True, stdout=subprocess.PIPE if capture else None, env=env
    )
    return result.stdout.decode().strip() if capture else None


def digest(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


def artifact_names(tag):
    filename_tag = tag.replace("+", "_")
    archive = f"Scribbler-{filename_tag}-windows-x64.zip"
    return archive, f"{archive}.sha256"


def describe(tag, commit, directory, repo=None):
    if repo:
        print(f"Repository: https://github.com/{repo}", flush=True)
    print(f"Tag: {tag}\nCommit: {commit}", flush=True)
    for name in artifact_names(tag):
        print(directory / name, flush=True)


def build(args):
    commit = run("git", "rev-parse", "--verify", "--end-of-options",
                 f"{args.ref}^{{commit}}", capture=True)
    manifest = run("git", "show", f"{commit}:Cargo.toml", capture=True)
    source_version = tomllib.loads(manifest)["package"]["version"]
    version = getattr(args, "version", None) or source_version
    tag = f"v{version}"
    validate_tag(tag)
    directory = args.output.resolve()
    if directory.exists():
        raise ValueError(f"Output already exists: {directory}")
    describe(tag, commit, directory)

    with tempfile.TemporaryDirectory(prefix="scribbler-windows-") as temporary:
        work = Path(temporary)
        source = work / "source"
        source.mkdir()
        snapshot = work / "source.tar"
        run("git", "archive", "--format=tar", f"--output={snapshot}", commit)
        run("tar", "-xf", str(snapshot), "-C", str(source))
        if version != source_version:
            set_package_version(source, source_version, version)
        target = work / "target"
        env = {**os.environ, "CARGO_TARGET_DIR": str(target)}
        env.pop("SCRIBBLER_RELEASE_SOURCE", None)
        run("cargo", "xwin", "build", "--locked", "--offline", "--release",
            "--target", TARGET, "--bin", "scribbler", cwd=source, env=env)

        archive, checksum = artifact_names(tag)
        metadata = {"tag": tag, "commit": commit, "target": TARGET}
        with zipfile.ZipFile(work / archive, "x", zipfile.ZIP_DEFLATED) as package:
            package.write(target / TARGET / "release/scribbler.exe", "Scribbler.exe")
            package.writestr("build.json", json.dumps(metadata, indent=2) + "\n")
            for license_file in PROJECT_LICENSES:
                package.write(source / license_file, license_file)
            for notice in NOTICES:
                archive_path = notice if notice.startswith("licenses/") else f"licenses/{notice}"
                package.write(source / notice, archive_path)
        hash_line = f"{digest(work / archive)}  {archive}\n"

        directory.mkdir(parents=True, exist_ok=False)
        with (work / archive).open("rb") as packaged, (directory / archive).open("xb") as destination:
            shutil.copyfileobj(packaged, destination)
        with (directory / checksum).open("x", encoding="ascii") as destination:
            destination.write(hash_line)
    print("Packaged. Windows smoke test pending.")


def validate_tag(tag):
    if not re.fullmatch(r"v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?", tag):
        raise ValueError(f"Expected a v-prefixed Cargo version, got {tag!r}")


def configured_repository():
    try:
        from dotenv import dotenv_values
    except ImportError as error:
        raise ValueError("Release commands require python-dotenv in the python3 environment") from error

    path = ROOT / ".env"
    repo = dotenv_values(path, interpolate=False).get("SCRIBBLER_RELEASE_REPO")
    if not repo or not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", repo):
        raise ValueError(f"Set SCRIBBLER_RELEASE_REPO=OWNER/REPO in {path}")
    return repo


def github_api(repo, endpoint, *options):
    return json.loads(run("gh", "api", "--hostname", "github.com",
                          f"repos/{repo}/{endpoint}", *options, capture=True))


def release(args):
    validate_tag(args.tag)
    directory = args.artifacts.resolve()
    archive, checksum = artifact_names(args.tag)
    archive_hash = digest(directory / archive)
    if (directory / checksum).read_text() != f"{archive_hash}  {archive}\n":
        raise ValueError("Local ZIP does not match its checksum")
    with zipfile.ZipFile(directory / archive) as package:
        metadata = json.loads(package.read("build.json"))
    commit = metadata["commit"]
    if (metadata["tag"] != args.tag or metadata["target"] != TARGET
            or not re.fullmatch(r"[0-9a-f]{40}", commit)):
        raise ValueError("ZIP build metadata does not match the requested release")
    describe(args.tag, commit, directory, args.repo)

    def api(endpoint, *options):
        return github_api(args.repo, endpoint, *options)

    if api(f"commits/{commit}")["sha"] != commit:
        raise ValueError("Built commit is unavailable in the target repository")
    refs = api(f"git/matching-refs/tags/{quote(args.tag, safe='')}")
    if any(ref["ref"] == f"refs/tags/{args.tag}" for ref in refs):
        raise ValueError(f"Remote tag already exists: {args.tag}")
    pages = api("releases", "--paginate", "--slurp")
    matches = [release for page in pages for release in page if release["tag_name"] == args.tag]

    if args.action == "draft":
        if matches:
            raise ValueError(f"Release already exists: {args.tag}")
        run("gh", "release", "create", args.tag, str(directory / archive),
            str(directory / checksum), "--repo", f"github.com/{args.repo}", "--target", commit,
            "--draft", "--prerelease", "--latest=false",
            "--title", f"Scribbler {args.tag} — Windows x64", "--notes", "")
        return

    if len(matches) != 1 or not matches[0]["draft"] or not matches[0]["prerelease"]:
        raise ValueError("Expected exactly one draft prerelease for this tag")
    draft = matches[0]
    if draft["target_commitish"] != commit:
        raise ValueError("Draft targets a different commit")
    expected = {archive: archive_hash, checksum: digest(directory / checksum)}
    assets = draft["assets"]
    if len(assets) != len(expected) or {asset["name"] for asset in assets} != expected.keys():
        raise ValueError("Draft asset names differ from the local package")
    for asset in assets:
        if asset["state"] != "uploaded" or asset.get("digest") != f"sha256:{expected[asset['name']]}":
            raise ValueError(f"Draft asset digest unavailable or mismatched: {asset['name']}")
    print(draft["html_url"], flush=True)
    published = api(f"releases/{draft['id']}", "--method", "PATCH", "-F", "draft=false",
                    "-F", "prerelease=true", "-f", "make_latest=false")
    print(published["html_url"])


def set_package_version(source, previous, next_version):
    manifest = source / "Cargo.toml"
    lockfile = source / "Cargo.lock"
    original_manifest = manifest.read_text()
    original_lockfile = lockfile.read_text()
    old_version = re.escape(f'version = "{previous}"')
    new_version = f'version = "{next_version}"'
    updated_manifest, manifest_matches = re.subn(
        rf'(\[package\]\n(?:(?!\[)[^\n]*\n)*?){old_version}$',
        rf'\g<1>{new_version}', original_manifest, flags=re.MULTILINE,
    )
    updated_lockfile, lock_matches = re.subn(
        rf'(\[\[package\]\]\nname = "scribbler"\n){old_version}$',
        rf'\g<1>{new_version}', original_lockfile, flags=re.MULTILINE,
    )
    if manifest_matches != 1 or lock_matches != 1:
        raise ValueError("Could not locate the matching Scribbler version in both Cargo files")

    manifest.write_text(updated_manifest)
    lockfile.write_text(updated_lockfile)


def prepare_and_release(args):
    commit = run("git", "rev-parse", "HEAD", capture=True)
    manifest = run("git", "show", f"{commit}:Cargo.toml", capture=True)
    previous = tomllib.loads(manifest)["package"]["version"]
    version = re.fullmatch(r"(\d+\.\d+\.)(\d+)(?:-beta\.(\d+))?", previous)
    if not version:
        raise ValueError("Automatic versioning expects X.Y.Z or X.Y.Z-beta.N")
    series, patch, beta = version.groups()
    base = f"{series}{int(patch) + (beta is None)}-beta."
    prefix = f"v{base}"
    refs = github_api(args.repo, f"git/matching-refs/tags/{prefix}")
    releases = github_api(args.repo, "releases", "--paginate", "--slurp")
    occupied = [ref["ref"].removeprefix("refs/tags/") for ref in refs]
    occupied += [item["tag_name"] for page in releases for item in page]
    numbers = [int(tag[len(prefix):]) for tag in occupied
               if tag.startswith(prefix) and tag[len(prefix):].isdecimal()]
    next_version = f"{base}{max([int(beta or 0), *numbers]) + 1}"
    tag = f"v{next_version}"
    output = (args.output_dir / f"tester-{tag}").resolve()
    if output.exists():
        raise ValueError(f"Output already exists: {output}")

    if github_api(args.repo, f"commits/{commit}")["sha"] != commit:
        raise ValueError("Built commit is unavailable in the target repository")

    build(argparse.Namespace(ref=commit, output=output, version=next_version))
    release_args = argparse.Namespace(action="draft", repo=args.repo, tag=tag,
                                      artifacts=output)
    release(release_args)
    release_args.action = "publish"
    release(release_args)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_subparsers(dest="action", required=True)
    build_parser = actions.add_parser("build", help="Cross-build a committed snapshot and package it")
    build_parser.add_argument("--ref", required=True, help="Local commit or ref to build")
    build_parser.add_argument("--output", required=True, type=Path, help="New artifact directory")
    workflow = actions.add_parser("workflow", help="Build, draft, and publish without prompting")
    workflow.add_argument("--output-dir", type=Path, default=ROOT / ".build")
    for action in ("draft", "publish"):
        remote = actions.add_parser(action)
        remote.add_argument("--tag", required=True, help="Tag printed by build")
        remote.add_argument("--artifacts", required=True, type=Path)
    args = parser.parse_args()
    try:
        if args.action != "build":
            args.repo = configured_repository()
        if args.action == "build":
            build(args)
        elif args.action == "workflow":
            prepare_and_release(args)
        else:
            release(args)
    except (OSError, ValueError, KeyError, EOFError, zipfile.BadZipFile,
            subprocess.CalledProcessError) as error:
        parser.exit(1, f"Release stopped: {error}\n")


if __name__ == "__main__":
    main()
