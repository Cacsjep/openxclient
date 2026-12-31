---
title: Alarms
description: The alarms of XProtect in the Viewing mode of OpenXClient. The list, the number of new alarms, an alarm and its cameras, acknowledge, put on hold, close, assign, change the priority and comment, and the alarm statistics.
---

The alarms of XProtect are in the Viewing mode. A strip at the bottom of the side names the newest new alarm (its
name and source) and the number of new alarms you may see, in the colour of the highest priority among them (High red,
Medium orange, Low grey). With none it says **Alarms** alone.

A press on the strip, **Enter** or **Space** on it, or **Alt+A** anywhere in the Viewing mode slides the list of alarms
up over the cameras. A press on its head, **Esc** or **Alt+A** again lets it down. The browser remembers whether it was
open. When the side is folded away, the tab at the left edge shows the bell and the number while there are new alarms.

Milestone decides which alarms you see and what you may do with them: OpenXClient asks with your own login.
Alarms need the Alarm Manager in the licence of XProtect. Without it, or without the permission of your role, the
list says "Milestone does not offer alarms here: …" or "Milestone does not allow you to see alarms."

## The list

The newest alarm comes first. Each row is one line: an icon for the state (a bell for **New**, a tick for
**In progress**, a pause sign for **On hold**, a ticked circle for **Closed**) in the colour of the priority (High red,
Medium orange, Low grey), the name of the alarm (bold while it is new) and its time. Point at a row to read its
priority, state and source.

![The alarms slid up over the side, beside four live cameras, with the number of new alarms](../../../assets/screens/alarms.png)

- **Search alarms…** finds alarms by name, message and source (**Ctrl+F** while the list is shown).
- The state beside it: **Open** (New, In progress and On hold together; the start), **New**, **In progress**,
  **On hold** or **Closed**. Closed alarms are shown only under **Closed**.

| | |
| --- | --- |
| Press an alarm | It is chosen. |
| **Ctrl** + press, **Shift** + press | Add an alarm to the choice, or take a range. **Esc** empties the choice. |
| Double press, **Enter** | The alarm opens. |
| Arrow keys, **Home**, **End**, **Space** | Move in the list and choose. |
| Right mouse button, or the menu key | **Acknowledge**, **Put on hold**, **Close…**, **Assign to me**, **Assign to…**, **Priority**, and **Open** for one alarm |

The menu offers what still fits the chosen alarms: an alarm that is in progress is not acknowledged again, a closed
one is not put on hold, assigned or given another priority. With several alarms chosen an action is done to each chosen alarm it fits, with one question; when
Milestone refuses some, the message says how many were not changed and why.

**Acknowledge all** and **Close all…** above the list do it to every alarm that is listed, as the state and the search are
set, after a question that says how many. Many alarms take a while: Milestone changes them one by one.

The list holds the newest 1000 alarms of a state. When Milestone has more, the list ends with "Only the newest alarms are
here.", the number on the strip ends with a plus sign, and the search and the two buttons reach the listed alarms only.

## An alarm

An alarm opens with a double press, **Enter**, **Open** in its menu or a press on the message of a new alarm. Its
dialog opens:

- **Its cameras play inside the dialog**: the cameras of the alarm and of its alarm definition that you may see, four
  at most. **Live** shows them live; **At the alarm** plays their recordings from the moment of the alarm, with
  pause and **From the alarm** to start again. A camera without a recording of that moment says so. The grid of the Viewing mode stays as it is. When a
  [user group](../../guide/user-groups/#ask-for-a-reason) of yours asks for one, a reason is asked first.
- **Open in the Archive** closes the dialog and opens the alarm's cameras in the Archive at the time of the alarm, to
  export or bookmark there. It takes the cameras you may play back, as many as are played at once; without one there is
  no button.
- **A dialog** shows its number, message, the instructions of its alarm definition where it has some, source, time, priority, state, who it is assigned to and
  its history (when, who, what changed, the comment), and the buttons **Acknowledge**, **Put on hold**,
  **Close…**, **Close and next…**, **Assign to me** and **Comment**. **Change…** beside the priority and **Assign to…** beside the
  person it is assigned to change these two. What is typed into **Comment** goes along with any of them. The
  dialog waits until Milestone has the change and then shows it.

![An alarm, live: its cameras, Open in the Archive, its facts, its history and the actions](../../../assets/screens/alarm-dialog.png)

**Close…** asks for a comment and, when Milestone keeps reasons for closing, the **Reason for closing**. An alarm
definition can make the reason or the comment necessary; the dialog says so before anything is sent.

**Close and next…** closes the alarm in the same way and then shows the next new alarm below it in the list, as the
state and the search are set. With none left the dialog closes and a message says so.

**Assign to…** lists the people whose role in Milestone may see the alarm, and **Nobody**. Administrators are in the list
when the alarm definition has **Assignable to administrators** switched on. With several alarms chosen it lists who may
see all of them. Members of a Windows group that is in a role are not listed: Milestone does not name them. When an
alarm is assigned to nobody, its history has an entry with the time and who did it, but Milestone does not write what was changed.

After a role was made in Milestone it can take about half an hour until its users can change alarms and are in this list.

The address names the alarm (`#viewing/alarm/<id>`): a link opens it for whoever may see it.

## Alarm statistics

The chart icon beside the search opens the tab **Alarm statistics** (also in the smart bar, **Ctrl+K**): the alarms of a
time range, closed ones too, by **Time**, **Cameras**, **Priority** and **State**. An alarm with several cameras counts
for each of them.

![Alarm statistics: the alarms of the last 7 days by time, cameras, priority and state](../../../assets/screens/alarm-stats.png)

- The range is today, the last 24 hours, 7, 30 or 365 days, or **From … to …** with a begin and an end of your own.
- A press on a bar shows its alarms in the list at the side, where you open, acknowledge or close them as always. The name of
  the bar stands above the list; a press on it, or on the bar again, brings back the list of before.
- **CSV** has a line per alarm (time, number, name, message, source, cameras, priority, state, who it is assigned to);
  **PDF** has the four charts on one page. The times of both are those of the computer OpenXClient runs on.

More than 20,000 alarms in a range are not counted: the newest ones are, and a sentence says so.

## New alarms

The list follows XProtect every 5 seconds while the Viewing mode is on the screen and the browser tab is in sight.
A new alarm shows a message "New alarm: <name> – <source>"; a press on it opens the alarm. Several at once are one
message ("3 new alarms") that shows the list. While an [alarm view](../alarm-views/) shows, there is no message: the
alarm comes onto the wall. The strip at the bottom of the side names the newest new alarm until it is
acknowledged, put on hold or closed.

With **Sound for a new alarm** in the [Client Settings](../views/#client-settings) two short quiet tones come with the
message, once for several alarms and once when OpenXClient is open in several windows of the browser. The setting is off
at first. A browser lets a page make sound only after something was pressed in it: press anywhere in the page after
loading it.

Alarms that were there when the page was opened are not announced.

## Alerts of Object watch

Lines with an eye instead of a bell are your own alerts of [Object watch](../object-tools/#object-watch). They are not
Milestone alarms: only you see them, in this browser. They can be acknowledged and closed, not assigned or put on hold.

## What is written down

Every change is an entry in Activity, also when Milestone refused it: "Alarm acknowledged", "Alarm put on hold",
"Alarm closed" (with the reason), "Alarm assigned" (to whom), "Alarm priority changed" (from which to which) and "Alarm commented", each with the number and name of the
alarm; "Alarm statistics downloaded" has the range and the number of alarms.

## Not built

Alarm definitions are made under [Rules and events](../../guide/rules-events/#alarm-definitions) in the
Configuration; priorities, states and reasons for closing are set up in the Management Client. Alarms are not
deleted, and there is no map of alarms.
