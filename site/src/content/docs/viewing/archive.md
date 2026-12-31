---
title: Archive
description: Recordings in the Viewing mode of OpenXClient. The timeline, the control row, speeds, the keyboard, and what playback needs.
---

**Archive** plays the recordings of the cameras that are shown, all on one clock. Switch with **Live | Archive**
at the bottom edge or with the key **L**. In Archive the switch stays in the middle of the control row.

![Archive with a timeline row per camera and a marked span](../../../assets/screens/archive.png)

You need *Playback* on a camera in Milestone. For the timeline and for previous / next recording you also need
*Read sequences*; without it the pictures are played and the row of the camera on the timeline stays empty.

## The timeline

Every camera that is played has a thin row of its own, in the order of the cells: a bar where it has
**recordings** in blue, red where the recording has **motion**. A camera that records all the time is mostly blue;
one that records on motion is mostly red, with blue for the seconds before and after. The moment that is shown
stays in the middle, under a line through all rows with its time; the rows move under it. A row ends at the
present, and the scale of the time stands beneath the rows. A thin line through the middle of a row shows where there is
recorded **sound** of the camera's [microphone](../live/#sound).

Up to eight cameras have their names to the left of their rows. With more, the rows are thinner and have no
names: the row under the pointer says its camera. No camera is selected at first. Press a picture to select its camera: the rows of the others are dimmed. A second press takes the selection away. With none selected, the buttons for one camera act on the one selected last, or on the first. On a stripe the pointer says "Motion", on the thin line "Sound". While one camera is
enlarged, the timeline shows the row of that camera alone.

| | |
| --- | --- |
| Drag the rows | Move through time |
| Press a place on the rows | Go there |
| Double press on a recording of the selected camera | Go to its start |
| Mouse wheel | Zoom, from 10 minutes to 7 days across the rows |
| Shift + wheel | Move through time |
| Press a bookmark | Open it: change it or delete it |
| Press an evidence lock | Open it: edit or lift it |

The mouse wheel on a picture is the [digital zoom](../live/#digital-zoom), as in Live; a zoom stays when you
switch between Live and Archive.

Where your role lets you play back none of your cameras, there is no Archive: the switch at the bottom edge is left out.

## Bookmarks

A **bookmark** marks a moment of a camera's recordings, with a header and a description, as in Milestone's own
clients: a yellow round badge with a bookmark in it on the camera's row at its moment, and a thin yellow line along the time it spans. The
pointer on it shows its header, time, description and who made it. Bookmarks set by a rule show the same way.

![Bookmarks and an evidence lock as badges on the rows of the Archive timeline](../../../assets/screens/bookmarks.png)

**Add a bookmark here** (the bookmark button, or **B**) adds one to the selected camera at the time shown: from 10
seconds before to 30 seconds after, which you can change before it is added. A press on the icon opens a
bookmark to change its header, description and times, or to delete it.

**Search bookmarks…** (the bookmark with a magnifier, left of it) lists the bookmarks of the cameras shown, newest first.
Type a word of the header, the description or the user, choose one camera or a period up to a year, and press a bookmark
to go there. At most 1000 bookmarks are read at once; **Read older bookmarks** reads the ones before them.

**Copy link** in the dialog of a bookmark copies a link that opens its camera in the Archive at its moment. When you see it in a
view that has the camera, **Copy link with this view** opens the view instead, with the camera selected. Whoever opens the link signs in and needs
the right to read the bookmarks of that camera: without it the page says only that the bookmark is gone or not theirs to
see, and neither the camera nor the time is in the link. Playing the recordings needs that right too. When the view is not theirs, no longer has the
camera, or has too many cameras to play it, the camera is shown alone. The buttons need a page served over HTTPS.

What you see and do follows the four bookmark rights of your role on the camera in Milestone (read, create, edit,
delete): without them the icons, the button or the buttons of the dialog are not there. Every bookmark added,
changed or deleted is in Activity.

![The bookmarks of the cameras shown, with a search, the camera and the period](../../../assets/screens/bookmark-search.png)

## Metadata search

Cameras with analytics recognise people, vehicles or faces and send that as metadata. The button with the person and the
magnifier, left of Play, searches it. What it finds is drawn as green bars on the rows of the timeline.

![The Archive after a search for people: green bars on the timeline and the card of one find](../../../assets/screens/metadata-search.png)

1. Show the time you are interested in on the timeline: that is what is searched, 7 days at most.
2. Press the button and choose **People**, **Vehicles** or **Faces**, and how sure the camera has to be at least. For
   vehicles there are the licence plate, type and colour; **Add filter** has [more](#more-filters), such as colours of the clothing.
3. Press **Search**. The finds appear while it searches, the newest first. **✕** beside the button stops the search, and
   takes it away when it is done.

- Point at a bar for a small picture and what the camera said. Press it to go there.
- **Previous find** and **Next find** beside Play go from one to the next.
- Other kinds, colours or another sureness show at once, without a new search.
- Where it was searched, recordings and motion are gray. Move the timeline and **Search here too** searches the rest.

A camera can be searched when it has a metadata device in Milestone that is enabled and recorded, and when you may play
it. The card says which cameras of the view cannot be searched, and why. A camera that sends objects without saying
what they are finds nothing. For a camera with a [privacy mask](../live/#privacy-masks) there is no small picture.

**Bounding boxes in the Archive** in the [Client Settings](../views/#client-settings), or **Show bounding boxes** in the
[smart bar](../../start/smart-bar/), draws boxes on the pictures round what the cameras recognised, with or without a search: green with a name for people, vehicles and faces, thin and white for everything else. While a search
is shown, only what fits it is green. Boxes are not in snapshots or exports, and not drawn over a privacy mask.

**Bounding boxes in search results**, on unless you switch it off in the Client Settings, boxes what fits the search shown
with the other setting off: only that, nothing else. A find you go to is boxed at once. Rest the pointer on a box to see what
is in it, enlarged: first from the picture shown, then, when it has come, cut from the picture as large as the camera recorded
it, with its size in pixels; it is the picture of the moment the card opened. For a camera with a privacy mask the card stays
with the picture shown.

You can run two searches at once, each for 10 minutes at most. Of one camera 5000 finds are shown; when there are more, the page
says so: search a shorter time. A search is written to Activity as "Metadata searched"
with the cameras and the time.

### More filters

![The card Metadata search with Vehicles chosen: licence plate, vehicle type, colour and Add filter](../../../assets/screens/metadata-search-card.png)

The card shows only the filters used most. **Add filter** adds others, and **✕** beside one removes it. Cameras differ in what they
say of what they recognise: a filter your cameras send nothing for finds nothing. After a search, the filters
that nothing found so far has are gray in the list; you can still add them, as a camera may send it at another time.

| | At first | With **Add filter** |
| --- | --- | --- |
| People | | Colours of the upper and lower clothing, age, height, gender, face seen, hair, beard, mustache, sideburns, glasses, hat, helmet, mask, clothing (sleeves, style, pattern), shoes, gloves, scarf, bag, and the colours of these |
| Faces | | Age, gender, hair, beard, mustache, sideburns, glasses, hat, helmet, mask |
| Vehicles | Licence plate, vehicle type, colour | Brand, model, speed in km/h, country, issuer and kind of the plate |
| Locations | A latitude and longitude, and how far round it | |

People, faces and vehicles can be filtered by location too, where a camera sends their position.

- A find has to fit every filter you set; of several values in one filter, one is enough. What a camera did not say of a
  find, it has not: with **Gender** set, people without a gender are left out.
- A licence plate, brand or model is found by a part of it; spaces and dashes do not matter. All readings of a plate count.
- **Locations** beside the kinds is where a camera itself was, for cameras that move and send it, or something with a
  position and no kind.

These are the fields of Milestone's own metadata search. How well they work is up to the camera that sends them.

## Object search

Where an administrator has set up [Object Tools](../object-tools/), the **Object search** button looks through the
recordings of one camera for people, cars and other objects with a model that runs in your browser. It needs no
analytics on the camera. See [Object search](../object-tools/#object-search).

## Evidence locks

An **evidence lock** keeps recordings of one or more cameras from being deleted when their retention time is over, as
in Milestone's own clients: an orange round badge with a lock in it on each locked camera's row at its begin, and a thin orange line along the
time it spans. The pointer on it shows its header, time, how long it is kept and who set it.

![The evidence locks of the cameras played, newest first](../../../assets/screens/locks.png)

**Lock evidence…** (the lock button) locks recordings of the selected camera: the span between the two export marks
(with one mark only, a minute after the start or before the end), else from a minute before the time shown to a minute after. In the dialog you can tick the other
cameras shown, change the times (at most 31 days), and keep it until it is lifted or until a day you choose. A
press on the lock badge opens the lock; **Lift**, pressed twice, takes it away.

While the cameras played have evidence locks, a button with a lock and their number stands among the controls,
whenever the locks are. A press opens them as a list, newest first, each with header, time and cameras (how long it is kept and who set it
under the pointer), and a search when there are more than eight; at most 200 are listed. Choosing one goes to its begin, with a cell of its camera chosen.

What you see and do follows the evidence lock rights of your role on the camera in Milestone (read, create and
extend, delete and reduce), and Milestone applies the evidence lock profile of your role. A lock is lifted only by who
may do that on every camera it holds. Every lock set, changed or lifted is in Activity.

**Edit** on an open lock changes its header, its description, From, To and how long it is kept; its cameras stay. It
needs the right to create and extend evidence locks on every camera of the lock. When Milestone refuses, for example
a shortening your role may not make, its message is shown. A lock that spans more than 31 days cannot be changed here.

## Recordings from the camera

Some cameras keep recordings on their own storage, for example a memory card that goes on recording while the
connection to the recording server is down. **Retrieve from camera…** (the button with an arrow into a tray) has the
recording server fetch the recordings of a span from the selected camera: the span between the two export marks
(with one mark only, a minute after the start or before the end), else from a minute before the time shown to a minute
after. You can change the times in the dialog, and tick the other cameras of the view as for an export: each gets its own
retrieval. At most 24 hours and 16 cameras are retrieved at once.

The recording server fetches them while you go on: the round button of the tasks in the corner, whose list can also
**Stop…** it, shows the retrieval while
Milestone works on it, and the timeline shows the recordings when they are there. A camera that was refused is named with why; how each ended is in
Activity, for administrators.

The button is there where your role has **Retrieve remote recordings** on the camera, and greyed while every camera
shown is offline. A camera that is offline is greyed in the dialog: nothing can be fetched from it then. Whether the camera has recordings
for the span is for the camera to say: the recording server fetches what is there.

## The control row

The **date and time** shown stand in the middle of the timeline. Press them to open a calendar: a day takes you there at
the same time of day, and a time can be typed below it, in the order of your browser's language on a 24-hour clock.

Under it:

- **Play** / **Pause**, with the **speed** as an arc round it: ¼×, ½×, 1×, 2×, 4×, 8×, 16×, 32×. Press or drag on the
  arc, or turn the mouse wheel over it. The number below it, or the right mouse button, goes back to 1×.
- A **jump button** on each side, back and on. It does the jump you used last and names it, for example **10 min**.
  The small arrow beside it lists them all: one picture, 10 seconds, 1 minute, 10 minutes, 1 hour, 1 day, the
  previous or next recording and the previous or next bookmark, in the camera or in the view. The one you choose is done at once, and is on both buttons from then on.
- The list on the left also has **Play backwards** and **The first recording**, the one on the right **The newest
  recordings**. While it plays backwards the number has a minus; a press on Play pauses.

On the left:

- **Search bookmarks…**, **Add a bookmark here**, the evidence locks with their number, **Lock evidence…**.

On the right: **Retrieve from camera…**, the two marks and the export button (a save icon) for an
[export](../export/), and the list of your exports.

The switch **Live | Archive** is below. In a narrow window the buttons of both sides stand below Play.

Faster than 4×, backwards and while you drag the timeline, only key frames are shown: the picture then moves in
steps of about a second.

A gap in the recordings is skipped, also by a jump: where no camera shown has a recording it goes on to the next
one, or back to the end of the one before. At the newest recording, **Next recording** says "There is no later
recording."

**Next bookmark in camera** and **Previous bookmark in camera** go to the nearest bookmark of the selected camera (with
none selected: the last one that was, at first the first camera). **In view** they go to the nearest bookmark of all
cameras on the timeline, and select the camera it belongs to. Bookmarks are looked for at most a year away. Where your role does not let you see
bookmarks, a message says so.

## Time-lapse

A **time-lapse** is a video of a long span with one picture every so often. Show one camera in the Archive, alone or enlarged with a double click, and press the
**Time-lapse** button (right of Play); it is there when you have the *Export* permission for the camera.

![The dialog Time-lapse: span, mode, a picture every 10 seconds, output fps and the number of pictures](../../../assets/screens/time-lapse.png)

- **Span**: the last 24 hours, 2 days, week or 4 weeks, or your own **From** and **To**, 31 days at most.
- **Mode**: **Continuous** takes pictures from the whole recording, one every 5 seconds up to one a day.
  **Event-based** takes them from events only, one every second up to every minute, and 5, 10 or 20 at most per event.
- **Only between** two times of the day, for example working hours, on the clock of the computer OpenXClient runs on. An end before the start goes over midnight.
- **Output fps**: how many pictures a second the video shows, 5, 10 or 25, in both modes. The video is an MP4.

The dialog says how many pictures that makes and how long they play. With more than 10,000, choose a longer interval or a
shorter span. When a [user group](../../guide/user-groups/#ask-for-a-reason) of yours asks for one, write the **Reason**.

Press **Prepare**. The service writes the video, which the dialog shows with a progress bar; then you can watch it there
and **Download** it (a ZIP, see [The files](../export/#the-files)). Where your browser cannot play the camera's video
(H.265 in some browsers), download it and use a video player. **New** goes back to the choices.

![The prepared time-lapse played in the dialog, with its size, New and Download](../../../assets/screens/time-lapse-ready.png)

**The time-lapse is not kept.** Closing the dialog or pressing **New** removes it from the service, also while it is
being written, and you can have one at a time. A download that has begun is finished.

## Keyboard

| Key | |
| --- | --- |
| **L** | Live or Archive |
| **Space** | Play or pause |
| **←** / **→** | One picture back or on |
| **Shift + ←** / **→** | 10 seconds back or on |
| **Ctrl + ←** / **→** | Previous or next recording |
| **+** / **−** | Faster or slower |
| **Home** / **End** | The first recording, or the newest |
| **I** / **O** | Start and end of an export span |
| **B** | Add a bookmark here |
| **Enter** / **Esc** | Enlarge a cell, back to the grid; with a [zoomed picture](../live/#digital-zoom) **Esc** first shows the whole picture |
| **Ctrl+F** | Search in the tree |
| **Ctrl+K** | The [smart bar](../../start/smart-bar/); its command **Go to a time…** jumps to a date and time |

## How many cameras

Recordings are played for 16 cameras at once (an administrator can set 1 to 64, see
[Limits](../../help/limits/#video)). A view with more cells plays the first ones; the others say "Not played:
recordings are played for N cameras at once, and this view has M."

The service plays recordings for 16 sessions at once and 4 per person. A session is one browser tab in Archive, or one
camera that [plays its recordings in Live](../live/#one-camera-back-in-time).

## What is written down

Opening Archive and what was watched are written to Activity with your name: "Archive opened" and, when you
leave, "Archive viewed" with camera and span.

A [user group](../../guide/user-groups/#ask-for-a-reason) can ask its members for a reason before Archive opens:
"Why do you open the recordings?". **Cancel** stays in Live; the reason is written into "Archive opened".

## What you may play

A [time limit for playback](../../guide/roles/#time-limits-for-playback) that your role has in Milestone (for example
"the last 24 hours only") holds here too: outside it the cell says "Your role in Milestone does not allow you to play
this time." The timeline still shows that something was recorded.

Cameras with a [privacy mask](../live/#privacy-masks) are played with the mask painted over them; a liftable mask
can be lifted as in Live.
