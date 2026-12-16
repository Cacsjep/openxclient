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

![Add hardware, first step: the three methods](../../../assets/screens/add-hardware.png)

Beside its title the dialog says how many device licences are free ("10 of 25 device licences free"). It has
nine steps:

1. **Method**: one of three cards.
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
   or the same device as another row. Detection changes nothing in Milestone, and the search of Express can be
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

## The page of a hardware

Press a hardware in the tree. On the left are the live pictures of its cameras, on the right its tabs:

| Tab | |
| --- | --- |
| **Info** | Name, description, enabled, address, user name. Model, MAC address, firmware and driver to read. **Change password…**, a link to the web page of the device, when the password was last changed, and the recording server it belongs to. |
| **Settings** | The settings of the driver, every value Milestone lets be set |
| **PTZ** | The PTZ settings of the hardware |
| **Events** | The events of the hardware: add, remove, enable, change |
| **Devices** | Its devices by kind with port and state; a camera opens its page |

The search icon beside the tabs opens **Search settings…**, which searches all tabs. Changes are collected in the bar at the bottom: **Save** or **Discard**.
If you leave with changes not saved, OpenXClient asks.

:::note
Changing the **address** to that of another device changes the MAC address Milestone knows, and the cameras
count as not licensed. Changing the **user name** breaks the connection to the device within seconds if the
device does not know that user.
:::

## Actions

The menu of a hardware (right mouse button in the tree):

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

:::caution[Built, not yet proven]
Update, Move, Replace and the password option **Also set it on the device** are built to Milestone's description but
could not be tried against a real system yet. Where it matters, use Management Client.
:::

### Remove

**Remove hardware…** (or **Del**) removes the hardware with all its devices from Milestone. The question says
what is lost: the recordings of its devices can no longer be reached, and the devices are taken out of their
groups, views and rules. This cannot be undone. Several chosen hardware are removed in one go.

## Not built

Updating firmware is left out on purpose. Remote connect hardware (Axis One-click) is not built.
