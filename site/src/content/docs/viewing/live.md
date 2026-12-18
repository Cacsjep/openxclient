---
title: Live
description: Live pictures in the Viewing mode of OpenXClient. How video reaches the browser, what a cell shows, and what it says when there is no picture.
---

The Viewing mode starts in **Live**. The switch **Live | Archive** is a pill that floats
over the bottom edge of the pictures: it shows when the pointer is near the bottom and goes a moment after.
The key **L** switches too.

## How the video gets to you

The video comes from the recording server through the OpenXClient service to your browser. Your browser needs no
path to the recording servers and no plug-in.

- **H.264, H.265 and AV1** are passed on as they are and decoded by the browser (WebCodecs).
- Where the browser cannot decode the codec, OpenXClient sends **JPEG** pictures instead. The cell then carries
  the tag **JPEG** (with the stream statistics on, the codec says it).
- A cell asks for the smallest live stream of the camera that is large enough for it, by its size on the screen and
  the shape of the picture (an upright camera too). A camera with one live stream always sends that one; more
  streams are added on the camera's Settings page. A cell whose size changes asks again for its stream (enlarged: at once; a resized
  window: once it rests). Zoomed, a cell asks for the largest live stream; a cell larger than 3840 pixels, not zoomed, gets the
  camera's default live stream.
  The Client Setting **Adaptive streaming** switches this off.
- A camera is fetched once per page, however many cells show it, and once from the recording server, however
  many people watch.

How long a picture takes from the camera to your screen, and what changes it: [Latency](../latency/).

A cell shows the name of the camera. Two dots for **recording** (red) and **motion** (orange) can be switched on
in the [Client Settings](../views/#client-settings).

## Digital zoom

Enlarge a part of a picture, up to 8×. It works live and in [Archive](../archive/), for every cell by itself,
and moves no camera.

| | |
| --- | --- |
| Mouse wheel on the picture | Zoom in or out, towards the pointer |
| Drag, while zoomed | Move the picture |
| Two fingers on a touch screen | Both |
| **Esc**, or the badge (such as **2.4×**) at the bottom right of the picture | Back to the whole picture |

A cell that is enlarged keeps its zoom: the first **Esc** goes back to the whole picture, the second one to the
grid. A zoomed cell is sent the camera's largest live stream. The zoom ends when another camera
comes into the cell or you pick something else in the tree.

While **PTZ control** is on, the wheel and the pointer move the camera, and the picture is shown whole.

## One camera back in time

Something happened a moment ago and the other cameras should stay live: move over the picture and press
**Play the recordings of this camera**, beside the button that saves the picture. This cell plays from 30 seconds ago, with
play and pause, the time and a small timeline at its foot:

- press the timeline to go to a time, drag it to move along, use the wheel or two fingers to zoom it;
- drag the line of the clock to search through the recording;
- ← and → go five seconds, with Shift 30 seconds, once the timeline was pressed.
- bookmarks and evidence locks show on it as on the timeline of the Archive, with their card under the pointer.

The same button brings the live picture back. PTZ is not offered meanwhile. Up to four cameras of one person play this way at once. The
button needs the **Playback** permission of the camera; whoever is asked for a reason in Archive is asked here too.

## Stream statistics

Switch on **Stream statistics** in the [Client Settings](../views/#client-settings), and every cell shows over its picture what
your browser receives, once a second:

| | |
| --- | --- |
| **FPS** | **Stream**: pictures per second that arrive. **Rendered**: pictures per second that are drawn. Both over the last five seconds. |
| **Video** | Size of the picture, bit rate and codec of what arrives. A small cell may be sent a smaller stream than the same camera enlarged. In Archive the bit rate is the one of the recording, whatever the speed. |
| **Frames** | **Dropped**: arrived and not drawn, because the browser was behind. **Queued**: the most that were in the decoder at once during the last second. |
| **GOP** | The pictures from one key frame to the next, and their size |
| **Server**, **Hardware**, **Address** | Where the camera is |

In Archive the first row is **Picture of**: the time of the picture.

A small cell shows the first rows only; enlarge it for all of them. A camera that is shown as JPEG pictures has
no **GOP** and no **Queued**. While a recording is paused, the rates are empty.

## When there is no picture

| The cell says | |
| --- | --- |
| **Offline** | The camera does not answer its recording server. |
| **Not licensed** | The camera has no licence in Milestone. |
| **Disabled** | The camera is disabled in Milestone. |
| **No video right now** | The recording server has no video of this camera right now. OpenXClient tries again by itself. |
| **No answer from the recording server** | The service does not reach the recording server; see [Troubleshooting](../../help/troubleshooting/#a-recording-server-shows-not-connected). |
| **Privacy mask** | The camera has a privacy mask and is not shown; see [below](#privacy-masks). |
| **Too many live views**, **Too many viewers** | A [limit](../../help/limits/#video) is reached. Close a view and try again. |
| "Milestone does not allow you to watch this camera live." | Your role lacks *View live* for this camera. |

When the connection to the service is lost (a restart, the network), the cells say so and connect again by
themselves.

## Who may watch

You need *View live* on the camera in Milestone. It is checked before the connection opens and again every 20
seconds while it runs: a permission that is taken away ends the picture.

Every start of a live view is written to Activity with your name and the camera, at most once in ten minutes
per person and camera.

## Privacy masks

A camera with privacy masking switched on is not shown, live or in Archive, and is not exported. OpenXClient
passes video on as the recording server sends it, which is without the mask; rather than show what the mask is
meant to hide, it shows nothing. Use Smart Client for these cameras.

## Not built

Audio (listening and talking) and smart search. Use Smart Client. Cameras on a map: see [Map](../map/). Bookmarks and evidence locks are on the
timeline of the [Archive](../archive/). Alarms are
in the Viewing mode: see [Alarms](../alarms/).
