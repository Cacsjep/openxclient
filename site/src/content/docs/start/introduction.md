---
title: What OpenXClient is
description: An open source web client for Milestone XProtect 2026, for administration and for viewing. What it covers and what it leaves to Management Client and Smart Client.
---

OpenXClient is a web client for **Milestone XProtect 2026**. One Windows service talks to your management server
and your recording servers and serves one page. You open that page in a browser and sign in with your own
Milestone user.

The page has two modes; the menu of the round button at the top right leads to the other one:

- **Configuration**: users, roles and permissions, devices and hardware, servers, licences, the state of the
  system, work schedules, reports and logs. For administrators and for sub-administrators who may do a part.
- **Viewing**: cameras live, recordings with a timeline, PTZ, snapshots and exports. For everybody who may see
  cameras.

It runs next to Milestone's Management Client and Smart Client and replaces neither. What it covers and what it
does not is listed item by item on the [feature completeness](../../project/feature-status/) page.

![The Overview of OpenXClient with the tree on the left](../../../assets/screens/overview-dark.png)

## What you can do with it

Viewing:

- **[Views](../../viewing/views/)**: cameras, camera groups and the views of XProtect in their folders.
- **[Live](../../viewing/live/)** and **[Archive](../../viewing/archive/)**: up to 16 cameras on one clock, with
  a timeline of recordings and motion.
- **[PTZ](../../viewing/ptz/)**, **[snapshots and exports](../../viewing/export/)**.
- **[Alarms](../../viewing/alarms/)**: the alarms of XProtect with their cameras; acknowledge, hold, close,
  assign and comment.
- **[Alarm views](../../viewing/alarm-views/)**: the open alarms as a wall of pictures, to work through.
- **[Dashboards](../../viewing/dashboards/)**: buttons, a clock, the open alarms, states and inputs and outputs in a
  tab or a cell of a view.
- **[Overlays](../../viewing/overlays/)**: values of machines and sensors over the live picture.
- **[Forums](../../viewing/forums/)**: threads, to-dos and mentions for the people who work with the system.
- **[Maps](../../viewing/maps/)**: floor plans and geographic maps with cameras, areas and links, in a tab.
- **[Smart bar](../smart-bar/)**: one key (**Ctrl+K**) finds cameras, groups, views, alarms, pages and commands
  in both modes, and goes there.

Configuration:

- **[Overview](../../guide/overview/)**: recording servers, storage, licences and cameras, with what is wrong
  shown where it belongs; a page of figures and cards for each area.
- **[Servers](../../guide/servers/)**: recording servers with their storages, failover servers, mobile servers.
- **[Devices and device groups](../../guide/devices/)**, **[hardware](../../guide/hardware/)** and
  **[camera settings](../../guide/camera-settings/)**.
- **[Roles and permissions](../../guide/roles/)** and **[users](../../guide/users/)**.
- **[User groups](../../guide/user-groups/)** and **[work schedules](../../guide/work-schedules/)**: users who
  can sign in to XProtect during their shift only.
- **[Reports](../../guide/reports/)**, **[Activity, the log and the server report](../../guide/activity-log/)**
  and the **[Milestone logs](../../guide/milestone-logs/)**; **[statistics](../../guide/statistics/)** of the system over
  time.
- **[Rules and events](../../guide/rules-events/)**: rules, alarm definitions, user-defined, analytics and
  generic events, time profiles and notification profiles.
- **[XRules](../../guide/xrules/)**: rules of your own from events, time, logic and actions, for example cameras in the
  Viewing mode of chosen users ([XVideo-Wall](../../guide/video-wall/)) when an event comes.

## How it works

- **One service, many browsers.** The service runs on one Windows computer, often the management server. The
  browser talks to the service only; the service talks to the management server and to the recording servers.
  Video goes the same way, so a browser needs no path to a recording server.
- **Your own login.** You sign in with your own Milestone basic user or Windows account. What you read and change goes to Milestone
  with your login: Milestone decides what you may do, and its audit log shows you, not the service.
- **A service account for what runs by itself.** Work schedules, reports and the status need a login when nobody
  is signed in. That is the service account, stored once at the [first setup](../installation/#first-setup).
- **Nothing in between.** OpenXClient keeps no copy of your configuration. It reads from Milestone and writes to
  Milestone. Only its own things live in its database: user groups, work schedules, dashboards, XRules
  entries, settings, statistics and Activity.

## What you need

| | |
| --- | --- |
| Milestone XProtect | 2026 R1 or 2026 R2, with the API Gateway. Older versions are not supported. |
| Computer of the service | Windows 10 or Windows Server 2016 or newer, 64-bit |
| Network | From the service to the management server, and to every recording server on its port (7563 unless changed) |
| Service account | A Milestone basic user (or a Windows account) in the Administrators role |
| Browser | A current Chrome or Edge (Firefox and Safari are not tried yet). Video in H.264, H.265 and AV1 needs WebCodecs; without it live pictures come as JPEG. |

Next: [Installation](../installation/).

## Not affiliated with Milestone

OpenXClient is an independent open source project. It is not affiliated with, sponsored by or endorsed by Milestone
Systems A/S. Milestone and XProtect are trademarks of Milestone Systems A/S. See
[Licence and trademarks](../../project/license/).
