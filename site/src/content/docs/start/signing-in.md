---
title: Signing in
description: Sign in to OpenXClient with your own Milestone login, what administrators and others see and may do, how long a session lasts and why a sign-in is refused.
---

You sign in with **your own Milestone login**: the user name and password you also use in Management Client
or Smart Client, of a basic user or of a Windows account. OpenXClient has no users of its own.

Open `https://<computer of the service>:5290`, type your user name and password and press **Sign in**.

![The sign-in card](../../../assets/screens/sign-in.png)

### Windows accounts

What you type as the user name says what it is:

| You type | It is |
| --- | --- |
| `anna` | a Milestone basic user |
| `DOMAIN\anna` or `anna@domain.example` | an account of a Windows domain (Active Directory) |
| `.\anna` | a local Windows account of the management server |
| `[BASIC]\anna` | a Milestone basic user, said outright |

A basic user whose own name has an `@` in it signs in with that name as ever. The account needs a role in Milestone,
by itself or through a Windows group. OpenXClient asks for the password, unless an administrator switched on the
Windows sign-in below.

### Windows sign-in without a password

When an administrator switched it on, the card has a **Sign-in type**: **Windows Authentication** is the user name and
password as above, **Windows Authentication Current User** shows the Windows user of your computer and a **Sign in**
button. Your browser signs in with that login, and you type nothing. The browser keeps your choice. It needs:

- **Kerberos.** Your browser must reach OpenXClient by a name that has a service principal name in the domain
  (`HTTP/<name>` on the computer account of the service), and that address must be in the **Local intranet** zone
  of Windows (or allowed by the policy of your browser). Opened by its IP address, or from outside the domain, the
  browser falls back to NTLM, and OpenXClient refuses that.
- **Delegation.** The domain must let the computer of the service pass your login on to the management server:
  constrained delegation (Kerberos only) to `HTTP/<management server>` on the computer account of the service.
- **HTTPS**, and an administrator switching it on under **System > OpenXClient > Connection > Windows sign-in**.

OpenXClient never signs anybody in by name alone: only the ticket your own browser sends counts. Your login is kept in
memory only, to renew your session's token, and ends with the session.

| The page says | |
| --- | --- |
| "Your browser did not sign in with Windows. …" | The browser does not sign in to this address with Windows. Add it to the Local intranet zone. |
| "Your browser did not sign in with Kerberos, …" | Open the page by its full name, not by its IP address, and check its service principal name. |
| "Milestone did not accept your Windows sign-in through this service. …" | The computer of the service may not pass logins on to the management server: delegation is missing. |

### External identity provider

When Milestone has an external identity provider, such as Microsoft Entra ID, the card has a second button, **Sign in with** and
its name. You sign in there with the account of your organisation. An administrator sets it up:
[Sign in with an external identity provider](../external-identity-provider/).

## Who may sign in

Whoever may read the configuration of the management server. Your user needs a role with these permissions under
**Overall security > Management Server**:

- **Connect**
- **Read**

Members of the **Administrators** role have both. Without them OpenXClient says: "You cannot sign in here: your
Milestone account may not read the configuration. It needs a role that allows Read under Management Server."

## What you may do

What you open is read with your login, and what you change is sent to Milestone with your login. Milestone
decides. When it refuses, you read "Milestone does not allow you to do this: …". Milestone's audit log shows your
name for everything you do.

### Administrators

Members of the Administrators role see and change everything. Only they see and use what is OpenXClient's own
and not Milestone's:

- [user groups](../../guide/user-groups/) and [work schedules](../../guide/work-schedules/),
- [reports](../../guide/reports/),
- [XVideo-Wall](../../guide/video-wall/) entries,
- [statistics](../../guide/statistics/) and their settings,
- making [dashboards](../../viewing/dashboards/) under Visuals (others see the ones shared with their roles),
- **System > OpenXClient**: Reports, [Activity, Log](../../guide/activity-log/) and Connection (service account,
  certificate, logging, server report).

Milestone lets only administrators change users and roles, so the buttons for that (new, edit, delete, members,
copy) are theirs too.

### Everyone else

Somebody who is not an administrator sees what their role lets them read, and no more:

- The **Viewing** mode with the cameras they may see.
- In **Configuration**: the Overview, servers, devices, users, roles, rules and events and **System > Milestone**
  (audit log, system log, licence information), each cut down to their permissions. A role opens read-only.
- **Not shown at all**: user groups, work schedules, XVideo-Wall and the whole section **System > OpenXClient**. The service
  refuses these to non-administrators, reading included, whatever a page asks for.
- A button for something Milestone would refuse anyway is hidden where OpenXClient knows it. Where it does not
  know, the button is there and Milestone's refusal is said in a sentence.

What a role needs, measured on XProtect 2026 R2:

| To do this | The role needs |
| --- | --- |
| Sign in; see users, roles and their members | Management Server: *Connect* and *Read* |
| See cameras in the trees, the Overview and on their pages | Cameras: *Read* (overall, or on single cameras or device groups) |
| Watch live pictures | Cameras: *View live* |
| Watch recordings | Cameras: *Playback*; for the timeline and previous / next recording also *Read sequences* |
| Move a PTZ camera, go to a preset, start and stop patrolling | The PTZ permissions of the camera, with the role's PTZ priority |
| Make, change and delete PTZ presets and patrolling profiles; lock presets | Cameras: the permission to manage PTZ presets; to manage locked presets |
| Export recordings | Cameras: *Export* |
| Change a camera (name, description, settings, streams) | Cameras: *Edit*, set under overall security. Milestone does not take it for a single camera. |
| Create and change device groups | Management Server: *Edit* |
| Add hardware | Recording Servers: *Read* and *Manage hardware* |
| Create or change basic users, roles, role members, permissions | The Administrators role |
| Audit log and system log of Milestone | The permission to read logs in Milestone |

### When your rights change

Whether you are in the Administrators role is asked from Milestone again while you are signed in, at the latest
every five minutes of use. When it changed:

- it takes effect at once in the service, without signing in again, and is written to Activity ("Rights
  changed"),
- the page follows within a minute and says "You are in the Administrators role of Milestone now." or "You are
  no longer in the Administrators role of Milestone.",
- while you have changes that are not saved or a dialog open, the page waits: "Your rights changed; the page
  updates when you are done".

While Milestone does not answer the question at all, the last answer counts, for 15 minutes at most. After that
nobody counts as an administrator until Milestone answers again.

## The tour at the first start

The first person who signs in after OpenXClient was installed sees a short tour of five pages: what OpenXClient
is, the two modes and the smart bar, two pages for their work, and what stays in Milestone's clients.
Administrators get pages about user groups, work schedules and roles; everybody else gets pages about the archive,
exports and alarms. Skip, Escape or × close it at any page.

The tour is shown **once per installation**: when it has been shown, nobody sees it again, and there is no way to
open it later. When the page was opened from a link to a camera, group, view or alarm, the tour waits for the next sign-in
or start of the page.

## Remember me

- **Not ticked:** you stay signed in for 12 hours from the last use and 24 hours at most.
- **Ticked:** you stay signed in on this browser for 30 days from the last use and 90 days at most, and your
  user name is filled in next time.

Only your user name is kept in the browser, never your password. One user has at most 10 sessions; with an
eleventh the one used longest ago ends.

## When you are signed out

- **You pressed Sign out** (in the menu of the round button at the top right).
- **The session ran out** (see above): "Your session has ended. Sign in again."
- **The service was restarted**, for example by an update: "The OpenXClient service was restarted. Your password
  is kept in memory only, so sign in again." This also applies with **Remember me**.
- **Milestone no longer takes your login**, because your password was changed or your account was deactivated:
  "Milestone no longer accepts your login: the password was changed or the account is deactivated. Sign in
  again." OpenXClient does not try the old password again, so it never locks your account.

After a sign-out nothing of the person before stays in the page: lists, open dialogs, exports and what was
selected are gone before the next person signs in.

## When a sign-in is refused

For the button of an identity provider see [there](../external-identity-provider/#when-it-does-not-work).

| The page says | |
| --- | --- |
| "Wrong user name or password" | Try the same login in Management Client. A Windows account is typed with its domain, `DOMAIN\name`. Every wrong password takes a moment longer to answer. |
| "Milestone asks you to set a new password first." | An administrator asked for it. Type a new password twice and press **Set password and sign in**. |
| "This Windows account is locked …", "… is disabled.", "… has expired.", "The password of this Windows account has expired. …" | Windows refuses the account. It says why only when OpenXClient runs on the management server; from another computer the page says "Wrong user name or password". |
| "Milestone does not take this Windows account. It needs a role in Milestone." | The password was right, but no role in Milestone has the account. |
| "The management server does not offer sign-in with Windows accounts." | Sign-in with Windows accounts is switched off at the web server of the management server. |
| "Too many wrong attempts. Wait a minute" | Too many wrong passwords in a minute: 5 for one user name from one address, 20 from one address, or 100 from everywhere together. A right password never counts. Wait a minute. |
| "You cannot sign in here: …" | Your role needs *Connect* and *Read* under Management Server. |
| "The service account is not set up yet. …" | Do the [first setup](../installation/#first-setup) on the computer of the service. |
| "The Milestone management server did not answer. The log of the service says more." | The management server is down, busy or not reachable. The sign-in gives up after 20 seconds. An administrator finds the cause in the [log](../../guide/activity-log/#log). |

A user who is **off shift** on a [work schedule](../../guide/work-schedules/) is deactivated in Milestone and
cannot sign in anywhere until the shift starts.

## The service account

**Why is it needed?** You work in OpenXClient with your own login, and that login ends when you sign out. Some things
must go on without you. A shift on a [work schedule](../../guide/work-schedules/) starts on the first of the month at
06:00, on a Sunday, with nobody at a computer: OpenXClient then has to activate the users of that shift in
Milestone, and deactivate them again when it ends. For this it needs a login that is always there. That is the
service account: one Milestone user for OpenXClient itself, stored once at the
[first setup](../installation/#first-setup).

| What it does | When |
| --- | --- |
| Activates and deactivates the users of [work schedules](../../guide/work-schedules/) | At the start and the end of every shift |
| Reads users, roles and cameras for the [reports](../../guide/reports/) | Every day at the time you set, and when an administrator creates one |
| Reads what everybody shares: the tree of servers and cameras, the status, some lists of names. It is read once for all, then cut down to what each user may see in Milestone. | While somebody works with OpenXClient |
| Opens the connection to the recording servers for live pictures and recordings. Whether you may see the camera is checked with your own permissions first, and again while you watch. | While somebody watches |
| Listens for the events of [XVideo-Wall](../../guide/video-wall/) and for changes of Milestone's configuration | While they are needed |
| Clears finished tasks at Milestone, which would otherwise keep device passwords | Every few minutes |

**What it does not do:** it signs nobody in and gives nobody more rights. What you change goes to Milestone with
**your** login, so Milestone's audit log shows your name, not that of the service account.

**Why an administrator?** Milestone lets only members of the **Administrators** role activate and deactivate users. It must be a
*basic user*. Make one for OpenXClient alone, with a long password, and use it for nothing else.

**When it stops working** (its password was changed, or it was deactivated or deleted), nobody is activated or
deactivated at a shift any more and no report is written. See
[Troubleshooting](../../help/troubleshooting/#the-service-account-no-longer-works). How its password is stored:
[Security](../../help/security/#the-service-account).
