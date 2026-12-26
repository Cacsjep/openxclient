---
title: Hardware
description: Add hardware to a recording server with an express scan, a range or addresses, and rename, enable, update, move, replace or remove a hardware and change its password in OpenXClient.
---

A hardware is one device on the network (a camera, an encoder, an I/O unit) with the devices Milestone makes of
it: cameras, microphones, speakers, metadata, inputs and outputs. In the tree every recording server holds its
hardware, and every hardware its cameras.

Everything on this page is written to [Activity](../activity-log/) with your name.

## Add hardware

Press **Add hardware** on the page of a recording server, or **Add hardware…** in its menu. The button shows
for who has *Read* and *Manage hardware* on a recording server in Milestone.

![Add hardware, first step: the three ways to search, and two ways with a check first](../../../assets/screens/add-hardware.png)

Beside its title the dialog says how many device licences are free ("10 of 25 device licences free"). The first
step offers three ways to search, and two ways [with a check first](#add-with-a-check). After a search it has
nine steps:

1. **Method**: under **Search**, one of three cards.
   - **Express:** the recording server looks on its own network for hardware and says which driver fits each.
   - **Address range:** **From**, **To** and a **Port**. IPv4 only, at most 254 addresses at a time.
   - **Manual:** addresses, one on a line, with `:port` if needed.
2. **Logins**: the connection **HTTP** or **HTTPS**, and up to three user names and passwords; at least one
   user name is needed. The logins are tried in this order at every address. They are kept only while the
   dialog is open. The factory default login of a device is not offered: type the login the device has.
3. **Drivers** (not with Express): detect automatically among the driver families you tick, or choose one
   driver. All drivers take minutes for every address, so tick the makes you have. A universal driver is never
   found by detection: choose it. The list works as described in
   [Choosing from a list](../rules-events/#choosing-from-a-list).
4. **Addresses** (not with Express).
5. **Detection**: the table shows every address with what was found: the driver, or that the login was refused,
   or nothing. Rows are marked when the device is already on this recording server, on another recording server,
   or the same device as another row. **The recording server itself** marks an address of that computer: software on it
   answered, such as Milestone's ONVIF Bridge, not a camera. Detection changes nothing in Milestone, and the search of Express can be
   cancelled. Tick what is to be added.
6. **Add**: the ticked hardware is added to Milestone, one at a time. Each row says whether it was added or what
   Milestone answered.
7. **Enable and name**: the name of each hardware and whether it is enabled; per kind of device a name and
   whether it is enabled. Only cameras are ticked at first.

   When more cameras are ticked than device licences are free, the dialog says so before it goes on: "The
   others will not record until licences are added."
8. **Groups**: per kind no group, an existing [device group](../devices/#device-groups) or a new one.
9. **Finish**: names, enabling and groups are written. The dialog ends with a list of the new hardware; press
   one to open it.

:::caution
Milestone adds hardware switched off and with a name made of driver and address. If you close the dialog after
step 6 and before the end, the hardware is in Milestone but still disabled and without your names. The dialog
asks before it closes, and it cannot be closed with Esc while it adds.
:::

## Add with a check

For one device whose address you know, the first step has two more cards under **With a check first**:

- **RTSP source**: a stream address of any camera or encoder, added with Milestone's Universal 1 channel driver.
- **ONVIF device**: a camera that speaks ONVIF, added with the ONVIF Conformant Device driver.

![The check of an ONVIF device: what was reached and found on the left, what the device declares on the right](../../../assets/screens/add-check.png)

A card is off when the recording server does not list its driver.

1. **Address**. For RTSP the **Stream address** (`rtsp://host:port/path`), shown below it in its parts, and the user
   name and password. A user name and password inside a pasted address move into their fields. For ONVIF the address,
   the port, the ONVIF user name and the password. Press **Check**. For a secure connection to an ONVIF device type
   `https://` before the address, for example `https://192.0.2.61`: the port is then 443 unless you type another one,
   the check does not check the certificate of the device, and the hardware is added with a secure connection.
2. **Check**: what was checked, line by line. **RTSP**: whether the
   device is reached, the login, the path, the video, whether pictures arrive and in which order, and the audio.
   **ONVIF**: reached, clock, login, video, PTZ, events, audio, inputs and outputs, with the ONVIF version and
   profiles the device declares. For RTSP a box says what will be set in Milestone. When something was wrong, **Check again** repeats it.
3. **Names and groups**: the name of the hardware and, per device the check found, whether it is enabled, its name
   and its [device group](../devices/#device-groups). The names follow the name of the hardware until you change one.
   The group used last in this browser is suggested, else the first; **change** picks another or a new one. Nothing
   has been added yet.
4. **Add**: one line per step. The hardware is added, the devices read, then for RTSP the stream is set (codec,
   connection URI, RTSP port, streaming mode, keep alive, retrieval mode) and read back, for ONVIF PTZ is enabled
   when the check found it complete; the devices are named, enabled and put into their groups, and at most a minute
   is spent waiting for the first picture. Devices Milestone made that the check did not find stay switched off.

:::note
The check runs on the computer of OpenXClient, **not on the recording server**. A device that passes it may still give
Milestone no picture when the recording server cannot reach it on its network.
:::

Milestone takes a second hardware at the same address and port, but the recording server never starts it. An RTSP
source therefore gets a port for its hardware that no other hardware at that host has. An ONVIF device has its own
port: when a hardware of this recording server is at that address and port, nothing is sent and the dialog names it.
Remove that one first, or use it. Two cases are not noticed: a hardware that you are not allowed to see, and the same
device written once as a name and once as an address.

A check that found a problem, or that could not be run, does not stop you: **Go on anyway** and **Go on without a
check** add the device all the same.

When something goes wrong:

- **Milestone refuses to add** (the device is there already as another hardware, a wrong login, nothing answers at
  the address, no licence): the dialog shows Milestone's answer. Nothing was added; **Back** returns to the address.
  Nothing is sent a second time unless you press **Try again**. When no answer came, the dialog says that it is not
  known whether the hardware was added: look at the recording server first.
- **A later step fails**: the steps before it stay done and the others still run where they can. The end says what was
  not done, with **Open the hardware** and **Remove it again**, which asks as [Remove](#remove) does.
- **No picture within a minute**: a warning. The recording server most likely cannot reach the device, or the login
  is not the one of the device, or Milestone has another hardware for it at the same address and port.

The dialog cannot be closed while it writes to Milestone; the wait for the first picture can be left.

## The page of a hardware

Press a hardware in the tree. On the left are the live pictures of its enabled cameras and, under them, what is only read: model, MAC address,
firmware, driver, the recording server (a link), when the password was last changed and when the hardware was
changed. On the right are its tabs:

| Tab | |
| --- | --- |
| **Info** | Name, description, enabled, address, user name. **Change password…** beside the user name, the web page of the device from the button at the end of the address, **Copy Id** for the id. |
| **Settings** | The settings of the driver, every value Milestone lets be set |
| **PTZ** | The PTZ settings of the hardware |
| **Events** | The events of the hardware: add, remove, enable, change |
| **Devices** | Its devices by kind with port and state; a press opens the [page](../devices/#microphones-speakers-metadata-inputs-and-outputs) of one |

The search icon beside the tabs opens **Search settings…**, which searches all tabs. Changes are collected in the bar at the bottom: **Save** or **Discard**.
If you leave with changes not saved, OpenXClient asks.

:::note
Changing the **address** to that of another device changes the MAC address Milestone knows, and the cameras
count as not licensed. Changing the **user name** breaks the connection to the device within seconds if the
device does not know that user.
:::

## Actions

The menu of a hardware (right mouse button in the tree):

### Devices

**Devices…** lists the cameras, microphones, speakers, metadata, inputs and outputs of the hardware; a press on one
opens it. What is switched off is left out until **Hide disabled** is unticked.

### Rename, enable

**Rename…** (or **F2**) and **Enabled**, which switches at once.

### Change password

**Change password…** asks for the new password twice and for one of two things:

- **Only in Milestone (the device already has this password)**: Milestone signs in to it with the new password
  from now on.
- **Also set it on the device**: the password is changed on the device too. Other systems that use the old password
  lose access.

One hardware at a time.

### Update

**Update hardware**: Milestone asks the device again what it has and brings the devices and settings of the
hardware in line with it, for example after a firmware update gave it new functions. Offered only where
Milestone offers it for the driver.

### Move

**Move hardware…** moves it to another recording server. What it has recorded so far stays on the recording
server it is on now; from the move on its devices record on the new one, into its default storage. Offered only
when there is more than one recording server.

### Replace

**Replace hardware…** puts a new device in the place of an old one. Enter the address, ports, login and driver
of the new device. Its devices and their recordings stay; devices the new hardware has no channel for are
removed if you allow it. A device with another MAC address counts as new hardware for the licence.

### Remove

**Remove hardware…** (or **Del**) removes the hardware with all its devices from Milestone. The question says
what is lost: the recordings of its devices can no longer be reached, and the devices are taken out of their
groups, views and rules. This cannot be undone. Several chosen hardware are removed in one go.

## Not built

Updating firmware is left out on purpose. Remote connect hardware (Axis One-click) is not built.
