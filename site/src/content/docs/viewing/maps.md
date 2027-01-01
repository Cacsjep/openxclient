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

![A geographic map with cameras, their view cones, areas, devices and a link to a floor plan](../../../assets/screens/map-geo.png)

In the Viewing mode, the tree lists the ones shared with you under **Visuals**. A press opens one in a tab of its own, and a link
`#viewing/map/<id>` opens it too.

- **Move and zoom.** Zoom with the mouse wheel and drag to move; **+** and **-** zoom too. The first button on the left leads
  back to the default view of a floor plan, and shows everything on a geographic map.
- **Cameras** carry their state as a ring: one ring for online, a second one for not fully online, a dashed one for no connection.
  Rest the pointer on one for a live picture; press it to open the picture large. **Open as archive tab** on it leads to the
  camera's recordings, **Open as live tab** to its snapshots and PTZ.
- **Base map.** A geographic map can have several base maps, such as streets and satellite. The folded map on the left
  switches between them; your browser keeps the choice.
- **Globe.** The button with the globe below it shows a geographic map as a globe, and flat again. Far out you turn
  the globe by dragging; what lies on its far side is not shown. Zoomed in, the map is flat as before. Your browser
  keeps the choice.

  ![A geographic map far out, shown as a globe](../../../assets/screens/map-globe.png)

- **Numbers** on a geographic map stand for items that lie close together. A press zooms in on them. A name without room shows
  when the pointer rests on its item.
- **Areas** are coloured shapes. A press lists the cameras inside with their state; **Open as live grid** shows them in a
  tab of their own, up to 16 cameras.
- **Links** open another map, with a way back at the top of the map. A lock means that the map is not shared with you.
- **Inputs and outputs** show whether they are active. A press on an output offers to activate, deactivate or trigger it, one on
  a user-defined event to trigger it, with your own rights. The commands of **plug-in items** are not on the map; where the
  plug-in has an action for rules, let a rule run it on a user-defined event, and put that event on the map.
- **Data points** show the live value of a [data point](../../guide/xrules/#data-points) with its name, to whoever sees the
  map. A press or a rest of the pointer says when it was read. Add one with the plus and **Data point…**; a map holds up to 50.
  Press one in the editor to give it an icon, or to untick **Show the name** so only the value is shown. An on/off data
  point can instead be a lamp or an icon in the colours you choose: choose its **Look**. A number can have up to four colour
  ranges (**Add range**), each from a number on: its value and icon take the colour of the range it is in. With the look
  **Bar** a thin bar under the value fills from its lowest to its highest value (0 to 100 at first), and the ranges lie
  between these two.
- **Moving items** show where a [position](../../guide/xrules/#positions) is, on geographic maps. See [Moving items](#moving-items).
- **Look back** shows a map with data points or moving items as it was, see [Looking back](#looking-back).
- **Saved positions** are behind the pin button on the left, when the map has any. After a jump, the arrow below it leads back
  to the last position.
- **Search** lists everything on the map, finds it by name and, on a geographic map, your other maps.

![A floor plan with cameras, an area, inputs, outputs and links to other maps](../../../assets/screens/map-plan.png)

## Setting one up

![The editor of a floor plan with a camera chosen and its settings beside it](../../../assets/screens/map-editor.png)

1. In the Configuration, choose **Visuals** on the rail and open **Maps**. For a geographic map, set a
   [tile server](../../guide/tile-servers/) first.
2. Press **New floor plan** or **New geographic map** and give it a name. Its page opens.
3. For a floor plan press **Choose a file…**: a picture as PNG or JPEG up to 6 MB, or a [DXF drawing](#cad-drawings-dxf) up to 32 MB. It is kept at once, without **Save**.
4. Under **Who sees it** press **Choose roles…**. With no role ticked, only administrators see the map.
5. Drag cameras, hardware or several chosen rows from the tree onto the map, or press the plus on the left and choose
   **Add cameras…**. Several cameras are laid out in rows; drag each to its place. On a
   geographic map, cameras with a position in Milestone are put there by themselves: see [below](#positions-of-cameras).
6. The plus also adds links, inputs, outputs, events and other items, and saves the position in sight under a
   name. **Draw an area** draws a polygon, a rectangle or a circle.
7. A press on an item opens its settings on the right: the icon, the side its name stands on, the map or saved position a link opens, the name and
   colour of an area. The view cone of a camera is dragged by its dots: length, width and direction. On a geographic map zoom in until you see it. The arrow keys move the chosen item, **Delete** removes it.
8. A floor plan opens as a whole. To open it closer, zoom and move it, press **Default view** on the left and choose
   **Use what is in sight as the default**.
9. Press **Save**.

When two administrators change one map at the same time, the second save is refused, and so is another picture: open the map
again to see it as it is now, and make the change there.

## Moving items

A **moving item** is a marker on a geographic map that follows a [position](../../guide/xrules/#positions), for example of a
vehicle, a person or a drone.

1. Make a data point of the kind **Position**.
2. In the map's page, press the plus and **Moving item…** and choose the data point.
3. Press the marker to choose its **icon** (Pin, Person, Vehicle, Drone or Camera), if you like a **camera**, and its **Tail**:
   **No tail**, **1 minute**, **5 minutes** (at first), **15 minutes** or **1 hour**.
4. Press **Save**.

In the Viewing mode the marker moves when the position changes, checked every second. A press opens the live picture of its
camera; without one it shows the name, the position and when it was read. Whoever may not see the camera sees the marker
without it.

Without a position there is no marker. A position that is no longer current stays, dimmed. A map holds up to 50 moving
items. Floor plans have none, and no direction is shown. Dashboards and overlays do not show positions.

The **tail** is a line behind the marker along the way it came, fading towards its old end. For a position in
[Data storage](../../guide/data-storage/) it is there when the map opens; for another one it grows while the map is open.

## Looking back

In a tab of its own, a map with a data point or a moving item has the button **Look back** among its buttons. It opens
the [time bar of the dashboards](../dashboards/#looking-back). A map in a cell of a view has none.

- Data points show the value that held at the moment, and a dash where nothing is stored.
- Moving items stand where they were at the moment. One of which nothing is known then has no marker.
- Each moving item draws its track over the time of the bar, strong up to the moment and faint after it. Drag the
  handle, with 1H or 1D, to play the movement. A longer time shows the track of the day that ends at the moment.
- Tracks reach back 30 days.
- Cameras, inputs, outputs and the rest of the map stay live.

## CAD drawings (DXF)

![A floor plan made from a CAD drawing, with cameras, a scale bar and the list of its layers](../../../assets/screens/map-drawing.png)

A floor plan can be a drawing from a CAD program instead of a picture. It stays sharp however far you zoom in, and follows the
dark and the light theme.

1. You need the drawing as a **DXF** file in text form, up to 32 MB. For a DWG file see [below](#from-dwg-to-dxf).
2. On the page of the floor plan press **Choose a file…** and choose the drawing.
3. The whole drawing is shown. Draw a rectangle round the part to show, for example one floor of several; the mouse wheel
   zooms. A click takes the whole drawing again. Press **Use**.

![The dialog with a drawing of two floors and a rectangle round the second floor](../../../assets/screens/map-drawing-part.png)

For another floor of the same file make another floor plan and choose the file again. When you replace a drawing with a newer version
of it, the same part is proposed, so that your cameras stay where they are.

**Layers.** The layers button on the left lists the layers of the drawing. Untick what the plan does not need, such as dimensions or furniture;
point at a layer to see which lines are on it. In the editor this sets, with **Save**, what everybody sees first. In the Viewing mode
everyone can show other layers for themselves; the browser keeps that until the drawing is replaced, and **As it was set** goes back.

![The editor of a floor plan: the pointer rests on the layer Furniture, whose lines are yellow](../../../assets/screens/map-drawing-layers.png)

**Scale.** In the editor, press the ruler on the left, click the two ends of something whose length you know, and type that length in
metres. The plan then has a scale bar, and the settings of a camera say how far its view cone reaches. The length proposed comes from the file, and
many files name a wrong unit: check it.

**Search** finds the texts of the drawing too, for example the name of a room.

- Shown are lines, curves, blocks, dimensions and texts, in the colours of the theme. Filled and hatched areas, pictures, linked files
  and paper space are not; the dialog says what was left out.
- Layers that are off or frozen in the file are not shown at first.
- Only what is drawn is kept, not the file itself.
- Old drawings with a font of their own for a language can show wrong letters.

### From DWG to DXF

DWG, the file format of AutoCAD, cannot be opened directly. Make a DXF file of it first, in one of these ways:

- **Ask whoever made the drawing** for a DXF file. Every common CAD program saves one.
- **In a CAD program** open the DWG file, choose **Save as** and take DXF as the file type, not binary DXF.
- **Without a CAD program** the free [ODA File Converter](https://www.opendesign.com/guestfiles/oda_file_converter) of the Open
  Design Alliance turns all DWG files of a folder into DXF files. Choose a DXF type as the output, not binary DXF. Read its terms of use
  before you use it in a company.

Is the file larger than 32 MB, or does OpenXClient say that the drawing is too large? Remove what the plan does not need in the CAD program, for
example hatching, pictures and other buildings, and save it again.

## Positions of cameras and other devices

On geographic maps the position of a camera is shared with Milestone, so it is the same in Smart Map:

- A **new geographic map** begins with every enabled camera that has a position in Milestone, with its view cone.
- A camera you **add later** goes to its position by itself, and the map zooms out to show everything. A camera without one
  stays where you put it, and **Save** gives that position to Milestone.
- When you **move** a camera or change its **view cone**, **Save** changes it in Milestone too. That changes Smart Map for everyone.
- Taking a camera off a map changes nothing in Milestone. A camera without a view cone here keeps the one it has in
  Milestone.
- A position or view cone changed in Smart Map, or on another of your maps, shows on every geographic map the next time it is opened.
- **Microphones, speakers, inputs and outputs** work the same way, except that a new map does not begin with them. Servers,
  events and plug-in items have their position only here.

Floor plans keep positions of their own.

## Saved positions and Smart Map locations

The saved positions of a geographic map are the **locations** of Smart Map. There is one list for the whole system:

- Every geographic map offers all locations, whichever product they were made in.
- A position you save on a geographic map is a location in Smart Map after **Save**.
- A position you rename, move or remove changes for everyone, in Smart Map too. OpenXClient asks before it removes one.
- Up to 5000 locations are shown. If there are more, the list says how many are left out; they are not changed.
- The zoom is carried over as Smart Map's scale, so the section you see can differ a little.

Floor plans keep saved positions of their own.

## OpenXClient maps and Smart Client maps

You can use both products side by side or change from one to the other. This is what comes along and what does not.
Milestone's Smart Map is **one** map for the whole system, so what is shared changes for everyone who uses it.

| What | Shared with Smart Client |
| --- | --- |
| Position and view cone of a camera on a geographic map | Yes, both ways |
| Tile server of a Smart Client profile | Offered as a start when you add a [tile server](../../guide/tile-servers/); later changes are not followed |
| Position of a microphone, speaker, input or output on a geographic map | Yes, both ways |
| Servers, events and plug-in items on a map | No, only in OpenXClient |
| Saved positions of a geographic map, locations in Smart Map | Yes, one list for both |
| Floor plans here, maps (not Smart Map) in Smart Client | No |
| Buildings, levels, overlays and links of Smart Map | No |
| Areas, icons, links and the roles a map is shared with | No, only in OpenXClient |

Floor plans, Smart Client's own maps, and the buildings, levels, overlays and links of Smart Map cannot be exchanged
because Milestone has no documented API for them. To have them in both products:

- **A floor plan or a Smart Client map:** load the same picture in the other product and place the cameras again.
- **A building with levels:** make a floor plan for each level here and connect them with links.
- **An overlay picture:** use it here as a floor plan. It cannot be laid over a geographic map.

There may be 200 maps, each with up to 5000 cameras, 2000 other items, 500 areas, 500 links and 500 saved positions. A floor
plan with several thousand cameras in sight at once moves slowly; zoom in or divide it into several plans.
