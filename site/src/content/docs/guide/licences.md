---
title: Licences
description: What OpenXClient shows about the licences of an XProtect system. Licence information, device licences in use, cameras without a licence.
---

**System > Milestone > Licence and system** shows on one page, as cards, what *Basics > License Information* shows in
Management Client, and the site of the management server:

![Licence and system](../../../assets/screens/licences.png)

- **Licence**: the product, the **software licence code**, Milestone Care and whether activation is automatic.
  Milestone does not say which login of My Milestone automatic activation uses.
- **Management server**: the **site name**, which you can change and save as on the other settings pages (every
  change is in Activity), and its version, computer and time zone.
- **Installed products** with their licence codes and expiration dates.
- **Licences of all sites**: per licence type how many are activated.
- **Licences of this site**: activated, changes without activation, in grace period, grace period expired, without
  licence.

:::note
The software licence code is shown in full to members of the Administrators role. Everybody else sees dots and
its last four characters.
:::

## Where else licences show

- The figure **Device licences** on the [Overview](../overview/#the-four-figures): device licences in use and free.
- A camera without a licence has the state **Not licensed** in the Overview, in the trees and in live cells,
  where such a camera is not connected to at all.
- **Add hardware** warns before more cameras are enabled than device licences are free: "The others will not
  record until licences are added."
- When you [replace a hardware](../hardware/#replace), the dialog reminds you that a device with another MAC
  address counts as new hardware for the licence.

![The page of the area System: days left of the licence and the certificate, the statistics, the log, then the licence, the management server and the reports](../../../assets/screens/system-area.png)

## Activating

Members of the Administrators role activate the licence on the same page:

- **Activate online…**: the user name and password of My Milestone. The management server sends the licence to
  Milestone and takes what comes back. The password is not kept, and Activity does not name the login. The user
  name of the last activation that worked is shown to administrators on the card Licence and in this dialog, as
  Milestone does not say which login automatic activation uses. Tick **Activate automatically from now on** to have
  changes of devices activated by themselves.
- Without internet at the management server, the menu **⋯**: **Make a request file…** downloads a file to activate
  at My Milestone on another computer, and **Take the activated file…** takes the file you get back.
- **Change the licence file…** puts another licence of Milestone in the place of this one.
- **Stop automatic activation…** (while it is on): changes are then activated by hand.

Each of these is one entry in [Activity](../activity-log/).
