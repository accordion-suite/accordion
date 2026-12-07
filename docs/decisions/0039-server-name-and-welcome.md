# 39. The server's name and the welcome

- **Status:** Accepted
- **Date:** December 7, 2026

## Context

Someone who signs in for the first time lands on Drive with no word about what else is there, that they can change the look, or that a desktop app syncs their files. The owner meets the same blank page straight after the setup wizard.

Every server is also called "Accordion" everywhere: on the sign-in page, in the tab, and on the page for setting a password. A server at work and one at home look the same, and the only thing telling servers apart is the address, such as `cloud.example.com`, which isn't meant for people.

The setup wizard asked for everything about the address on one long form, and restoring a backup put every kind of place on one form too.

Mockups were agreed with the developer on December 7, 2026: https://claude.ai/artifact/U7wKX6ttVxvbCEe39XrGux (option A for the welcome, and the setup pages).

## Decision drivers

1. **Once per person.** The welcome shouldn't come back on each new browser or phone.
2. **Works at home or at work.** No text assumes a household.
3. **One decision per page** in the wizard, so a step's errors sit with what caused them.
4. **Names people use.** The server has a name for people, separate from its address.

## Decision

### The server's name

The owner names the server during setup, such as "Riverside" or "Acme Design". It shows:

- on the sign-in page: "Sign in to Riverside"
- on the welcome: "Welcome to Riverside, Sam"
- on the page for setting a password: "Welcome to Riverside"
- on the owner's last setup page: "Riverside is ready"

Admins change it in **Settings** > **General**, under **Server**. Renaming is logged in the admin log (`server_renamed`, with `from` and `to`), and every open tab hears the live hint `server.name`.

The name is 1–50 characters, trimmed, with no line breaks or tabs. Anyone who reaches the server can read it at `GET /api/server`, since the sign-in page shows it before anyone signs in. Admins change it with `PUT /api/server/name`.

A server set up before names existed has none, and shows "Accordion" until an admin names it.

#### Name and address

The DNS name that decision 5 calls the server's name is now called its **address** in everything people read: the wizard, the Network page, and the gateway's error messages. Code and decision 5 keep `ServerName` and "name" for it.

### Where it's kept

- **The name:** the suite's own table `server_name` (one row), opened before the wizard, so the wizard can keep it before there's an owner. A restored backup brings its own.
- **Who has seen the welcome:** core identity's `identity_welcomed` (identity migration 14). It's per account, like the appearance in decision 36. Everyone who already had an account when the migration ran counts as welcomed, since they know their way around. `PUT /api/account/welcomed` records it, and the session's `welcome` says whether to show it.

### The welcome

A dialog over the app the first time someone signs in, in three steps, each with **Back** and **Next**:

1. **Welcome to Riverside, Sam:** the apps that are on (Drive, Docs, Notes), each with one line, and "Moving from Google? Import from Google Takeout" while Drive is on, which opens in a new tab so the welcome stays.
2. **Make it yours:** **Light or dark** (this device), **Color**, and **Style** (the account), drawn at once behind the dialog.
3. **Get the apps:** Windows, Mac, and the phone app, each in its own box. The box for the device the reader is on comes first, with the filled button. **Download** fetches the newest installer or disk image itself (see **Desktop downloads** below), or opens the desktop app's releases page until the server has found them. The phone app shows **Planned**, with the server's address to use in the meantime.

The same boxes are on **Settings** > **Apps and devices**, in a **Get the apps** card above the one for adding the app with a code, so the downloads don't depend on the welcome.

**Skip**, **Done**, and Escape all count as seen. A click outside doesn't close it, so a stray click doesn't lose it. **Show the welcome** in **Settings** > **Account** opens it again (not the account menu, since it's meant to be seen once). Its code and text load only when it shows.

The owner sees it after setup too: **Open Riverside** on the wizard's last page signs into the app as a new account.

### Desktop downloads

GitHub's `releases/latest/download/` links skip pre-releases, and the desktop app's releases are pre-releases for now. So each update check also reads GitHub's list of the desktop app's releases (decision 12) and keeps the newest `-setup.exe` and `.dmg` links in `update_state` (updates migration 4). Each computer gets the newest full release that has a file for it, or the newest pre-release while there's none. Only links under the desktop repo's `releases/download/` are kept. Anyone signed in reads them at `GET /api/apps/desktop`, each `null` until found. With the update check off, the server doesn't look, and the buttons open the releases page.

From December 8, 2026, the desktop release names its files `Accordion-windows-setup.exe` and `Accordion-mac.dmg`, without the version, so `releases/latest/download/` links will work once a release isn't a pre-release.

A computer setup for someone else (decision 25) keeps linking to the releases page, since the admin making it doesn't say which computer it's for.

### The setup wizard

One page per step, in the welcome's look: Accordion's icon above a card, "Step 3 of 6", the title, one line under it, the fields, then the step's dots with **Back** and the way forward.

A new server, six steps:

1. Enter the setup code
2. Start fresh or restore
3. Name your server, with a preview of the sign-in page
4. Choose the server's address, and where its DNS is hosted
5. Connect deSEC or Cloudflare, then getting the certificate
6. Create your account, on the secure page

Restoring, seven steps: the first two, then where the backups are, the details for that place, the recovery key, choosing a backup, and restoring.

The server's routes: `POST /api/setup/server-name` keeps the name, and `POST /api/setup/address` (once `/api/setup/name`) starts the certificate. Both refuse once a restore has started.

## Build order

Built in one go on December 7, 2026: core (identity migration 14, `server_renamed` and events migration 5), the gateway's wording, the suite (the name, the routes, the session, the wizard's pages), and the web app (sign-in, the welcome, **General** in Settings, admin log text).

## Later

- A hint about **Open Anyway** under the Mac download, while the Mac app isn't notarized.
- The phone app's box once the app exists.
- The desktop app could show the server's name on each account.
- Once a desktop release isn't a pre-release: link the welcome's buttons to `releases/latest/download/Accordion-windows-setup.exe` and `Accordion-mac.dmg`, and remove the lookup, its route, and its mention on the Network page. The `desktop_downloads` column stays, since migrations aren't undone.
