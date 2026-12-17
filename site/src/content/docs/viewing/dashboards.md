---
title: Dashboards
description: A cell of an XProtect view that shows widgets instead of a camera, in OpenXClient. Buttons, a clock, alarms, states, an audio stream and a picture; how they are kept at Milestone, who may change them, and why there is no web page.
---

A **dashboard** is a cell of an XProtect view that shows widgets instead of a camera: buttons, a clock with a
note, the open alarms, the state of the recording servers or cameras, an audio stream and a picture.
The view decides how much room the dashboard has; the widgets keep their places inside it.

## Making one

Only members of the Administrators role in Milestone make and change dashboards.

1. Open an XProtect view you may change in the Viewing mode, with an empty cell (make one with **Change layout…**).
2. Press the empty cell with the right mouse button and choose **Put a dashboard here…**.
3. **Add widget** puts the chosen widget into the first free place. When there is none, a message asks you to make
   room first.
4. Drag a widget to move it, drag its corner to size it; with the keyboard, the arrow keys move it, Shift with the
   arrow keys sizes it, Delete removes it. Widgets snap to a grid and never lie over each other.
5. Set the chosen widget on the right, then press **Done**. The view is saved at once.

**Change the dashboard…** and **Take the dashboard out** are in the menu of its cell.

## Widgets

| Widget | What it shows or does |
| --- | --- |
| **Button** | Triggers a user-defined event, or activates, deactivates or triggers an output. It may ask a question first. It works with the login of whoever presses it: who may not trigger the event or switch the output gets Milestone's refusal. Every press is in Activity. |
| **Clock and text** | The time, the date if wanted, and a line of text. |
| **Alarms** | The open alarms the viewer may see, highest priority first. A press opens the alarm. |
| **State** | The recording servers (connected or not), or the cameras (online, offline, recording). |
| **Audio stream** | A player for an audio address, for example a radio or a tower frequency. |
| **Image** | A picture from an address, loaded again every few seconds to every hour, for example a weather radar. |

## Where a dashboard is kept

The whole dashboard is kept **in the XProtect view, at Milestone**, in the cell it fills. It is backed up with the
view, and whoever may see the view sees the dashboard. OpenXClient keeps no copy. Each view has its own
dashboard; copy the view to use one twice.

The Smart Client does not know this kind of cell. What it shows there has not been tried yet.

## Pictures and audio

These widgets load what they show **straight from the site, in the browser of whoever looks at the view**.
OpenXClient does not fetch or pass on anything of it.

- **Only `https://` addresses** are taken. Addresses of OpenXClient itself and of the computer it runs on are refused.
- **The name of the site** stands in a corner of a picture, so everybody can see that it comes from elsewhere.
- The site must be reachable **from the computer of the viewer**, not from the computer of OpenXClient.
- As with any page you open, the site sees the address your visit comes from, the browser and the time. It does not learn
  which view, which OpenXClient or which user showed it.

## Why there is no web page

A dashboard cannot show a web page, on purpose:

- **Most sites would not show.** Many sites forbid other pages to show them inside a frame. The browser then shows an
  empty box or "refused to connect", and nothing on our side can change that.
- **A page inside OpenXClient is a risk.** Showing other sites inside OpenXClient's own page means loosening the protections
  of that page and fencing the site in a sandbox whose edges are easy to get wrong. That is a poor trade for a box that
  mostly stays empty.
- **A picture of the page made on the server is worse.** It would open every site on the computer of OpenXClient, often the
  management server itself, with the rights of the service and a way into its network.

What helps instead: many sites offer a **picture** (a radar, a webcam, a chart) or an **audio stream**, which the Image
and Audio stream widgets show. A page itself is opened in a browser tab of its own.
