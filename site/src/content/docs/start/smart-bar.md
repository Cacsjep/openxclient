---
title: Smart bar
description: The smart bar of OpenXClient. One field, opened with Ctrl+K in both modes, that finds cameras, views, maps, alarms, rules, pages and commands and goes there.
---

The smart bar is one field in the middle of the screen. Type a few letters of what you look for and press
**Enter**: OpenXClient goes there, into the Viewing mode for cameras, views and maps, into the Configuration for its
pages, switching the mode when it has to.

It opens in both modes:

- with **Ctrl+K**, also while you type in another field, or with the key you chose in the
  [Client Settings](#its-key),
- from the menu of the round button at the top right: **Smart bar (Ctrl+K)**.

The same key closes it again, and so do **Esc** and a press beside it.

![The smart bar over the Viewing mode with “stair” typed: the cameras it found, with their state and place](../../../assets/screens/smart-bar.png)

## Only one kind

The chips under the field (**Cameras**, **Groups**, **Views**, **Alarms**, **Configuration**,
**Users and roles**, **Commands**) show only that kind; a press on the chosen chip shows everything
again. With nothing typed a chip lists all of its kind, recent picks first. A chip is there only when
there is something of its kind.

The keys are at the foot of the bar.

## What it finds

| Kind | Where it goes |
| --- | --- |
| Cameras | The camera in the Viewing mode. A camera the Viewing mode does not show (switched off) opens its page in the Configuration. |
| Camera groups, **All cameras** | The group in the Viewing mode, up to 16 cameras |
| Views, dashboards, alarm views, maps | The view, or the [dashboard](../../viewing/dashboards/), [alarm view](../../viewing/alarm-views/) or map in a tab of its own, in the Viewing mode (all of them under the chip **Views**) |
| Alarms | The open alarms you may see; an alarm opens with its cameras ([Alarms](../../viewing/alarms/#an-alarm)) |
| Pages | Overview, servers, device groups, rules, alarm definitions, maps, tile servers, roles, users, logs, licences and the other pages of the tree of the Configuration |
| Rules, time profiles, notification profiles, user-defined, analytics and generic events, alarm definitions | Found by name, under a heading of their own; the page of that one in the Configuration (under the chip **Configuration**) |
| [XRules](../../guide/xrules/), data points and connectors | Found by name, under headings of their own, for administrators; the rule, data point or connector in the Configuration. A data point of a connector shows the connector's name. |
| Recording servers, hardware, failover and mobile servers | Their page in the Configuration |
| Users, roles, user groups, work schedules | Their page in the Configuration; a user group opens its dialog |
| Commands | See below |

You see only what OpenXClient shows you elsewhere: the cameras and views Milestone lets you see, and the pages
of the tree of the Configuration. Pages of OpenXClient itself (user groups, work schedules, Activity, Log, Reports,
General, Maps, Tile Servers, XRules) are there for administrators only. A map is found by who it is shared
with.

A camera says how it is as the trees do: by its icon, with the word (offline, not licensed, disabled or unknown) in
the tip of its row. The grey text after a name says where it is (recording server and hardware, the
folders of a group or view).

### Commands

| Command | |
| --- | --- |
| **Viewing**, **Configuration** | The other mode |
| **Archive**, **Live** | What the Viewing mode shows, as recordings or live |
| **Go to a time…** | What the Viewing mode shows, in Archive at the date and time you type |
| **Alarms** | The list of the alarms in the Viewing mode (**Alarms (Alt+A)** there) |
| **Alarm statistics** | The tab [Alarm statistics](../../viewing/alarms/#alarm-statistics) in the Viewing mode |
| **Sync views** | Views, folders, dashboards and maps read again [at once](../../viewing/views/#views), in the Viewing mode |
| **Client Settings** | The [Client Settings](../../viewing/views/#client-settings), in the Viewing mode |
| **Hide offline cameras in the Live tree**, **Show offline cameras in the Live tree**, **Show stream statistics**, **Hide stream statistics**, **Show bounding boxes**, **Hide bounding boxes**, **Show bounding boxes in search results**, **Hide bounding boxes in search results**, **Show recording and motion dots**, **Hide recording and motion dots**, **Camera name always**, **Camera name on hover**, **Keep aspect ratio**, **Fill the pane**, **Adaptive streaming on**, **Adaptive streaming off**, **Sound for a new alarm on**, **Sound for a new alarm off** | Each Viewing setting of the Client Settings changed at once, without the dialog; the command offers the other value than the one set. In the Viewing mode |
| ***Recording server* Add hardware** | The [Add hardware](../../guide/hardware/#add-hardware) wizard of that recording server, for who may add hardware. Shown once you type or press the chip **Commands** |
| **New basic user**, **New role** | The dialog for a [new basic user](../../guide/users/#new-basic-user) or a [new role](../../guide/roles/#new-role), for administrators. Shown once you type or press the chip **Commands** |
| **New rule** | The [rule wizard](../../guide/rules-events/#a-new-rule), for who may change rules. Shown once you type or press the chip **Commands** |
| **New XRule**, **New data point**, **New connector** | A new [XRule](../../guide/xrules/), or the dialog for a data point or a connector, for administrators. Shown once you type or press the chip **Commands** |
| **Light theme**, **Dark theme** | The other theme |
| **Full screen**, **Leave full screen** | The whole screen for OpenXClient |
| **Documentation** | This documentation, when the service carries it |
| **Sign out** | As in the menu of the corner |

Nothing in the smart bar deletes or changes anything at Milestone by itself.

## Asking the assistant

Where an administrator has set up the [AI assistant](../assistant/) and chosen you, the bar also takes a
question in your own words: the row **Ask**, or the chip **Assistant**. It answers, shows what it names and
opens things for you. It changes nothing by itself: changes it [proposes](../assistant/#changes) are made only when you press them.

## How the rows are ordered

Every word you type must be found. A name that starts with it comes first, then a word inside the name that
starts with it, then the first letters of the words ("fdc" finds "Fake Dev Camera"), then the rest of the name,
then the grey text. A whole word counts more, so **cam 1** finds "Camera 1" before "Camera 10". What you chose
lately comes a little earlier, and the rows are grouped by kind. At most 50 rows are shown; type more to narrow
them.

With nothing typed, the bar shows what you chose lately (**Recent**, ten at most, kept in this browser for each
user), the commands and the pages.

## Keys

| | |
| --- | --- |
| **↑** **↓**, **Page Up** **Page Down** | Move through the rows |
| **Enter** | Go there |
| **Shift+Enter** or **Ctrl+Enter** on a camera | Its page in the Configuration (the cog at the end of the row does the same) |
| The lightning button at the end of a user-defined event | Triggers the event, for those who may trigger it. No key does this. |
| **Tab** on a camera | Choose it; **Enter** then shows all chosen cameras together in one grid. **Ctrl** + press does the same with the mouse. |
| **Alt+1** … **Alt+7** | Only the kind of that chip (again: everything); **Alt+0** everything |
| **Esc** | Forgets the chosen cameras first, then the chip, then closes the bar |

## Its key

The key is a setting of this browser: **Client Settings** › **Smart bar**. Press the button and then the keys you
want, for example **Ctrl+Shift+P**; **Esc** keeps the key there was. A key needs **Ctrl**, **Alt** or the
Windows key with it, or is one of **F1** to **F12**. Keys the page or the browser uses are refused with a
sentence: **Ctrl+F**, **F2**, **F5**, **Delete**, **Esc**, the arrow keys, **Space**, **Enter**, **Tab**, **Alt** with a digit (it chooses a tab or a chip), **Alt+A** (it opens the alarms), the keys of
editing text (**Ctrl+C**, **Ctrl+V**, …) and keys the browser keeps for itself (**Ctrl+W**, **Ctrl+T**, **Ctrl+N**,
**F11**, **F12**).

The Client Settings are in the Viewing mode (the menu of its corner, or the command **Client Settings** of the
smart bar there). The key works in both modes.
