---
title: PTZ
description: Move a PTZ camera from the Viewing mode of OpenXClient. The ring, zoom, click to centre, home, presets and how to make them, patrolling, and what happens when Milestone refuses.
---

In **Live**, the tool **PTZ control** on a cell switches moving on for that camera. It shows only for PTZ
cameras that you may move.

## Moving

| | |
| --- | --- |
| **The ring** | Drag from the middle: the further, the faster. The arrow buttons around it move while they are held. |
| **Zoom in**, **Zoom out** | The buttons, or the mouse wheel on the picture |
| **Press a place in the picture** | The camera centres on it, where the camera can |
| **Presets** | The same menu as on the cell, see [Presets](#presets) |
| **Home position** | Where the camera offers it |
| Keyboard | Arrow keys move, **+** and **−** zoom, **Esc** stops. Buttons work with Space and Enter. |

## Presets

![The Presets tab of a PTZ camera with its presets and a patrolling profile](../../../assets/screens/presets-camera.png)

A PTZ camera in **Live** has a pin icon among the tools of its cell when you may send it to presets. It opens a
menu with the presets by name; a choice sends the camera there, whether **PTZ control** is on or not. With more
than 15 presets the menu begins with **Search…**.

Who may manage the presets of the camera in Milestone also finds there:

- **Save this position…**: a new preset of where the camera stood when you pressed it, with a name and, if you like, a
  description. A camera takes each name once.
- **Edit presets…**: the list, with a menu on each: **Go to preset**, **Name and description…**, **Set to this
  position…** (asks first, the old position is lost), **Make default**, **Lock** or **Unlock** (needs the right to
  lock presets), **Delete…** (the question names the rules that use it; a preset a patrolling profile goes to stays until
  it is taken out there).

The same list is the tab **Presets** of the camera's page in the Configuration. A rule keeps a preset that is renamed
or set to another position. A rule whose preset is deleted stays, without its target.

### Presets stored in the camera

**Get from camera…**, above the list, takes over the presets that are stored in the camera itself. They **replace** the
presets there: with presets in the list a question comes first and names the rules and patrolling profiles that use them.
When the camera cannot be reached, nothing is replaced.

A preset from the camera can be renamed and deleted. Its position is changed in the camera, on its own web page; then get
the presets again.

:::caution
This is built after Milestone's documentation and not yet tried with a real camera. Not every camera can do it.
:::

## Patrolling

A patrolling profile sends the camera from preset to preset, in an order of yours and for the time you set at each, and
then from the top again. The profiles of a camera stand below its presets, on the tab **Presets** of its page and in
**Edit presets…**. Each is read from top to bottom: preset, after how many seconds, next preset. The menu on it, or
Enter and Delete on the chosen one, changes, deletes, starts and stops it.

**New patrolling profile…** asks for:

- **Presets**: **Add presets…** takes several at once, and the same one more than once. Drag a row by its grip, or press
  the up and down arrows on the grip, to change the order.
- **Customise the movements**: how many seconds each movement takes and how fast it is, from 0 to 1. Without it Milestone
  decides.
- **When it ends, go to**: the preset the camera goes to when the patrol is stopped.

The menu of the pin icon on the live cell starts a profile, and stops the one that runs. Who may send the camera to
presets may do that; who may manage presets may change the profiles. A rule starts and stops patrolling by itself, see
[Rules](../../guide/rules-events/). When a profile is deleted, the question names the rules that use it; they stay, without
their target.

The position can be saved only while the camera is online and says where it stands. Otherwise the page says "The
camera did not say where it stands. It may be offline, or not be a PTZ camera."

## With your own permission

A move goes to Milestone with **your** login, so your PTZ permission and the PTZ priority of your role apply as
in Smart Client. When Milestone refuses, the cell says why:

- "Someone with a higher PTZ priority is controlling this camera. Try again when they are done."
- "This camera cannot be moved: it is not a PTZ camera, or PTZ is switched off for it in Milestone."
- "The camera gets too many PTZ requests at once. Wait a moment."
- "Milestone does not allow you to move this camera"

After a refusal nothing more is sent until you release the pointer and start again: holding it does not repeat
the request.

## A camera never keeps moving

- A move stops when you release, at the latest 2 seconds after the page last confirmed it, and when the
  connection or the page goes away.
- A stop that does not get through is sent again until it does.
- When the service is stopped, every camera it moves is stopped first.

Every burst of moves, every preset and every home position is written to Activity with your name: "PTZ moved",
"PTZ preset", "PTZ home". So is every change of a preset: "PTZ preset created", "PTZ preset changed", "PTZ preset made
the default", "PTZ preset deleted", "PTZ presets taken over from the camera", and of a patrolling profile: "Patrolling profile created",
"Patrolling profile changed", "Patrolling profile deleted", "PTZ patrolling started", "PTZ patrolling stopped".

## Not built

Reserving a PTZ session, and moving by dragging a rectangle.
