# 43. The font pack

- **Status:** Accepted
- **Date:** December 11, 2026

## Context

Docs comes with 40 open fonts, bundled into the web app ([decision 30](0030-documents-and-co-editing.md)). The developer wants as many open fonts as possible, and decision 30 planned an optional pack of the rest: about 2,100 more families, too big to bundle, downloaded from Accordion's own release when an admin turns it on, and never from Google, since loading fonts from Google Fonts would tell Google who's reading. Decision 30 left open how the pack is packaged, how its fonts reach the editor and the print page, and what a document naming a pack font does while the pack is off.

Some pieces exist already:

- **Downloads from Accordion's release:** OCR's languages ([decision 42](0042-text-in-scans-and-pictures.md)) and the speech models ([decision 33](0033-transcribing-voice-memos.md)) come from releases of the `accordion` repo, through the server's fetcher, checked against hashes built into the program.
- **Fontsource** publishes every Google Fonts family and about 200 other open fonts as npm packages, already split by script into WOFF2 files with each file's characters, which is how the 40 bundled fonts come.
- **Docs always names the font it shows** (decision 30): a font Docs doesn't have becomes one it has as a document is read, and the editor says so.

## Decision drivers

1. **As many open fonts as possible,** for everyone on the server.
2. **No font comes from Google** or any other site while people read and write.
3. **Space and downloads in proportion:** a server that needs only Latin text shouldn't keep Japanese and Chinese fonts.
4. **A font menu people can use,** not a list of 2,000 names.
5. **Documents never lose a font's name** because of a server setting.

## Decision

The developer chose these on December 11, 2026:

- **What's in it:** every open font Fontsource carries, from Google Fonts and elsewhere, but icon fonts and the 40 that come with the app: 2,143 fonts. Each font's license comes with it.
- **How it downloads:** in parts by script, which an admin picks in **Settings** > **Fonts**. Latin comes whenever the pack is on, with symbols and math, and fonts that aren't split by script. The other parts are Cyrillic, Greek, Arabic, Hebrew, and 22 more scripts and languages, plus one for every other script.
- **How people choose:** **More fonts** at the top of Docs' font menu, as in Google Docs: a dialog with a search, a kind filter, and a script filter, each font shown in itself. Fonts a person picks join their font menu, kept on their account.
- **When the pack is off:** documents keep their pack fonts' names. The editor shows the text in a font of the same kind that comes with the app and says so in the status line ("The font pack is off, so Docs shows Poppins in Arimo."). When the pack is back, the text shows in its font again. The same happens for a font whose scripts aren't downloaded. This bends decision 30's rule that Docs names the font it shows, but it says what it shows.

### The pack

`scripts/build-font-pack.py` in the `accordion` repo builds the pack from Fontsource's npm packages: the variable package where a font's weight varies, else the package with a file for each weight. A package whose whole-script file sits beside its numbered pieces, as some Japanese fonts' do, gives only the pieces, which are smaller to show a page with. A font name Docs can't keep (`style::font_name`) is left out.

Each part is one or more tar archives of about 100 MB, so a failed download starts again with little lost. Each holds a folder for each font with the part's files and `faces.json`, which lists each file's weights, style, and characters. Latin's archives also hold every font's license, and the release has `LICENSES.md`, a list of each font, its license, and its source. The archives are built the same way each time, so the same packages make the same files.

| Part | Fonts | Size |
|---|---|---|
| Latin (always) | 2,127 | 536 MB |
| Japanese | 70 | 319 MB |
| Chinese | 31 | 219 MB |
| Korean | 39 | 90 MB |
| Cyrillic | 299 | 23 MB |
| Other scripts | 183 | 16 MB |
| Devanagari | 62 | 14 MB |
| The other 20 | 3–118 each | 38 MB together |

All 27 parts are 1.26 GB in 37 archives. The pack is the `font-pack-1` release of the `accordion` repo, a pre-release, so it's never the latest release.

### Packs in core

Core gains packs (`accordion_core::packs`), a service for any module's download of this kind. A module describes its pack, with each archive's size and SHA-256, and registers it when it starts. Core keeps the admin's choice (`packs_chosen`), downloads the chosen parts through the server's fetcher, checks each archive's hash, unpacks it into `cache/packs/<pack>/<part>/` in the data folder, which backups leave out, and deletes the archive. An archive holds only folders and regular files with plain names: no links, no paths outside the part's folder, no names starting with a dot, and at most 100,000 entries. A part's folder records which archives it came from, so a restart downloads nothing, and a release with a changed part downloads it again. Turning a part off removes its folder at once. Changing the setting doesn't wait for a download under way: it stops after the archive it's on.

`ACCORDION_FONTS_URL` gives a folder to download the font pack from in place of its release, for trying it on a test machine. Archives are checked against the built-in hashes either way.

### Docs

Docs registers the pack and keeps the list of its fonts, from `fonts.json`, built into the program. A pack font counts as a font Docs has whether or not the pack is on, so `fonts::resolve` keeps its name, in pastes, opened files, and outside changes too.

- `GET /api/docs/fonts`: for everyone signed in, every pack font with its kind, weights, italics, and parts, whether the pack is on, and which parts are here.
- `GET /api/docs/fonts/{id}/faces`: a font's files in the parts that are here, each with its weights, style, characters, and address.
- `GET /api/docs/fonts/{id}/files/{part}/{file}`: a font file, which browsers keep for good, since its address names the pack's version.
- `GET` and `PUT /api/docs/font-pack`: the setting, for admins. A change is in the admin log as `pack_changed`.
- Each person's fonts are `fonts` in `/api/docs/settings`: pack fonts only, by their own names, up to 200 (Docs migration 6).

### The web app

The editor waits for the pack's list before it starts, so it never takes a pack font for one Docs doesn't have. If the list can't be had, fonts it doesn't know stay as they are. The first time text shows in a pack font, the page asks for its files and adds them with the FontFace API, as it adds the app's own fonts, so the browser downloads only the scripts and weights a page shows. Print frames and Docs' page pictures get the same faces. The More fonts dialog draws a font in itself only once it scrolls into view, so opening it fetches only the fonts on screen.

## Consequences

- **About 2,100 more fonts** in Docs once an admin turns the pack on, with nothing fetched from outside the server while people read and write.
- **Downloads:** 536 MB for Latin alone, 1.26 GB with every script. On a Raspberry Pi's SD card that's a real share of the space.
- **A document can name a font its reader's server doesn't have,** such as one written on another server, or opened from a file. It keeps the name and shows a stand-in, with the notice.
- **Word and OpenDocument downloads** name pack fonts as they name Docs' own. Word and LibreOffice show them only where they're installed.
- **The Network page** lists the font pack's download while the pack is on. **The health page** says whether it's downloading, ready, or failed. **The admin log** records each change.
- **Modules' test servers** need `Services.packs`. `Packs::canned` serves a test's files without downloading.

## Built

Built December 11, 2026:

- **Core:** `packs.rs` (`Pack`, `Part`, `Archive`, `Packs` with `open`, `canned`, `register`, `status`, `registered`, `url`, `folder`, and `set`; migration `packs` 1), `Action::PackChanged` with events migration 8, and `Services.packs` in `accordion-module`. Tests: `chosen_parts_download_stay_after_a_restart_and_go_when_dropped` and `wrong_or_unsafe_archives_are_refused`.
- **Suite:** `packs.rs` (`ACCORDION_FONTS_URL`), packs in `Services` and the health page, the Network page's entry, and `scripts/build-font-pack.py`.
- **Docs:** `font_pack.rs` with `font_pack/fonts.json` and `font_pack/parts.rs` from the build, `api/fonts.rs`, pack fonts in `fonts::named`, each person's fonts in settings. DejaVu Sans is in the pack now, so it's no longer a stand-in for Noto Sans. Tests: `tests/fonts.rs`, access cases for the five routes, and `pack_fonts_keep_their_names`.
- **Web:** pack fonts in `docs/fonts.ts` (`setPackFonts`, `fontIsHere`, `standInFor`), `loadPackFonts` and pack faces in `docs/font-faces.ts`, `docs/more-fonts.tsx`, More fonts and each person's fonts in the font menu, `docs/font-parts.ts` (part names from the browser's `Intl.DisplayNames`), **Settings** > **Fonts** for admins, the Network page's entry, and admin log text.

## Not now

- **Embedding fonts in Word and OpenDocument downloads,** so they show where the font isn't installed.
- **Showing a font's own sample text** in More fonts, such as Japanese for a Japanese font. Names show in the font, in the Latin letters every font in the list has.
- **Recently used fonts** at the top of the menu, as Google Docs has.
- **Notes** using the pack's fonts. Notes has no fonts of its own.
