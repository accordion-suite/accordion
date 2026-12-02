# 35. Groups and shared drives

- **Status:** Accepted
- **Date:** December 2, 2026

## Context

The spec asks for groups, and for shared drives that are "owned by a group rather than a person". Two earlier decisions left room for them:

- **[Decision 16](0016-sharing.md)** shares any file or folder with chosen people, and everything in a folder tree belongs to its owner. It says shared drives come later, as their own decision, once identity has groups, and that a group should receive a share the same way a person does.
- **[Decision 7](0007-module-interface.md)** says modules can be turned on per group, once groups exist.

What exists today:

- **Identity has people, not groups.** Each account has a role: owner, admin, user, or guest. Admins manage accounts on the **People** page.
- **Storage gives every item an owner,** a person. Quotas, the trash, versions, the plain view, and sync are all organized by owner. Each person has one top folder for each place: My Drive, and one for each app that keeps files, such as Notes ([decision 32](0032-a-place-for-each-apps-files.md)).
- **A share gives one person access** to an item and everything inside it, as a viewer, commenter, or editor. Core answers what someone may do with an item, and every module and every way in (the web app, WebDAV, sync, search) asks it.
- **Deleting an account** needs its files moved to someone else or deleted first.

The problem shared drives solve shows up as soon as a family shares a folder. A "Family" folder belongs to whoever made it. Everything the others add counts against that person's storage, goes to their trash when deleted, and has to be handed to someone else if their account is deleted. If they remove someone, that person's files stay in a folder they can no longer open.

## Decision drivers

1. **Obvious to families.** A "Family" drive everyone can use, without anyone having to own it.
2. **Nobody owns the shared files.** People come and go without anything being handed over.
3. **One access check.** Groups and shared drives go through core's existing check, so every module and every way in gets them for free.
4. **Familiar.** People who've used Google Drive's shared drives and groups should find no surprises.
5. **Scales from a family to a small team.** Up to 25 people, as the spec says.
6. **One developer.** Reuse what storage already does for owners.

## Groups

### What a group is

- **A named set of people,** such as "Kids" or "Parents". Only people, not other groups, so nobody has to work out who's in a group of groups.
- **Admins make, rename, and delete groups,** and choose who's in them, in a **Groups** card on the **People** page. On a family server, one person in charge is easier than everyone making their own.
- **Everyone** is a built-in group: every account except guests, including people added later. It can't be renamed, deleted, or changed by hand. Sharing a folder with **Everyone** is the simplest way to share with the whole household.
- **Everyone signed in sees each group's name and members,** in the same places they already see people's names, such as the **Share** dialog. Guests see none.

### What a group does

- **A group receives a share the same way a person does.** Sharing a folder with "Kids" as viewers gives each of them viewer access, and someone who joins the group later gets it too. Someone who leaves loses it on their next request, as when a share is removed.
- **Someone's access is still the highest level any share gives them,** whether to them directly or to a group they're in. Removing a person's own share doesn't remove what a group gives them, so the **Share** dialog says when someone also has access through a group.
- **Groups are members of shared drives,** as people are (below).
- **Deleting a group removes what it was given:** its shares and its places in shared drives. Before deleting, the admin sees how many items are shared with the group, and later which drives it's in. Only the count, since an admin can't otherwise see other people's file names.
- **Sharing with a group rings each member's bell,** apart from whoever shared it, and the item's owner. **Shared with me** lists each item once, at the highest level any share gives, and names the group when that's how it reached someone.

### Options: where a group's share is stored

**Option A: one shares table with a person or a group.** Each share names either a person or a group. One table, but every query that reads shares has to handle both.

**Option B: a second table for groups' shares.** The check reads both tables. The existing table and its queries stay as they are.

**Recommendation: option B.** It leaves every existing query and its tests alone, and adds one join to the access check.

### Later

- **Turning modules on per group,** as decision 7 says, such as Mail for staff but not guests. It's a check the server makes before passing a request to a module. Families rarely need it, so it waits until someone asks.
- **Group managers** who aren't admins, for teams.

## Shared drives

### Options: who owns a shared drive's files

**Option A: the drive owns them.** A shared drive is its own owner, with its own top folder, storage limit, and trash. People and groups are its members, each with a role.

- **Nothing to hand over.** When someone leaves the drive, or their account is deleted, what they added stays.
- **Storage stays fair.** What members add counts toward the drive's limit, not toward a person's.
- **Matches Google Drive,** whose shared drives work this way.
- **The biggest change:** storage assumes every owner is a person.

**Option B: a person owns it, shared with a group.** A shared drive is a folder in someone's My Drive, shared with a group as editors, with a different icon.

- **Almost no new code:** it's sharing with a group.
- **Has every problem shared drives are meant to solve:** the person who made it pays for everything in it, gets everyone's deletions in their trash, and has to hand it over when they leave.

**Option C: the group owns it.** Each shared drive belongs to one group, and the group's members can edit it.

- **Simple to explain,** but one group per drive is rigid. A drive for the parents with the kids able to view needs two levels, which one group can't give.
- **Same storage change as option A.**

**Recommendation: option A.** Option B is a shared folder with a new name. Option C is option A with less flexibility and the same cost.

### How a drive owns its files

Storage already keeps quotas, the trash, versions, places, the plain view, and sync by owner. To reuse all of it, **each shared drive gets an owner of its own:** a row in identity's accounts with a new role, `drive`, that never has a password, can't sign in, and is left out of every list of people. The drive's top folder is that owner's My Drive.

- **The alternative,** an owner that's either a person or a drive in every storage table, is cleaner on paper. But it changes about 40 queries in core's storage, plus Drive's, and every one is a chance to leak access.
- **The risk of this way** is a list that forgets to leave drives out, so "Family" shows up as a person to share with. Identity's lists leave them out by default, and a test checks every list of people.
- **Owner-only actions** (sharing, emptying the trash, and so on) are allowed by the person's role in the drive, not by being the owner. Core's access check answers "owner" for a drive's managers, so modules that already ask it need no change. The few places in Drive that compare owners directly change to ask the check.

### Roles in a drive

Each member, a person or a group, has one role. Someone in several of a drive's groups gets the highest.

| Role | Can |
|---|---|
| **Manager** | Everything an editor can, plus add and remove members, change roles, share items with people outside the drive, rename and delete the drive, and empty its trash. |
| **Editor** | Add, edit, rename, and move items inside the drive, move them to the trash, and restore from the trash. |
| **Commenter** | View, and comment where there are comments, such as Docs. |
| **Viewer** | Open, download, and copy to their own My Drive. |

Google Drive also has a Contributor, who can add but not delete. Families rarely need the difference, so it isn't here.

### Making and managing drives

- **Anyone except guests can make a shared drive,** and becomes its first manager. In a family, a teenager making a drive for a school project shouldn't need an admin.
- **A drive always has at least one manager.** Removing or demoting the last one is refused. If the last manager's account is deleted, the drive's management passes to the server's admins, and the admin log says so.
- **Admins see every drive** in a **Shared drives** card on the **People** page, with its members and size, and can make themselves a manager. They can't see a drive's files without doing that, and doing it is recorded.
- **Each drive can have a storage limit,** set by an admin, as people have. With none, it has no limit, as people's accounts have today.
- **Deleting a drive needs it empty,** including its trash, as in Google Drive. A whole drive's files never disappear in one step.

### Files in a drive

- **Moving items into a drive gives them to the drive.** Only their owner can do it, and Drive asks first, naming who gains access, as moves into shared folders do today ([decision 32](0032-a-place-for-each-apps-files.md)). Shares the items had stay.
- **Moving items out of a drive** into someone's My Drive needs a manager, and gives the items to that person. Editors can **Make a copy** instead.
- **Each drive has its own trash.** Editors and managers see it and restore from it. Managers delete forever and empty it. Items stay in it as long as in people's trash.
- **Sharing an item inside a drive** with someone outside it works as today's sharing, done by a manager. So do links, unless the admin has turned links off.
- **Members who leave** lose access on their next request. What they added stays.

### Where drives appear

- **Drive:** a **Shared drives** heading in the sidebar lists each drive the person is in, under the places. Opening one works like My Drive. A **New shared drive** button and a drive's **Manage members** dialog sit there too.
- **Search, Recent, and Starred** include drives' files, with paths such as "Family > Holidays".
- **Docs** lists documents in drives too, and can make a new document in one. **Notes** reads only each person's own Notes place, as now.
- **The desktop app** syncs each drive as its own folder, under `Shared drives`, beside `My Drive` and `Shared with me`.
- **WebDAV** serves each drive at `/dav/drives/<name>`, beside `/dav/drive`, `/dav/shared`, and `/dav/places`.
- **The plain view** shows each drive under `shared/<drive name>/`, as [decision 6](0006-file-storage.md) planned.
- **Backups** need no change, since drives are ordinary storage.

### Notices and logs

- **The bell** tells someone when they're added to a drive or a group, until Mail can send a message.
- **The admin log** records groups made, renamed, and deleted, and members added and removed; drives made, renamed, and deleted; members and roles in each drive; and admins making themselves managers.
- **A drive's own activity** shows its files' changes, as a folder's does today.

## Build order

1. **Groups:** identity's tables, the **Everyone** group, the **Groups** card, the admin log, and the bell. Built December 2, 2026.
2. **Sharing with a group:** the second shares table, the access check, groups in the **Share** dialog, and **Shared with me** naming the group. Built December 2, 2026.
3. **Shared drives in core:** drive owners, roles, the access check, storage limits, each drive's trash, moving in and out, and the logs.
4. **Shared drives in Drive and the web app:** the sidebar, making a drive, managing members, the trash, and the admins' **Shared drives** card.
5. **Computers:** sync, the desktop app's `Shared drives` folder, WebDAV, and the plain view.
6. **Docs:** documents in drives, and new documents in a drive.

Each step ships on its own. Steps 1 and 2 are useful without drives.

## Testing

- **Core:** a group's share reaches its members, and joining or leaving changes access on the next check. The highest level wins across people's and groups' shares. **Everyone** follows accounts being added, turned off, and deleted. A drive's roles, its last manager, its storage limit, its trash, and moving in and out, with what stays shared.
- **Lists of people:** every list identity offers leaves drives out, and the test fails when a new list is added without saying.
- **Drive's access test** ([decision 16](0016-sharing.md)) gains every drive role, a member through a group, and someone outside the drive, for every address and WebDAV method.
- **Sync:** a new member's devices get the drive, and a member who leaves stops getting changes.
- **The web app:** the **Groups** card, groups in the **Share** dialog, making a drive, members, and the trash.

## Revisit this decision if

- Teams ask for group managers, or for modules turned on per group.
- Families want a role that can add but not delete.
- Drive owners as accounts cause more leaks than expected.

## Consequences

- **Core:** identity gains groups, their members, and the `drive` role, which every list of people leaves out. Storage gains groups' shares, drives with roles and limits, each drive's trash, and moves in and out of drives. The access check reads groups and roles.
- **The server:** the **Groups** and **Shared drives** cards' API, and drives in sync and the plain view.
- **Drive:** the sidebar, drive pages, the trash, and the few owner comparisons changed to ask the access check. WebDAV gains `/dav/drives/`.
- **Docs:** lists and new documents in drives.
- **The desktop app:** a `Shared drives` folder.
- **Decision 16:** its open question about who sees whom gets groups, and its revisit note about groups is answered here.

## Open questions

- **Whether managers can share outside a drive** by default, or only when an admin allows it, as Google Drive offers.
- **Turning modules on per group,** from decision 7.
