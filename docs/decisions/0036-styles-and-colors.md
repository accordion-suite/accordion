# 36. Styles and colors

- **Status:** Accepted
- **Date:** December 5, 2026

## Context

Today the only appearance choice is **Light**, **Dark**, or **Auto**, on **Settings** > **Appearance**. It's kept in the browser (`accordion.appearance` in `localStorage`) and applied before the app first draws, so there's no flash. The desktop app's window has the same switch.

The web app's look follows Google Drive's: pill-shaped buttons and search, large rounded panels, and blue-tinted surfaces. Some people prefer a flatter, denser look, closer to Proton Drive's, and most people like to make an app their own with a color.

What makes this possible:

- **Every color is already a token** in `app.css` (`--accent`, `--surface`, `--border`, and so on), with a second set for dark. A new color only needs new token values.
- **Shape and spacing aren't tokens yet.** Corner radii are written out about 50 times (mostly `8px` and `999px` for pills), and row heights and padding are set page by page.

## Decision drivers

1. **Readable in every combination.** Every style and color passes WCAG AA contrast in light and dark.
2. **Follows the person.** Choosing once is enough, on any device.
3. **No flash.** The page draws in the chosen look from its first frame.
4. **Few combinations to test.** One developer checks every page in each.
5. **Content keeps its own colors.** File-type icons, folder colors, note colors, and a document's page don't change with the accent.

## Decision

### Style

**Settings** > **Appearance** gains **Style**, with two choices:

- **Bubble**, today's look and the default: pills, large rounded panels, tinted surfaces, roomy rows.
- **Slate**: small corners (pills become 6 px, panels 6 px, controls 4 px), neutral grays instead of blue-tinted ones, borders where Bubble uses tinted surfaces, a flat highlight for the selected sidebar item, and denser rows and padding, about 20% less, as in Proton Drive.

Density belongs to Slate rather than being a setting of its own, so there are two layouts to check, not four.

### Color

**Color** offers eight presets: **Blue** (today's, the default), **Purple**, **Teal**, **Green**, **Orange**, **Red**, **Pink**, and **Graphite**. No custom color: each preset is tuned by hand for light and dark.

A color sets the accent tokens: `--accent`, `--accent-text`, `--accent-soft`, `--on-accent-soft`, `--selected`, and `--focus`. That covers buttons, links, selection, focus rings, and the selected sidebar item.

In Bubble, a color also turns the grays (`--text`, `--muted`, `--page`, `--panel`, `--surface`, `--surface-strong`, and `--border`) toward its own hue at the same lightness, as Google's own apps do. Bubble's grays lean blue today, and blue-gray surfaces look wrong beside an orange or green accent. Blue keeps today's grays exactly. Slate's grays stay neutral in every color.

| Color | Light accent | Dark accent |
|---|---|---|
| Blue | `#1a5fb4` | `#8ab4f0` |
| Purple | `#6a3fb5` | `#c2a6f2` |
| Teal | `#006c74` | `#6dcfd8` |
| Green | `#2a7034` | `#86d290` |
| Orange | `#a94a05` | `#f3a868` |
| Red | `#b5223f` | `#f4a0ae` |
| Pink | `#a62f72` | `#f1a3cc` |
| Graphite | `#3d444e` | `#c5cad2` |

Every style and color must pass, in both light and dark:

- 4.5:1 for `--accent-text` on `--accent`, and for `--accent` as link text on `--panel`.
- 4.5:1 for `--on-accent-soft` on `--accent-soft`.
- 3:1 for `--focus` against `--panel` and `--page`.
- 4.5:1 for `--text` on `--selected`, and for `--muted` on `--surface`, since a color now sets the selected row and, in Bubble, the grays.

`src/colors.test.ts` in the web app reads `app.css`, works out each combination's tokens as the browser's cascade does, and checks these numbers, so a new or changed color, or a mistyped selector, can't ship unreadable. It also checks that choosing Light or Dark gives the same tokens as a device set to it, since the dark blocks appear twice.

Red stays clear of errors. Its accent is a crimson (`#b5223f`), apart from the errors' brick red (`#b3261e`), and errors keep their own tokens, icons, and tinted boxes, so a red button never reads as a warning on its own.

Graphite has no hue: a near-black accent in light and a light gray one in dark, with dark text on its buttons. In Bubble, its grays keep a little coolness, so the page isn't flat.

### Light or dark

The existing choice stays as it is, kept per device, so a phone can be dark and a laptop light. Its heading changes from **Theme** to **Light or dark**, so it isn't confused with **Style**.

Light or dark picks which version of the chosen style and color is shown. Every color has a light version and a dark version, tuned separately, since one shade rarely reads well on both. Today's blue is `#1a5fb4` in light and `#8ab4f0` in dark. Slate's neutral grays have both versions too. For example, someone who picks Slate and Purple sees white panels and a deep purple on a laptop set to Light. On a phone set to Dark, they see near-black panels and a softer, lighter purple. The two styles, eight colors, and two versions make 32 combinations, and the contrast test checks every one.

### Where the choices are kept

**Style and color are kept on the account. Light or dark stays per device.**

- Core's identity stores them (migration 11, `identity_appearance`: person, style, color), with `appearance` and `set_appearance` in its public API. The suite answers `GET` and `PUT /api/account/appearance` and adds `appearance` to `GET /api/session`. Choosing them isn't in the admin log, since it's a personal choice like a browser setting.
- The browser caches the last answer in `localStorage` (`accordion.style` and `accordion.color`). The app's script reads it and sets `data-style` and `data-color` on `<html>` before it first draws, as it already does for light and dark. The session's answer then corrects it if it changed elsewhere.
- The browser's own bar (`theme-color`), on phones and installed apps, takes the page's color whenever the style, color, or light or dark changes.
- A live hint (`account.appearance`) updates other open tabs and devices without a reload.
- An unknown style or color from an older or newer server falls back to Bubble and Blue.

### How it's built in CSS

- **Corners become six tokens:** `--radius-pill`, `--radius-dialog`, `--radius-panel`, `--radius`, `--radius-control`, and `--radius-small`. Shapes that mean something stay literal: avatars and switches are round, and a document's page, its thumbnails, and code in it keep paper's small corners.
- **Density is one factor, `--density`,** that multiplies the height of controls and rows (buttons, fields, the search box, sidebar places, list rows, menu items, toolbars, and Settings' rows and cards), never widths or text. One number keeps every page's rows in proportion, where a spacing scale would need each page tuned again.
- **Bubble's values equal today's,** so the first step changes nothing on screen.
- **`:root[data-style="slate"]`** overrides the shape, density, and surface tokens. Slate's neutral surfaces get their own dark values.
- **`:root[data-color="purple"]`** and the others override the accent tokens, and `:root[data-color="purple"]:not([data-style="slate"])` Bubble's grays, each with its dark versions after the existing dark blocks. Blue is the base tokens and has no attribute, so an unknown color draws Blue.

### Not affected

- File-type icon colors, folder colors, and note colors. Decision 38 adds color-blind friendly versions of these, chosen separately.
- A document's page in Docs, which stays paper-white or the document's own dark colors.
- The desktop app's window, which keeps its own **Light**/**Dark**/**Auto** switch for now. It could read the account's style and color later.

## Build order

1. **Tokens.** Turn radii, row heights, and padding into tokens with Bubble's values. Nothing on screen changes (compare screenshots before and after).
2. **Slate.** The style's tokens, light and dark, then check every page at both densities on desktop and phone widths.
3. **Colors.** The eight presets, light and dark, and the contrast test.
4. **Keeping and choosing.** Core's table and API, the suite's route and session field, the live hint, the cache and inline script, the browser bar's color (`theme-color`) following the page, and the **Appearance** page with a small preview for each style and a swatch for each color.

## Later

- **The desktop app's window** following the account's style and color.
- **The phone app** following them too, when it exists.
- **An admin's default** style and color for new people, if a household asks for one.
