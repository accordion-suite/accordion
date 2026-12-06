# 38. Color vision

- **Status:** Accepted
- **Date:** December 6, 2026

## Context

Decision 36 gave each person a style and an accent color. It left alone the colors Accordion picks for itself: status colors, file types, folder and note colors, syntax colors, and people's caret colors. About 1 in 12 men and 1 in 200 women have some color blindness, almost all of it red-green.

A check of the web app on December 6, 2026 found most meaning already carried by more than color:

- Health states, errors, and confirmations have words.
- Docs' **Show changes** underlines insertions and strikes through deletions.
- Links in text are underlined.
- The folder color dialog and the note color menu name each color.

What still depends on color, measured as the distance in OKLab (times 100) between the two closest colors of a group, with each kind of color blindness simulated (Machado, Oliveira, and Fernandes, 2009). Below about 5, two colors look the same at a glance.

| Group | Typical | Protanopia | Deuteranopia | Tritanopia |
|---|---|---|---|---|
| Status text, dark | 9.7 | 5.3 | 0.5 (good and problem) | 4.1 |
| Folder colors, light | 8.0 | 3.7 | 2.8 (orange and yellow) | 3.9 |
| File types, light | 4.1 | 0.2 (code and file) | 1.5 | 3.2 |
| Note colors, light | 2.4 | 1.4 | 0.7 (pink and gray) | 1.7 |
| Syntax colors, light | 8.0 | 4.9 | 0.9 (number and tag) | 5.0 |
| People's carets | 8.1 | 4.6 | 1.7 | 1.2 |

Two places rely on color for everyone:

- **People's carets.** A person's name shows over their caret for three seconds, then fades. After that, only the color says whose caret it is.
- **The storage bar by file type.** Its parts are hidden from screen readers and have no tooltip, so a part is matched to the list below it by color.

## Decision drivers

1. **Tell things apart without color.** Wherever color carries meaning, something else (a word, a shape, a pattern) carries it too.
2. **Names stay true.** A folder named red still looks red to people with typical vision, so a household talking about "the red folder" means the same one.
3. **Few combinations to test.** Decision 36 already has 32.
4. **Follows the person.** Like style and color.

## Decision

### Fixes for everyone

- Pointing at another person's caret, in Notes or Docs, shows their name again.
- Pointing at a part of the storage bar shows its type and size.

### The setting

**Settings** > **Appearance** gains **Color vision**, with **Standard** (the default) and **Color-blind friendly**: "Colors that stay apart, with patterns on notes and storage."

Color-blind friendly swaps:

- **Status colors:** good becomes blue, warnings amber, and problems raspberry, so no two depend on red against green.
- **File type, folder, note, and syntax colors**, light and dark (values below).
- **People's carets:** each browser draws others' colors from its own palette, since a caret's color comes from the other person's browser.
- **Patterns:** each note color and each file type gets a pattern of its own (stripes, dots, hatching, and so on). On a note card, the pattern fills a 10 px band along the top edge, so text stays on a plain background. The note color menu, the storage bar, and its list show the same patterns.

It doesn't change the accent color, the style, pictures, or colors people put in documents.

### How the palettes were chosen

Each palette came from a search that maximized the distance between its two closest colors under typical vision, protanopia, deuteranopia, and tritanopia together, within limits:

- **Each color stays nearest its own name.** In typical vision, every new color is closer to today's color of the same name than to any other.
- **Hue moves at most 25°**, lightness at most 0.15, and colors keep at least 70% of their chroma, so nothing turns gray or neon.
- **Contrast holds** on every style's and color's panels: icons 3:1 (2.5:1 for yellows, as today), status and syntax text 4.5:1, status text on its own tinted box 4.5:1, white names on carets 4.5:1, note text 9:1 in light and 7:1 in dark.

A last pass, against the same checks as the test below, moved a few colors slightly so every one passes on Bubble's tinted panels too.

Closest pairs with the setting on, worst of the four kinds of vision:

| Group | Today | Color-blind friendly |
|---|---|---|
| Status text, light and dark | 3.8, 0.5 | 8.2, 6.9 |
| Folder colors, light and dark | 2.8, 1.9 | 8.5, 8.6 |
| File types, light and dark | 0.2, 0.9 | 6.6, 5.5 |
| Note colors, light and dark | 0.7, 0.4 | 2.0, 1.9 |
| Syntax colors, light and dark | 0.9, 1.0 | 10.5, 12.4 |
| People's carets | 1.2 | 7.1 |

No palette of 11 pale shades stays apart for everyone, which is why notes get patterns. File types, at 5–7, also differ by icon shape, and get patterns on the storage bar.

### One setting, not two modes

The first plan offered **Red-green** and **Blue-yellow**, as GitHub does. Searching for one palette for all three kinds gave the same distances for red-green as a palette tuned for red-green alone, and 1–2 points less for blue-yellow on a few groups. One setting halves the combinations to test, and people don't need to know which kind of color blindness they have.

### Where it's kept

On the account, beside style and color: identity migration 13 adds `vision` to `identity_appearance`, `/api/account/appearance` and the session's `appearance` gain `vision` (`standard` or `friendly`; an unknown value reads as `standard`), and the live hint `account.appearance` carries it. A `PUT` without `vision`, from a web app older than this decision, keeps the person's choice. The browser caches it as `accordion.vision` and sets `data-vision="friendly"` on `<html>` before the app first draws.

### How it's built in CSS

`app.css` gains `:root[data-vision="friendly"]` blocks for light and dark, after decision 36's color blocks, setting `--ok`, `--ok-soft`, `--warning`, `--warning-soft`, `--error`, `--error-soft`, `--kind-*`, `--folder-*`, `--note-*`, and `--code-*`. Patterns are CSS gradients in a translucent ink: each note color's class (`.note-red`) and each storage part's (`.storage-pdf`) sets `--pattern`, so the ink resolves on that element, soft on pale notes (`--pattern-ink`) and strong on the bar's colors (`--pattern-ink-strong`). Note cards, the take-a-note box, and the open note draw it in a 10 px `::before` band at the top; the note color menu's swatches, the storage bar's parts, and a swatch beside each type in its list draw it whole.

Caret colors become tokens, `--caret-0` to `--caret-7` in the order of `CARET_COLORS` in `shell/coedit.ts`. Browsers still send the standard color, so older apps keep working, and `caretPaint` turns a color from that list into `var(--caret-N)` wherever a caret, a visitor's circle, or a version's changes are drawn. Others' selections in Docs mix the same tokens at 20%.

`src/colors.test.ts` gains the simulation: it reads each group from `app.css` and fails if a group's closest pair under any kind of vision drops below its floor (status 6, folders 8, file types 5, syntax 10, carets 5), if a color moves nearer another name's color than its own, if a contrast drops below the limits above in any style and color, if choosing light or dark differs from a device set to it, or if a note color or file type lacks a pattern of its own.

### Palettes

| Group | Light | Dark |
|---|---|---|
| Status | ok `#1060b0`, warning `#865000`, error `#a8286e` | ok `#86bdf5`, warning `#f0c45c`, error `#f59ac6` |
| Folders | red `#b01f0c`, orange `#c76208`, yellow `#bca156`, green `#17663e`, teal `#2aa1c3`, blue `#3e76dd`, purple `#572c9b`, pink `#f45da7`, brown `#a7796a` | red `#be5317`, orange `#f69f22`, yellow `#faee63`, green `#78de9c`, teal `#a0f3fd`, blue `#388eea`, purple `#ac65a7`, pink `#fea1ff`, brown `#b8976d` |
| File types | document `#358af8`, design `#3f2eb7`, audio `#9154b4`, video `#de5dbe`, font `#94415d`, pdf `#df5159`, image `#ab3607`, presentation `#bc8b0d`, ebook `#a26f00`, archive `#722902`, spreadsheet `#329060`, code `#006287` | document `#77a0e2`, design `#d5acfe`, audio `#9f74dd`, video `#be4e98`, font `#fab1d4`, pdf `#d0621f`, image `#d9943b`, presentation `#e9b025`, ebook `#b0c77b`, archive `#b7956c`, spreadsheet `#529143`, code `#9ce4fc` |
| Notes | red `#fcb4ba`, orange `#fed6b7`, yellow `#fdeca0`, green `#d4f5cf`, teal `#b5e7dc`, blue `#c8e1f5`, dark blue `#b2c8e0`, purple `#ecc3f7`, pink `#fcd4e8`, brown `#d8d3c0`, gray `#e9e9e9` | red `#562215`, orange `#5c3719`, yellow `#514b13`, green `#2f461e`, teal `#19494c`, blue `#1a4a6d`, dark blue `#1b3050`, purple `#43265e`, pink `#5d3852`, brown `#413622`, gray `#383838` |
| Syntax | keyword `#9f51d8`, string `#074101`, number `#b45d1f`, tag `#8e0047`, key `#344697` | keyword `#fec8fe`, string `#adfe93`, number `#eb9e1d`, tag `#d65f6b`, key `#5f82e6` |
| Carets | red `#aa2f01`, blue `#293398`, green `#096933`, orange `#9d6d0e`, purple `#8551f6`, pink `#890a64`, teal `#50815e`, gray `#5f6368` | the same |

Uncolored folders, other files, and code comments keep today's grays. Status backgrounds (`--ok-soft` and so on) take each color's hue at lightness 0.945 and chroma 0.035 in light, and 0.30 and 0.05 in dark.

Notes' patterns: red diagonal stripes, orange small dots, yellow horizontal lines, green crosshatch, teal vertical lines, blue reverse diagonal, dark blue grid, purple checks, pink large dots, brown zigzag, gray waves. File types: document reverse diagonal, spreadsheet grid, presentation horizontal lines, PDF diagonal stripes, image small dots, video checks, audio waves, archive zigzag, code vertical lines, font large dots, e-book rings, design crosshatch; other files plain.

## Build order

1. **Fixes for everyone:** caret names on hover, storage bar tooltips.
2. **Palettes and patterns** in `app.css`, with the simulation in `colors.test.ts`.
3. **Keeping and choosing:** core's column, the suite's route and session field, the cache, and the **Color vision** choice on **Appearance**.

All three were built together on December 6, 2026. The developer took every recommendation: one setting, a band on note cards, and patterns that come with the setting.

The design page, from before the last pass: https://claude.ai/artifact/5cepLi9ffBzQhihsvDHCUG
