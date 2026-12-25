---
title: Servers
description: Recording servers with their settings and storages, failover servers and groups, and mobile servers in OpenXClient.
---

**Servers** in the tree has three folders: **Recording servers**, **Failover servers** and **Mobile servers**.
What you may change here Milestone decides by your role; a non-administrator needs the matching permissions
under overall security.

![The page of the area Servers: the figures, a strip per recording server, the failover and mobile servers](../../../assets/screens/servers-area.png)

## Recording servers

The folder **Recording servers** shows a strip per server: its state (**Connected**, **Not connected** or
**Disabled**), its cameras by state, every storage with how full it is and how long it keeps recordings (each recording storage followed by its archives, in the order they take the recordings), its
version and, for a server that is not connected, why. Press a strip to open the server.

Press a recording server. On the left are its cameras, on the right its settings in tabs.

![A recording server with its cameras and the Storage tab](../../../assets/screens/recording-server.png)

### The cameras

As [live tiles](../live-view/) (4, 9, 16, 25 or 36 on a page) or as a **List** with state, the reason for a
problem, codec, resolution, bitrate and recording. Above them: the filter **All / Online / Problems** and,
behind the search icon, **Search cameras…**. Disabled cameras are not
shown here; you find them in the tree. Your choice of tiles and view is remembered in this browser.

**Add hardware** opens the [Add hardware](../hardware/#add-hardware) dialog for this server.

### Info

**Name** and **Description**; to read: host name, address, version, time zone and when it was last changed.

### Storage

- **Stop the recording server if a recording storage is unavailable.**
- **Recording storages**: each as what happens to a recording, from top to bottom: **Record** (the storage, with
  its path, how full it is and how many devices record to it), **Archive** (each of its archives, in their order)
  and **Deleted**. The arrow between two steps says after how long, and when the archive is filled.
- A press on the name of a storage or an archive opens its settings.
- **Add storage…** asks for a name, the **path on the recording server**, the **largest size** and the
  **retention time**.
- The menu of a storage (**⋯**): **Edit…**, **Move…**, **Encrypt…**, **Add archive…**, **Make default…**, **Remove…**.

:::caution[A smaller size or a shorter retention deletes recordings]
When you reduce the largest size or the retention time of a storage, the recording server at once archives or
deletes what no longer fits. OpenXClient asks first ("Reduce … ?") and saves only after **Reduce and delete what
no longer fits**. It also asks when it cannot tell whether the new value is smaller.
:::

- **Make default**: devices added from now on record to it; the others stay where they are.
- **Remove** is offered only for a storage that is not the default and has no devices. Milestone deletes
  its folder with the recordings still in it, and its archives with it; the question names them.

#### Move a storage or an archive

**Move…** puts a storage or an archive, with its recordings, into another folder of the **same recording server**: another drive,
or a network folder the recording server may write to. It cannot go to another recording server. OpenXClient names the old and
the new folder and how much there is to move, and begins only after your yes.

- It can take hours with many recordings. Do not stop the recording server meanwhile.
- OpenXClient cannot see whether the new folder has enough room. Check that first.
- A moved storage does not take its archives along: move each by itself.

#### Encrypt a storage

![The dialog to encrypt a storage](../../../assets/screens/storage-encrypt.png)

**Encrypt…** protects the recordings of a storage with a password, so that its files cannot be played by whoever gets hold of
them. It needs XProtect Expert or Corporate. **Light** encrypts the beginning of each record and costs less processor time,
**Strong** encrypts everything. Watching and exporting stay as they are.

:::caution[Keep the password safe]
OpenXClient does not store it and cannot show it again. Without it the encryption cannot be changed or removed.
:::

An encrypted storage shows **Encrypted: Light** or **Encrypted: Strong**, and its menu has **Change encryption…**,
**Change encryption password…** and **Remove encryption…** instead. Each asks for the password.

While Milestone moves or encrypts a storage, its card says so and neither it nor its archives can be changed; such a task cannot be
stopped from OpenXClient. How it ended is in Activity.

#### Archives

An archive takes the recordings a storage no longer keeps. A storage can have several: recordings go from the
storage to the archive with the shortest retention time, then to the next, and are deleted after the last one.

- **Add archive…** asks for a name, the **path on the recording server**, the **largest size**, the
  **retention time**, the **schedule** and, if you want, a **reduced frame rate**.
- The **retention time** counts from the recording, not from the move. It must be longer than that of the storage
  or archive before it and shorter than that of the next one.
- The **schedule** is **Once a day** at a time, or **Several times a day** (every so many hours between two
  times). A weekly or monthly schedule is set in Management Client; it is shown as "Schedule of the Management
  Client" and stays until you choose another.
- **Reduce the frame rate**: recordings moved into the archive keep only so many pictures a second (0.1 is one
  picture every ten seconds). According to Milestone, H.264 and H.265 keep at least their key frames.
- The menu of an archive (**⋯**): **Edit…**, **Move…** and, for the last one, **Delete…**. Milestone deletes only the last
  archive of a storage.

OpenXClient asks first before a smaller size, a shorter retention time, a lower frame rate and a deletion. The path
of an archive cannot be changed afterwards.

Which storage a single camera records to is chosen on the camera's [Record tab](../camera-settings/#record).

### Failover

**None**, **Failover groups** (a primary and a secondary group) or **Hot standby** (one server), and the
**failover service communication port**. A new port is used only after the recording server was restarted; the
page says so before you save. **Per device** sets what a device does during failover: Full support, Live only
or Disabled.

### Multicast and Network

**Multicast**: on or off, the address range, the port range, MTU and TTL, the source address.
**Network**: public access on or off, the public address and port.

### Check the connection

**System > OpenXClient > Configuration** (administrators) lists the recording servers with a **Check** button. It
tries the direct connection from the service to each recording server and says **Connected**, **Failed** or
**Disabled**. Status, live pictures, recordings and PTZ need this connection.

### Delete a recording server

**Delete recording server…** in the menu of a recording server (right-click it in the tree or on its strip) deletes it
from Milestone with its settings and all its hardware. The question says what is lost: the recordings of its devices can
no longer be reached, and the devices are taken out of their groups, views and rules. The button works only once you
have typed the name of the recording server, with capital and small letters as shown. This cannot be undone.

Your role needs the right to delete the recording server and its hardware. When its devices have evidence locks, Milestone
deletes a recording server only while it is offline.

## Failover servers

The folder shows a lane per failover group with its servers in their order (numbered), and a lane **Not in a
group**. Press a server or the name of a group to open it.

- **New failover group** asks for a name and a description.
- The arrows on a server in a lane, or **Move up…** and **Move down…** in its menu, move it one place; a question
  ("Move … to place N in “…”?") comes first, as recording servers that use the group try its failover servers in
  this order. The page of a group changes the order too.
- **Move to another group…** on a failover server: it becomes the last server of that group.
- **Delete group…** works for an empty group: move its servers to another group first. Recording servers that
  have it as their failover group are left without it.
- A failover server is one page of three cards: **General**, **Failover** and **Network** (public access, and the
  source address of multicast).
- How a failover server is: **Answers** when its failover service answers (port 8990, where the management server
  asks it too), **Does not answer**, or **Stands in for** a recording server, in blue: it is doing its job.
  The recording server it stands in for has a warning, **Failover … stands in**, here, in the tree and on the Overview, and its
  address is the failover server's. Milestone does not tell a failover server's version.
  In standby a failover server runs no recording server, so its port 7563 is not asked.

## Mobile servers

![The Status tab of a mobile server: who uses the mobile app now and their connections](../../../assets/screens/mobile-status.png)

The page of a mobile server has its settings in the tabs **General**, **Connectivity**, **Performance**,
**Investigations**, **Video Push**, **Notifications** and **Two-step verification**. Passwords of the mobile
server are never shown and not changed here.

**Video Push** has the switch and shows the number of channels. Channels are added, changed and removed in
Management Client.

**Status** (administrators only) is what the mobile server says of itself: its
CPU load. Below it the users of the mobile app and the Web Client
now, each with their state, number of connections and the bit rate that goes out to them, and their connections:
the camera, live, playback or upload, video or audio, the bit rate and the frame rate. It is read every 15 seconds
while the tab shows. The users are shown with their names; one is numbered instead (User 1) for the moment
when the mobile server gave no name.

To ask, OpenXClient signs in to the mobile server with its service account, at the address Milestone names for it. It asks over https first; when nothing answers there it asks over http and shows a warning that names both addresses: check the https port and the certificate, and avoid http. It signs in as a Web Client does;
the mobile server's own log and Milestone's audit log show that sign-in. It stays signed in while an
administrator looks at the tab or at the Overview, and signs out 90 seconds after the last look. Over https the certificate
of the mobile server is checked unless the connection to Milestone accepts untrusted certificates. Who
OpenXClient is signed in as is not listed as a user.

## Not built, on purpose

Use Management Client for these; a mistake costs recordings or a server:

- truncating a storage or an archive (deleting all its recordings),
- disabling or installing a recording server; disabling, removing or installing a failover server.

:::note
Hot standby, failover with more than one failover server, the mobile server settings and its users could be tried on a
small test system only; the bandwidth and the connections of a user were never seen there. Look at the result in Management Client when it matters.
:::
