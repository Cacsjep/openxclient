---
title: Devices and device groups
description: Device groups for cameras, microphones, speakers, metadata, inputs and outputs in OpenXClient, and what can be done with each kind of device.
---

**Devices** in the tree are Milestone's device groups, the same ones Management Client shows. There is one
branch per kind:

![The page of the area Devices: cameras online, hardware, other devices and device groups, then the cameras by state, the hardware by recording server and the other devices by kind](../../../assets/screens/devices-area.png)

**Cameras · Microphones · Speakers · Metadata · Inputs · Outputs**

A kind is read from Milestone when you open it for the first time.

## What works for which kind

| | Cameras | Microphones, speakers, metadata, inputs, outputs |
| --- | --- | --- |
| Device groups | yes | yes |
| Listed with **Enabled** / **Disabled** | yes | yes |
| Named and enabled while [adding hardware](../hardware/#add-hardware) | yes | yes |
| Permissions of a [role](../roles/#devices) | yes | yes |
| Rename, enable and disable afterwards | yes | yes |
| A page with settings | [yes](../camera-settings/) | [yes](#microphones-speakers-metadata-inputs-and-outputs) |
| Live | [yes](../live-view/) | [heard with its camera](../../viewing/live/#sound) |

For what is not built use Management Client.

## Device groups

**Devices** opens the page of the area (see [The page of an area](../overview/#the-page-of-an-area)); its figures
**Other devices** and **Device groups** open **Device groups**, the groups of all kinds, with a chip per kind; a kind opens the groups of
that kind (for cameras, see [The Cameras page](#the-cameras-page)). The groups are a table that folds open: name,
kind (on the page of all kinds), the devices of the group and below, the groups below, and a bar with the state of
its devices in words. A press opens a group; its menu, **Delete** and dropping onto it work as in the tree.

- **New group** on the page of a kind, **New subgroup** on the page of a group. A group has a name (200
  characters at most) and a description.
- **Rename…** (or **F2**) and **Delete…** are in the menu of the group. Deleting a group deletes only the group:
  the devices themselves stay in Milestone. A group with groups in it asks whether to delete those too.
- A group cannot be moved to another parent: Milestone does not allow it.

### Put devices into a group

A device can be in several groups.

- **Add cameras…** (or the kind of the group) opens a list of all devices of that kind with a search (see
  [Choosing from a list](../rules-events/#choosing-from-a-list)). Tick what you want and add them in one go.
- **Drag** a camera from the tree onto a group, or several: hold **Ctrl** or **Shift** to choose them first.
- **Drag a hardware** onto a camera group: all its cameras are added.
- **Remove …** in the menu of the group takes devices out. In the tree, **Del** takes the chosen devices out of
  the group they are shown under, after a question.

Taking a device out of a group never deletes the device.

:::note
From 400 devices in one group OpenXClient shows a warning: Milestone advises fewer than 400 devices in a group.
:::

### The page of a group

- A **camera group** shows its cameras live, with the same toolbar as a
  [recording server](../servers/#the-cameras). The cameras of the groups below it are shown and counted with
  its own.
- A group of another kind lists its devices with their state. A press opens one; its menu and **Del** are those of
  the tree.
- The groups below it are the same table as on the page of the kind.

### Permissions in a group

What a role may do on a device group, and so on every device in it and below, is set in the
[role editor](../roles/#device-groups-and-inheritance). **Permissions of a role…** in the menu of a group, for administrators,
asks for the role and opens it there, at this group.

The same menu has **Clear a role's permissions in this group…** and **… in this group
and below…**; see [Clearing](../roles/#clearing-a-roles-permissions-in-a-group).

## The Cameras page

**Cameras** under Devices is one table that folds open: recording server › hardware › camera, with the address and
a bar with the state in words. A hardware whose cameras in use are all online has only a tick; what is offline or
not licensed is said in words. Recording servers start open, hardware folded. A press opens a camera or a hardware;
**Ctrl** and **Shift** choose several, and the menus and **Del** are those of the tree. The live pictures are on
the page of a [recording server](../servers/#the-cameras); the camera groups are in the tree. The page and the tree
read 5000 cameras; when Milestone has more, a line at the end says how many are left out.

![The Cameras page: recording server, hardware and cameras with address and state](../../../assets/screens/cameras.png)

## Cameras

The menu of a camera in the tree: **Go to hardware** (where the camera is not shown under its hardware
already), **Rename…**, **Enabled**, **Add to group…** and, under a group, **Remove from "…"** with the name of the group.

With several cameras chosen the menu has **[Settings of N cameras…](../camera-settings/#several-cameras-at-once)**, **Add N … to a group…**, **Enable N** and **Disable N**.

## Microphones, speakers, metadata, inputs and outputs

Open one from the tree, from its group or from the tab **Devices** of its [hardware](../hardware/). The menu is that of
a camera: **Go to hardware**, **Rename…** (or **F2**), **Enabled**, **Add to group…**.

The page has the tabs Milestone has something for:

| Tab | What | For |
| --- | --- | --- |
| **Info** | Name, short name, description, enabled; the hardware and the recording server | all |
| **Settings** | What the device offers, for example the audio source or how long a triggered output stays on | all, as far as the device has settings |
| **Record** | Recording, pre-buffer, when a manual recording stops; the storage is shown | microphones, speakers, metadata |
| **Events** | The events of the device that Milestone uses | inputs, some microphones |
| **Client** | Shortcut, live multicast; the related cameras are shown | microphones, speakers, metadata |

Which cameras a device belongs to is set on the [camera](../camera-settings/). Changes are kept with **Save**; the
magnifier searches all tabs.

### Recorded metadata

![The page of a metadata device: where something was recorded, the packets and the XML of the chosen one](../../../assets/screens/metadata-recorded.png)

The page of a metadata device shows on the left what the device recorded, as the camera sent it:

- The thin line shows where something was recorded in the last **24 hours** or **3 days**. Press it to go to a time; **Newest**
  goes back to the end.
- At the newest the list follows what is recorded, every 5 seconds. It stands still once you pick a packet or load older ones,
  until **Newest**, and while you scroll, search or show **Only with objects**.
- Each row is one packet: its time, the kinds of objects in it with their number, or **Event**, and its size. **Object** stands for
  one the camera gave no kind. **Load older** adds the 50 packets before.
- Below is the XML of the chosen packet, with **Copy** and **Enlarge**.

**Only with objects** and the search look through the packets that are loaded, not through everything that was recorded.

Limits: 3 days back, and 512 KB of one packet. You need *Read*, *Playback* and *Read sequences* on the metadata device. When nothing is there,
check that the device is enabled, that its recording is on, and that a rule records it.

### Switch an output

The menu and the page of an enabled output have **Activate…**, **Deactivate…** and **Trigger…**. Each asks first and names
the output: a gate, a light or a siren may hang on it. Every press is an entry in Activity, with its outcome.

When Milestone gives no answer, the page says so and nothing is sent again: look at the output before you try once more.

## What your role needs

To create and change device groups your role needs *Edit* under Management Server; to change a device, *Edit*
for its kind (cameras, microphones and so on) under overall security; to switch an output, *Read* and *Activate* on it. See [Signing in](../../start/signing-in/#everyone-else).
