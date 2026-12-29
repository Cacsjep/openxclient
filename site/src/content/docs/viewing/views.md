---
title: Viewing mode and views
description: The Viewing mode of OpenXClient. The tree of cameras, groups and views, tabs and sequences, views and their folders at Milestone, the layout editor and links.
---

The **Viewing** mode shows cameras: live, and their recordings. It is for everybody who may see cameras in
Milestone, administrator or not. Open it with **Viewing** in the menu of the round button at the top right; **Configuration** in the same menu leads back.
Administrators also have **Configuration** in the switch beside **Live** and **Archive**.
The browser remembers the mode you used last.

![Four cameras picked from the tree, live; the tree says how each camera is](../../../assets/screens/live-grid.png)

You see only the cameras Milestone lets you see. With none, the tree says "There is no camera you may see."

While the Viewing mode is on the screen, the Configuration asks nothing of Milestone and shows no pictures; it
picks up where it was when you come back.

## The tree

On the left, with **Search cameras and views…** above it (**Ctrl+F**):

- **Views**: the views of XProtect, the same that Smart Client users have, in their folders (the view groups of
  Milestone). Your own group is called **Private**.
- **Cameras**: **All cameras** and below it the camera groups of Milestone as folders. A PTZ camera has its own
  icon. Every camera shows how it is by its icon: green online, red offline, dimmed when it is not licensed, its
  hardware is disabled or its state is unknown. Point at the row for the state in a word and the reason of the
  recording server.
- **Visuals**: the [dashboards](../dashboards/), [alarm views](../alarm-views/) and [maps](../maps/) shared with you,
  told apart by their icon; only when there is one. A press opens one in a tab of its own.

The strip below it names the newest new [alarm](../alarms/); a press on it, or **Alt+A**, slides the alarms over the tree.

| | |
| --- | --- |
| Press a camera | It is shown alone, in a tab of its own (see [Tabs](#tabs)). |
| **Ctrl** + press, **Shift** + press | Add a camera to the selection in the open tab, or take a range. The cameras are shown as a grid ("Selection"). |
| Press a group or **All cameras** | Its cameras as a grid: the first 16 when it has more. |
| Press a view | The view with its layout. |
| Arrow keys, **Enter** or **Space** | Move in the tree and open a row; with Ctrl or Shift to pick several. |
| Middle mouse button, or **Open in new tab** in the menu of a row | The row in a new tab |
| Right mouse button, or the menu key | The menu of a row |

A grid picked from the tree holds at most 16 cameras ("A grid shows at most 16 cameras."). A view holds up to
64 cells.

## Tabs

What you pick is shown in a tab. The tabs are in a row at the top, beside the round button; the row is there
as soon as something is shown.

![The Viewing mode with a view of sixteen cells in the tab shown, beside three other tabs](../../../assets/screens/view-tabs.png)

- Every pick opens a tab of its own: from the tree, the [smart bar](../../start/smart-bar/) or a link.
  Something that is open in a tab already is shown in that tab.
- **Ctrl** or **Shift** on a camera in the tree grows the selection in the open tab instead, unless that tab is
  pinned.
- Press a tab to show it; the **×** on a tab closes it, and so does the middle mouse button on a tab that is
  not pinned. Closing the last tab leaves the grid empty.
- Drag a tab along the row to give it another place. Pinned tabs stay at the front.
- With the keyboard: the arrow keys, **Home** and **End** move between the tabs, **Delete** closes one that is not pinned, and
  **Alt** + **1** to **9** chooses a tab from anywhere in the Viewing mode (**9**: the last one).
- **Live** or **Archive** holds for all tabs; in Archive another tab carries on at the same moment.

The menu of a tab (right mouse button, the menu key or **Shift** + **F10**):

| | |
| --- | --- |
| **Pin tab**, **Unpin tab** | A pinned tab stands at the front, keeps what it shows (Ctrl or Shift in the tree do not add to it) and has a pin instead of the **×**. |
| **Close tab**, **Close other tabs**, **Close all tabs** | Pinned tabs too. |
| **Sequence** | **Every 10 s**, **Every 30 s** or **Every 60 s**: the tabs are shown one after the other, starting with this one. A thin line under the open tab fills until the next one comes. |
| **Stop sequence** | While a sequence runs |

A sequence stops when you press a tab, press **Esc**, pick something in the tree or choose **Stop sequence**. It
waits while a dialog or a menu is open. Cameras that two tabs share keep their connection when the sequence goes
from one to the other.

The browser keeps your tabs for you: they are there again after a reload or the next sign-in at this browser,
without what no longer exists.

## Views

A view is a layout of cells with a camera in each, kept under a name **at Milestone**: the views here are the views
of XProtect, and Smart Client shows the same ones. Their layouts are mapped to the grid of OpenXClient; a cell
that holds something besides a camera (a map, a plug-in) shows its name and keeps it.

- A **Smart Map** cell shows a geographic map with the cameras you may see where Milestone places them, and the
  Smart Map locations. Its background is the tile server set for the [maps](../maps/) of OpenXClient, not the one
  of your Smart Client profile, and where it starts and its layers are not taken from Smart Client. A press on a
  camera opens its live picture. So a view you already have works here as it is; a [map](../maps/) made in
  OpenXClient can do more (floor plans, areas, links to other maps, microphones, inputs and outputs) and is the
  better choice for anything new.
- A **hotspot** cell shows the camera of the cell you last clicked in the same view (or chose with **H**), as in Smart Client, or the
  camera you pressed on the view's Smart Map (the picture that shows while you rest on a camera there is a little
  smaller in such a view). It stays empty until then; the cross at the top right of the hotspot empties it again.
  What it shows is not saved into the view, and no camera can be dropped into it. To have one, right-click an
  empty cell of a view you may change and choose **Hotspot**, or right-click a cell of the layout (or press **H**)
  when you make a new view. A right click on a hotspot or a Smart Map cell takes it out of the view again.

A view or folder made, renamed or deleted in Smart Client shows in the tree by itself; so do dashboards and maps:

- when you come back to the window, at most every 10 seconds,
- every 5 minutes while the window is in sight,
- at once with **Sync views** in the [smart bar](../../start/smart-bar/#commands) (**Ctrl+K**).

On a large system where reading the views takes long, the tree reads them less often by itself: after each reading it
waits 20 times as long as that one took. Tabs that are open stay as they are. Cameras and camera groups are read
when the Viewing mode opens.

The views of your **Private** group, and for administrators every view, are changed here:

- **New view…** (the **+** beside **Views**, or the menu of a folder) asks for a **Name** and a **Layout**.
- **Save as view…** keeps what is shown right now as a view: a selection of cameras, a group, or a view you may
  not change. It asks for a **Name**, a **Folder** (**Private** unless you choose another) and a **Layout**. It is
  in the menu of a camera, of a selection, of a group, of **All cameras** and of the pictures themselves in Live (right
  mouse button); a view you may not change has it as a button below the tree.
- **Drag** cameras, a selection or a group from the tree onto a cell. The first camera goes into that cell, the
  others into the cells that follow. Dropping onto a filled cell replaces its camera. The view is saved at once;
  its row in the tree shows "Saving…" and then "Saved".
- The tool **Take this camera out of the view** on a cell empties it.

The menu of a view (the **…** on its row, or the right mouse button): **Open in new tab**, **Rename…** (**F2**),
**Change layout…**, **Move to…** and **Delete…** (**Delete**).

A change other than the name makes the view anew at Milestone: Smart Client shows it as a new view of the same
name. Rules that show the view on the [XVideo-Wall](../../guide/video-wall/) follow it, also when it is moved to another
folder. When somebody changed the view meanwhile, the change is refused and the view is shown as it is now.

A camera of a view that you may not see, or that no longer exists, is left out, and its cell says so.

A [dashboard](../dashboards/) or a [map](../maps/) shared with you goes into a cell of a view you may change: drag it
there from **Visuals** in the tree. A right click on the cell takes it out again. A map in a cell works
as in a tab of its own; a link to another map opens that map in a new tab. In a view with a hotspot, a press on a
camera of the map shows it in the hotspot.

Without the permission to read them, the tree says "Milestone does not let you read the views."

### Folders

The folders of the tree are the view groups of Milestone. New views go into **Private** or into a folder inside a group
at the top (the groups at the top are those of the roles); new folders go there too, and also directly into a group at
the top.

- **New folder…** in the menu of a folder makes one in it.
- **Rename…** (**F2**) and **Delete…** (**Delete**) are in the menu of a folder inside another one. Only an empty
  folder is deleted; one that holds views or folders says what it holds.
- **Move a view** to another folder by dragging it onto that folder, or with **Move to…** in its menu. The view is
  made anew in the folder and the old one is deleted. When the folder has a view of that name already, nothing
  is moved.

## The layout editor

**Layout** in the dialogs of a view:

- **Columns** and **Rows**, 1 to 8 each.
- **Drag across squares to join them** into one large cell; press a joined cell to split it again. With the
  keyboard: arrow keys move, Shift + arrow keys select, Enter joins, Delete splits.
- **Reset** goes back to plain squares.

![The dialog of a new view: its name and the layout editor with three columns and two rows](../../../assets/screens/layout-editor.png)

A layout has at most 64 cells. Cameras keep their place by the order of the cells. When a new layout has fewer
cells than the view has cameras, the dialog says how many cameras do not fit and are taken out, before you save.

## A cell

Move the pointer onto a cell for its tools:

| Tool | |
| --- | --- |
| **Save this picture as a file** | A [snapshot](../export/#snapshot) |
| **PTZ control** | [PTZ](../ptz/), in Live, for cameras you may move |
| **Enlarge** | The cell fills the grid. Also by double click or **Enter**; **Esc** goes back. |
| **Take this camera out of the view** | In a view you may change |

A cell without a picture, of a camera that is offline for example, has the shape 16:9 and only the tools that still
do something.

The mouse wheel zooms into the picture; see [Digital zoom](../live/#digital-zoom).

One camera shown in several cells is fetched once.

## Client Settings

In the Viewing mode the round button at the top right opens a menu with **Client Settings**. They act at once, belong to this browser and
are there after a reload.

| Setting | |
| --- | --- |
| **Theme** | **Dark** or **Light**, for the whole page |
| **Smart bar** | The key that opens the [smart bar](../../start/smart-bar/#its-key) in both modes; **Ctrl+K** unless you choose another |
| **Install as app** | Only while the browser offers it: [OpenXClient as an app](../../start/install-as-app/) |
| **Hide offline cameras in the Live tree** | While Live is chosen, the tree leaves out cameras that are offline, and groups in which all are. One that comes online appears by itself, usually within a minute; nothing has to be reloaded. Archive shows all of them, and the smart bar still finds them. Views and opened groups keep their offline cameras. Off unless you switch it on |
| **Camera name** | **Always**, or **On hover**: while the pointer is on the cell or the keyboard is in it. A cell without a picture always shows its name, in the middle above the reason. |
| **Picture** | **Keep aspect ratio**, or **Fill the pane**: the picture is stretched to the whole cell |
| **Recording and motion dots** | Off unless you switch them on |
| **Adaptive streaming** | On: each cell is sent the camera's smallest live stream that is large enough for it, where the camera has several ([Live](../live/#how-the-video-gets-to-you)). Off: every cell gets the camera's default live stream |
| **Stream statistics** | [Figures of the stream](../live/#stream-statistics) over every picture; off unless you switch them on |
| **Bounding boxes in the Archive** | Boxes round [what the cameras recognised](../archive/#metadata-search), on the pictures of the Archive; off unless you switch them on |
| **Bounding boxes in search results** | Boxes round what fits a [metadata search](../archive/#metadata-search) while it is shown, also with the setting above off; on unless you switch it off |
| **Sound for a new alarm** | Two short tones with the message of a [new alarm](../alarms/#new-alarms); off unless you switch it on, and heard once when you do |

## Links

The address in the browser names what the open tab shows, so you can keep it as a bookmark or pass it on:

- cameras, a camera group or a view,
- an [alarm](../alarms/#an-alarm), which opens with its cameras,
- a [bookmark](../archive/#bookmarks), with the link copied from its dialog,
- with Archive open, also the moment on the timeline.

A link opens like a pick from the tree: in a tab of its own, or in the tab that shows it already. Whoever
opens the link signs in first and sees what they may see: cameras that are not theirs are left out, and
the page says how many.
