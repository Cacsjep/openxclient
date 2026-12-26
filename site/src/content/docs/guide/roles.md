---
title: Roles and permissions
description: Create, copy and delete roles, set overall security and the permissions of a role on devices and device groups in OpenXClient, and see where each permission comes from.
---

**Roles** in the tree lists the roles of your XProtect system. Roles are Milestone's own: what you change here is
changed in Milestone, and Management Client shows the same.

Milestone lets only members of the Administrators role create and change roles, their members and permissions.
Others can open a role and read its **General** tab.

## The list

Press **Roles**. The roles are one table: a row per role, and columns that **Members** or **Areas** at the top
chooses. A press on a row, or Enter, opens the role. The search icon at the end of the row opens **Search
roles…**; the filter icon beside it narrows the columns by name. The chips after Members and Areas show one
group of columns alone; **Only columns with something set** leaves out the empty ones; **Administrator roles**
shows the built-in roles, which are hidden at first. The column and row under the pointer are marked, and a cell
says what it stands for when you rest on it.

![The Roles page with the columns Members: a column per user group, one group opened into its users](../../../assets/screens/roles-members.png)

| Columns | What a cell shows |
| --- | --- |
| **Members** | How many users the role has, then a column per user group: a full circle when the whole group is in the role, a slice when part of it is, a dash when none is. Press the name of a group to see its users, one column each; the users in no user group come last. |
| **Areas** | The overall security of the role in each area, in the groups System, Devices, Viewing, Events and alarms and Other: a full circle when everything is allowed, a half circle when some is, a red square when something is denied, a dash when nothing is set. Press a group's name to fold it into one column. |

Milestone answers the overall security one role and one area at a time, so the service reads it slowly in the
background, with your login, and the table fills while you look ("… to go"). With a hundred roles that takes about
a quarter of an hour; what was read is kept for half an hour, and a role whose overall security is saved here is
read again at once. A role Milestone does not let you read says so across its row. The Administrators role may do
everything.

![The Roles page with the columns Areas: what the overall security of each role allows and denies](../../../assets/screens/roles-areas.png)

In the tree a role opens to its members. Drag users onto a role to add them. The menu of a role has
**Members…** and **Delete role…**.

## New role

**New role** asks for a name, a description and how to start:

| Start with | |
| --- | --- |
| **Start empty** | No permissions. Set everything yourself in the tabs. |
| **Live only** | Watch live video and listen to live audio. No recordings. |
| **Live & Archive** | Live plus playback, timeline, smart search and viewing bookmarks. |
| **Live & Archive & Export** | Everything in Live & Archive, plus exporting video, audio and metadata. |
| **Copy an existing role** | The same permissions and Smart Client profile as the role you pick. |

A template sets **Allow** under overall security, never Deny, and switches the sign-in with Smart Client on.
Check the result under **Overall security** after creating.

:::note
Milestone makes an empty view group with the name of every new role. See [Delete](#delete).
:::

## The role editor

Press a role. The buttons at the bottom:

- **Members** opens a dialog with the users of the role: add and remove (see
  [Choosing from a list](../rules-events/#choosing-from-a-list)), then **Save**. Basic users and Windows
  users can be members; **Add Windows accounts…** finds accounts that are in no role yet (see
  [Windows users](../users/#windows-users)).
- **Copy** makes a new role with the same device permissions, overall security and Smart Client profile.
- **Delete**, see [below](#delete).

A tab with changes shows **Save** and **Discard**. The built-in Administrators role is read-only but for its
members and claims: it has full access.

### General

- **Name** and **Description**.
- **Sign in**: whether members may sign in with **Smart Client**, **Web Client** and **Mobile**; **Allowed
  during**, the time profile for signing in; **Dual authorization**: somebody else has to confirm each sign-in. Who may
  confirm is set under **Overall security**: **Authorize users (dual authorization)** in the area Management Server.
- **Client**: the **Smart Client profile**, the **Default time profile** and **Anonymous during PTZ sessions**.

Time profiles and Smart Client profiles are chosen here. A [time profile](../rules-events/#time-profiles) is made under
**Rules and events**, a Smart Client profile in Management Client.

### Overall security

![Overall security of a role](../../../assets/screens/role-overall.png)

The permissions of the role for a whole area, such as Management Server, Recording Servers, Cameras, View
Groups, Rules or Alarms. An area your XProtect does not have is left out. The areas of plug-ins
are there too, named with their plug-in.

- Every permission is a chip with three states. Press it to go from **Not set** to **Allow** to **Deny**.
- An area with more than eight permissions shows what is set; **… not set** opens the rest, each at its place by
  name. A search opens every area.
- Press the name of an area to set all its permissions at once.
- The chip **Only areas with settings** and the search (the icon at the end of the row) narrow the list.

Milestone takes the areas one at a time, one a second, so saving many areas takes a moment.

### Devices

![The permissions of a role on every camera](../../../assets/screens/role-devices.png)

Choose the **Device type**: Cameras, Microphones, Speakers, Metadata, Inputs or Outputs. The grid has one row per
device and one column per permission; the row and the column under the pointer are marked. The list comes once everything is read; until then you see how many device groups
are read. It shows the **effective** permissions of the role and where each comes
from:

| A tick | |
| --- | --- |
| plain | Set on this device itself |
| dashed | Comes from a device group the device is in, or from the role's overall security. Point at it to see from where. It cannot be unticked on the device. |
| dashed and underlined | Both: inherited and also set on the device |

- Tick or untick a box to change what is set on the device itself. Ticking anything also ticks **Read**:
  Milestone lets nothing work without Read.
- Press a **column header** to tick or untick that permission for all devices shown.
- At first only the most used permissions are columns; the chip **All permissions** shows the rest.
- The **Device group** filter and the search (the icon at the end of the row) narrow the rows.
- Whether an inherited tick is also set on the device itself shows once the row was read: press the name of
  the device.

How Milestone adds permissions up (measured on XProtect 2026 R2): a device gets what is set on the device, on
every device group it is in and on the groups above those, and what the overall security allows, all together.
A permission that is off on the device does not take away what a group gives.

:::note[Saving takes a second per device]
Milestone handles device permissions one device at a time, and more than one a second overloads the management
server. So OpenXClient sends one a second, for all users together: changing 20 devices takes about 20 seconds
to read and 20 to save. It says so before it starts. A save that was stopped or failed in part says how many
changes were not saved and keeps them marked.
:::

**Edit** cannot be given on a single device: Milestone takes it from the overall security only (Cameras >
Edit), so the grid has no such column.

#### Time limits for playback

The clock beside a tick of **Playback** opens **Limit playback**: when the role may play recordings (always, the default
time profile of the role, or a time profile) and **Only the last** minutes, hours or days. It is there where Playback
is set on the device or the group itself, and for microphones, speakers and metadata too. The recording server keeps
the limit, in OpenXClient and in Milestone's clients, from the next picture on.

### Device groups and inheritance

Switch **Rows** from **Devices** to **Groups** to set what the role has on a device group itself. It then holds
for every device in the group and in the groups below it, and shows there as a dashed tick. **Permissions of a role…** in the menu of a device group leads to the same place.

### Items

![What a role may do with each view group](../../../assets/screens/role-items.png)

What else has permissions of its own, one by one: Smart Walls, view groups, user-defined events, Matrix, access control
and the items of plug-ins, such as incident projects. The tree on the left shows the kinds your system has; those of
plug-ins are under **Plug-ins**. Choose one: the table has a row per item and a column per permission, and works like that of
**Devices**. A dashed tick comes from the role's overall security.

Of view groups only those at the top have permissions; the groups inside follow them. What Management Client shows as PTZ,
Speech and Remote Recordings are columns of the **Devices** tab.

### Claims

Who signs in through an [external identity provider](../../start/external-identity-provider/) has the role when the provider
says about them what stands here, such as `roles = vms-guards`. **Add claim…** offers the claims registered for the provider;
**Remove…** is in the menu of a row. The Administrators role has this tab too.

### Clearing a role's permissions in a group

The menu of a device group in the tree has, for administrators:

- **Clear a role's permissions in this group…**: removes what one role was given directly on the devices that
  are direct members of the group.
- **Clear a role's permissions in this group and below…**: the same for the devices in all groups below, and
  for what is set on those groups. What is set on the group itself stays.

Choose the role. OpenXClient first asks Milestone how many devices and groups would be cleared, which changes
nothing, and shows the numbers. Only your confirmation clears. **This cannot be undone.** Other roles and what
the overall security gives are not touched.

## Delete

**Delete** deletes the role in Milestone, with its permissions and members.

The view group Milestone made for the role is deleted with it when it is empty and still has exactly the role's
name. A view group that holds views is kept, and the page says so: "The view group … was kept: it has 1 view."

## Not built

- Permissions on a single recording server, alarm definition, rule, analytics or generic event, or LPR match list: Milestone
  offers none to other programs. The areas as a whole can be allowed or denied under **Overall security**.
- The number of a role's PTZ priority: use Management Client.
- Permissions that hold only during a time profile, but for Playback.

Which role may do what on which camera is also a [report](../reports/#camera-permissions).
