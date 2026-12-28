---
title: XVideo-Wall
description: Cameras or a view in the Viewing mode of chosen users when a rule says so.
---

**XVideo-Wall** shows cameras or a view in the Viewing mode of chosen users. What is shown, to whom, when and for how
long is the node **Show on the XVideo-Wall** of a rule in [XRules](../xrules/). Entries made before are rules now.

The node names users and [user groups](../user-groups/) (the members a group has when the event comes) and shows
**Cameras** (up to 16; with **Into cell** they go into that cell of the grid the user sees and the cells after it, and
a grid with too few cells grows), a **View**, **Nothing** (an empty grid) or **What showed before** (the wall's tab
goes). **For** is how many seconds it stays, 5 seconds to a day; without a number it stays until something else is
shown.

## What the users see

What a rule shows comes into a tab of its own, **XVideo-Wall** with the rule's name, beside the tabs of the
[Viewing mode](../../viewing/views/). Everybody it names who has OpenXClient open in a browser sees it, on every
screen where they are signed in. The pictures are those the user may see: a camera the user may not see stays an
empty cell that says so, and so does a view the user may not see.

- In **Live**, with no dialog open, the wall's tab is shown at once.
- In the **Archive**, with a dialog open, or in the **Configuration**, the tab is added and a short message says
  so; what the user does is not taken over. In the Configuration the tab appears when the Viewing mode opens within
  the time.
- When its time is over, the tab goes and the tab shown before comes back. The same node again starts the time anew.
- A sequence through the tabs waits while the wall's tab shows.

The same node is shown at most once in two seconds.
