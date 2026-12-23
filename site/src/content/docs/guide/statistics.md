---
title: Statistics
description: How Milestone, the recording servers, the cameras and OpenXClient itself behaved over time, kept by the service for as long as its space allows.
---

OpenXClient keeps figures of the system over time: how fast the management server answered, which recording
servers and cameras were connected, the bit rates and frames a second, and how busy the service itself was. The
page and its settings are for members of the Administrators role only.

## The page

The button **Statistics** at the bottom of the Overview opens it. Its head is one row: the tabs, the time range (the last hour,
24 hours, 7 or 30 days, 365 days, or **From … to …**; until you choose one, the shortest that holds all that is kept), how much is kept and since when, and **CSV**, which
downloads every series of the open tab in that range.

![The Statistics page on the tab Milestone](../../../assets/screens/statistics.png)

- **Milestone**: the answer time of the management server (median, 95 % within, slowest), requests a minute and
  how many failed, and the longest wait for one of the six request slots.
- **Recording servers**: how many were connected, on failover or not connected (the tip names them), and of one
  recording server what it received and recorded, how fast its status service answered, how full each storage
  was, and how many of its cameras were online.
- **Cameras**: how many were offline or not licensed at a time (the tip names them), and a table of every camera:
  how much of the range it was online, how often it was lost, its average bit rate and frames a second, the frames
  a second it was asked for, how much room its recordings take now (whatever the range; a dash for a
  disabled camera, and while its recording server does not say), and its bit rate as a small curve. A press on a camera opens a dialog: first its
  **outages**, as a line over the chosen time range that drops, in red, while the camera was offline; point at a drop to read when it was and how long (a camera that fails every night at the same hour shows there), then its frames a second and
  the bit rate of each of its streams. The table sorts by a press on a column head (at first the cameras
  lost most often come first), and from nine cameras on a search narrows it. It shows 200 cameras at most, chosen in
  the order it is sorted by: "N more. Narrow the search to see them."
- **This service**: people signed in, live streams, archive sessions and exports writing, what was sent to
  browsers, its memory and processor, how fast it answered its pages, and the warnings and errors of its log.

Move the pointer over a chart, or focus it and use the arrow keys, to read the values of a moment.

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
