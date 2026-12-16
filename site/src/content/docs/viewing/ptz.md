---
title: PTZ
description: Move a PTZ camera from the Viewing mode of OpenXClient. The ring, zoom, click to centre, home, presets and how to make them, and what happens when Milestone refuses.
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

A PTZ camera in **Live** has a bookmark icon among the tools of its cell when you may send it to presets. It opens a
menu with the presets by name; a choice sends the camera there, whether **PTZ control** is on or not. With more
than 15 presets the menu begins with **Search…**.

Who may manage the presets of the camera in Milestone also finds there:

- **Save this position…**: a new preset of where the camera stood when you pressed it, with a name and, if you like, a
  description. A camera takes each name once.
- **Edit presets…**: the list, with a menu on each: **Go to preset**, **Name and description…**, **Set to this
  position…** (asks first, the old position is lost), **Make default**, **Lock** or **Unlock** (needs the right to
  lock presets), **Delete…** (the question names the rules that use it).

The same list is the tab **Presets** of the camera's page in the Configuration. A rule keeps a preset that is renamed
or set to another position. A rule whose preset is deleted stays, without its target.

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
the default", "PTZ preset deleted".

## Not built

Taking over the presets stored in the camera itself, patrols, reserving a PTZ session, and moving by dragging a
rectangle.
