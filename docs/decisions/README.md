# Decision records

Each file in this folder records one significant decision about how Accordion is built: the context, the options considered, and why one was chosen. Decisions aren't deleted when they change. A new record replaces the old one, and the old one's status points to it.

| Number | Decision | Status |
|---|---|---|
| [1](0001-where-core-services-run.md) | Where core services run | Accepted |
| [2](0002-metadata-database.md) | Which database stores metadata | Accepted |
| [3](0003-sessions-and-tokens.md) | How sign-in sessions and tokens work | Accepted |
| [4](0004-encryption-at-rest.md) | How user data is encrypted at rest | Accepted |
| [5](0005-server-name-and-certificates.md) | How the server gets its name and certificate | Accepted. People see its name as the **address** since [39](0039-server-name-and-welcome.md) |
| [6](0006-file-storage.md) | How file contents are stored on disk | Accepted |
| [7](0007-module-interface.md) | How modules plug into the server | Accepted |
| [8](0008-backups.md) | How backups work | Accepted |
| [9](0009-releases-and-installing.md) | How Accordion is released and installed | Accepted |
| [10](0010-backups-a-compromised-server-cant-delete.md) | Backups a compromised server can't delete | Accepted |
| [11](0011-the-network-page.md) | The Network page | Accepted |
| [12](0012-updates.md) | How Accordion updates itself | Accepted |
| [13](0013-the-web-app.md) | How the web app is built | Accepted |
| [14](0014-thumbnails-and-sandboxed-workers.md) | Thumbnails, and how workers are sandboxed | Accepted |
| [15](0015-video-thumbnails.md) | Video thumbnails | Accepted |
| [16](0016-sharing.md) | Sharing files and folders | Accepted |
| [17](0017-office-previews.md) | Office previews | Accepted |
| [18](0018-the-event-log.md) | The event log | Accepted |
| [19](0019-live-updates.md) | Live updates | Accepted |
| [20](0020-search.md) | Search | Accepted |
| [21](0021-remote-access.md) | Remote access | Accepted |
| [22](0022-link-sharing.md) | Link sharing | Accepted |
| [23](0023-sync.md) | How devices sync files | Accepted |
| [24](0024-signing-the-apps.md) | How the Windows and macOS apps are signed | Accepted |
| [25](0025-the-browser-away-from-home.md) | The browser away from home | Accepted |
| [26](0026-a-thumbnail-and-preview-for-every-file.md) | A thumbnail and a preview for every file | Accepted |
| [27](0027-running-on-umbrelos.md) | Running on umbrelOS | Accepted |
| [28](0028-carrier-grade-nat.md) | Reaching a home behind carrier-grade NAT | Accepted |
| [29](0029-sandboxing-workers-without-landlock.md) | Sandboxing workers without Landlock | Accepted |
| [30](0030-documents-and-co-editing.md) | Documents and co-editing | Accepted |
| [31](0031-notes.md) | Notes | Accepted. Where notes live is replaced by [32](0032-a-place-for-each-apps-files.md) |
| [32](0032-a-place-for-each-apps-files.md) | A place for each app's files | Accepted |
| [33](0033-transcribing-voice-memos.md) | Transcribing voice memos | Accepted |
| [34](0034-importing-from-google-takeout.md) | Importing from Google Takeout | Accepted |
| [35](0035-groups-and-shared-drives.md) | Groups and shared folders | Accepted |
| [36](0036-styles-and-colors.md) | Styles and colors | Accepted |
| [37](0037-profile-pictures.md) | Profile pictures | Accepted |
| [38](0038-color-vision.md) | Color vision | Accepted |
| [39](0039-server-name-and-welcome.md) | The server's name and the welcome | Accepted |
| [40](0040-the-servers-time-zone.md) | The server's time zone | Accepted |
| [41](0041-file-drop-links-and-guests.md) | File drop links and guests | Accepted |
| [42](0042-text-in-scans-and-pictures.md) | Text in scans and pictures | Accepted |
| [43](0043-the-font-pack.md) | The font pack | Accepted |
| [44](0044-the-mail-engine.md) | The mail engine | Accepted |

To add a decision, copy the structure of an existing record, give it the next number, and add it to this table.
