---
title: Alarm views
description: A wall of the open alarms in OpenXClient, one tile for each alarm with a camera. Who makes one and who sees it, what a tile shows, its buttons and keys, the two ways of placing new alarms, and the limits.
---

An **alarm view** is a wall of tiles for working through alarms: one tile for each open alarm that has a camera. It
starts empty, grows as alarms come in and shrinks as they are closed. The alarms are those of XProtect, the same as
in the [list of alarms](../alarms/).

## Making one

Members of the Administrators role in Milestone make alarm views.

1. In the Configuration, choose **Visuals** on the rail and open **Alarm views**.
2. Press **New alarm view** and give it a name. Its page opens.
3. Under **Who sees it** press **Choose roles…** to tick the roles whose members see it. With no role ticked, only
   administrators see it.
4. Set the settings below and press **Save**.

| Setting | What it does |
| --- | --- |
| **Order** | **Free alarms first** (the start): alarms nobody has, then yours, then other people's, then those on hold; inside each, High first, then the newest. **Priority first**: High first, then as before. **Newest first**: by time alone. |
| **New alarms** | **Wait while I work** (the start) or **Come in at once**, see [placing](#new-alarms-while-you-work). |
| **Alarm definitions** | **All**, or **Chosen ones**: only alarms of the definitions you pick. |
| **Largest grid** | 2×2, 3×3, 4×4 (the start) or 5×5 tiles. |

## Working with one

In the Viewing mode, the tree has the heading **Alarm views** when one is shared with you. A press opens it in a tab,
and the [smart bar](../../start/smart-bar/) finds it by its name.

The wall has one tile for one alarm, two by two for up to four, then three by three, four by four and five by five,
never larger than the view's largest grid. When there are more alarms than tiles, a bar above the wall says how many
do not fit and how many of them are High; **Open the list** shows the list of alarms. Alarms without a camera are not
on the wall; a note says how many there are. With no open alarm the wall says **No open alarms** and when it last
read them. When the alarms cannot be read, it says so.

## A tile

- At the top, over the picture: the priority in words, in its colour, the name of the alarm and, at the right, the time of
  the alarm and how long ago that was (**22:07:45 · 8 min**).
- The picture: a still of the moment of the alarm. The tile you select, and every alarm
  you have accepted, plays live instead, marked **LIVE**. Where there is no still, the tile says why: you may not play
  back the camera, a reason is asked before recordings are opened, or nothing was recorded or may be shown.
- **Camera 1 of 3**: the alarm has more cameras; the first one is shown. Press it for the next camera of the alarm,
  still or live, in the same tile.
- At the bottom left who has it: **New**, **Mine**, the person's name or **On hold**. Somebody else's alarm is dimmed.
- At the bottom right the actions as round buttons. Rest the pointer on one to read its name. The one with the yellow drawing is the
  usual next step. On a 5×5 wall the buttons show on the selected tile only.

| Button | What it does |
| --- | --- |
| **Accept** | The alarm is yours and in progress. |
| **Hold** | Puts it on hold. |
| **Resume** | An alarm on hold is in progress again. |
| **Give back** | It is new again, and free for anybody. |
| **Clear** | Closes it, after asking for the reason as the list of alarms does. |
| **Take over** | On somebody else's alarm: asks, naming the person, and then it is yours. |
| **More** | **Open the alarm**, **Open in the Archive**, **Assign to…**, **Priority**, **Comment…**, **Hold with a comment…**, **Give back with a comment…** |

One press on a tile selects it; a double press opens the alarm with all its cameras, as in the list. Milestone decides
what you may do: an action it refuses is said in a message. Only the person who has an alarm, or an administrator,
can give it back.

| Key | On the selected tile |
| --- | --- |
| Arrow keys | Select another tile |
| **Enter** | Open the alarm |
| **A** | Accept |
| **H** | Hold |
| **R** | Resume |
| **G** | Give back |
| **C** | Clear (asks first) |
| Menu key | **More** |
| **Esc** | Select none |

## New alarms while you work

With **Come in at once** the wall is always in its order: a new alarm takes its place as soon as it is read.

With **Wait while I work** tiles do not move while a tile is selected, the pointer is over the wall, a question is open
or an action is being sent, and for five seconds after. A new alarm takes a free place of the grid; without one it
waits, and a bar says for example "2 new, 1 High are waiting" with **Show**. A tile whose alarm is closed says
**Closed** and keeps its place. Then, or when you press **Show**, the wall is put in order.

## Limits

- 200 alarm views; 500 alarm definitions chosen in one.
- The wall shows the newest 1000 open alarms at most. The alarms are read every 5 seconds.
- Stills are read one after another, so a full wall fills in a moment.
- There is no limit of our own on how many tiles play live; a computer and a network have one.
- An alarm view that is deleted, or no longer shared with you, closes and says so within half a minute.
