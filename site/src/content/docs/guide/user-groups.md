---
title: User groups
description: OpenXClient's own groups of users, what they are for and how to make them.
---

Milestone has no groups for basic users. OpenXClient keeps its own: a **user group** is a named list of basic
users and Windows users.

A user group is **not** a role and gives **no permissions**. It exists so that you can put a whole team onto the
days of a [work schedule](../work-schedules/) in one move, and so that its members can be asked for a
[reason before playback and export](#ask-for-a-reason). User groups live in OpenXClient's database, not in
Milestone, and Management Client does not show them.

User groups are for members of the Administrators role only: nobody else sees them.

## The list

**User groups** in the tree opens the groups as cards: the name and description, the members as faces, "Asks for
a reason" when it [asks](#ask-for-a-reason), and the work schedules that name the group as chips ("On no work
schedule" otherwise). A press on a card opens **Edit group…**; its menu and **Del** are those of the tree. The
search icon among the buttons of the page opens **Search user groups…**.

![The user groups as cards with their members, two of them asking for a reason, and their work schedules](../../../assets/screens/user-groups.png)

## Make a group

One of:

- **New user group…** in the menu of **User groups** or of **Security › Users**,
- drag one or several users onto **User groups** in the tree.

A group has a **Name**, a **Description** and its **Members**. Names are unique.

## Change a group

- Drag users onto the group in the tree to add them.
- On the page of a user: **Add to group** and **Remove**.
- **Edit group…** in the menu of the group changes its name, description and members; **Delete group…** deletes
  it, after a question.

Deleting a group takes it off every day of every work schedule it was on. The users themselves stay.

## Ask for a reason

The switch **Ask for a reason before playback and export** in the dialog of a group asks every member of the group
why they open recordings:

- before [Archive](../../viewing/archive/) opens in the Viewing mode (by the switch, the key **L** or a link that
  names Archive): the question "Why do you open the recordings?" with one field **Reason**. **Cancel** stays in
  Live. It is asked once each time Archive is opened;
- before an alarm's cameras play **At the alarm** in the [dialog of the alarm](../../viewing/alarms/#an-alarm),
  once per dialog;
- in the dialog of an [export](../../viewing/export/#export-recordings): the field **Reason**.

A reason is needed and holds at most 500 characters. It is written into [Activity](../activity-log/), in the entry
"Archive opened" (with the cameras) or "Export created", as `reason: "…"`; the search of Activity finds it by its
words. The service decides who is asked: without a reason it does not open the recordings, whatever the page does.

To ask a single user, put the user into a group of their own. Somebody who is in several groups is asked when one
of them asks. Administrators are never asked, as they cannot be members of a group (below).

Turning the switch on or off is written into Activity as "Group updated" with "ask for a reason: off -> on".

## Who cannot be in a group

Members of an **administrator role**. OpenXClient refuses them: administrators are never deactivated, so a work
schedule can never lock an administrator out.
