---
title: Statistics
description: How Milestone, the recording servers, the cameras and OpenXClient itself behaved over time, kept by the service for as long as its space allows.
---

OpenXClient keeps figures of the system over time: how fast the management server answered, which recording
servers and cameras were connected, the bit rates and frames a second, and how busy the service itself was. The
page and its settings are for members of the Administrators role only.

## The page

The button **Statistics** at the bottom of the Overview opens it. It is one page. On top is a small strip over
everything that is kept, with the number of cameras offline and, in red at its foot, the times when any camera was
offline. The bright frame on it is the time the whole page shows.

![The Statistics page](../../../assets/screens/statistics.png)

## Choosing the time

You choose the time by zooming; at first the page shows everything that is kept, up to now.

- Drag across a chart to zoom into that stretch; double-click a chart to see everything again.
- Hold Ctrl and turn the wheel over a chart to zoom around the pointer. The wheel alone scrolls the page.
- On the strip, drag the field to move it or one of its two handles to change where it begins or ends, press
  outside it to centre it there, or turn the wheel to zoom. A bar stands where figures were kept; it is red and
  higher where more cameras were offline than at the best time. With the strip focused, the left and right arrow keys move the time, **+** and **-** zoom and **Home** shows everything.
- Under the strip the time shown is written, and how much is kept and since when.

The shortest time shown is 10 minutes, the longest a year. A time that ends now goes on with the clock and is read
again every 30 seconds. The page remembers how long a time you chose.

## What you see

The page has everything, one part under the other: the recording servers, the cameras, Milestone and, last, this service. **Details ›** beside a heading, a press on a recording server
or a press on a camera of the table shows one thing alone, and **Overview** above it leads back. The recording
servers and the cameras each have a search of their own.

- **Milestone**: the answer time of the management server (median, 95 % within, slowest), requests a minute and
  how many failed, and the longest wait for one of the six request slots.
- **Recording servers**: how many were connected, on failover or not connected (the tip names them). Of one
  recording server also what it received and recorded, how fast its status service answered, how full each storage
  was, and how many of its cameras were online.
- **Cameras**: how many were offline or not licensed at a time (the tip names them), and a table of every camera:
  how much of the time it was online, how often it was lost, its average bit rate and frames a second, the frames
  a second it was asked for, how much room its recordings take now (whatever the time shown; a dash for a
  disabled camera, and while its recording server does not say), and its bit rate as a small curve. The table sorts
  by a press on a column head (at first the cameras lost most often come first). It shows 200 cameras at most,
  chosen in the order it is sorted by: "N more. Narrow the search to see them."
- **Details of Cameras**: before the chart and the table, the five cameras that stand out in each of these:
  most outages, least online, furthest below the frame rate asked for, highest bit rate, most space used. A
  press on one shows that camera.
- **One camera**: first its **outages**, as a line over the time shown that drops, in red, while the camera was
  offline; point at a drop to read when it was and how long (a camera that fails every night at the same hour
  shows there), then its frames a second and the bit rate of each of its streams.
- **This service**: people signed in, live streams, archive sessions and exports writing, what was sent to
  browsers, its memory and processor, how fast it answered its pages, and the warnings and errors of its log.

Move the pointer over a chart, or focus it and use the arrow keys, to read the values of a moment; the other charts
mark the same moment.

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
