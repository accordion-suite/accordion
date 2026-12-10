# 42. Text in scans and pictures

- **Status:** Accepted
- **Date:** December 10, 2026

## Context

Search ([decision 20](0020-search.md)) reads the text inside PDFs, Office files, and plain text. A scanned letter, a photo of a receipt, or a screenshot has no text of its own, so it's found only by its name. Decision 20 left OCR for its own decision, and the spec commits to "optional on-box OCR for scans", with Tesseract in sandboxed workers.

Some pieces exist already:

- **The text worker** reads each file's text in the background, newest first, into a full-text index by contents hash.
- **The sandbox** ([decision 14](0014-thumbnails-and-sandboxed-workers.md), [decision 29](0029-sandboxing-workers-without-landlock.md)) runs untrusted decoders with no network and only the files they're given. libvips and poppler already run there.
- **Model downloads** ([decision 33](0033-transcribing-voice-memos.md)): files a feature needs come from Accordion's own release, checked against hashes built into the program, through the server's fetcher.

## Decision drivers

1. **Search finds the words** in scans, photos of documents, and screenshots.
2. **Untrusted pictures stay in the sandbox,** as every other decoder does.
3. **New files' text never waits** behind a folder of photos. Reading a picture takes a second or more, reading a PDF's text a fraction of one.
4. **No made-up words.** A photo of a beach shouldn't fill the index with nonsense.
5. **Works on a Raspberry Pi** and without an internet connection for English.

## Decision

The developer chose these on December 10, 2026:

- **Which files:** scans and pictures. PDFs with no text of their own, every picture Accordion recognizes, and DjVu books.
- **Languages:** English by default. An admin adds others in Settings, up to five, downloaded from Accordion's release.
- **On or off:** on wherever Tesseract is installed. Tesseract becomes a recommended package, like LibreOffice and ffmpeg, so `install.sh` installs it with Accordion. An admin turns OCR off in Settings, which removes the downloaded languages but leaves Tesseract installed, or removes Tesseract with `sudo apt remove tesseract-ocr`.
- **Where it shows:** search, plus **Copy text** in Drive's viewer.

### How a file is read

The text worker sorts each file as before. A picture, or a PDF whose `pdftotext` text is empty, goes to a second queue, `ocr`, instead of being marked as having no text. The worker takes one file from that queue only when nothing else is waiting, then looks again, so a new PDF is read before the next photo.

| File | Read by |
|---|---|
| JPEG, PNG, GIF, WebP, TIFF | libvips turns it upright and shrinks it to at most 3,300 pixels on its longer side (a Letter page at 300 dots per inch) as PNG, then Tesseract reads the PNG |
| HEIC, AVIF, camera raw, SVG, BMP, and other pictures the browser can't show | The same, from the large picture the viewer shows, once the thumbnail worker has made it |
| PDFs with no text | `pdfinfo` counts the pages, then poppler draws each page, up to 100, at 3,300 pixels, and Tesseract reads each one |
| DjVu books | The same, from the PDF preview the thumbnail worker makes |

Tesseract reads only pictures Accordion made, never the uploaded file itself, so its picture decoders see nothing hostile. Every step runs in the sandbox with one thread, the same limits as previews, and no network.

Tesseract writes each word with how sure it is. Words under 60 out of 100, or without a letter or digit, are left out. Lines stay lines, and paragraphs are a blank line apart, so the copied text reads like the page.

### Languages

Tesseract's fast models (`tessdata_fast`, Apache-licensed) cover 124 languages and scripts, 355 MB in all. Each chosen language is a file in `cache/ocr/` in the data folder, which backups leave out:

- **Copied** from Tesseract's own folder when the system has the same file. Ubuntu's and Debian's English is the same file as the fast model, so English needs no download.
- **Downloaded** otherwise, from the `ocr-languages-1` release of the `accordion` repo, through the fetcher updates use. Each file is checked against the SHA-256 built into the program, and a wrong file is refused.

Changing the languages reads every file read before in other languages again. Its words stay searchable until then. Turning OCR off keeps words already read.

### Copy text

Drive's file facts say whether OCR read words in a file. If so, the viewer shows **Copy text**, which asks `GET /api/drive/items/{id}/words` for the words as plain text. Anyone who can view the file can copy them. Files with text of their own don't get the button, since their text is there to select.

## Consequences

- Search finds scans and photos of documents by their words, with the matching line in results, as for PDFs.
- **A first pass over existing files.** Raising the text worker's version reads every picture and scanned PDF once. On a desktop processor a picture takes under a second. A Raspberry Pi is slower, so a large photo library takes days in the background.
- **Photos cost time even with no words.** Each is read once.
- **More languages read more slowly,** since Tesseract tries each one.
- **The Network page** lists the language download while a chosen language needs one.
- **The health page** says whether OCR is on, getting languages, reading files, or unavailable. A missing Tesseract isn't a warning, since it's optional.
- **The admin log** records each change to the setting.

## Built

Built December 10, 2026:

- **Core:** `texts/ocr.rs` (languages with sizes and hashes, the setting, getting the languages, reading pictures and PDF pages, keeping sure words), text worker version 2, texts migration 4 (the `ocr` state, `languages`, `texts_ocr`), `Texts::set_ocr`, `ocr_status`, `recognized`, `has_recognized`, event `ocr_changed` with events migration 7. Tests: `reads_the_words_in_scans_and_pictures` and `reads_again_in_new_languages_and_keeps_only_the_right_files`.
- **Suite:** `GET` and `PUT /api/admin/ocr` for admins on the home network, `ACCORDION_OCR_URL` for trying languages from another folder, the health check, the Network page's entry, `tesseract-ocr` in the package's recommended packages and in CI. Test: `admins_at_home_choose_how_scans_and_pictures_are_read`.
- **Drive:** `words` in file facts and `GET /items/{id}/words`, with an access case.
- **Web:** **Settings** > **Text in pictures**, **Copy text** in the viewer, admin log text.

## Not now

- **Scans with some text.** A PDF with a text layer on some pages and pictures on others is read by `pdftotext` alone.
- **Text over the page.** Selecting words on a scan in the viewer, as a searchable PDF allows.
- **Multi-page TIFFs** past their first page.
- **Per-person languages.** Every file is read in the server's languages.
- **Pictures in Notes and Docs.** Pictures inside a note's folder are files and get read. Pictures inside a Docs document aren't.
