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
data that is added, and one row for each of them.

![The Statistics page](../../../assets/screens/statistics.png)

## Choosing what you see

Press **+ Add data**, choose what to see, and then of which camera, recording server or storage: all of them
together, or one, found with the search. The chooser shows 200 names at most, and not what is a row already. Each choice is a row; the **×** on
its chip removes it. Several can be ticked at once (Shift ticks a stretch): each becomes a row of its own. At most 24 rows can be shown, and the page remembers them until you sign out. A new page shows
camera outages, the bit rate of all cameras and the usage of all storages.

| Data | All together | One of them |
| --- | --- | --- |
| **Outages** (cameras) | how many cameras were offline at a time | the times the camera was offline, in red |
| **Bit rate** (cameras) | the bit rates added up | of the camera |
| **Frames a second** (cameras) | the average of the cameras | of the camera, with the frame rate asked for as a dashed line |
| **Connection** (recording servers) | how many were not connected at a time | the times it was not connected |
| **Recorded**, **Received** (recording servers) | added up | of the recording server |
| **Usage** (storages) | the fullest storage | how full the storage was |
| **Milestone answer time** | the median of the management server | |
| **Milestone requests failed** | requests a minute that failed | |
| **This service: live streams**, **memory** | what OpenXClient itself did | |

Cameras, hardware and recording servers that are switched off in Milestone are neither offered nor counted. A row
of one of them is taken off the page.

## Choosing the time

You choose the time by zooming; at first the page shows everything that is kept, up to now.

- Press a step: **1M**, **1W**, **1D** or **4H**; **−** and **+** zoom out and in. The step of the time shown is marked.
- Drag across a row to zoom into that stretch; double-click a row to see everything again.
- Hold Ctrl and turn the wheel over a row to zoom around the pointer. The wheel alone scrolls the page.
- On the strip, drag the field to move it or one of its two handles to change where it begins or ends, press
  outside it to centre it there, or turn the wheel to zoom. With the strip focused, the left and right arrow keys
  move the time, **+** and **-** zoom and **Home** shows everything. The strip draws the first row of the page.
- The arrows beside the days go one whole time shown back or on.

The shortest time shown is 4 hours, the longest a year. A time that ends now goes on with the clock and is read
again every 30 seconds. The page remembers how long a time you chose.

Move the pointer over a row, or focus it and use the arrow keys, to read every row at that moment. Without a
pointer a row shows its latest value. Where a row counts cameras or recording servers, the tip of the count names them.

## Settings

**System > OpenXClient > Statistics**:

- **Statistics**: the switch in the head keeps them or stops keeping them. Nothing is deleted when it is off.
- **At most**: how much room they may take, 1 GB by default. When the file is full the oldest days go first. A size below what the statistics take at that moment deletes the oldest of them at once and for good; the page asks first.
- **In use**: how much they take, since when, and about how many days fit.
- **Delete all statistics…** deletes them after a question.

Every 30 seconds the service writes what it learned. Those points are kept for 7 days (a single camera every
5 minutes), then as 5-minute averages for 30 days, then as hourly ones, each with its lowest and highest value.
At most the last five minutes of the averages are lost when the service is ended hard; a stop or an update loses nothing.

While statistics are kept, the service reads the state of the recording servers and cameras all the time, not only
while somebody looks at them, and the list of failover servers every five minutes. These are the same reads the
Overview makes.
