# 37. Profile pictures

- **Status:** Accepted
- **Date:** December 5, 2026

## Context

Everyone appears as the first letter of their name in a purple circle: on the account button, on **People** in Settings, in Drive's **People** filter, as the owner on shared Notes cards, and on Docs' comments and the circles of who's in a document. In a household, several people often share a first letter, and a picture is quicker to recognize.

What makes this possible:

- **Core already shrinks pictures safely.** `Thumbnails::shrink_picture` runs libvips in the sandbox, checks that the bytes are a picture, turns it upright, and drops its metadata, such as where a photo was taken. Docs uses it for pictures in documents.
- **Identity already keeps per-person settings** (decision 36's style and color), and live hints already reach open tabs.

## Decision drivers

1. **Recognizable at 20 px.** The smallest place a picture shows is a menu's icon.
2. **Safe to show everyone.** An uploaded file never reaches another person's browser as it was sent.
3. **Works without uploading.** Not everyone has a photo they want to use.
4. **No licensing questions.** Presets are drawn for Accordion.
5. **Modules stay unaware.** Drive, Notes, and Docs shouldn't each store or serve pictures.

## Decision

### What people see

**Settings** > **Account** gains a **Picture** card: the current picture, **Upload picture**, **Remove**, and **Or pick one** with the person's initial and 12 presets. Choosing a preset saves it at once, as **Style** and **Color** do. **Remove** goes back to the initial.

A person's picture replaces their initial everywhere it shows, for everyone signed in to the server:

- The account button and its menu.
- **People** in Settings.
- The **Share** dialog's list of people.
- Drive's **People** filter and the owner on shared Notes cards.
- Docs' comments, mentions, and the circles of who's in a document, which keep their caret color as a ring.

Someone without a picture keeps their initial. Groups keep their icon. Link visitors who aren't signed in don't see pictures.

### Presets

Twelve SVG pictures, drawn for Accordion: four animals (**Fox**, **Owl**, **Cat**, **Panda**), four nature scenes (**Mountains**, **Wave**, **Sunset**, **Planet**), and four patterns (**Rings**, **Shapes**, **Stripes**, **Triangles**). Each has its own background color, so they're easy to tell apart at 20 px. They're pictures, so they look the same in light and dark and in every style and color. They ship with the web app; the server stores only the preset's name, and a name the web app doesn't know shows the initial.

### Uploading

1. The person chooses a JPEG, PNG, or WebP file (a GIF's first frame works too).
2. A **Crop your picture** dialog shows it under a circle. They drag it, or use the arrow keys, and zoom with a slider. **Save picture** sends the square under the circle, drawn by the browser at 512 by 512 pixels.
3. The server passes it through `shrink_picture` at 256 pixels, which checks it, drops its metadata, and writes a new file. Only that file is kept and served.

HEIC photos from iPhones can't be cropped in most browsers. Until the server can convert them for cropping, the dialog says to choose a JPEG.

### Admins

An admin's ⋮ menu on **People** gains **Change picture**, with the same card in a dialog, so an admin can set a child's picture or remove one that isn't suitable. It works only on the home network, like the rest of **People**, and it's in the admin log. A person's own changes aren't logged, as with style and color.

### Where it's kept

- **Core's identity** stores it: migration 12, `identity_pictures` (person, preset name or picture bytes, a version, `changed_at`), deleted with the account. The public API gains `picture`, `pictures` (everyone's, for the web app's list), `picture_file` (an upload's bytes), `set_picture`, and `remove_picture`. Only the 12 preset names are accepted, and an upload is at most 512 KB once shrunk. Kept in the database, a picture is in every backup.
- **The suite** answers:
  - `GET /api/pictures`: every account's picture as a preset name or a version, for anyone signed in. Accounts without one are left out.
  - `GET /api/pictures/{person}?v=…`: the picture itself, cached for a year since the version changes with it.
  - `PUT` and `DELETE /api/account/picture`: a preset name as JSON, or the cropped picture as `image/png` or `image/jpeg`, at most 2 MB.
  - `PUT` and `DELETE /api/people/{person}/picture` for admins.
- **A live hint** (`people.pictures`) to every account redraws open tabs.
- **The web app** loads the list once signed in, and again on the hint, and a `Face` component draws a person by ID: their picture, or their initial. The presets are SVG files in `src/pictures/`, which the build copies to `/app/` under their hashes.

### What modules change

Modules never store or serve pictures; the web app draws them by person ID. Two places only know a name today:

- **Docs' comments** keep the author's ID on the server but don't send it; the comment view gains `author`.
- **Who's in a document** comes from each browser's co-editing presence, which gains the person's ID.

### Not affected

- **The desktop app** shows no people today.
- **Email.** Accordion sends no email with people's pictures.

## Build order

1. **Core and the suite.** The table and API, the routes, the hint, and tests, including a file that isn't a picture and a photo whose location data must be gone.
2. **The web app.** The presets, `Avatar` in every place listed above, the **Picture** card with cropping, and **Change picture** on **People**.
3. **Docs.** Comment authors and presence by ID.

## Later

- **HEIC uploads**, converted by the server before cropping.
- **The phone app** showing pictures, when it exists.
- **A picture from Google Takeout**, if its profile export includes one.
