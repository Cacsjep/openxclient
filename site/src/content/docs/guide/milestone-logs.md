---
title: Milestone logs
description: Read the audit log, the system log and the rule log of Milestone XProtect in OpenXClient, with time ranges, search and filters.
---

**System > Milestone** shows the three logs that XProtect keeps itself:

- **Audit log**: who did what in XProtect.
- **System log**: what the servers report.
- **Rule log**: what your rules wrote. A rule writes here only when it has the action **Make new &lt;log entry&gt;**.
  Milestone keeps these entries 7 days unless that was changed on the management server, and documents this log for
  XProtect 2026 R2.

They are read live from the management server with **your** login. You need the permission to read logs in
Milestone; without it the page says "Milestone does not allow you to read the audit log."

This needs XProtect 2026 R1 or newer with the API Gateway.

## Read a log

![The system log of Milestone](../../../assets/screens/milestone-log.png)

- **Time range**: the last 15 minutes, hour, 6 hours, 24 hours (at first), 7 days or 30 days, or **From … to …**: two
  moments you type, for a certain day or hour (31 days at most). A whole moment can be pasted, such as
  `2026-12-21 00:00:00`.
- **Search… (Enter)**: type and press Enter, or stop typing.
- **Filter**: opens the list of the fields you can filter by, such as the user name or the event type. The
  field you choose is added to the bar with its values, each with how often it occurs. The small button
  beside a filter takes it away again. The fields you added are there the next time; their values are not.
- **Order**: newest first or oldest first.
- **Columns**: which columns the table shows. Drag the right edge of a column's head to change its width;
  a double click gives the width back. Both are remembered in this browser, per log.
- **Level** is an icon in its colour (error red, warning orange, information blue); point at it for the word.
- Press a row to see all its fields.
- **CSV**, at the bottom of the page: downloads every record of the range that matches the search and the filters.
  [What is in the file](../activity-log/#as-a-csv-file) is the same for all logs.

Field names are always shown in English, whatever language the server writes them in.

### Limits

31 days at most in one request, 500 rows on a page, 20,000 rows in a CSV file, and two requests at a time.

## Every look is recorded

Milestone writes every request for a log into its own audit log, under your name. So:

- The pages never read again by themselves. They read when you open them and when you change the range, the
  search, a filter or the order.
- OpenXClient also writes each look and each download, with range and search, to [Activity](../activity-log/).

## Event log

Administrators also find the **Event log** there: the events XProtect kept, such as a live feed requested, communication
lost, a recording server deleting recordings, an alarm changed, or a camera's motion. It works like the logs above, with
these differences:

![The event log of Milestone: time, event, device, kind and message](../../../assets/screens/event-log.png)

- **Search** looks in the message of an event.
- **Filter** offers **Event** and **Device**: the events and the devices of the time range, with how often each occurs (the
  numbers are left out when the range holds more than the newest 2,000 events, of which the lists are made).
- Milestone does not say how many events there are, so the pages say only which events they show.

Milestone keeps an event only when its kind is kept for at least a day: in Management Client, **Tools > Options > Alarms
and Events**. A kind that is kept 0 days never shows here.

## Not built

- Export of what you see.
