---
title: Dashboards
description: Widgets instead of a camera in OpenXClient. Buttons, a clock, alarms, states, inputs and outputs, data points, charts and a picture; looking back; who makes and sees them, how they go into a view, and why there is no web page.
---

A **dashboard** shows widgets instead of a camera: buttons, a clock with a note, the open alarms, the state of the
recording servers or cameras, the state of inputs and outputs, a picture, a data point and a chart. It fills
the whole tab or cell it is shown in, and the widgets keep their places inside it. The editor shows it 16:9.

Dashboards are OpenXClient's own. Members of the Administrators role in Milestone make them and choose the roles whose
members see each one; administrators see them all.

## Making one

1. In the Configuration, choose **Visuals** on the rail and open **Dashboards**.
2. Press **New dashboard** and give it a name. Its page opens.
3. Under **Who sees it** press **Choose roles…** to tick the roles whose members see it. With
   no role ticked, only administrators see it.
4. **Add widget** puts the chosen widget into the first free place. When there is none, a message asks you to make
   room first.
5. Drag a widget to move it, drag its corner to size it; with the keyboard, the arrow keys move it, Shift with the
   arrow keys sizes it, Delete removes it. Widgets snap to a grid and never lie over each other.
6. Set the chosen widget on the right, then press **Save**.

![The page of a dashboard: name, who sees it, Add widget and the editor with its widgets](../../../assets/screens/dashboard-editor.png)

In the list and in the tree, **Rename…** (F2), **Copy…** and **Delete…** (Delete) are in the menu of a dashboard.
When two administrators change one dashboard at the same time, the second save is refused: open the dashboard again
to see it as it is now, and make the change there.

## Seeing one

In the Viewing mode, the tree lists the ones shared with you under **Visuals**. A press opens one in a tab of
its own; the smart bar finds them too, and a link `#viewing/dashboard/<id>` opens one.

![A dashboard in a tab of its own: gauges, charts of the last hour, lamps, numbers and bars of data points, a clock, a picture, the state of the recording servers and the open alarms](../../../assets/screens/dashboard.png)

To put one into a view, drag it from the tree onto a cell of a view you may change. The view is saved at once, and the
cell shows the dashboard from then on: a change to the dashboard shows in every view that has it. Who sees the view but
not the dashboard sees "This dashboard is not shared with you." in the cell; a deleted dashboard leaves "This dashboard
is gone.". **Take the dashboard out** is in the menu of its cell; administrators also find **Change the dashboard…** there.

## Widgets

| Widget | What it shows or does |
| --- | --- |
| **Button** | Triggers a user-defined event, or activates, deactivates or triggers an output. It may ask a question first. It works with the login of whoever presses it: who may not trigger the event or switch the output gets Milestone's refusal. Every press is in Activity. |
| **Clock and text** | The time (small, medium or large), the date if wanted, and a line of text. A button's text has the same three sizes. |
| **Alarms** | The open alarms the viewer may see, highest priority first. A press opens the alarm. |
| **State** | The recording servers (connected or not), or the cameras (online, offline, recording). |
| **Inputs and outputs** | Up to 20 inputs and outputs you choose, each a tile with its icon, its name and **Active**, **Inactive** or **Not available** (switched off, no connection to its hardware, not licensed, or its recording server does not answer; the reason is in the tip). Read from the recording servers every 15 seconds. A viewer sees only the inputs and outputs Milestone lets them read. |
| **Data point** | The live value of a [data point](../../guide/xrules/#data-points) with your label or its name under it, in the look you choose, see below. Whoever sees the dashboard sees the value, read every 5 seconds. A deleted data point leaves "This data point is gone.". |
| **Chart** | [Stored data points](../../guide/data-storage/) and system statistics over time, see [Charts](#charts). |
| **Image** | A picture you upload (a floor plan, a logo, a notice), kept with the dashboard and shown without any other site; or a picture from an address, loaded again every few seconds to every hour, for example a weather radar. An uploaded picture is made smaller in the browser first. |

The editor shows every widget as it will look.

## The looks of a data point

Choose the data point, then its **Look**. What is offered depends on the kind of the data point.

| Kind | Look | What you set |
| --- | --- | --- |
| Number | **Number**: large, with its unit. | 0 to 3 decimals. |
| Number | **Gauge**: a thin ring in the colours of its ranges with a pointer at the value and the number in the middle. **Bar**: the name and the number, and under them a thin line in the colours of its ranges with a mark at the value. | Decimals, the start and end of the scale (0 to 100 at first) and up to four colour ranges, each from a number on. A value beyond the scale stops at its end. |
| On or off | **Lamp**: a round lamp, dimmed while off. **Icon**: a drawing such as a door, a lock or a bell. | The colour (green, amber, red, blue or grey) and the word for on and for off, and the drawing. |
| Text | **Text**: the text. | |

## Charts

A chart shows 1 to 8 lines of [stored data points](../../guide/data-storage/) (numbers, on/off values and texts, no
positions) and of system statistics, together. In its settings choose them with **Add data points…** and
**Add statistics…**, then a **Look** (**Line**, **Steps**, **Area** or **Bars**), a **Time** (**Last hour**,
**Last day**, **Last week**, **Last 30 days** or **Last year**; the last day at first), a label, and **Show the legend**: untick it to leave the names of the lines off the widget; the tip at the pointer still names them.
Switches are drawn as a row each, green while the switch is on, with the name over the row.

- The statistics are the measures of the [Statistics page](../../guide/statistics/), chosen there as on that page: of all
  together as one line, or of chosen cameras, recording servers or storages as a line each. A thing that is switched off
  or gone has no line. Outages or the connection of a single thing are a band, on while it is offline or not connected.
- Who the dashboard is shared with sees the statistics its charts show, with the names of the cameras, recording servers
  and storages chosen, also those Milestone does not let them see. The Statistics page stays for administrators.
- Numbers are drawn in the chosen look, with a second axis on the right where the units differ. An on/off value or a
  text is a band of states under them.
- Point at the chart to read the values at that time. With the keyboard, focus it and use the left and right arrow keys.
- Turn the mouse wheel over the chart to zoom in and out at the pointer, or drag across it to zoom into that stretch.
  **Back to live** or a double click goes back.
- A gap is a time of which nothing is known. A data point that is not stored and has no values says so, with a link to
  **Data storage** for administrators.

## Looking back

A dashboard in a tab of its own with a chart or a data point has the button **Look back** in its corner; one in a cell
of a view has none. It opens a time bar under the dashboard.

- **1H**, **1D**, **1W**, **1M** and **1Y** set how long a time is shown, one day at first. The arrows beside the track
  go that time back or on.
- The handle is the **moment**. Drag it, press a place on the track, or use the arrow keys (with Shift a larger step),
  **Home** and **End**. A press in a chart puts the moment there.
- Charts show the time of the bar and mark the moment. A drag or the mouse wheel zooms a chart until **Zoom out**.
- Data points show the value that held at the moment, and a dash where nothing is stored.
- Buttons, clocks, alarms, states, inputs and outputs and images stay live and are dimmed.

**Back to live** or **Escape** in the bar leaves.

## Where a dashboard is kept

OpenXClient keeps the dashboards in its own database. A cell of a view at Milestone holds only which dashboard it shows.
The Smart Client does not know this kind of cell. What it shows there has not been tried yet.

![The page of the area Visuals: the dashboards, with whom each is shared and the views that show it](../../../assets/screens/visuals-area.png)

## Pictures of other sites

An image from an address is loaded **straight from the site, in the browser of whoever looks at the view**.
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

What helps instead: many sites offer a **picture** (a radar, a webcam, a chart), which the Image widget
shows. A page itself is opened in a browser tab of its own.
