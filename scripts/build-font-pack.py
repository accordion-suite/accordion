#!/usr/bin/env python3
"""Builds Docs' font pack (decision 43) from Fontsource's npm packages.

    scripts/build-font-pack.py WORK OUT BUNDLED

WORK is a folder for downloads, kept between runs so a second run
downloads only what's new. OUT gets the release's files: tar archives, one
or more for each part (a script, such as Cyrillic), and LICENSES.md. It
also gets `fonts.json` and `parts.rs`, which go into accordion-docs'
`src/font_pack/`. BUNDLED is the web app's `src/docs/fonts.ts`, whose
fonts come with the app and stay out of the pack.

Every open font Fontsource carries is in the pack, from Google Fonts and
elsewhere, but icon fonts. A font with a variable weight comes as its
variable files, else as a file for each weight. Each part's archives hold,
for each font, its files for the part's scripts and `faces.json`, which
lists them with their weights, style, and characters. Latin's archives
also hold every font's license. Archives are built the same way each time,
so the same packages make the same files.
"""

import concurrent.futures
import io
import json
import os
import re
import sys
import tarfile
import time
import urllib.error
import urllib.request

API = "https://api.fontsource.org/v1/fonts"
REGISTRY = "https://registry.npmjs.org"
# A plain name, as for every request the build makes.
HEADERS = {"User-Agent": "font-pack-builder/1"}

# The most an archive holds, so a download that fails starts again with
# little lost.
ARCHIVE_SIZE = 100 * 1000 * 1000

# Parts, in the order Settings lists them, and the scripts in each, by
# Fontsource's names. Latin always comes, with symbols, math, and the
# files of fonts that aren't split by script. Numbered pieces of Chinese,
# Japanese, and Korean fonts go with the font's script.
PARTS = [
    ("latin", ["latin", "latin-ext", "vietnamese", "symbols", "symbols2", "math", "music",
               "braille", "mayan-numerals", "indic-siyaq-numbers", "ottoman-siyaq-numbers"]),
    ("cyrillic", ["cyrillic", "cyrillic-ext"]),
    ("greek", ["greek", "greek-ext"]),
    ("arabic", ["arabic"]),
    ("hebrew", ["hebrew"]),
    ("armenian", ["armenian"]),
    ("georgian", ["georgian"]),
    ("ethiopic", ["ethiopic"]),
    ("devanagari", ["devanagari"]),
    ("bengali", ["bengali"]),
    ("gujarati", ["gujarati"]),
    ("gurmukhi", ["gurmukhi"]),
    ("kannada", ["kannada"]),
    ("malayalam", ["malayalam"]),
    ("oriya", ["oriya"]),
    ("tamil", ["tamil", "tamil-supplement"]),
    ("telugu", ["telugu"]),
    ("sinhala", ["sinhala"]),
    ("thai", ["thai"]),
    ("lao", ["lao"]),
    ("khmer", ["khmer"]),
    ("myanmar", ["myanmar"]),
    ("tibetan", ["tibetan"]),
    ("japanese", ["japanese", "kana-extended"]),
    ("korean", ["korean"]),
    ("chinese", ["chinese-simplified", "chinese-traditional", "chinese-hongkong"]),
    # Every other script: historic ones, and ones few fonts have.
    ("other", []),
]
PART_OF = {script: part for part, scripts in PARTS for script in scripts}
# Which script a font's numbered pieces are, by the first it has.
SLICED = ["japanese", "korean", "chinese-simplified", "chinese-traditional", "chinese-hongkong"]

KINDS = {"sans-serif": "sans-serif", "serif": "serif", "slab-serif": "serif",
         "monospace": "monospace", "display": "display", "handwriting": "handwriting",
         "other": "display"}


def fetch(url):
    for attempt in range(6):
        try:
            request = urllib.request.Request(url, headers=HEADERS)
            with urllib.request.urlopen(request, timeout=300) as response:
                return response.read()
        except urllib.error.HTTPError as err:
            if err.code == 404 or attempt == 5:
                raise
        except OSError:
            if attempt == 5:
                raise
        time.sleep(2 * (attempt + 1))


def bundled_ids(fonts_ts):
    text = open(fonts_ts, encoding="utf-8").read()
    return set(re.findall(r'(?:variable|fixed)\("[^"]+", "([^"]+)"', text))


def packages(work, bundled):
    """Each font's packages and their versions: the variable one first
    where the font has one, then the one with a file for each weight."""
    listed = json.loads(fetch(API))
    chosen = []
    for font in listed:
        if font["category"] == "icons" or font["id"] in bundled:
            continue
        chosen.append(font)

    def pick(font):
        return [found for found in (version_of(work, name) for name in names_of(font)) if found]

    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        return [found for found in pool.map(pick, chosen) if found]


def names_of(font):
    """A font's packages, the variable one first where it has one."""
    names = []
    if font["variable"]:
        names.append(f"@fontsource-variable/{font['id']}")
    names.append(f"@fontsource/{font['id']}")
    return names


def version_of(work, name):
    """The newest version of the package `name`, kept in WORK, so a second
    run builds from the same packages."""
    cached = os.path.join(work, "versions", name.replace("/", "__"))
    if os.path.exists(cached):
        return name, open(cached).read()
    try:
        version = json.loads(fetch(f"{REGISTRY}/{name}/latest"))["version"]
    except urllib.error.HTTPError:
        return None
    os.makedirs(os.path.dirname(cached), exist_ok=True)
    with open(cached, "w") as out:
        out.write(version)
    return name, version


def download(work, name, version):
    path = os.path.join(work, "tarballs", f"{name.replace('/', '__')}@{version}.tgz")
    if os.path.exists(path):
        return path
    short = name.split("/")[1]
    try:
        data = fetch(f"{REGISTRY}/{name}/-/{short}-{version}.tgz")
    except urllib.error.HTTPError as err:
        print(f"couldn't download {name}@{version}: {err}", file=sys.stderr)
        return None
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path + ".part", "wb") as out:
        out.write(data)
    os.rename(path + ".part", path)
    return path


def read_package(path):
    """A package's metadata, characters, license, and font files."""
    files = {}
    meta = unicode = license_text = None
    with tarfile.open(path, "r:gz") as tar:
        for member in tar.getmembers():
            if not member.isfile():
                continue
            name = member.name.removeprefix("package/")
            if name == "metadata.json":
                meta = json.load(tar.extractfile(member))
            elif name == "unicode.json":
                unicode = json.load(tar.extractfile(member))
            elif name in ("LICENSE", "LICENSE.md", "LICENSE.txt", "OFL.txt"):
                license_text = tar.extractfile(member).read()
            elif name.startswith("files/") and name.endswith(".woff2"):
                files[name.removeprefix("files/")] = tar.extractfile(member).read()
    return meta, unicode or {}, license_text, files


def faces_of(meta, unicode, files, variable):
    """The package's font files to use, with the part each goes in."""
    prefix = meta["id"] + "-"
    sliced = next((script for script in SLICED if script in meta["subsets"]), None)
    has_slices = any(name[len(prefix):].split("-")[0].isdigit() for name in files)
    faces = []
    for file_name, data in sorted(files.items()):
        if not file_name.startswith(prefix):
            continue
        rest = file_name[len(prefix):-len(".woff2")]
        subset_weight, _, style = rest.rpartition("-")
        subset, _, weight = subset_weight.rpartition("-")
        if style not in ("normal", "italic") or not subset:
            continue
        if variable:
            if weight != "wght":
                continue
            axis = meta["variable"]["wght"]
            weights = [int(float(axis["min"])), int(float(axis["max"]))]
        else:
            if not weight.isdigit():
                continue
            weights = [int(weight), int(weight)]
        if subset.isdigit():
            script = sliced or "other"
            characters = unicode.get(f"[{subset}]")
        else:
            script = subset
            characters = unicode.get(subset)
            # Some packages have a whole file for a script beside its
            # numbered pieces. The pieces are smaller to show a page with.
            if not characters and has_slices and PART_OF.get(subset) not in (None, "latin"):
                continue
        if characters or subset.isdigit():
            part = PART_OF.get(script, "other")
        else:
            # A file with every character the font has: in its script's
            # part, or Latin's for fonts that aren't split by script.
            part = PART_OF.get(script, "latin")
        faces.append({"part": part, "file": f"{subset}-{weight}-{style}.woff2",
                      "style": style, "weights": weights, "range": characters, "data": data})
    return faces


class Archives:
    """Writes a part's archives, starting another past ARCHIVE_SIZE, the
    same way each time."""

    def __init__(self, out, part):
        self.out, self.part, self.number, self.tar, self.size = out, part, 0, None, 0
        self.written = []

    def add_font(self, entries):
        size = sum(len(data) for _, data in entries)
        if self.tar is None or (self.size and self.size + size > ARCHIVE_SIZE):
            self.close()
            self.number += 1
            name = f"fonts-{self.part}-{self.number}.tar"
            self.tar = tarfile.open(os.path.join(self.out, name), "w", format=tarfile.USTAR_FORMAT)
            self.written.append(name)
            self.size = 0
        for path, data in entries:
            info = tarfile.TarInfo(path)
            info.size, info.mode, info.mtime = len(data), 0o644, 0
            info.uname = info.gname = ""
            self.tar.addfile(info, io.BytesIO(data))
        self.size += size

    def close(self):
        if self.tar is not None:
            self.tar.close()
            self.tar = None


def sha256(path):
    import hashlib
    digest = hashlib.sha256()
    with open(path, "rb") as file:
        for block in iter(lambda: file.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def main():
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    work, out, fonts_ts = sys.argv[1:]
    os.makedirs(work, exist_ok=True)
    os.makedirs(out, exist_ok=True)
    found = packages(work, bundled_ids(fonts_ts))
    print(f"{len(found)} fonts", file=sys.stderr)
    with concurrent.futures.ThreadPoolExecutor(16) as pool:
        list(pool.map(lambda candidates: download(work, *candidates[0]), found))

    by_part = {part: [] for part, _ in PARTS}
    catalog, licenses, names = [], [], set()
    for candidates in found:
        # A variable font whose weight doesn't vary, such as one that
        # varies only in width, uses its file for each weight.
        for name, version in candidates:
            path = download(work, name, version)
            if path is None:
                continue
            meta, unicode, license_text, files = read_package(path)
            faces = faces_of(meta, unicode, files, name.startswith("@fontsource-variable/"))
            if faces:
                break
        else:
            print(f"no font files for {candidates[0][0]}", file=sys.stderr)
            continue
        family = " ".join(meta["family"].split())
        # Docs keeps only names it can write safely (accordion-docs'
        # `style::font_name`).
        if len(family) > 64 or not re.fullmatch(r"[\w .&-]+", family):
            print(f"{family} has a name Docs doesn't keep", file=sys.stderr)
            continue
        if family.lower() in names:
            print(f"{family} is in the pack twice; keeping the first", file=sys.stderr)
            continue
        names.add(family.lower())
        font_id = meta["id"]
        weights = sorted({w for face in faces for w in range(100, 1000, 100)
                          if face["weights"][0] <= w <= face["weights"][1]})
        parts = [part for part, _ in PARTS if any(face["part"] == part for face in faces)]
        license_id = meta.get("license", {}).get("type", "") if isinstance(meta.get("license"), dict) else ""
        catalog.append({"name": family, "id": font_id,
                        "kind": KINDS.get(meta.get("category"), "display"),
                        "weights": weights, "italic": any(face["style"] == "italic" for face in faces),
                        "parts": parts, "license": license_id})
        for part in parts:
            listed = [{key: face[key] for key in ("file", "style", "weights", "range")}
                      for face in faces if face["part"] == part]
            entries = [(f"{font_id}/{face['file']}", face["data"]) for face in faces if face["part"] == part]
            entries.append((f"{font_id}/faces.json", json.dumps(listed, separators=(",", ":")).encode()))
            if part == "latin" and license_text:
                entries.append((f"licenses/{font_id}.txt", license_text))
            by_part[part].append((font_id, entries))
        if "latin" not in parts and license_text:
            by_part["latin"].append((font_id, [(f"licenses/{font_id}.txt", license_text)]))
        source = meta.get("source", "")
        licenses.append(f"| {family} | {license_id} | {name}@{version} | {source} |")

    catalog.sort(key=lambda font: font["name"].lower())
    rust = ["// Made by the accordion repo's scripts/build-font-pack.py. Don't change it by hand.", "",
            "pub(super) static PARTS: &[Part] = &["]
    for part, _ in PARTS:
        fonts = sorted(by_part[part], key=lambda font: font[0])
        if not fonts:
            continue
        archives = Archives(out, part)
        for _, entries in fonts:
            archives.add_font(sorted(entries))
        archives.close()
        rust.append(f'    Part {{\n        id: "{part}",\n        always: {"true" if part == "latin" else "false"},\n        archives: &[')
        for archive in archives.written:
            path = os.path.join(out, archive)
            rust.append(f'            Archive {{\n                name: "{archive}",\n                size: {os.path.getsize(path)},\n'
                        f'                sha256: "{sha256(path)}",\n            }},')
        rust.append("        ],\n    },")
        print(f"{part}: {len(fonts)} fonts, {len(archives.written)} archives", file=sys.stderr)
    rust.append("];")
    with open(os.path.join(out, "parts.rs"), "w") as file:
        file.write("\n".join(rust) + "\n")
    with open(os.path.join(out, "fonts.json"), "w") as file:
        json.dump(catalog, file, separators=(",", ":"), ensure_ascii=False)
    with open(os.path.join(out, "LICENSES.md"), "w") as file:
        file.write("# Licenses\n\nEvery font in Accordion's font pack, its license, the Fontsource "
                   "package it came from, and where its makers publish it. Each font's license "
                   "text is in the Latin archives, as `licenses/<id>.txt`.\n\n"
                   "| Font | License | Package | Source |\n|---|---|---|---|\n")
        file.write("\n".join(sorted(licenses, key=str.lower)) + "\n")


if __name__ == "__main__":
    main()
