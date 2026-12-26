---
title: Camera settings
description: The page of a camera in OpenXClient, tab by tab. General, the video streams, recording, motion detection, events, client and privacy masks.
---

Press a camera in the tree. On the left is its live picture with resolution, codec, frame rate and bitrate, and
under it what is only read: the hardware (a link), the recording server (a link), model, address, the storage
and how long it keeps. On the right are the tabs. Drag the line between the two to change the widths.

![A camera with its tabs](../../../assets/screens/camera-settings.png)

- Every value Milestone lets be set is a field, edited where it is shown. What Milestone only shows, is shown.
- The search icon beside the tabs opens **Search settings…**, which finds a setting in any tab.
- Changes are collected in the bar at the bottom: **Save** or **Discard**. If you leave the page with changes
  not saved, OpenXClient asks whether to save, discard or stay.
- A value Milestone refuses comes back as a plain sentence. When only a part could be saved, the page says how
  many changes were not saved and keeps them marked.
- Every change is written to [Activity](../activity-log/) with the old and the new value.
- **Open in Viewing mode** leads to the camera's recordings, PTZ and snapshots.

To change a camera your role needs *Edit* for cameras under overall security; see
[Signing in](../../start/signing-in/#everyone-else).

## General

**Name**, **Short name**, **Description** and **Enabled**, then what the driver of the camera lists under General
(for example a mirrored picture). **Copy Id** copies the id of the camera.

## Streams

A table with one column per **video stream** in use, and below it the other settings of the driver in small tables
(the settings of pan, tilt and zoom only for a camera with PTZ; PTZ is switched on on the tab PTZ of its hardware).
Press a value to change it; Enter or leaving the field keeps it, Escape puts it back.

Above the settings of a stream stands what it is used for:

- **Live**: When needed, Always or Never, and **Default for live**.
- **Recording**: Primary, Secondary or None, and **Default for playback**.
- **Fill gaps from the camera**: recordings missing on the server are fetched from the camera's own storage.

With several streams only what differs is shown; **Show what is the same too** opens the rest. **Add stream** takes
the next stream the camera offers, the small button beside a stream's name removes it. Both are kept until **Save**,
like any other change.

Some combinations Milestone does not take, so they are not offered: one stream is the default for live and is live,
one stream is the primary recording, a recording belongs to one stream only, and every stream is live or recorded.
A stream that takes over a default or a recording takes it from the one that had it.

Left out on purpose, because they change the picture on the device itself: brightness, sharpness, contrast,
saturation, white balance, black and white mode, the on-screen display and multicast. The settings of the camera's
own recorder (Recorder mode and the like) and the driver's **Camera name** are left out too. Set those in Management Client or on the camera.

## Recording

![The Recording tab of a camera: the card Recording as sentences, each with its switch, and the storage as its last line](../../../assets/screens/record-tab.png)

One card **Recording**, with the switch for recording in its head and a sentence for each setting; the switch in
front of a sentence turns it on or off, and while it is off its number is dimmed. While recording itself is off,
all the sentences are dimmed:

- **Keep the … seconds before**: the pre-buffer, 0 to 3600 seconds.
- **Stop a manual recording after … minutes**: 1 to 1440 minutes.
- **Record on related devices too**.
- **Fetch recordings from the camera when the connection is back**: only for a camera that can record in itself;
  not offered when several cameras are set at once.

The recording frame rate, key frames only and whether the pre-buffer is kept in memory or on disk are not offered
here; OpenXClient leaves them as they are set in the Management Client.

- **Storage**, the last line of the card: the storage this camera records to, with how long it keeps recordings and
  how large it gets before the choice. Point at these words for its path and what the camera uses there.

:::note
What was recorded so far stays in the old storage and can be played as long as that storage keeps it. Milestone offers other
programs no way to move it along.
:::

A second card, **Recording in the camera**, has what the driver offers for
fetching from the camera's storage. Management Client lists these under General on its Settings tab.

## Motion

While **Motion detection** is off only its switch is shown; turned on, the rest appears: motion detection on or off, hardware acceleration, manual sensitivity with **Sensitivity** and **Threshold**,
key frames only, **Process image every**, **Detection resolution** (12 %, 25 %, 100 %), **Generate motion data
for smart search** and **Use exclude regions**.

![The Motion tab with the grid over the picture](../../../assets/screens/camera-motion.png)

**Exclude regions** are painted on the live picture: choose a **Grid size** (8 × 8 to 64 × 64) and a pen
(**Fine**, **Medium**, **Broad**) and drag over the picture. **Clear** empties the grid.

## Events

The events in use, with adding the events the camera offers; in **Add events** an ONVIF event stands under its topic
and is named by the camera's own words. Each event has its **Enabled** switch, its own
settings and its removal.

## Client

**Shortcut (number)**, **Live multicast**, and the **related microphones**, **speakers** and **metadata** of this
camera: add and remove.

## Privacy

**Privacy masking** on or off, and the masks painted on the picture:

- **Paint with**: **Permanent mask** or **Liftable mask**. A permanent mask covers its area for everybody, live,
  in playback and in exports. A liftable mask can be lifted by users with that permission.
- The grid size and the pen as for motion; **Clear**.
- Per kind of mask how it covers: blurring from light to heavy, or **Solid**.

:::note
While privacy masking is on for a camera, OpenXClient shows it live and in Archive with the mask painted over
the picture by your browser, and does not export it. Here the mask you paint is drawn over that picture.
:::

## Not built

These tabs of Management Client are missing. Use Management Client for them.

- **Fisheye lens**
- The picture settings named under [Settings](#settings)

The other kinds of devices have a page too, see
[Microphones, speakers, metadata, inputs and outputs](../devices/#microphones-speakers-metadata-inputs-and-outputs).

## Several cameras at once

Choose cameras in the tree with **Ctrl** or **Shift**, open the menu with the right mouse button and take
**Settings of N cameras…**. The menu of a hardware and of a device group of cameras has the same
entry, for all the cameras below it.

- A value all of them have is shown as on the page of one camera. Where they do not agree it says **Different**: press
  it to see which camera has what, then take one of these values for all, or **Another value…**.
- **Settings** (the streams and what the driver offers) goes by model: with several models, choose one above the table.
  **Record**, **Motion** and **Client** are for all the cameras together.
- When the streams of the cameras are not used alike, **Used for** says **Different**. Take the streams of one camera
  for all of them first; then they can be changed like those of one camera.
- **Save** asks once, with every change and the number of cameras it is for. Only what you changed is written, and only
  to cameras that do not have it yet.
- A camera that does not take a change is named with the reason, and the change stays: **Save** again sends it to that
  camera only.

Names, addresses, the recording storage, events, exclude regions, privacy masks, shortcuts and related devices belong to
one camera and are set on its own page.
