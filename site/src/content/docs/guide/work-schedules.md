---
title: Work schedules
description: Work schedules in OpenXClient. A month calendar of shifts that lets basic users sign in to XProtect during their shift only.
---

A work schedule is a month calendar of shifts. Users on an active work schedule can sign in to XProtect **during
their shift** and are **deactivated outside it**. OpenXClient does this by itself, with the
[service account](../../start/signing-in/#the-service-account).

![A work schedule](../../../assets/screens/work-schedule.png)

Work schedules are for members of the Administrators role only: nobody else sees them.

## What happens to the users

- Every basic user named on any day of an **active** work schedule is deactivated in Milestone whenever they are
  not on shift. That includes the time after the last planned day.
- When a shift of theirs starts, they are activated again.
- A deactivated user cannot sign in with any Milestone client, nor to OpenXClient.
- OpenXClient only activates users it deactivated itself. A user you deactivated by hand stays deactivated.
- Roles are not touched. Who is in which role is set by hand.

Every change is written to [Activity](../activity-log/): "User deactivated", "User activated", with the
reason.

### Who is never deactivated

- **Members of administrator roles.** They cannot be put on a work schedule at all.
- **The service account.**
- **Windows accounts.** They can be on a schedule, but OpenXClient cannot deactivate them; it says so.

## The list

**Work schedules** in the tree opens the schedules as cards: the shift on a 24-hour dial with a hand for now, the
days of this week with a shift, who is on shift ("Off" for a schedule that is not active), the next change, and
the user groups and users it names as chips. A press on a card opens the schedule; its menu and **Del** are those
of the tree.

## New work schedule

**New work schedule…** asks for a name and the shift: **Shift from** and **to**, 07:00 to 07:00 at first. An end
that is not after the start is on the next day, so 07:00 to 07:00 is a shift of 24 hours.

## Fill the days

The page shows one month, Monday to Sunday. Move with the arrows and **Today**.

- **Drag** users and [user groups](../user-groups/) from the tree onto a day.
- Drop onto a **weekday** in the header to fill every such day of the month.
- Drag a name from one day to another to move it; hold **Ctrl** to copy.
- **Double-click** a day to edit it: its groups and users, and **Other times on this day** if this day's
  shift differs.
- The **right mouse button** on a day: **Edit day…**, **Repeat every (weekday) this month**, **Copy to all
  following days this month**, **Clear day**.

Changes are saved by themselves.

## Switch it on

Nothing happens while the schedule is off. Switch **Active** on when the month is filled.

:::caution
The moment a schedule is active, everybody named on it who is not on shift right now is deactivated. Check the
days first.
:::

The summary shows **On shift now**, **Deactivated until their shift** and the **Next change**.

Switching **Active** off, or deleting the schedule, activates the users it deactivated again.

## How exact it is

OpenXClient acts a second after the start and the end of every shift, a moment after you change a schedule, and
besides that checks Milestone every 60 seconds (10 to 3600, under **System > OpenXClient > Configuration**, **Check
Milestone every**). If Milestone cannot be reached, it tries again every 30 seconds.

- The service must be running. While it is stopped, nobody is activated or deactivated.
- Shifts are reckoned by the clock of the computer of the service. A change to or from daylight-saving time is
  not treated specially: in that night a shift is an hour longer or shorter.

## Before you remove OpenXClient

Users deactivated by a work schedule stay deactivated in Milestone if the service is gone. Switch your work
schedules off first and check that the users are activated.

The same holds before you connect OpenXClient to another Milestone system: the users it deactivated stay deactivated
on the system it leaves, and the service no longer knows them. Switch the work schedules off first, so that everybody
is activated.
