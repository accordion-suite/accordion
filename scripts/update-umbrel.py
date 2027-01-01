#!/usr/bin/env python3
"""Updates the Umbrel app to a published release (decision 27).

Usage: scripts/update-umbrel.py <version> [store folder]

Run it once the release is published and its Container image workflow has
pushed ghcr.io/accordion-suite/accordion:<version>. The store folder is a
clone of accordion-umbrel, ../accordion-umbrel by default. The script:

- looks the image up in GitHub's container registry without signing in, as
  umbrelOS does, so it fails if the package isn't public yet, and checks that
  it has linux/amd64 and linux/arm64;
- writes the version and packaging/release-notes/<version>.md into the
  app's umbrel-app.yml, and the image's tag and digest into its
  docker-compose.yml;
- runs the store's own check.

It refuses a version older than the app's, so testers never move back. It
changes only those lines, keeping the files' comments, and leaves committing
and pushing to you: a push reaches every tester's dashboard.

ACCORDION_IMAGE names another image, such as a public one for trying the
script before Accordion's exists.
"""

import hashlib
import json
import os
import re
import subprocess
import sys
import urllib.error
import urllib.request
from pathlib import Path

IMAGE = os.environ.get("ACCORDION_IMAGE", "ghcr.io/accordion-suite/accordion")
PLATFORMS = {"linux/amd64", "linux/arm64"}
INDEX_TYPES = (
    "application/vnd.oci.image.index.v1+json",
    "application/vnd.docker.distribution.manifest.list.v2+json",
)
root = Path(__file__).resolve().parent.parent


def fail(message):
    sys.exit(message)


def version_key(version):
    if not re.fullmatch(r"\d+\.\d+\.\d+", version):
        fail(f'"{version}" isn\'t a version such as 0.9.0.')
    return tuple(int(part) for part in version.split("."))


def notes(version):
    """The release's short notes as Markdown paragraphs, without the
    settings at the top that update-json.py reads."""
    path = root / "packaging" / "release-notes" / f"{version}.md"
    try:
        text = path.read_text(encoding="utf-8")
    except FileNotFoundError:
        fail(f"There are no release notes at {path.relative_to(root)}.")
    head, _, body = text.partition("\n\n")
    if not all(re.fullmatch(r"[A-Z][a-z ]+: (yes|no)", line) for line in head.splitlines()):
        fail(f"{path.relative_to(root)} should start with its settings, then a blank line.")
    lines = [line.strip() for line in body.splitlines() if line.strip()]
    if not lines:
        fail(f"{path.relative_to(root)} has no notes after its settings.")
    return lines


def index_digest(version):
    """The digest of the image's index for `version`, checked against the
    bytes, after checking that the index has every platform."""
    registry, _, repository = IMAGE.partition("/")
    token_url = f"https://{registry}/token?scope=repository:{repository}:pull"
    try:
        with urllib.request.urlopen(token_url, timeout=30) as response:
            token = json.load(response)["token"]
        request = urllib.request.Request(
            f"https://{registry}/v2/{repository}/manifests/{version}",
            headers={"Authorization": f"Bearer {token}", "Accept": ", ".join(INDEX_TYPES)},
        )
        with urllib.request.urlopen(request, timeout=30) as response:
            body = response.read()
            kind = response.headers.get("Content-Type", "").split(";")[0]
            said = response.headers.get("Docker-Content-Digest")
    except urllib.error.HTTPError as err:
        if err.code in (401, 403):
            # The registry answers the same for a package that doesn't exist.
            fail(
                f"{IMAGE} can't be read without signing in. If the Container image workflow has "
                "pushed it, make the package public in its settings on GitHub, then run this "
                "again. umbrelOS pulls it the same way."
            )
        if err.code == 404:
            fail(
                f"{IMAGE}:{version} isn't in the registry yet. Check that the Container image "
                "workflow for the release finished."
            )
        fail(f"The registry answered {err.code} for {IMAGE}:{version}.")
    except (urllib.error.URLError, TimeoutError, KeyError, ValueError) as err:
        fail(f"Couldn't look up {IMAGE}:{version}: {err}.")
    if kind not in INDEX_TYPES:
        fail(f"{IMAGE}:{version} is a single image ({kind}), not one for each platform.")
    digest = "sha256:" + hashlib.sha256(body).hexdigest()
    if said and said != digest:
        fail(f"The registry said {IMAGE}:{version} is {said}, but its bytes are {digest}.")
    found = {
        f"{entry['platform']['os']}/{entry['platform']['architecture']}"
        for entry in json.loads(body).get("manifests", [])
        # Attestations are listed as unknown/unknown.
        if entry.get("platform", {}).get("os", "unknown") != "unknown"
    }
    if not PLATFORMS <= found:
        fail(f"{IMAGE}:{version} has {', '.join(sorted(found)) or 'no platforms'}, not {', '.join(sorted(PLATFORMS))}.")
    return digest


def release_notes_block(lines):
    """A folded `releaseNotes: >-` block. Umbrel shows it as Markdown, and
    two blank lines in a folded block make one paragraph break."""
    out = ["releaseNotes: >-"]
    for i, line in enumerate(lines):
        if i:
            out += ["", ""]
        out.append(f"  {line}")
    return out


def current_version(path, version):
    """The app's version now, after checking `version` isn't older."""
    for line in path.read_text(encoding="utf-8").splitlines():
        match = re.fullmatch(r'version: "([^"]+)"', line)
        if match:
            current = match.group(1)
            if version_key(version) < version_key(current):
                fail(f"The app is at {current}, which is newer than {version}. Testers never move back.")
            return current
    fail(f'{path} has no version: "…" line.')


def update_manifest(path, version, lines):
    text = path.read_text(encoding="utf-8").splitlines()
    for i, line in enumerate(text):
        if re.fullmatch(r'version: "([^"]+)"', line):
            text[i] = f'version: "{version}"'
            break
    start = next((i for i, line in enumerate(text) if line.startswith("releaseNotes:")), None)
    if start is None:
        fail(f"{path} has no releaseNotes line.")
    # The block ends at the next top-level key, past its blank lines.
    end = next(
        (i for i in range(start + 1, len(text)) if text[i] and not text[i].startswith(" ")),
        len(text),
    )
    text[start:end] = release_notes_block(lines) + [""]
    path.write_text("\n".join(text) + "\n", encoding="utf-8")


def update_compose(path, version, digest):
    text = path.read_text(encoding="utf-8")
    image = f"{IMAGE}:{version}@{digest}"
    text, count = re.subn(r"(?m)^(\s+image:\s*)\S+\s*$", lambda m: m.group(1) + image, text)
    if count == 0:
        fail(f"{path} has no image lines.")
    path.write_text(text, encoding="utf-8")
    return count


def check_notes(path, lines):
    """Reads the manifest back, where PyYAML is installed, to be sure the
    notes come out as written."""
    try:
        import yaml
    except ImportError:
        return
    read = yaml.safe_load(path.read_text(encoding="utf-8")).get("releaseNotes")
    if read != "\n\n".join(lines):
        fail(f"{path}'s release notes read back differently:\n{read}")


def main():
    if len(sys.argv) not in (2, 3):
        fail(__doc__.strip())
    version = sys.argv[1]
    version_key(version)
    store = Path(sys.argv[2]) if len(sys.argv) == 3 else root.parent / "accordion-umbrel"
    app = store / "accordion"
    manifest, compose = app / "umbrel-app.yml", app / "docker-compose.yml"
    if not manifest.is_file() or not compose.is_file():
        fail(f"{app} doesn't have umbrel-app.yml and docker-compose.yml. Give the accordion-umbrel clone's folder.")
    before = current_version(manifest, version)
    lines = notes(version)
    digest = index_digest(version)
    update_manifest(manifest, version, lines)
    check_notes(manifest, lines)
    services = update_compose(compose, version, digest)
    print(f"The app goes from {before} to {version}: {IMAGE}:{version}@{digest} in {services} services.")
    check = subprocess.run([sys.executable, str(store / "scripts" / "check-store.py")])
    if check.returncode != 0:
        fail("The store's check failed. Fix what it says before committing.")
    print(
        f'Review the change in {store}, then commit it as "Update Accordion to {version}" and push. '
        "Testers see the update in their dashboard once umbrelOS reads the store again."
    )


if __name__ == "__main__":
    main()
