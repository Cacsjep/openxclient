---
title: XVideo-Wall
description: Show cameras or a view in the Viewing mode of chosen users when an event comes.
---

**XVideo-Wall** is the last kind under **Rules and events** in the tree. Its entries are OpenXClient's own: only
administrators see, make, change and delete them. An entry says: **when** this event comes, show **who** these users
**what** for **how long**. Everybody it names who has OpenXClient open in a browser follows it, on every screen
where they are signed in.

An entry has no conditions of its own. To show something only at night, or only for some cameras, make a
[rule](../rules-events/#rules) with those conditions that triggers a
[user-defined event](../rules-events/#user-defined-events), and let the entry wait for that event.

## The list and the page

The list shows each entry as one strip: its name, **When** (the event and its sources), **Who**, **Shows** and
**For**. A press opens the entry's page, which shows the same four parts as blocks; a block opens the wizard at its
step, and **Save** at its end writes the entry. **Show now** shows the entry to its users at once, without its event,
to try it. **Delete** asks first.

![The list of XVideo-Wall entries: When, Who, Shows and For](../../../assets/screens/video-wall.png)

![The page of an XVideo-Wall entry with its four blocks, Show now and Delete](../../../assets/screens/video-wall-entry.png)

## A new entry

**New XVideo-Wall entry** opens a wizard:

1. **Entry**: the name, and whether it is switched on.
2. **When**: the event, chosen as the event of a rule is (a folder per event group), and its sources. No source
   means any source.
3. **Who**: users and [user groups](../user-groups/). The members of a user group are the ones it has when the
   event comes.
4. **Shows**: **Cameras** (up to 16; with **Into cell** they go into that cell of the grid the user sees, and the
   cells after it; a grid with too few cells grows), a **View**, **Nothing** (an empty grid), or **What showed before**
   (the wall's tab goes). A view of XProtect that is made anew by a change or moved to another folder stays the one the
   entry shows. An entry that showed one of OpenXClient's own views of an earlier version says "A view that is gone"
   until you choose what it shows.
5. **For**: how many seconds it stays (5 seconds to a day). Without a number it stays until something else is shown.

## What the users see

What an entry shows comes into a tab of its own, **XVideo-Wall** with the entry's name, beside the tabs of the
[Viewing mode](../../viewing/views/). The pictures are those the user may see: a camera the user may not see stays an
empty cell that says so, and so does a view the user may not see.

- In **Live**, with no dialog open, the wall's tab is shown at once.
- In the **Archive**, with a dialog open, or in the **Configuration**, the tab is added and a short message says
  so; what the user does is not taken over. In the Configuration the tab appears when the Viewing mode opens within
  the entry's time.
- When its time is over, the tab goes and the tab shown before comes back. The same event again starts the time
  anew.
- A sequence through the tabs waits while the wall's tab shows.

The same entry is shown at most once in two seconds.

## Activity and the log

Making, changing and deleting an entry and **Show now** are written to [Activity](../activity-log/). Each time an
entry is shown because of its event is a line of the service's log, with the event, its source and how many pages
were told.

The service listens to Milestone's events with its service account, and only while an entry is switched on and one
of its users has the Viewing mode open.
