---
title: Statistics
description: How Milestone, the recording servers, the cameras and OpenXClient itself behaved over time, kept by the service for as long as its space allows.
---

OpenXClient keeps figures of the system over time: how fast the management server answered, which recording
servers and cameras were connected, the bit rates and frames a second, and how busy the service itself was. The
page and its settings are for members of the Administrators role only.

## The page

The button **Statistics** at the bottom of the Overview opens it. It is one page, and it shows only what you add to
it. From top to bottom: the zoom steps, a small strip over everything that is kept, the days of the time shown, the
data that is added, and one row for each of them. A row can hold one thing or many: 30 ticked cameras are one row
with 30 lines, not 30 rows.

![The Statistics page](../../../assets/screens/statistics.png)

## Choosing what you see

Press **+ Add data**, choose what to see (each entry says in a line what it is), and then of which cameras, recording
servers or storages. The first two choices are all of them: **as one line**, with what that line is in brackets (the
total, the average, the shortest and so on, as the table below says; the row says it too, such as "All cameras,
average"), or **a line each**, which takes all there are at that moment. Under them are the single ones, found with
the search: cameras in the folders of their device groups, storages in the folder of their recording server. The tick
of a folder ticks all it holds. Everything ticked at once (Shift ticks a stretch) is **one row** with one chip, such
as "3 cameras", up to 300 things. "As one line" ticked beside them is a row of its own. The same camera may be in
several rows, so that sets can be compared.

A press on the words of a chip opens the chooser again with its things ticked, to change them. The **×** on a chip
removes its row, and **Remove all**, beside **+ Add data** in front of the chips, removes every row at once. At most
24 rows can be shown, and the page remembers them until you sign out. A new page shows camera outages, the bit rate
of all cameras and the usage of all storages.

## Several things in one row

- **Values** (bit rate, frames, used space, usage and so on) are a line for each thing on one scale, each in a colour
  of its own. More than six are drawn thin, and the line nearest to the pointer is drawn in full on top.
- A tooltip at the pointer names the lines with their colours and values at that moment, the highest first, with the
  highest and the lowest marked; of more than twelve it says how many it leaves out.
- **Outages** and **Connection** are a thin strip for each thing, in the order of their names, coloured where it was
  offline or not connected. Beside the row is how many were off, and the tooltip names the strip under the pointer
  and the others that were off. A row of all cameras as one line names in its tooltip which were offline. When there
  are more than fit, those with the most time off are shown, and the row says how many of them.
- With the keyboard, Up and Down go through the lines or strips of the focused row, so that each can be named.
- The strip at the top shows of such a row the highest value, or how many were offline.

The menu has these groups: Cameras, Recording servers, Storages, Milestone, This service and Service health.

| Data | All together | One thing |
| --- | --- | --- |
| **Outages** (cameras) | how many cameras were offline at a time | the times the camera was offline, in red |
| **Bit rate** (cameras) | the bit rates added up | of the camera; a camera with more than one stream has a thin line for each, four at most |
| **Frames a second** (cameras) | the average of the cameras | of the camera, with the frame rate asked for as a dashed line |
| **Used space** (cameras) | the space added up | what the recordings of the camera take in its recording storage |
| **Recording span** (cameras) | the shortest of any camera that has recordings; the tip of the value names it | how far back the recordings of the camera reach, with what its storage keeps as a thin line |
| **Cameras online**, **Cameras not licensed** | how many there were | |
| **Connection** (recording servers) | how many were not connected at a time | the times it was not connected |
| **Recorded**, **Received** (recording servers) | added up | of the recording server |
| **Cameras online**, **Cameras offline** (recording servers) | added up | on the recording server |
| **Status answer time** (recording servers) | the slowest of them | the median of its answers about its state and cameras |
| **Usage** (storages) | the fullest storage | how full the storage was |
| **Milestone answer time** | the median of the management server | |
| **Milestone requests**, **requests failed** | requests a minute | |
| **Milestone request slot wait** | the longest wait of a request for one of the six places | |
| **Milestone requests held back** | requests a minute not sent because Milestone did not answer | |
| **People signed in**, **Live streams**, **Archive sessions**, **Exports writing** | what OpenXClient itself did | |
| **Sent to browsers** | bits a second over live, recording, PTZ and XVideo-Wall connections | |
| **Processor**, **Memory**, **Page answer time**, **Log warnings**, **Log errors** | how OpenXClient itself was; warnings and errors a minute | |

Cameras, hardware and recording servers that are switched off in Milestone are neither offered nor counted, nor are
the cameras of a switched-off recording server. A row of one of them is taken off the page; in a row of several it is
taken out of the row. The same happens to one that is gone from Milestone.

## When nothing is known

A time is left empty, never shown as online or connected, when nothing is known of it: before a camera or recording
server was there, while its state was unknown (for example the cameras of a recording server that does not answer),
and while the service was stopped or could not read the state of the system. A row of one thing then shows no base
line and reads "nothing written"; a strip has no track; a count says how many are not known. Strips thinner than
4 pixels have no track, so there only the value tells. Of very many outages only the newest are kept in a reading:
the time before them is left empty too, and the row says that older outages are left out.

## Used space and recording span

The used space is what the recording server says the recordings of a camera take in its recording storage; a
camera whose recording server does not answer has none for that time.

For the recording span the service asks each camera that is switched on for its oldest recording once an hour, one
camera after the other, with the login of the service. The first
5000 cameras are asked. A recording server that does not answer for three cameras in a row is not asked for the rest
of that round. After a start the values of all cameras are there only after an hour, and the shortest span
of all cameras counts those read so far. A camera without recordings has no span. The thin line of what the storage
keeps is left out for a recording server that has an archive, as an archive keeps recordings longer. Recordings older
than 400 days are not looked for.

## Choosing the time

You choose the time by zooming; at first the page shows everything that is kept, up to now.

- Press a step: **1M**, **1W**, **1D** or **4H**; **−** and **+** zoom out and in. The step of the time shown is marked.
- Drag across a row to zoom into that stretch; double-click a row to see everything again.
- Hold Ctrl and turn the wheel over a row to zoom around the pointer. The wheel alone scrolls the page.
- On the strip, drag the field to move it or one of its two handles to change where it begins or ends, press
  outside it to centre it there, or turn the wheel to zoom. With the strip focused, the left and right arrow keys
  move the time, **+** and **-** zoom and **Home** shows everything. The strip draws the first row of the page.
- The arrows beside the days go one whole time shown back or on. Above about three months the header shows months.

The shortest time shown is 4 hours, the longest a year. A time that ends now goes on with the clock and is read
again every 30 seconds. The page remembers how long a time you chose.

Move the pointer over a row, or focus it and use the left and right arrow keys, to read every row at that moment. Without a
pointer a row shows its latest value. Where a row counts cameras or recording servers, the tip of the count names them.

## Settings

**System > OpenXClient > Configuration**, card **Statistics**:

- **Statistics**: the switch in the head keeps them or stops keeping them. Nothing is deleted when it is off.
- **At most**: how much room they may take, 1 GB by default. When the file is full the oldest days go first. A size below what the statistics take at that moment deletes the oldest of them at once and for good; the page asks first.
- **In use**: how much they take, since when, and about how many days fit.
- **Delete all statistics…** deletes them after a question.

Every 30 seconds the service writes what it learned. Those points are kept for 7 days (a single camera every
5 minutes), then as 5-minute averages for 30 days, then as hourly ones, each with its lowest and highest value.
At most the last five minutes of the averages are lost when the service is ended hard; a stop or an update loses nothing.

While statistics are kept, the service also asks each camera once an hour for its oldest recording (above).

While statistics are kept, the service reads the state of the recording servers and cameras all the time, not only
while somebody looks at them, and the list of failover servers every five minutes. These are the same reads the
Overview makes.
