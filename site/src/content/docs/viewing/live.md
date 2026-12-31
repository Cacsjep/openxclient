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
| Drag over the whole picture (mouse or pen) | Draw a rectangle: when you let go, it fills the cell |
| Drag, while zoomed | Move the picture |
| Two fingers on a touch screen | Both |
| **Esc**, or the badge (such as **2.4×**) at the bottom right of the picture | Back to the whole picture |

A cell that is enlarged keeps its zoom: the first **Esc** goes back to the whole picture, the second one to the
grid. A zoomed cell is sent the camera's largest live stream. The zoom ends when another camera
comes into the cell or you pick something else in the tree.

While **PTZ control** is on, the wheel and the pointer move the camera, and the picture is shown whole.

## Object watch

Where an administrator has set up [Object Tools](../object-tools/), the eye button of a cell watches the live picture:
it alerts you when an object is in an area, counts what crosses a line or how many are in an area. A watch runs only in
your own browser. See [Object watch](../object-tools/#object-watch).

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

## Sound

A camera with a microphone has a **sound** button among its tools. Sound is off at first; press the button to hear the
camera, and press it again to switch it off. One camera is heard at a time: switching another one on ends the first.
The same button is there in the [Archive](../archive/) and for one camera back in time, where you hear what was
recorded. Recorded sound is heard at normal speed forwards, not at other speeds or backwards.

When a camera is the only one shown, its recorded sound is switched on by itself; switch it off with the button.

- The button shows when Milestone relates an enabled microphone to the camera: **Related microphones** on the
  [Client tab of the camera](../../guide/camera-settings/). With several, the first one you may read is heard.
- Milestone decides whether you may listen to the microphone, as it does for the camera.
- G.711, PCM and AAC can be played, G.726 cannot.
- An [export](../export/#sound) can have the sound too.

## Talking through a speaker

A live camera with a speaker has a **talk** button (a microphone) beside the sound button. Press it and speak: what the
microphone of your computer hears comes out of the camera's speaker. The button stays lit while the speaker takes
sound; press it again to stop. The first time, the browser asks whether the page may use the microphone.

- The button shows when Milestone relates an enabled speaker to the camera (**Related speakers** on the
  [Client tab of the camera](../../guide/camera-settings/)) and your role has **Speak** on that speaker.
- You talk through one camera at a time. Talking ends when the camera leaves the grid, and by itself after 5 minutes;
  press the button again to go on.
- While somebody else talks through the same speaker, Milestone refuses, and the page says so.
- Every talk is in [Activity](../../guide/activity-log/).
- It works with live pictures only, and only when the page is opened over HTTPS.
- Listening is written to [Activity](../../guide/activity-log/) ("Live sound started", "Recorded sound opened").

## Recording by hand

A live camera has a **record** button (a dot in a ring). Press it to start a manual recording of Milestone; the button
is red while one is on, whoever started it. Press it again to stop.

- The button shows for cameras your role may **Start manual recording** of; stopping needs **Stop manual recording**.
- Left alone, the recording ends after the time of the camera (**Stop a manual recording after** on its
  [Record tab](../../guide/camera-settings/#recording)).
- It does not stop what the rules of Milestone record.
- Every start and stop is in [Activity](../../guide/activity-log/).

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
| **Privacy mask** | The privacy mask of the camera cannot be read here, so the camera is not shown; see [below](#privacy-masks). |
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

![Another user approves lifting the privacy mask of a camera](../../../assets/screens/privacy-mask.png)

A camera with privacy masking switched on is shown with its mask painted over the picture, live, in Archive, in
the alarm dialog and in the tiles of the Configuration: solid areas in their colour, blurred ones as strongly as
their level on the [Privacy tab](../../guide/camera-settings/) (1 is the lightest, 10 the strongest). The
recording server sends the picture without the mask and your browser paints it, as Milestone's own clients do;
so the unmasked picture does reach your browser. No picture is shown before its mask is known, and when the
mask cannot be read the camera is not shown at all. A snapshot has the mask as you see it.

**Lifting a mask.** Where a camera has a liftable mask and your role has *Lift privacy masks* on it in
Milestone, its cell has a button with an eye. Press it, and the liftable areas are no longer painted once
Milestone has said you may; press it again to have them painted at once. A lift lasts 30 minutes, then the mask
comes back by itself (Milestone sets that time per Smart Client profile; OpenXClient uses 30 minutes for now).
It also ends when another camera comes into the cell, when you leave Live or Archive or close the view, and when
you sign out. Permanent masks are always painted, for administrators too.

**When you may not lift it yourself**, the button is there as well, and asks first for the name and password
of another user who may lift masks on this camera. They type them on your screen; OpenXClient asks Milestone
whether that user may, and then lifts the mask for you for 30 minutes. Their password is not kept, and wrong
passwords count as wrong sign-ins. You cannot approve for yourself. Activity then names both of you ("Privacy mask lift approved", and "approved by …" on the lift). Every lift is written to Activity
("Privacy mask lifted", with the camera). Recordings played in a live cell are masked but cannot be lifted
there: open the Archive for that.

A camera with a privacy mask is [exported](../export/) in the XProtect format only; the export dialog says so.

## Not built

Smart search. Use Smart Client. A camera on a [map](../maps/) shows its live
picture there. Bookmarks and evidence locks are on the
timeline of the [Archive](../archive/). Alarms are
in the Viewing mode: see [Alarms](../alarms/).
