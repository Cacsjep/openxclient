---
title: Overview and system status
description: The first page of OpenXClient's Configuration, with four figures (cameras, recording servers, storage, licences), the servers and who is connected; and the tree.
---

**Overview** is the first page of the Configuration and the first button of the rail. It shows the state of the
system at a glance.

![The Overview: four figures, the servers, and under them who is connected, users and roles and the connectors](../../../assets/screens/overview-dark.png)

The figures are collected only while somebody has the page open, and the page keeps itself current.
There is no refresh button anywhere: **F5** on the tree reads everything again from Milestone.

The page keeps one width on a wide screen and rearranges itself in a narrow window. There is no separate list
of problems: what is wrong is shown where it belongs, with an icon and in words, never by colour alone.

A table of a list (the recording servers here, the cameras of a recording server, device groups, the Cameras page, the
licences) sorts by a press on a column head, and again the other way; this browser keeps the choice.

## The four figures

One band of four figures, each built the same way: a number, a thin bar and one line that says how things are.
Each one can be pressed.

| | | |
| --- | --- | --- |
| **Cameras online** | Of the cameras that are enabled, how many are online; the line counts the offline, not licensed and disabled ones. | Opens the list of cameras below (see under the table). |
| **Recording servers** | How many are connected; the line says how many are not, or the bit rate of the video that comes in. | Opens [Recording servers](../servers/). |
| **Storage** | How full the fullest storage is, with its free space and the number of storages; a storage that is not available is said here. | Opens its recording server. |
| **Device licences** | How many are in use and free, and whether all are activated, in a grace period or without a licence. | Opens [Licence and system](../licences/). |

A storage is marked as a warning from 90 % full and as critical from 95 %.

The list of cameras has the columns Camera, State, Why, Recording server, Resolution, Bitrate and Recording, a
search (the icon at the end of the row) and the filters All / Online / Offline / Not licensed / Disabled.

## Servers

A table with one row per recording server: **Connected**, **Not connected**, **Disabled** or, with a warning,
**Failover … stands in** (a failover server records for it; the figure above says how many are on failover), how many of its
cameras are online and offline, **Incoming** (the bit rate it receives from its cameras), **Recorded** (how much of
that it records) and its storages. What it sends to clients Milestone does not tell. Every storage of the server is
a line in its row, its recording storages first and then its archives, each with its name, how long it keeps
recordings, a bar and how full it is. Blue at the start of the bar is what evidence locks keep
(read every five minutes), with its size in the tip. Under a server that is not connected stands the reason. Press a row to
open the server. In a narrow window the bit rates are left out, in a very narrow one also how long a storage keeps.

Under the table are the failover and mobile servers, when Milestone has any: one row per server with its group or kind
and how it is: **Answers**, **Does not answer**, **Stands in for …** (a failover server at work, in blue) or
**Disabled**. Administrators also see on a mobile server how many use it now and the bit rate that goes out to them.
Press a row to open the server.

## Connected now

For administrators only: who uses the **Smart Client**, the **Management Client** or **OpenXClient** now, each with the address they come from.
Milestone's clients are read every minute and when somebody connects. Several connections of the same name from the same address are one row with their number.

Below them, in the same list, is one row per user of the mobile app or the Web Client, with the bit rate that goes out
to them and over how many connections, and the mobile server's name when there are several. Press such a row to open the
[mobile server](../servers/#mobile-servers).

Limits:

- Somebody who left may stay in Milestone's list for some minutes. Who closes OpenXClient without signing out stays for up to
  two and a half minutes.
- Behind a proxy, users of OpenXClient have the address of the proxy.
- Services and integrations are left out.
- The IPv4 address is looked up by the computer's name. Without an answer the IPv6 address is shown, and of a computer with several
  addresses it may be another one than the one it connected with.
- Milestone lists clients that use its messaging. A Smart Client may be missing when none of its plug-ins does.
- In a federated system only the site OpenXClient is connected to.
- For Milestone's clients the computer of OpenXClient needs .NET Framework 4.7.2 or newer (part of Windows Server 2019 and newer).

## Users and roles, work schedules

For administrators only: how many users, roles, [user groups](../user-groups/) and
[work schedules](../work-schedules/) there are and whether users have a [warning](../users/#warnings). When there are
work schedules, one line says how many are on shift now, how many are deactivated by a schedule and when the next
change comes. Each row leads to its page.

## Connectors

For administrators only, and only where there are some: the [connectors](../xrules/#connectors) of XRules, each connected, switched off or
with what is wrong. Those in trouble come first. A row opens the page of the connector.

## Certificate Status

For administrators only: the button **Certificate Status** beside **Statistics** shows until when the certificates of your
servers are valid, the worst first, each with the address and who issued it. It covers the management server, the services
registered in Milestone, the recording and mobile servers and OpenXClient itself. **Check again** asks all of them anew, for example
after you replaced a certificate. Certificates cannot be changed here.

Below 30 days a row is marked as a warning, and an expired certificate as critical. **Not encrypted** means that the address is
plain HTTP and has no certificate.

Limits:

- The computer of OpenXClient asks the servers, so it must be able to reach them. A server that does not answer within 5 seconds says so.
- Devices and failover servers are left out.
- Whether a certificate is trusted by your computers is not checked, only when it ends.

## The rail and the tree

The left side of the Configuration is a narrow rail of the areas and, beside it, the tree of the area you chose.
A button of the rail opens the page of its area (below), with the area's tree beside it; the name of the area is the top
row of its tree and opens the same page. **Overview** on the rail opens this page with the rail alone beside it: the
search button at the foot of the rail, or **Ctrl+F**, unfolds the tree with its search field.

| Area | Its tree |
| --- | --- |
| **Overview** | This page; no tree beside it until you search |
| **Servers** | **Recording servers** (each with its hardware, and below a hardware its cameras), **Failover servers**, **Mobile servers**. See [Servers](../servers/). |
| **Rules** | **Rules and events**: Rules, Time profiles, Notification profiles, the folder **Events** (user-defined, analytics and generic events), Alarm definitions and, for administrators, XRules. See [Rules and events](../rules-events/) and [XRules](../xrules/). |
| **Visuals** | Administrators only: **Dashboards**, widgets that a tab or a cell of a view shows instead of a camera. See [Dashboards](../../viewing/dashboards/). **Alarm views**: walls of open alarms. See [Alarm views](../../viewing/alarm-views/). **Overlays**: values of data points over live pictures. See [Overlays](../../viewing/overlays/). **Forums**: who reads and writes each forum. See [Forums](../../viewing/forums/). **Maps**: floor plans, geographic maps and their tile servers. See [Maps](../../viewing/maps/). |
| **Devices** | Milestone's device groups: Cameras, Microphones, Speakers, Metadata, Inputs, Outputs. See [Devices](../devices/). |
| **Security** | **Warnings** (users with a warning, only while there are any), **Users** (Basic users, Windows users and, for administrators, Not in any group and User groups; see [Users](../users/)), **Roles** (every role with its members; see [Roles](../roles/)) and, for administrators, **Work schedules** (see [Work schedules](../work-schedules/)). |
| **System** | **OpenXClient** (administrators only): Reports, Activity, Log, General. **Milestone**: Audit log, System log, Rule log, Event log, Licence and system. The page of System is for administrators; for others its button shows its tree. |

You see the areas you have. **Alt** + **1** to the number of areas chooses one by its place (**1** is the Overview).
With the keyboard, **Tab** reaches the rail, the arrow keys, **Home** and **End** move in it, **Enter** or
**Space** chooses, and **→** goes into the tree (**←** on a top row of the tree comes back).

Icons carry the state of servers, hardware and cameras: online, offline, not licensed, disabled. When something
inside an area is down or warns, its rail button carries a state icon (red for down, orange for a warning), and
so does a folded row whose branch holds it; point at it to read what. Rows carry no numbers.

The search at the foot of the tree looks through every area, with the hits under the name of their area.

### The page of an area

Each area has a page built like this one: a band of figures, then cards, and whatever you press opens the page it names;
a camera state opens **Devices › Cameras**.
You see only what you may see: Visuals and the page of System are for administrators, and Security shows others the users and
roles alone.

![The page of the area Security: users, deactivated users, roles and warnings, then the work schedules, the roles with the most members and how people sign in](../../../assets/screens/security-area.png)

| Area | Figures | Cards |
| --- | --- | --- |
| **Servers** | Recording servers connected, the fullest storage, failover servers standing in, mobile servers answering (the last two when there are any) | A strip per recording server (state, cameras, every storage, version, the reason when it is not connected), the failover and mobile servers |
| **Rules and events** | Rules on, with those Milestone cannot read or name; alarm definitions enabled; events by kind; time profiles in use | The rules Milestone cannot read or name, the rules by how they start, the time profiles with the rules and alarm definitions that use them |
| **Visuals** | Dashboards, shared with roles, in views | The dashboards with who sees them, the cells of views that name a dashboard, and those that name one that is gone |
| **Devices** | Cameras online, hardware enabled, other devices enabled, device groups (with one over Milestone's advised size) | The cameras by state (a state opens the Cameras page), hardware by recording server, other devices by kind |
| **Security** | Users who can sign in, users deactivated by a work schedule now, roles, warnings | Work schedules with who is on shift, the warnings with their roles, the roles with the most members, signing in (the external identity provider, user groups that ask for a reason) |
| **System** | Days left of the licence and of the certificate, the size of the statistics, the days the log is kept | The licence and the management server, the daily report and its folder |

### Using the tree

It behaves like a list in Windows:

| | |
| --- | --- |
| Press a row | Choose it and open its page |
| **Ctrl** + press, **Shift** + press | Choose several users, cameras, hardware or device groups; **Esc** lets go of them |
| Right mouse button, menu key, **Shift+F10** | The menu of the row, or of all chosen rows together |
| Arrow keys, **Enter**, **Space** | Move, fold, open |
| **F2** | Rename a hardware, a camera or a device group |
| **Del** | Take users out of the group or role they are shown under, devices out of their group; remove hardware or delete groups, after a question |
| **F5** | Read everything again from Milestone |
| **Ctrl+F** | The search at the foot of the tree, which looks through every area (beside the Overview it unfolds the tree first); it is emptied when you open something or choose another area |
| **Ctrl+K** | The [smart bar](../../start/smart-bar/): a page, a camera or a view by its name, in both modes |
| Drag | Users onto a user group or a role; cameras, devices or a hardware onto a device group; users and user groups onto the days of a work schedule. Dragging one of several chosen rows takes all of its kind. |

The page you had open is opened again after a reload of the browser.

## What you see depends on your role

The tree and the Overview come from what the service account reads, cut down to what you may read in Milestone.
Members of the Administrators role see everything. See [Signing in](../../start/signing-in/#what-you-may-do).

## What it needs

The service asks every recording server directly. It needs a network path to each of them on its port (7563
unless changed). A server the service cannot reach shows as **Not connected**; see
[Troubleshooting](../../help/troubleshooting/#a-recording-server-shows-not-connected).

## Not built

- CPU, memory and network load of the servers: use *System Monitor* in Management Client. For figures over time see
  [Statistics](../statistics/).
- Thresholds you set yourself.
