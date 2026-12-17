---
title: Dashboards
description: A cell of an XProtect view that shows widgets instead of a camera, in OpenXClient. Buttons, a clock, alarms, states, an audio stream, a picture and a web page; how they are kept at Milestone, who may change them, and why a web page may not show.
---

A **dashboard** is a cell of an XProtect view that shows widgets instead of a camera: buttons, a clock with a
note, the open alarms, the state of the recording servers or cameras, an audio stream, a picture and a web page.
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
| **Web page** | A page of a site, see below. |

## Where a dashboard is kept

The whole dashboard is kept **in the XProtect view, at Milestone**, in the cell it fills. It is backed up with the
view, and whoever may see the view sees the dashboard. OpenXClient keeps no copy. Each view has its own
dashboard; copy the view to use one twice.

The Smart Client does not know this kind of cell. What it shows there has not been tried yet.

## Web pages, pictures and audio

These widgets load what they show **straight from the site, in the browser of whoever looks at the view**.
OpenXClient does not fetch or pass on anything of it.

- **Only `https://` addresses** are taken. Addresses of OpenXClient itself and of the computer it runs on are refused.
- **A web page is shown in a locked frame.** It may run its scripts, use its own cookies and send its own forms, but
  it cannot reach OpenXClient, your session or the page around it, open windows, download files, or use the camera,
  microphone or location. It is not told which page shows it.
- **The name of the site** stands in a corner of the widget, so everybody can see that the content comes from
  elsewhere.

### When a web page stays empty

Many sites do not allow other pages to show them in a frame (they send `X-Frame-Options` or `frame-ancestors`).
The browser then shows its own message instead of the page, such as "refused to connect". OpenXClient cannot change
that and does not go around it: it is the site owner's choice. What helps:

- Many sites offer an address meant for embedding (an "embed" or "widget" link). Use that one.
- For a stream or a picture, use the **Audio stream** or **Image** widget with the address of the stream or picture
  itself.

The site must be reachable **from the computer of the viewer**, not from the computer of OpenXClient: a page of your
own network shows only where that network is reached.

### What the site learns

As with any page you open, the site sees the address your visit comes from (mostly the public address of your
company's network), the browser and its language, and the time; with its own cookies it may recognise the browser
again. It does not learn which view, which OpenXClient or which user showed it.
