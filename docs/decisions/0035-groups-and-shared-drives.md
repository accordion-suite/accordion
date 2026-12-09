# 35. Groups and shared folders

- **Status:** Accepted. Shared drives dropped December 9, 2026, for shared folder features.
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

1. **Obvious to families.** A "Family" folder everyone can use.
2. **Shared files outlive the people who use them.** People come and go without what they added being lost.
3. **One access check.** Groups and what shared folders gain go through core's existing check, so every module and every way in gets them for free.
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
- **Deleting a group removes what it was given:** its shares. Before deleting, the admin sees how many items are shared with the group. Only the count, since an admin can't otherwise see other people's file names.
- **Sharing with a group rings each member's bell,** apart from whoever shared it, and the item's owner. **Shared with me** lists each item once, at the highest level any share gives, and names the group when that's how it reached someone.

### Options: where a group's share is stored

**Option A: one shares table with a person or a group.** Each share names either a person or a group. One table, but every query that reads shares has to handle both.

**Option B: a second table for groups' shares.** The check reads both tables. The existing table and its queries stay as they are.

**Recommendation: option B.** It leaves every existing query and its tests alone, and adds one join to the access check.

### Later

- **Turning modules on per group,** as decision 7 says, such as Mail for staff but not guests. It's a check the server makes before passing a request to a module. Families rarely need it, so it waits until someone asks.
- **Group managers** who aren't admins, for teams.

## Shared drives

**Dropped December 9, 2026, before anything shipped.** This decision first chose shared drives that own their files: each drive an account of its own, with Manager, Editor, Commenter, and Viewer roles for people and groups. Step 3 built that in core. The code is kept on a local branch, `shared-drives-set-aside`, in core and Drive, and this decision as first accepted is in the suite's history.

### Why

- **A drive's storage needs a person's limit anyway.** A drive with no limit of its own let anyone get around theirs: make more drives, or move their files into one. Counting a drive toward the person who made it closes that, but then a drive's storage works as a shared folder's does.
- **Accordion's shared folders don't have Google's problem.** In Google Drive, each file in a shared folder belongs to whoever uploaded it, so files leave with their uploader. In Accordion, everything in a folder belongs to the folder's owner, and deleting an account gives its files to someone an admin chooses ([decision 16](0016-sharing.md)).
- **What was left costs less on shared folders.** Drives still differed in four ways: more than one person in charge, keeping going when someone leaves, editors restoring what's deleted, and a place of its own in Drive. Three fit shared folders (below) without a hidden account per drive, an in-place edit to the accounts table, moves between owners, and drives' own rules for storage, sync, and leaving. The fourth turned out not to be needed (see **The trash stays the owner's**).
- **Accordion is for households and small teams.** Drives nobody owns matter most in a large organization where people come and go. They can come back if someone asks.

### Shared folders instead

- **A Manager share level,** above Editor, for people and groups: everything an editor can do, plus share the folder and stop sharing it, below manager. Only the owner makes managers or changes their access, as the developer chose on December 9, 2026. The owner alone transfers ownership and moves or deletes the folder itself.
- **Transfer ownership,** as in Google Drive. The owner offers a file or folder to someone, who accepts it if they have room. Shares stay. With it, a family folder passes on without an admin.
- **Shortcuts in My Drive,** as in Google Drive, so a shared folder sits beside your own.

Storage stays as it is: a shared folder counts toward its owner's limit, whoever adds to it. Each feature's details are settled when its step starts.

### The trash stays the owner's

Editors can move anything in a shared folder to the trash, and it goes to the owner's trash. Only the owner restores it or deletes it for good, and Activity shows who deleted what. This is how Proton Drive works. Google Drive is stricter: editors can't trash files they don't own. Editors restoring from a shared folder's trash was planned as a step of its own, then dropped on December 9, 2026, since neither offers it and it would add a second kind of item to everyone's trash.

A rule that lets someone delete their own upload until it's changed, as Proton Drive has, waits for upload-only links. Today only editors upload, and they can already delete.

## Build order

1. **Groups:** identity's tables, the **Everyone** group, the **Groups** card, the admin log, and the bell. Built December 2, 2026.
2. **Sharing with a group:** the second shares table, the access check, groups in the **Share** dialog, and **Shared with me** naming the group. Built December 2, 2026.
3. **Shared drives in core.** Built December 9, 2026, and set aside the same day (see **Shared drives** above).
4. **A Manager share level.** Built December 9, 2026:
   - **Core.** `ShareLevel::Manager` and `Access::Manager`, between Editor and Owner. Storage's migration 13 makes both shares tables again with the new level, as migration 9 did for Commenter. Core checks who shares: the owner may do anything, a manager may give, change, and remove shares below manager, and only the owner stops sharing with everyone at once. Anyone else gets "Only the owner or a manager can share this", or "not found" if they can't open it. Managers see sharing in an item's activity, but not what's deleted.
   - **Drive.** The sharing addresses take managers, and managers remove any link. Item views say `manager` and carry `owner_id`. Sync tells devices `editor`, since older apps don't know the level. Everything owner-only stays so: the trash, deleting for good, and stopping sharing with everyone.
   - **Docs and Notes.** Docs says `manager`. Notes says `editor`, since a manager shares a note from Drive.
   - **The web app.** The **Share** dialog offers **Manager** to the owner only. A manager sees the owner and can't change other managers' rows, or their own. The details panel lists who has access for managers too.
5. **Transfer ownership,** with request access, since both are about who has an item.
6. **Shortcuts in My Drive.**

Each step ships on its own.

## Testing

- **Core:** a group's share reaches its members, and joining or leaving changes access on the next check. The highest level wins across people's and groups' shares. **Everyone** follows accounts being added, turned off, and deleted. A manager's rights and their limits, and transfers, with what stays shared.
- **Drive's access test** ([decision 16](0016-sharing.md)) gains the Manager level, for a person and through a group, for every address and WebDAV method.
- **The web app:** the **Groups** card, groups in the **Share** dialog, managers, transfers, and shortcuts.

## Revisit this decision if

- Teams ask for group managers, or for modules turned on per group.
- Families want a role that can add but not delete, or editors want to restore what's deleted from a shared folder.
- Someone asks for drives nobody owns, such as a team where people come and go often. Start from the `shared-drives-set-aside` branches.

## Consequences

- **Core:** identity gains groups and their members. Storage gains groups' shares, the Manager level, transfers, and shortcuts. The access check reads groups.
- **The server:** the **Groups** card's API.
- **Drive:** groups and managers in sharing, transfers, and shortcuts.
- **Decision 16:** its open question about who sees whom gets groups, and its revisit note about groups is answered here.

## Open questions

- **Turning modules on per group,** from decision 7.
