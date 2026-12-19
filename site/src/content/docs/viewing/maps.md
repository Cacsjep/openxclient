---
title: Maps
description: Floor plans and geographic maps in OpenXClient. Open a map, a camera's live picture, areas as a live grid, links and saved positions, search, and how administrators set maps up.
---

A **map** shows where the cameras are: on a **floor plan** (a picture you upload) or on a **geographic map** (its
ground comes from a [tile server](../../guide/tile-servers/)). Maps are OpenXClient's own; Milestone's Smart Map is not
shown.

Members of the Administrators role in Milestone make the maps and choose the roles whose members see each one. On a
shared map you see only the cameras Milestone lets you see.

## Using a map

In the Viewing mode, **Maps** lists the ones shared with you. A press opens one in a tab of its own, and a link
`#viewing/map/<id>` opens it too.

- **Move and zoom.** A geographic map is dragged and zoomed with the wheel. A floor plan is zoomed with **Ctrl** and the wheel
  or the buttons on the left, and scrolled once it is larger than its place. The button below them shows
  everything again.
- **Cameras** carry their state as a ring and a sign: online, not fully online, no connection. Rest the pointer on one for
  a small picture; press it for its **live picture** on the right, which can be enlarged.
- **Numbers** on a geographic map stand for cameras that lie close together. A press zooms in on them.
- **Areas** are coloured shapes. A press lists the cameras inside with their state; **Open as live grid** shows them in a
  tab of their own, up to 16 cameras.
- **Links** open another map, with a way back at the top of the map. A lock means that the map is not shared with you.
- **Inputs and outputs** show whether they are active. A press on an output offers to activate, deactivate or trigger it, one on
  a user-defined event to trigger it, with your own rights.
- **Saved positions** are behind the pin button on the left, when the map has any.
- **Search** finds what is on the map by name and, on a geographic map, your other maps. Where a search address is set,
  **Enter** looks for places.

## Setting one up

1. In the Configuration, choose **Visuals** on the rail and open **Maps**. For a geographic map, set a
   [tile server](../../guide/tile-servers/) first.
2. Press **New floor plan** or **New geographic map** and give it a name. Its page opens.
3. For a floor plan press **Choose a picture…**: PNG or JPEG, up to 6 MB. The picture is kept at once, without **Save**.
4. Under **Who sees it** press **Choose roles…**. With no role ticked, only administrators see the map.
5. Drag cameras, hardware or several chosen rows from the tree onto the map, or press the plus on the left and choose
   **Add cameras…**. Several cameras are laid out in rows; drag each to its place. On a geographic map,
   **Add cameras from Smart Map…** copies the place and view cone of cameras Milestone's Smart Map has in the part in sight, once.
6. The plus also adds links, inputs, outputs, events and other items, and saves the position in sight under a
   name. The shapes below it draw an area: a polygon, a rectangle or a circle.
7. A press on an item opens its settings on the right: the view cone and icon of a camera, the map a link opens, the name and
   colour of an area. The arrow keys move the chosen item, **Delete** removes it.
8. Press **Save**.

When two administrators change one map at the same time, the second save is refused, and so is another picture: open the map
again to see it as it is now, and make the change there.

There may be 200 maps, each with up to 500 cameras, 200 other items, 100 areas, 50 links and 50 saved positions.
