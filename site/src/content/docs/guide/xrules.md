---
title: XRules
description: Build your own rules from events, time, logic and actions on a canvas and watch them work.
---

**XRules** is a folder under **Rules and events** in the tree. It is OpenXClient's own rule engine: rules of boxes joined by
wires, run by the service. Only administrators see and use it. It is not Milestone's [rules](../rules-events/#rules),
which stay as they are.

## The page

The folder holds **Data points** and your rules; a rule that is off is dimmed. Press a rule to see its canvas, with one
sentence above it that reads the rule back. At the right are the settings of the node you press. Below are the events
that come in from Milestone and the runs of the rules; drag the line between to give one of the two more room.

**New rule** (in the menu of the folder, under **More** in the toolbar, or on the start page) starts with one "Event" node. **Add** puts another node on the canvas, and dragging from the dot of a
node into empty space offers what may follow it. **Tidy up**, **Undo** and **Redo** work on the canvas. A change is
kept with **Save** (Ctrl+S); the switch **On** of a stored rule is written at once. A rule that is off may have things
not chosen yet; switching it on says what is missing.

## Events and conditions

A wire carries one of two things:

- An **event** is a moment: something happened. It runs down the wire, from top to bottom.
- A **state** is true or false for as long as it lasts. Only **Only if** takes a state.

A rule reads from top to bottom: what starts it is at the top, what it does at the bottom.

Events and actions are the rounded boxes. **Once in**, **Wait** and **Only if** sit on the wire as small labels, so a
simple rule reads as one column: "Motion started", "once in 30 s", "only if 22:00 to 06:00", "Add a bookmark". Point at a
wire and press **+** to put a node into it.

A condition stands inside its **only if**. Press the "only if" to see its conditions to the right of it: press one to set it,
remove it with its cross, or add one with **+ condition**. A state that several **only if** use, or none yet, is shown by
itself with a thin blue wire.

A rule that was arranged from left to right is shown as it was left; **Tidy up** arranges it from top to bottom.

## The nodes

Events:

- **Event**: an event of Milestone, of chosen sources or of any.
- **Time**: every so many minutes, or at a time of day on chosen days.

States:

- **Schedule**: true between two times of day, on chosen days. One that passes midnight belongs to the day it begins on.
- **Compare**: true while a [data point](#data-points) is above, below, equal to, at least or at most a number, is on or
  off, or is exactly a text.

Logic:

- **All within**: goes on when every wired event has come within the time.
- **Any of**: goes on at each of the wired events.
- **In order**: goes on when the wired events come one after the other, from the left input to the right, within the time.
- **Once in**: lets one event through and then none for the time.
- **Wait**: passes an event on after the time.
- **Only if**: lets an event through while every wired condition is true.

Actions:

- **Show on the XVideo-Wall**: cameras, a view or nothing for chosen users and user groups, see
  [XVideo-Wall](../video-wall/).
- **Add a bookmark**: on a camera, from some seconds before to some seconds after.
- **Trigger event**: a [user-defined event](../rules-events/#user-defined-events).
- **Set an output**: on or off.
- **Data point**: counts a number up or down or sets it, switches an on/off data point on, off or over, or sets a text.

The actions are carried out with the service account.

## Watch a rule work

The chosen rule shows its state on the nodes: which inputs have been seen, how long a node still blocks or waits,
whether a condition is true, and the last result of each action. The nodes a run passed light up for a moment.

The events that come in are listed below, newest first. **Pause** holds the list, and **Use in a rule** adds an
"Event" node for that event and source to the chosen rule. The list is not stored.

## Test

**Test** in the toolbar acts as if an "Event" or "Time" node had fired. Without carrying out the actions it shows
what would happen now and changes nothing. With them it acts at Milestone, so it asks first, as does **Run now** on an
action node, which carries out that one action. Both use the stored rule, so save first. What came of it is a line of
the run log.

## The run log

Each run that reached an action, or that a node stopped, is a line with its outcome. Press it to see it on the
canvas: the way it took, why it stopped and what each action said. **Back to live** returns. A run from before the
rule was last saved may not match what is on the canvas, and the page says so. The newest 2000 lines are kept.

## Data points

**Data points**, the first entry of the folder, are values the service keeps. A data point is a **number** (with a unit if
you like), **on or off**, or a **text** of one line with up to 200 characters. Which of the three is chosen when it is made
and cannot be changed. Rules change and compare them, and you can set a value by hand: a number with **Set value…**, the
others in their row. A data point that a rule uses cannot be deleted. You can also show one on a
[dashboard](../../viewing/dashboards/) or a [map](../../viewing/maps/), where whoever sees it sees the live value;
deleting it says where it was shown.

## Limits

- 200 rules, 40 nodes in a rule, 500 data points.
- A rule that reaches its actions more than 60 times in a minute pauses for a minute.
- What a rule remembers, such as an event that is waiting, is forgotten when the rule is saved and when the service
  restarts.
- 30 changes and 30 tests and runs by hand a minute for each person.

Making, changing, deleting and testing a rule and running an action are written to [Activity](../activity-log/).
