---
title: Camera settings
description: The page of a camera in OpenXClient, tab by tab. Info, settings, streams, record, motion, events, client and privacy masks.
---

Press a camera in the tree. On the left is its live picture with resolution, codec, frame rate and bitrate; on
the right are the tabs of Management Client. Drag the line between the two to change the widths.

![A camera with its tabs, Streams open](../../../assets/screens/camera-settings.png)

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

## Info

**Name**, **Short name**, **Description** and **Enabled**. To read: the hardware (a link), model, address, the
recording server (a link) and the id.

## Settings

The settings of the driver for this camera, grouped as the driver gives them, General first.

Left out on purpose, because they change the picture on the device itself: brightness, sharpness, contrast,
saturation, white balance, black and white mode, the on-screen display and multicast. Set those in Management
Client or on the camera.

## Streams

One block per stream: its name, the **stream of the camera**, **Live mode** (Always, Never, When needed),
**Default live stream**, **Recording**, **Default playback** and **Use edge recordings**.

Adding and removing a stream act at once, without the save bar. Milestone adds the next stream the camera
offers that is not in use; the last stream cannot be removed.

## Record

- **Recording** on or off, and **Record on related devices**.
- **Stop manual recording by itself** after a number of minutes.
- **Pre-buffer** with its seconds, kept in memory or on disk.
- **Frame rate** and **Key frames only**.
- **Storage**: the storage this camera records to.

To read: the path, how much this camera uses, how long the storage keeps, its largest size, edge storage and
failover.

:::note
Changing the storage with the recordings made so far moved along is built, but a real move could not be tried
yet. Where the old recordings matter, do it in Management Client.
:::

## Motion

Motion detection on or off, hardware acceleration, manual sensitivity with **Sensitivity** and **Threshold**,
key frames only, **Process image every**, **Detection resolution** (12 %, 25 %, 100 %), **Generate motion data
for smart search** and **Use exclude regions**.

![The Motion tab with the grid over the picture](../../../assets/screens/camera-motion.png)

**Exclude regions** are painted on the live picture: choose a **Grid size** (8 × 8 to 64 × 64) and a pen
(**Fine**, **Medium**, **Broad**) and drag over the picture. **Clear** empties the grid.

## Events

The events in use, with adding the events the camera offers. Each event has its **Enabled** switch, its own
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
While privacy masking is on for a camera, OpenXClient does not show this camera live or in Archive and does not
export it: it would have to show the picture without the mask. On this tab the picture is shown plain so you can
paint.
:::

## Not built

These tabs of Management Client are missing. Use Management Client for them.

- **Patrolling** of PTZ cameras. Their presets are on the tab **Presets**, see [PTZ](../../viewing/ptz/#presets).
- **Fisheye lens**
- The picture settings named under [Settings](#settings)

The other kinds of devices (microphones, speakers, metadata, inputs, outputs) have no settings page; see
[Devices and device groups](../devices/#what-works-for-which-kind).
