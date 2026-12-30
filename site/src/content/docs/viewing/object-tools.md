---
title: Object Tools
description: Object detection in the browser with a model you upload. Search recordings for people, cars and other objects, and watch live pictures for objects in an area, across a line or for how many there are.
---

**Object Tools** finds objects such as people and cars in the pictures of your cameras, with a model that an
administrator uploads. It has two parts:

- **Object search** looks through the [recordings](../archive/) of one camera and marks on the timeline where the objects
  were seen.
- **Object watch** looks at the [live picture](../live/) of a camera and alerts you or counts.

The model runs **in your browser**, on the computer you sit at: on its graphics card where the browser offers WebGPU,
else on its processor. No picture is sent anywhere else to be looked at. The cameras need no analytics of their own.
A [privacy mask](../live/#privacy-masks) is painted over a picture before the model sees it, a liftable mask too.

## Set it up

An administrator does this once, under **System > OpenXClient > Object Tools** in the Configuration.

1. In the card **Model**, press **Upload…** and choose a model file (`.onnx`, 128 MB at most).
2. The browser reads the file once. The card then shows its family (YOLOX or DETR), the size of its picture in pixels and
   how many kinds of object it knows. A file that cannot be used is removed again, and a message says why.
3. In the card **Use**, switch on **Object search in the Archive and Object watch on live cameras**.

![The page Object Tools: the card Model with the uploaded file, its family, picture size and kinds, and the card Use switched on](../../../assets/screens/object-tools.png)

**Replace…** puts another model in its place: the one in use goes on until your browser has read the new file, and the
switch stays as it is. The bin removes the model and switches Object Tools off. These changes are
written to Activity.

### Which model

No model comes with OpenXClient. It reads models of the **YOLOX** family and of the **DETR** family (D-FINE and
RT-DETR) in ONNX form.

The models of YOLOX can be downloaded from
[YOLOX models for Object Tools](https://github.com/Cacsjep/openxclient/releases/tag/models-yolox-1). The YOLOX project
states the Apache-2.0 licence, which allows commercial use:

| File | Size | Choose it when |
| --- | --- | --- |
| `yolox_tiny_batch.onnx` | 20 MB | in most cases: it is fast, and good for people and vehicles of ordinary size |
| `yolox_s_batch.onnx` | 36 MB | small or distant objects matter; a search takes about twice as long |
| `yolox_m_batch.onnx` | 101 MB | accuracy matters more than time; a search takes about four times as long |
| `yolox_nano_batch.onnx` | 3.6 MB | the computer has no usable graphics card |

These are the files of
[release 0.1.1rc0 of YOLOX](https://github.com/Megvii-BaseDetection/YOLOX/releases/tag/0.1.1rc0) with one change: a run
takes several pictures at once. The original files work too, but they take one picture a run, and a search with them is
much slower.

A small model is faster. A larger one usually finds more, above all small objects, and takes longer for each picture.
You are responsible for the licence of the file you upload. Every signed-in user's browser downloads it.

A model with 80 kinds is shown with the names of the COCO list (Person, Car, Dog, Backpack and so on). A model with
another number of kinds shows **Kind 1**, **Kind 2** and so on.

## Object search

Show **one camera** in the Archive, alone or enlarged with a double click, and press the **Object search** button left of
Play. You need *Playback* on the camera.

1. Show the time you are interested in on the timeline: that is what is searched, 7 days at most.
2. In **What to look for**, tick the kinds. **Person** is chosen at first, and your browser keeps your choice.
3. Set **The model is at least this sure**. A lower value finds more and is wrong more often.
4. If you want only one part of the picture, press **Draw an area** and click its corners on the picture. Press the first
   corner or **Enter** to finish; **Backspace** takes a corner back and **Esc** cancels.
5. **Only every other picture** makes the search faster.
6. The card says about how many pictures that is and how long it takes on this computer. Press the button
   **Search … to …**.

![The card Object search over the Archive of one camera: the kind Person, how sure the model has to be, Draw an area, Only every other picture and the button Search](../../../assets/screens/object-search-card.png)

The search reads the **key frames** of the recording, not every picture. A key frame often comes about once a second;
the camera decides that. **Something that is in the picture for less time than lies between two looked-at pictures can
be missed.** As an example: on one strong computer with a graphics card, a day of one Full HD camera took about 4
minutes, and about 2 with every other picture. Your computer, camera and model can be much slower.

While it runs:

- The finds appear on the timeline at once. The controls show the share done, how many were found, the time left and the
  pictures looked at a second.
- **✕** stops the search and keeps what was found. A second press removes the finds.
- Point at a find for a small picture, what was seen and how sure the model was. Press it to go there.
- **Previous find** and **Next find** beside Play go from one to the next.
- With **Bounding boxes in search results** in the [Client Settings](../views/#client-settings), what was seen is boxed
  on the picture that plays.

![The Archive after an Object search for people: the finds as a green bar on the timeline, two boxes with Person and how sure the model was on the picture, Previous find and Next find](../../../assets/screens/object-search.png)

The finds are not kept: they are gone when you leave the Archive. An Object search and a
[Metadata search](../archive/#metadata-search) share the timeline, so starting one ends the other. A search is written
to Activity as "Objects searched" with the camera and the time, and a [user group](../../guide/user-groups/#ask-for-a-reason)
that asks for a reason before playback asks for it here too.

## Object watch

In **Live**, a camera cell has an eye button beside the snapshot button. It switches a tool bar on over the picture. You
need to see the camera live.

| Button | What it does |
| --- | --- |
| **Select** | Choose a drawn area or line. Pull its corners to change it. |
| **Area** | Click the corners, up to 16. The first corner or **Enter** finishes, **Backspace** takes a corner back, **Esc** cancels. |
| **Line** | Click its two ends. An arrow marked **in** shows the direction that counts as in. To turn it round, draw the line from the other end. |
| **Remove** | Remove what is chosen and stop its watch. |
| **Boxes** | Show boxes round what the running watches of this camera see. Each box has a number that stays with the object while the model follows it, and a line behind it shows the way the object went in the last 5 seconds. A box is blue while the object is in an area, and amber for a second when a line has counted it. |
| **Show detections** | Try the model before you draw anything: it looks at the whole picture of this camera and shows a box round everything it finds. Nothing is counted and there are no alerts. With **Sure from** and **Speed** beside the bar you choose how sure the model has to be for a box and how often it looks. While it is on, the other buttons and your drawings are hidden; your watches go on. |

**Show detections** uses the computer as a watch does, the whole time it is on. A small dialog reminds you of that before it starts. Switch it off when you are done: while it
is on, the picture says **Showing detections** and the round eye button at the top right stays in the warning colour.
It ends by itself when you sign out or reload the page.

![A live camera with the tool bar of Object watch, a drawn area that is watched, blue boxes round the people in it, the card of the area and its alert in the alarm bar](../../../assets/screens/object-watch.png)

Each thing you draw has a card beside it: **Name** (such as "Gate" or "Yard"), **Looks for** (the kinds of object),
**Sure from** (how sure the model has to be), **Speed** and, for an area, **Used for**. Under them are the **State** and what was
counted. Press **Start** to watch. **Stop** ends the watch and keeps the drawing, and **Reset** sets its counters to zero. A press on an area, a line or its name opens the card again while
the tool bar is on.

### Three kinds of watch

- **Alert area** (**Used for**: **Alert**): an alert when a chosen object is there in two
  looks in a row. The next one comes only after the area was empty for 10 seconds.
- **Line**: counts what crosses it, **In** and **Out**. It gives no alerts.
- **Count** (**Used for**: **Count**): shows how many are in the area now and the most since the reset. With a number in
  **Alert from** it also alerts, by the same rule as an alert area: two looks in a row with that many, and again
  only after 10 seconds with fewer.

An object is in an area when the middle of the lower edge of its box is in it: for a person, where they stand.

### Speed

**Speed** is how often the model looks at the picture:

| Speed | Looks | Good for |
| --- | --- | --- |
| **Low** | 1 a second | An area: mostly enough. A line cannot have it. |
| **Middle** | 5 a second | A line, and whatever depends on how an object moves. |
| **High** | 10 a second | Fast movement across a line. |

An area starts with **Low**, a line with **Middle**. A higher speed uses more of the graphics card. When a camera has
several watches, the model looks at it as often as the fastest of them asks.

### While it runs

The picture shows the areas and lines with their counters, the boxes, and a note **Watching**. You can leave the camera
and work elsewhere in OpenXClient: another view, the Archive or the Configuration.

A round eye button at the top right shows how many watches there are. Its card lists them, one line each: the camera's
name with a mark for a line or an area, its alerts or counters, and buttons to reset the counters and to stop the watch.
The coloured edge of the name shows the state: green while the watch looks, orange when it needs attention. Hold the
pointer on a line to read the name of the watch, what it looks for and what is wrong. Press a line to open the camera.
**Stop all** stops them all.

**Details** shows whether the computer keeps up: the **looks a second** against what was wanted, how **old** a picture
is when the model gets it, the pictures **left out** because the model was busy, and how long one run of the model
takes. The foot says whether the graphics card or the processor is used and how busy it is. The button turns to the
warning colour when a watch needs attention.

### Alerts

An alert is a message such as "Person in Gate: *camera*" with the small picture and **Show**. It also stands in the
[alarm panel](../alarms/), among Milestone's alarms, with an eye where an alarm has its bell, and counts in the strip of
new alarms. With **Sound for a new alarm** in the Client Settings it sounds too.

Opening an alert shows the picture of the hit, the camera live and, where you may play it, **Open in the Archive** at
that moment. **Close** closes it, and **Close and next** goes on to the next new one. In the list, **Acknowledge** and
**Close** both close an alert.

## Limits of Object watch

**A watch is yours, in your browser. It is not an analytic of the video system.**

- It runs while the page is open and in sight and you are signed in. Closing the tab, signing out or a computer that
  sleeps ends the watching.
- While the tab is hidden or minimised, nothing is promised.
- A reload or your next sign-in in the same browser starts the watches again that were running.
- A watch that ends by itself (the graphics card stopped, the model could not be fetched, Object Tools were off) is
  tried again a few times over about 12 minutes. After that it says why it stopped.
- With two tabs open, only one of them runs the watches.
- Nobody else sees your watches or your alerts.
- **The alerts are not Milestone alarms.** They are not in Smart Client, on alarm views or in the alarm statistics, and
  no rule of Milestone reacts to them. Do not rely on them to guard something that needs to be guarded at all times.
- At most 8 watches run at once, and at most 20 drawn things are kept in a browser.
- The last 200 alerts are kept in the browser. Their small pictures are kept only until the page is loaded again.

## How sure to be of what it says

- What passes between two looks is missed.
- A wrong find of the model is a wrong find, alert or count. A camera's view, the light and the weather matter; try the
  model and the sureness on your own cameras.
- Line counting follows the lower middle of each object's box. In a crowd, or where objects hide one another, it can
  miscount.
- Objects that are only partly in the picture, at its edge, can be counted wrongly.

Other numbers are on [Limits and settings](../../help/limits/#object-tools).
