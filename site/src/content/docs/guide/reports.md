---
title: Reports
description: The reports of OpenXClient. Every role with its users as PDF and Excel, every day by itself, and which role may do what on which camera.
---

**System > OpenXClient > Reports** writes two reports. The page and the reports are for members of the
Administrators role only. It has three cards, **Daily report**, **Folder** and **Camera permissions**, and below
them the reports written.

![The Reports page](../../../assets/screens/reports.png)

## Roles and users

Every role with its users, as a **PDF** and an **Excel** file.

- A summary: roles, users in roles, activated, disabled, off shift.
- Per role: its users with **Activated**, **Disabled** or **Off shift**, and whether the role is switched on
  for the Smart Client, the Web Client and the mobile client.
- The Excel file has the sheets Roles, Summary and Changes.

### Every day by itself

| | |
| --- | --- |
| **Daily report** | The switch on its card; on at first |
| **At** | The time of day, 06:00 at first, by the clock of the computer of the service |
| **Keep for** | 1 to 365 days, 365 at first. Older reports are deleted. |
| **Folder** | Where the files go; see below |

**Run now** writes a report at once. A daily report that could not be written is tried again every ten minutes
and noted in Activity once a day.

### The folder

At first the reports go to `reports` in the [data folder](../../start/installation/#the-data-folder-backup-and-move).
**Choose** opens a list of the drives and folders of the computer of the service; **Standard folder** goes back.

- The folder must be on a **drive of that computer**. A network share, a mapped network drive or a device path
  is refused.
- The account of the service, `NT SERVICE\OpenXClient`, must be allowed to write there.
- The service tries the folder at its start and every hour. When it cannot write there, the card **Folder** says
  so and Activity gets an entry "Report folder" once a day.

## Camera permissions

Which role may do what on which camera, as a **PDF** and a **CSV** file: one row per role and camera with the
effective permissions, as the [role editor](../roles/#devices) shows them. Tick **Include disabled cameras** if
you want them, then **Write now**. The report is written in the background, with a bar; **Cancel** stops it.

On a large system this takes a while: one question to Milestone per role.

## The list

The reports stand under the day they were written ("Today", "Yesterday", then the weekday and date), each with
its time and its files: **PDF**, **Excel** or **CSV** downloads it. **Delete report…** in the menu of a row, or
**Del**, deletes a report after a question; its files are deleted from the folder.

## Not built

- Milestone's own configuration report.
- Sending reports by e-mail.
