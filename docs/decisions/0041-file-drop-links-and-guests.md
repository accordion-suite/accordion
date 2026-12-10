# 41. File drop links and guests

- **Status:** Accepted
- **Date:** December 10, 2026

## Context

Links ([decision 22](0022-link-sharing.md)) let people without an account view and download a file or folder. They can't send anything back. Collecting files from people who aren't on the server, such as photos from wedding guests or a scanned form from an accountant, still means email attachments or another company's service.

Decision 22 left this open: "Upload links, for collecting files from people without accounts: quotas, file size limits, and what an owner reviews before the files join their Drive." The spec's roles include a guest, "link-share only", and decision 35 deferred Proton Drive's rule that someone can delete their own upload until it's changed to upload links.

Some pieces exist already:

- **Resumable uploads** in core: an upload starts with its size, which counts toward the owner's storage at once, and arrives in pieces that survive a dropped connection.
- **The link listener** serves link pages and nothing else, on its own name.
- **The event log** rings the owner's bell when a link is opened.

## Decision drivers

1. **Nothing to install and no account** for the person sending files.
2. **The owner stays in charge** of what lands in their storage, and how much.
3. **A visitor can take back a mistake,** such as the wrong photo, without asking.
4. **Nothing new on the internet** beyond the link pages, as decision 22 requires.
5. **One developer.**

## Decision

The developer chose, on December 10, 2026: three kinds of folder link, a review queue the owner turns on per link, a name required from every visitor, and an optional size limit per link.

### Kinds of link

A link to a folder lets its visitors do one of three things, chosen when it's made:

- **View only,** as links do today.
- **Upload only** (a file drop): the page shows the folder's name, who shared it, and a place to drop files. Nothing already in the folder shows, so many people can send to one link without seeing each other's files.
- **View and upload:** the folder's page as today, with an upload button on it and on each folder inside it, so files go into the folder being looked at.

A link to a file stays view only. Links made before this decision are view only.

### Guests

- **Before uploading, a visitor gives a name,** up to 50 characters. The page won't take files without one.
- **Accordion keeps a guest session** for them: a random 128-bit token in a cookie on the links name, kept only as a hash, with the name and the link. It's `HttpOnly`, `Secure`, and `SameSite=Strict`, and limited to that link's addresses. It ends when the link is removed or expires.
- **A guest isn't an account.** They can't sign in or reach anything but their link, and identity's guest role stays unused. The spec's "guest (link-share only)" is this session.
- **A guest sees their own uploads** on the link's page, and can delete each one until it's changed: while it waits for review, or while the file still has what they sent and is still in the link's folder. Deleting removes it for good, not to the owner's trash, since it's taking back what they sent.
- **Another name** starts a new session from the same browser, without the first one's uploads.

### Where uploads go

- **Straight into the folder,** by default. A taken name gets a number, such as `Photo (2).jpg`, so an upload never replaces a file. Uploads count toward the folder owner's storage, as an editor's do.
- **Or held for review,** when the link's maker turns on **Review uploads first**. Held uploads wait outside the folder, still counting toward the owner's storage, and nothing syncs them. People who can add files to the folder see how many wait on its page, and review them: download one to look at it, **Accept** it into the folder (named as above), or **Delete** it. **Accept all** and **Delete all** take every one at once.
- **The file's details** say who sent it ("Sent by Jo through a link"), and Activity lists it as added through a link.
- **The owner and the link's maker hear about it** in their bell, at most once an hour for each link.

### Limits

- **The owner's storage:** an upload that doesn't fit is refused before any of it arrives.
- **An optional size limit per link,** such as 5 GB, counting what's been sent through it and is still kept. A guest deleting their upload gives the space back.
- **Four uploads at once from one address,** as for downloads, and the link listener's request limits.
- **Uploads stop** when the link expires, is removed, or link sharing is turned off, or when the link's maker can no longer add files to the folder.

### On the link listener

- **Uploads use core's resumable uploads,** in pieces of up to 8 MB, from a small script on the link pages. The pages' content security policy gains `script-src 'self'` and `connect-src 'self'`, and only `/links.js` is served as a script. Without scripts, the page says to turn them on.
- **The routes** are a guest's name (`POST /s/{token}/guest`), starting, sending, and finishing an upload, and deleting one's own, all under `/s/{token}/`. Each needs the guest's cookie and, on a link with a password, the password's cookie. Writes need a custom header, which a form on another site can't send.
- **Uploads stay in the server process.** Decision 22 said to revisit a sandboxed link server if link pages took uploads. The server only writes what arrives into a file and hashes it, and reads nothing inside it. Thumbnails, previews, and search already read files in the sandbox, and uploaded HTML and SVG files only download, as every file from a link does.

## Consequences

- **Core** gains held uploads (kept past the day an unfinished upload waits, until accepted or deleted), saving an upload sent through a link with its sender's name in the event, deleting such a file for good while its contents are unchanged, and a `link_uploaded` event for the bell.
- **Drive** gains each link's kind, review switch, and size limit, the guest sessions and what each sent, the upload routes on the link listener, and the review routes for people who can add files to a folder.
- **The web app** gains the link's kind, **Review uploads first**, and the size limit in **Share**, the review line and dialog on a folder's page, "Sent by" in the details panel, and the bell and Activity texts.
- **The link pages** gain the name form, the drop area, the upload button, and the guest's list of uploads.

## Built

Built December 10, 2026:

- **Core:** storage migration 16 (`held_at` on `storage_uploads`, so the day's cleanup skips held uploads), `hold_upload`, `read_upload`, `finish_sent_upload` with `Sent` (the added event's `how` is `link`, with `link` and `sender`), `take_back` (deletes a file for good while its contents are unchanged, else `Changed`), and the `link_uploaded` event, which rings the link's maker and the folder's owner and stays out of activity. Tests in `tests/link_uploads.rs`.
- **Drive:** migration 7 (each link's `kind`, `review`, `size_limit`, and `upload_noticed_at`; `drive_link_guests`; `drive_sent`), `drops.rs` (guest sessions, the link pages' upload routes, the section on the page, `/items/{id}/held`, `/held/{id}`, `/held/{id}/accept`, and `/held/{id}/content`, and an hourly tidy of sends that stopped and held files whose folder is gone), `link_pages/links.js`, the pages' policy, upload requests counted apart from other requests (2,000 a minute from one address, beside the 600 for pages), and `sent_by` in a file's facts. Tests in `tests/drops.rs` and cases in the access test.
- **The web app:** the link form's **People with the link can**, **Review uploads first**, and **Size limit**, link rows that say what each takes, `drive/held.tsx` (the line on a folder's page and the review dialog), **Sent by** in the details panel, and the bell and Activity texts.

## Not now

- **Uploading folders** through a link. Visitors send files; a folder dragged onto the page sends the files in it, without their folders.
- **A message from the visitor** to go with their files.
- **Docs and Notes** by link.
