---
title: Overlays
description: The value of a data point over the picture of cameras in OpenXClient, live and in recordings. Who makes one and who sees it, its place, when it shows, and the limits.
---

An **overlay** shows the value of a [data point](../../guide/xrules/#data-points) on the picture of one or more
cameras: the pressure on the camera of the boiler room, the state of a door on the camera beside it.

## Making one

Members of the Administrators role in Milestone make overlays.

1. In the Configuration, choose **Visuals** on the rail and open **Overlays**.
2. Press **New overlay** and give it a name. Its page opens.
3. Under **Who sees it** press **Choose roles…** to tick the roles whose members see it. With no role ticked, only
   administrators see it.
4. Choose the **Data point** and the **Cameras**.
5. Press a place on the picture under **Position**, set the settings below and press **Save**.

| Setting | What it does |
| --- | --- |
| **Look** | For an on/off value: a **Badge**, a **Lamp** or an **Icon**, with a word and a colour for on and for off. For a number: a **Badge** or a **Bar**, a thin bar under the value. |
| **From … to** | With a **Bar**: the lowest and the highest value of the bar, 0 to 100 at first. A value beyond them leaves it empty or full. |
| **Add range** | For a number: from which number on the value is green, amber, red, blue or grey, up to four ranges. With a **Bar** they lie between its lowest and highest value. |
| **Icon** | A small drawing before a number, a text or a badge. |
| **Show the name** | The name of the data point after its value. |
| **Shown** | **Always**, or **On hover**: only while the pointer is on the picture. On a touch screen, on the picture you pressed last. |
| **Position** | One of the four corners or four edges of the picture. |

## On the live picture

Each value is a small dark label. A number in a range has its value, its icon and its bar in the colour of that range. Several in one place stand under each other. A value that is not current any more,
because its connector lost the connection, is muted, and where there is room it says since when.

The labels keep clear of the camera's name, its buttons and the count of [Object Tools](../object-tools/). They are
away while you steer a camera or draw an area. On a small picture they move together at
the left or right; **+2** says that two more find no room, so open the camera larger to see them.

## Over recordings

In the **Archive**, and in a live cell that plays its recordings, each label shows the value that held at the playback
time and follows it. A dash stands where nothing is known, also for a data point that is not in
[Data storage](../../guide/data-storage/).

## Limits

- 200 overlays, up to 200 cameras in one.
- The values are read every 5 seconds.
- Somebody sees an overlay only on cameras they may watch live, over recordings too.
- Overlays are on the pictures of the Viewing mode only: not on alarm views, in snapshots or in exports.
