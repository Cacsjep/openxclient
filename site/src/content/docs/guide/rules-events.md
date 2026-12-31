---
title: Rules and events
description: Rules, alarm definitions, user-defined, analytics and generic events, time profiles and notification profiles of XProtect.
---

**Rules and events** in the tree holds seven kinds of Milestone's things: **Rules**, **Time profiles**,
**Notification profiles**, **User-defined events**, **Analytics events**, **Generic events** (these three in the
folder **Events**) and **Alarm definitions**. For administrators there is also **[XRules](../xrules/)**, whose
entries are OpenXClient's own. A kind lists its items when it is opened. **New …** is in the menu of
the kind and on its list page; **Copy…** and **Delete…** are in the menu of an item and on its page. In a list, a
press chooses an item; a double press, **Enter** or **Open** opens its page. A list draws 500 items at most; its search
looks through all of them, and its last line says how many are left out.

![The page of the area Rules and events: rules, alarm definitions, events and time profiles, the rules Milestone cannot read or name, the rules by how they start, the time profiles](../../../assets/screens/rules-area.png)

Everything here is read and written with your own Milestone login: Milestone decides what you may see and change.
Every change is written to [Activity](../activity-log/), also when Milestone refused it.

## Choosing from a list

Whatever you choose from a list here (sources, cameras, events, actions, the owner of an alarm definition) is
chosen in one kind of picker, the same as for users and devices elsewhere:

- A search field on top narrows the list; **Esc** empties it.
- Ticks for several things, or one choice; the arrow keys move, **Space** ticks, **Shift** takes a range,
  **Ctrl+A** ticks all shown, **Enter** confirms.
- Folders (a camera group, an event group, a kind of action) open on a press; their items are read from Milestone
  when the folder is opened or a search needs them.
- Where Milestone allows all items of a kind, **All …** (such as **All cameras**) is the first row of that kind.
  Ticked, it stands for the whole kind: the other rows of the kind are dimmed and cannot be ticked, and what was
  ticked of them is let go.
- What is switched off in Milestone is hidden until **Show disabled**, which is offered only while the kind has
  such items.
- A list shows at most 300 rows: "N more. Narrow the search to see them."
- Layouts of a video wall stand beside the name of their layout group, archives beside their recording server and
  storage.

## Rules

The list of rules shows each rule as a strip **When** → **If** → **Then** → **Until**: the event and its sources
(or the schedule), the conditions ("Always"), the actions with an icon each, and how it stops. The chips **Event**,
**Time interval**, **Recurring** and **Off** above it show one kind of rule; a chip is there only when the list has
such rules.

**Group by**, beside the search, puts the rules under headings: **How it starts** (On an event, In a time interval,
Recurring), **Event group**, **Event**, **Source** (each source the rule's event comes from), **Action** (the kinds of
action of the start and the stop, as the wizard's tree of actions has them; actions of plug-ins under "Plug-ins"),
**Condition** (Always, each time profile with Within or Outside, a time of day, days of the week, a time window,
failover) or **State** (On, Off, and "Milestone cannot read or name it"). A rule with several sources, kinds of action
or conditions stands under each of them. What a rule does not have comes last ("No source", "Not started by an
event"). A press on a heading folds it. The chips and the search still narrow the list, and the choice is kept in
this browser.

![The list of rules grouped by Action](../../../assets/screens/rules-grouped.png)

An event group of a plug-in is named once the event tree of a rule has been opened (Milestone names its groups only
there); until then such rules stand under "An event group of a plug-in".

![The list of rules: each rule is a strip of When, If, Then and Until](../../../assets/screens/rules.png)

The page of a rule shows its name, description and the switch **Enabled**, and below them the rule as a card of
four blocks, as in the list of rules:

- **When**: the event and its sources, the schedule, or "In a time interval".
- **If**: its conditions, or "Always".
- **Then**: each action with what it acts on and its texts.
- **Until**: how it stops (not at all, after a time, on an event, at the end of the interval) and what is done then.

A long list of sources shows the first six and "and N more"; the tip of that chip names the rest. Each block opens
the wizard at its step: the event or the schedule, the conditions, the actions, how it stops. **Save** at the end
writes the whole rule at once.

![The page of a rule: name, description, Enabled, and the rule as a card of four blocks](../../../assets/screens/rule-card.png)

### A new rule

**New rule** opens a wizard:

1. **Rule**: name, description, and when it acts: **On an event**, **In a time interval** or **On a recurring
   time**.
2. **Event** (for a rule on an event): the event, chosen in one tree with a folder per event group (see
   [Choosing from a list](#choosing-from-a-list)), and its sources.
3. **Schedule** (for a recurring rule): daily, weekly, monthly on a day, or monthly on "the first Monday"; once a
   day at a time, or again and again between two times.
4. **Conditions**: within or outside a time profile, a time of day, days of the week, a time window, while
   failover is active or not. **Always** is on while none of them is; switching it on switches the others off.
5. **Actions**: what Milestone offers for this rule, as a tree to tick with a folder per kind of action, each
   with its settings. Under the text of **Make new &lt;log entry&gt;**, **Add to the text** puts in the device name, the
   event name, the triggering time or the rule name: Milestone fills them in when the rule runs.
6. **Stop**: **No actions when it ends**, or how the rule stops (on an event, after a number of seconds, at the end of the interval)
   and what is done then: Milestone's own actions and those of the plug-ins installed on the system, each with the
   settings Milestone asks for it.
7. **Finish**: the whole rule as the same card. When an action acts on the world (switches outputs, moves PTZ
   cameras, changes what is recorded, sends e-mails, runs an action of a plug-in), one line under it says so, each
   thing once, and names an action of a plug-in as one. **Switch the rule on** decides whether it runs; it is ticked at the start, so a new
   rule runs once it is made unless you switch it off here.

What each step asks is what Milestone asks for the rule so far: the choices of the next field depend on the ones
before.

A rule that is made switched off is never live, not even for a moment: OpenXClient makes it with conditions that
are never true, switches it off, and only then gives it its own conditions. [Activity](../activity-log/) has one
entry for it, "Rule created", which says that it was created switched off.

A setting of a plug-in's action that names items of the plug-in (a webhook, a relay of an intercom) offers every
item of every plug-in, under its plug-in and kind, because Milestone does not say which kind the action wants:
choose one of the plug-in the action belongs to. A rule that has one already keeps it when you copy it or change
another part of it.

What Milestone cannot name is shown as "Unknown camera", "Unknown item", "Unknown source" or "Unknown event";
point at it to read why (it was deleted, or a plug-in does not list its events). Some plug-ins (on our test
system "Certificate Watchdog") make rules with events that Milestone does not list: such a rule names no event
group, and to change it here you choose another event first.

When a rule names something that no longer exists, saving it takes that out of its lists, and the field says how many.
Where one thing alone is named, such as a PTZ preset or a time profile, choose another first. Closing without saving
changes nothing.

### Copy and delete

**Copy…** asks for the name of the copy. The copy is made switched off. **Delete…** asks first; for one of the rules Milestone
made at its installation ("Default …") it also says that Milestone does not make it again. Several rules chosen in the
tree with Ctrl or Shift are deleted together, from their menu or with the Delete key, after one question that names them.

### Rules in a file

The **⋯** button at the end of the row of the list of rules has **Export** and **Import…**. **Export** saves the rules as
one JSON file, "rules <date>.json": all of them, or those you chose in the tree with **Ctrl** or **Shift** (their menu
then says **Export N rules**). The menu of a rule has **Export** for that rule alone. Every export is written to
[Activity](../activity-log/).

The file holds each rule as Milestone stores it, with the ids of what it names (cameras, events, time profiles, …), and
beside the rules the names of those things, so that another system can say what it lacks. You can also copy a rule in
the file, change its name and its ids by hand and bring it back:

```json
{ "openxclient": "rules", "version": 2, "rules": [ { "id": "…", "name": "…", "startRuleType": "Event", … } ],
  "names": { "<id>": { "kind": "cameras", "name": "Gate" } }, "events": { "<id>": "Motion started" } }
```

A file of version 1, without the names, is read too.

**Import…** takes such a file of up to 200 rules and at most 2 MB. Before anything is written, a dialog lists every rule
with what would become of it:

- **New**: the rule has no id, or an id that is no rule of this system. It is made as a new rule.
- **Replaces**: its id is a rule of this system, which is switched off and then given the rule of the file. Where
  Milestone does not take the change in place (an action with devices the rule did not have), the rule is made anew
  with a new id and the old one deleted.
- **Needs a choice**: the rule names something this system does not have (it is of another system, it was deleted, or
  you may not see it). Choose what takes its place above the list.
- **Unchanged**: the rule is so already, and switched off.
- **Not imported**: why, as when a rule is made by hand. A rule whose event this system does not have says "This system
  has no event “…”."; choose the event in the wizard of a rule here instead. A rule that Milestone stores without an event
  group (some rules of the Management Client and of plug-ins) is not taken back: "Milestone stores this rule without an
  event group and does not take it back in that form."

Each rule that can be imported has a tick, ticked at first; untick those you do not want, they stay as they are. The
button says how many rules are imported.

Above the rules, **What this system lacks** lists, once each, what the ticked rules name and this system does not have:
the name it has in the file (or "Unknown camera" and the like) and a button with what takes its place here. Where this
system has exactly one thing of that kind with the same name, it stands there at first ("Yard (same name)"); else the
button says **Choose…** and opens the picker of that kind. A rule whose thing has nothing in its place is not imported
and says so. Nothing is ever replaced by "the device of the event". A rule that replaces a rule of this system may keep
what that rule names already, even when it was deleted since. Presets, patrolling profiles and video wall monitors are
not chosen there: rules that lack one are not imported.

Only the start and the stop of a rule are taken from the file; its id, its switch and what Milestone keeps for itself
are not. **Every imported rule arrives switched off**, also one that replaces a rule that was on: look at it, then
switch it on. **Import N rules** writes them one after the other, each read back as a rule made by hand, and each with
its entry in Activity ending "; imported", and then what took the place of what ("; imported, Gate → Gate west"). When
not every rule went in, a list says what came of each.

#### From another system

A file of one system can be imported into another:

![Import rules: what this system lacks with a button to choose what takes its place, and every rule of the file with what would become of it](../../../assets/screens/rules-import.png)

- What the rules name (cameras, inputs, device groups, time profiles, …) is chosen anew under **What this system lacks**.
- Built-in events (Motion started, Input activated, …) and "the device of the event" of an action mean the same on every
  system and come over as they are.
- A rule started by an event that only the other system has (its user-defined, generic and analytics events, the events
  of a plug-in) is not imported: "This system has no event “…”." Make it here with the wizard, choosing the event of this
  system.

### When Milestone cannot read its rules

If Milestone stores a rule in a shape it cannot read back, it answers no reading of its rules at all any more
(Management Client included). OpenXClient reads every rule back after it wrote it. Should that ever fail, the page
says "Milestone cannot read its rules since the rule “…” was written. An administrator can remove that rule here."
and members of the Administrators role get the button **Remove the unreadable rule “…”**, which removes it through
Milestone's configuration interface.

### Rules that are not listed

Milestone's interface for rules knows neither the action **Play audio** nor **Send notification**. The wizard here
cannot offer them, and a rule that has one of them is not in the list at all, although Management Client shows it:
Milestone leaves such a rule out without a word, so the number of rules here can be smaller than there. Among them is
Milestone's own "Default Play Audio on Request Rule". Make and change such rules in Management Client. Measured on
XProtect 2026 R2.

## Alarm definitions

The list groups the alarm definitions by event group, on the right; the one you chose stands on the left: its
trigger event and sources, then **Active**, **Alarm** (priority and owner), **Time limit** and **Close**, then its
related cameras. In a narrow window the list comes first.

![The alarm definitions: the chosen one with its trigger, priority, time limit and related cameras, the list on the right](../../../assets/screens/alarm-definitions.png)

The page of an alarm definition has three parts, and **New alarm definition** has the same three as steps:

- **Trigger**: name, description, the event group, the event and its sources.
- **When**: **Always**, **Time profile** (with the time profile), or **Event triggered** (between a start and a stop
  event).
- **Handling**: priority, category, a time limit with the events that follow it, events when it is raised, related
  cameras, a related map, the initial owner, whether it can be assigned to administrators, and whether closing it
  needs a reason and a comment.

The time limit offers the choices of Management Client, from 30 seconds to 24 hours. The initial owner is chosen
from the basic users and Windows users of Milestone. **Copy…** asks for a name of its own. The instructions of an
alarm definition are not shown here: set them in Management Client.

The alarms themselves are in the Viewing mode: see [Alarms](../../viewing/alarms/).

## User-defined events

The events are rows, each with chips of the rules and alarm definitions that use it and, at the end, **Trigger**;
the built-in ones stand under "Built in". Analytics and generic events are listed the same way, without
**Trigger**. **New user-defined event**, rename, **Trigger** and **Delete**. The question before a delete names the rules
and alarm definitions that use the event. The built-in events of Milestone (such as "Request play audio") can be
triggered but not changed or deleted.

**Trigger** sends the event to Milestone as if it had happened. A new event is not known to Milestone's event
service at once (measured: one was still unknown more than an hour after it was made); until then a trigger is
refused with "Milestone is still adding this event to its event server. Try again in a few minutes." The Management Client says the same of such an event.

## Time profiles

The list groups the time profiles by kind, **Calendar** and **Day length** (Sunclock), on the right; the one you
chose stands on the left: its series and next appointments, or the four values of a day length profile, then the
rules that use it (as strips, the profile framed) and its alarm definitions, or "Not used".

**New time profile** (name, description, kind), the name and description of one, delete.

A time profile of the kind **Calendar** shows its calendar under General: **Appointments**, under the day they start
on (days gone by are dimmer), and **Series**, each said in one line ("Every week on Monday to Friday, 08:00 to 09:00,
from …"). **Add appointment** asks a subject and a start and end, or the first and last day of an appointment that
lasts all day. **Add series** asks how often it repeats (every so many days, weeks, months or years; on chosen days
of the week; on a date or on the first to last of a weekday of the month), the time of day it runs from and to, its
first day and how it ends (never, on a day, after a number of times). Press a row to change it, or use its **⋯** menu
to change or remove it. A change adds the new appointment or series and then removes the old one; the dialog says
so. Every dialog names the rules and alarm definitions that use the profile, as they follow a change at once.

![A time profile of the kind Calendar with its appointments, its series and the rules and alarm definitions that name it](../../../assets/screens/time-profile.png)

The times are those of the management server's clock, shown as they are, whatever the time zone of your browser.
Exceptions of one occurrence of a series are set in Management Client.

A time profile of the kind **Sunclock** has its GPS coordinates, the minutes to sunrise and to sunset and its time
zone on its page.

## Notification profiles

The notification profiles are cards: the subject with its placeholders marked in words, what goes along
(pictures, "Video clip" or "Text only"), the recipients, and chips of what uses it or "Not used".
**New notification profile**, every setting (subject, message, recipients, images, an AVI clip), delete. A
notification profile sends e-mails only when a rule uses it. OpenXClient sends no test e-mail.

## Analytics events

**New analytics event** (name and description), delete.

## Generic events

**New generic event** with its data source, expression, expression type and priority, delete. XProtect 2026
R2 refuses the expression types **Search** and **Match** with "Expression is out of range"; **Regular expression** is
taken. The data sources of generic events are set in Management Client.
