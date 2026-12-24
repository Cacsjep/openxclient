---
title: Reports
description: The reports of OpenXClient. Every role with its users, which role may do what on which camera, the device inventory and how far the recordings reach.
---

**System > OpenXClient > Reports** writes four reports. The page and the reports are for members of the
Administrators role only. It has the cards **Daily report**, **Folder**, **Camera permissions**, **Device
inventory** and **Recordings**, and below them the reports written.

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

## Device inventory

One row for every hardware, under its recording server, as a **PDF** and an **Excel** file. Press **Write now**.
Disabled hardware is in it, with **Enabled** "No".

| Column | Where it comes from |
| --- | --- |
| Hardware, enabled, model | Milestone |
| Address | The host and port of the address Milestone stores, nothing else |
| Driver | Name and version of the driver on the recording server |
| Firmware, MAC address, serial number | The driver settings of the hardware in Milestone. Not every driver fills them. |
| Cameras, microphones, speakers, metadata, inputs, outputs | How many are enabled / how many there are |
| Password changed in Milestone | The date only. No password and no user name is in any report. |

An example:

| Hardware | Address | Firmware | Cameras | Password changed |
| --- | --- | --- | --- | --- |
| Gate | 192.0.2.10 | 1.2 | 1 / 1 | 2026-03-04 |
| Yard | 192.0.2.11:8080 | | 3 / 4 | |

An empty cell means Milestone does not give this value for the device. The report does not judge a firmware.
After the rows come the number of hardware per model and firmware, and per driver (in Excel on the sheet
**Summary**). The PDF cuts long texts with "…"; the Excel file has them whole. One report holds at most 5000
hardware and says how many it left out. Milestone is asked once for each hardware, two at a time.

## Recordings

One row for every enabled camera, under its recording server, as a **PDF** and an **Excel** file. Disabled
cameras, and cameras of disabled hardware or recording servers, are not in it.

| Column | Where it comes from, and how old it is |
| --- | --- |
| Camera, hardware, storage | Milestone, when the report is written. The storage the camera is set to record to. |
| First and last recording, span in days | The recording server, when the report is written |
| Used space in GB | The recording server, when the report is written |
| Recorded stream, codec, resolution, frames a second, bit rate | What the recording server reports at that moment for the stream it records. **Not** what is set in Milestone. |

An example:

| Camera | First recording | Last recording | Days | GB | Codec now | FPS now |
| --- | --- | --- | --- | --- | --- | --- |
| Door | 2026-12-01 08:00 | 2026-12-23 10:00 | 22.1 | 41.5 | H264 | 12.5 |
| Roof | | | | 0 | | |

- An empty cell means the value was not given. A camera without recordings has no first and last recording.
  Where something could not be read, a note at the end of the report says so once.
- The first recording is looked for 400 days back. For recordings that reach further, the date shown can be
  later than the true one.
- A recording server is asked about four cameras at a time, for at most 10 minutes in all. One report holds at
  most 5000 cameras. Both are said in the report when they apply.
- Statistics does not have to be on for this report.

## The list

The reports are one list, newest first. Each row says its report and below it when it was written ("Today",
"Yesterday", then the weekday and date, and the time); **PDF**, **Excel** or **CSV** downloads it. The chips above
the list show one kind of report only.

The bin on a row, **Delete report…** in its menu or **Del** deletes a report after a question. **Delete all…**
deletes the reports listed: all of them, or all of the kind a chip chose. Their files are deleted from the folder.

## Not built

- Milestone's own configuration report.
- Sending reports by e-mail.
