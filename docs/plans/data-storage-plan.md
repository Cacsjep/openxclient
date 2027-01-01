# Plan: data storage, charts and replay

State: decided with the owner on 2027-01-01. All steps of the order of building are built (the store and the
page "Data storage"; the reading route and the Chart widget with data points and system statistics; the time bar of a dashboard and data point
widgets at a moment, 4.5.10.f; overlays over recordings, 4.5.17; map tail, track and time, 4.5.13.f; in the guide: the rows of `datastore.rs`,
`api\datastore.rs`, `api\dashboards.rs`, `xstorage.js`, `chart.js`, `timebar.js` and `maptracks.js`, 2.4.3, 2.4.4, 4.5.10.d, 4.5.16.k). This file is
the plan of one feature and is deleted when the feature is built; what stays is in the guide (`docs\agents\`).

Left by step 1 for the steps that read:

- Every value is kept 30 days, the 5-minute points 366 days, the hourly ones until the limits; when the file is over
  its size the oldest days of all finenesses go together (a quarter of what it holds while that is under four days).
  Whether the values of every second should go before the rest: open. Measured 2027-01-01 on a copy with 186 numbers
  kept every second: about 5 KB a second (27 bytes a value, 430 MB a day), so 2 GB hold between four and five days
  of that; 2 % of one processor core in a debug build.
- "Stored" on the page counts the rows of every fineness, and is counted once a minute.
- The drawing of the statistics page and `chart.js` hold the same code twice: the page is not moved (owner).
- Thresholds of the gauge as lines in a chart are not built.
- A chart with bars asks as many values as a line does, so dense bars read as an area.

Left by steps 4 and 5:

- The history of the overlays follows the live right of a camera, not the playback right.
- Spans answered with `more: true` are not followed: a dash.
- The moment cannot be set from a chart by keyboard.

Left by step 6:

- A moving item with a camera shows the camera's picture of now while looking back.
- Positions are kept as raw values only, so tracks reach back 30 days; one that stands still is written again once a day.
- A gap in a track carries no time, so during a drag a marker stays at the last position before it until the moment rests.

Step 3 is built as "Chart only" (owner, 2027-01-01): system statistics in the Chart widget; the Statistics page is not
moved to the chart's drawing code.

## What is wanted

Data points keep their values over time. A dashboard draws them as charts, beside the system statistics. What shows a
data point (dashboard widgets, overlays on video, maps) can show it as it was at a past time: on a dashboard by a time
bar, in the Archive by the playback time. It is one feature and must not feel added on; fundamental changes are
welcome (owner).

## Decisions of the owner

1. **Where it is set.** One page "Data storage", a node of the tree under XRules beside Data points, Connectors and
   Sounds. Not a setting on each data point and not a node on a rule's canvas. The page is a table of the chosen data
   points and has one limit of size and one limit of time for the whole store.
2. **One Chart widget** for stored data points and for the system statistics: one reading route, one chart code.
3. **Time range.** Each chart has a default range in its settings. A dashboard has one time bar that all charts
   follow.
4. **Replay in the first version, everywhere**: overlays in the Archive, maps (tail and track of a position), and the
   other widgets of a dashboard.

## Proposed by the lead, not objected to

- "Keep" is a column of the table, per data point: on change, or every N seconds or minutes. Defaults by kind: a
  number every minute, a switch, a text and a position on change.
- Limits: 2 GB and one year, whichever is reached first; 200 stored data points at most; the fastest "every" is one
  second.
- Who may see a dashboard, an overlay or a map sees the history of what it shows. No new permission.
- A data point that is not stored: the chart or overlay says so in one sentence; an administrator gets a link to the
  page.
- No value at a time: an overlay shows a dash, a chart a gap, never a line drawn through.
- Left out: a query language, formulas between series, a database outside the product, overlays drawn into exported
  video.

## Parts

### 1. The store

- Built on what `statistics.rs` has (series, three finenesses, pruning by size, one reader), in a file of its own
  in the data folder so that its size is its own. Read 2.4, 2.9 and the row of `statistics.rs` first; extend that
  code, do not write a second engine (0.6).
- What is kept:
  - number: the raw values as "Keep" says, and points of 5 minutes and of an hour with least, most, average and last;
  - switch and text: from when to when, as outages are kept;
  - position: the track (time, latitude, longitude).
- Written from the hub of data points (`Points::changes`), never from a page. "Every N" writes the value that holds at
  that time; "on change" writes each change, at most one a second for a point.
- A value of a connector that is not current (`state` old) is kept as "not known" from then on, so that a chart shows
  a gap.
- Pruned by the two limits, oldest first; the page says how full the store is and how much each point takes.
- A deleted data point: its history goes with it. A point taken out of the table: asked whether its history is kept
  until the limits remove it or deleted at once.
- Backup and restore: decide whether the store is in the backup (the statistics are the precedent).

### 2. The reading route

- One route for a page: these series, from A to B, at most N values each. The service chooses the fineness. A series is
  a stored data point or a series of the statistics.
- "The value at T" for many points at once: the last value at or before T, or "not known".
- Upper ends for every list; who asks is checked against what they may see (the dashboard, overlay or map that names
  the point), as the routes of values are today. Answer 0.7.1 for the route.

### 3. The page "Data storage"

- Table: data point, kind, Keep, stored so far, oldest value. "Add data points..." with the one picker, many at once.
  The limits and the fill above the table. Administrators only.
- In the tables of data points a mark on a stored point that leads to this page; nothing is set there.
- `PAGES` of `src\api\find.rs` gets the page.

### 4. The Chart widget

- One or many series, chosen in a picker with two groups: stored data points, system statistics.
- Looks: line, step, area, bars, and a band of states for a switch or a text. The unit decides the axis; a second axis
  where the units differ. The colour ranges of the gauge are reused as lines of thresholds.
- A default range (last hour, day, week, 30 days, a year). Drag to zoom. A tip with the values at the pointer.
- Colours and marks by the rules of the page (4.5.1, 4.5.2); dark and light; a long name, an empty and a failed state.
- The charts of the statistics page move to the same drawing code in a step of their own (moving and changing apart).

### 5. The time bar of a dashboard

- One bar in the Viewing mode: the range, a moment, "Back to live". All charts take the range; gauge, lamp, number and
  text show the value at the moment. Widgets that have no history (buttons, alarms, inputs and outputs, pictures) say
  nothing or stay live: decide and say it in the docs.

### 6. Overlays in the Archive

- An overlay over archive video asks for the value at the playback time and follows it while it plays, with one
  reading for all overlays of the tab and a pace that does not load the service (read a stretch ahead, not each
  frame).
- Live stays as it is.

### 7. Maps

- A position shows a tail (its length a setting of the item). With a time, the item stands where it was and moves
  along its track.
- Where a map gets its time from: its own time bar, as a dashboard has. Fixed badges of numbers and switches follow it
  too.

## Order of building (released together)

1. The store and its tests; the page "Data storage".
2. The reading route; the Chart widget with data points.
3. System statistics in the chart; the statistics page on the same drawing code.
4. The time bar; the other widgets at a moment.
5. Overlays in the Archive.
6. Map tail, track and time.
7. Docs of the site, the guide, the feature list, one line in the changelog.

## To measure or decide while building

- What a stored value costs on disk, and so what 2 GB hold; the write load of 200 points at one second.
- How the statistics' series are named for a person in the picker.
- Whether a rule may ask the store ("average of the last 10 minutes"): later, not in this feature.
- CSV export of a series: small, decide at the end.
