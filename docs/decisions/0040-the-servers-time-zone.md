# 40. The server's time zone

- **Status:** Accepted
- **Date:** December 8, 2026

## Context

Nightly backups start at an hour the admin chooses, 3 a.m. by default ([decision 8](0008-backups.md)). That hour was in the time zone of the computer Accordion runs on.

A server installed from a default image is often on UTC. Ubuntu Server and most containers start that way, and nothing in Accordion's setup said so. On the developer's own server in Perth, the 3 a.m. backups ran at 11 a.m., in the middle of the day, from December 3 to 8, 2026. The Backups page showed "11:00 AM" for each run, with nothing saying why.

The person setting up a server shouldn't have to know what `timedatectl` is.

## Decision drivers

1. **Right without thinking.** A new server's schedules should run in its people's time zone, without anyone running a command.
2. **Works everywhere Accordion runs.** That includes a container, such as on umbrelOS ([decision 27](0027-running-on-umbrelos.md)), where there's no computer clock of its own to set.
3. **Nothing new runs as root.** The server has no root access, and the update helper that does ([decision 12](0012-updates.md)) does one job.
4. **A change takes effect at once,** including for a backup that's already waiting for its hour.

## Options

### A. Accordion keeps its own time zone

The time zone is a server setting in the database, like the server's name. Accordion's schedules use it. The computer's time zone is used only until someone chooses one.

- Needs no root, and works the same in a container.
- Comes back with a restored backup, so a restore to a new computer keeps the schedule.
- The computer's own clock can still show another time zone, such as in `journalctl`. Accordion's log lines are in UTC either way.

### B. Set the computer's time zone

The setup wizard and Settings ask the root update helper to run `timedatectl set-timezone`.

- One time zone for the whole computer, so the system's own logs and scheduled jobs agree with Accordion.
- Gives the helper a second job, and the server one more thing it can ask root to do.
- Can't work in a container, so those servers would need option A anyway.
- Changes a setting other programs on the computer rely on.

## Decision

**Option A.** Accordion keeps its own time zone.

- **Core keeps it** (`accordion_core::time_zone`), in a table of its own with one row. It holds a name from the time zone database, such as `Australia/Perth`, so daylight saving is followed. Core checks a name against the database before keeping it.
- **Until someone chooses,** the computer's time zone is used, as before. An existing server changes nothing until an admin chooses.
- **The setup wizard asks** on the page that names the server. The list starts on the browser's own time zone, since the person setting up is usually where the server is.
- **Admins change it** under **Settings** > **General**, on the home network like the other server settings. While nobody has chosen and the computer's differs from the browser's, the page offers the browser's. A change is in the admin log.
- **The browser lists the time zones,** grouped by region, each with its distance from UTC. The one in use is always in the list, even if the browser spells it another way.
- **Nightly backups follow it.** A change works out the wait for the next backup again, so tonight's backup moves too.
- **The Backups page names the time zone** beside the hour and shows when the next backup starts. That time is in the browser's time zone, like every other time on the page. Where the browser's clock isn't the server's, the line says so.
- **Reports of Google Takeout imports** write their dates in it.

What doesn't follow it: reminders in Notes keep the time zone of the browser that set each one ([decision 31](0031-notes.md)), and the log is in UTC.

## Consequences

- A new server's backups run at night where its people are, with no command to run.
- The computer's own time zone and Accordion's can differ. The setting's page says which one Accordion uses.
- A module that needs "today" or "tonight" for the whole server, such as a calendar's default time zone later, has one place to ask. Modules don't get it through `Services` yet, since none needs it.
- If a time zone's name is later removed from the time zone database, Accordion warns in the log and uses the computer's until an admin chooses again. The choice stays in the database.
