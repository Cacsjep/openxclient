---
title: Installation
description: Download and install OpenXClient, what the installer sets up, the first setup, your own certificate, firewall and port, update, backup and uninstall.
---

OpenXClient is one Windows service. You install it on one computer, usually the management server, and open its
page from any browser in your network.

## Before you start

- **Milestone XProtect 2026 R1 or R2** with the API Gateway (the management server installs it).
- A **Windows computer** for the service: Windows 10 or Windows Server 2016 or newer, 64-bit. You need
  administrator rights on it.
- A **service account**: a Milestone *basic user* that is a member of the **Administrators** role. Make one for
  OpenXClient alone, with a long password. See [what it is used for](../signing-in/#the-service-account).
- A free **TCP port**. The standard is 5290.
- A **network path** from the service to the management server and to every recording server (port 7563 unless
  you changed it). Status, live pictures, recordings and PTZ need the recording servers.

## Download

Get `OpenXClient-<version>-win-x64.msi` from the releases of the project on GitHub (the download button of the
Download page of the website leads there).

**The installer is not signed.** Windows therefore says so in two places:

- After a download with a browser, Windows may show "Windows protected your PC". Press **More info**, then **Run
  anyway**.
- The question of the User Account Control names the publisher as **Unknown**.

Nothing vouches for the file but its source. If you want to be sure it is the one that was released, you can
compare your download with `SHA256SUMS.txt` of the same release:

```powershell
Get-FileHash .\OpenXClient-<version>-win-x64.msi -Algorithm SHA256
```

The value is the same as in `SHA256SUMS.txt`.

## Install

Run the `.msi`. It asks no questions, and refuses a Windows before Windows 10 or Windows Server 2016. It

- puts the program into `C:\Program Files\OpenXClient`,
- installs the Windows service **OpenXClient**: it starts with Windows and is started again if it stops,
- lets the service run as its own Windows account, `NT SERVICE\OpenXClient` (a virtual service account that
  Windows makes for this one service; it has no password and nobody can sign in with it),
- creates the data folder `C:\ProgramData\OpenXClient` and gives it to SYSTEM, the Administrators and the account
  of the service only ([when one is there already](#a-data-folder-that-is-there-already)),
- opens the Windows firewall for the program (TCP, whatever its port) in every network profile, **Domain**,
  **Private** and **Public** (rule **OpenXClient**),
- adds the Start menu entries **OpenXClient** (the page) and **OpenXClient documentation** (these pages, served
  by the service itself),
- puts **OpenXClient** (the page) on the desktop of all users.

The entries open `https://localhost:<port>` in your browser, with the port the service listens on at that moment, so
they are of use on the computer of the service.

### Options on the command line

Start the installer from an administrator command line to change what it does:

```powershell
msiexec /i OpenXClient-<version>-win-x64.msi PORT=8443 INSTALLFOLDER="C:\Program Files\Web\OpenXClient"
```

| Property | |
| --- | --- |
| `PORT=<number>` | The port of the page, a number from 1 to 65535; anything else is refused. Standard 5290. Remembered: an update keeps it, unless you give another one then. Later you [change it in the page](#change-the-port). |
| `DESKTOPSHORTCUT=0` | No **OpenXClient** on the desktop. Remembered for updates; `DESKTOPSHORTCUT=1` with an update brings it back. |
| `INSTALLFOLDER="<folder>"` | Where the program goes. Remembered for updates. Choose a folder that only administrators may write to: the installer runs the program with the rights of the system, and whoever can replace it gets them. |

Add `/qn` to install without windows.

These properties take effect when OpenXClient is installed and when a **newer version** is installed
over it. Running the installer that is already installed once more only repairs it: the port,
the folder and the desktop entry stay as they are, whatever the command line says. (An installer of the same version that was built anew replaces the installed one, like a
newer version.) The port is [changed in the page](#change-the-port). To change the others for an installed version, uninstall it (the data folder stays, with
everything in it) and install again with the property, or give the property when you install the next version.

### A data folder that is there already

Every user of a Windows computer may make a folder in `C:\ProgramData`. So the installer looks at a
`C:\ProgramData\OpenXClient` that is there before it uses it, also at an update and a repair:

- **It stays, with everything in it**, when it is a real folder that belongs to SYSTEM, the Administrators or the
  account of the service, and nobody else may write to it. The folder of an earlier installation is like that.
- **Anything else is set aside**: renamed to `OpenXClient.set-aside-<date>-<time>` beside it, with nothing in it
  changed or deleted, and a new, empty folder is made. That goes for a folder of another user, one other accounts
  may write to, a link to another place, and a file of that name. The service then asks for the
  [first setup](#first-setup), and writes a warning to its log at every start until the folder is gone.

Look at what was set aside, then delete it. If it was your own data, and you are sure that nobody changed it: stop
the service **OpenXClient**, **copy** (do not move) the content into the new folder as an administrator, and
start the service again.

If the folder cannot be renamed, for example because a file in it is open, the installation ends and says so.
Rename or delete the folder as an administrator and install again.

## First setup

The first setup stores the address of the management server and the service account. It is possible **only on
the computer of the service**, with the page opened as `localhost`, and not through a proxy or anything else that
passes requests on. So nobody on the network can claim a fresh installation.

:::caution
Until the first setup is done, any user of that computer can do it. Do it right after the installation.
:::

1. On the computer of the service open **https://localhost:5290** (or use **OpenXClient** in the Start menu or on the desktop).
2. The browser warns about the certificate, because the service made it itself. Continue to the page
   (*Advanced*, then *Continue*). How to get rid of the warning: [Certificate](#certificate-and-https).
3. Read the terms of use and press **I accept**.
4. Enter the address of the management server (for example `https://vms.example`), and the **user name** and
   **password** of a Milestone account in the Administrators role. This is the service account: OpenXClient uses it
   for background tasks.
5. Switch **Accept untrusted certificates** on if the management server has a certificate this computer does
   not trust.
6. Press **Save and connect**.

The page says "OpenXClient is connected to Milestone. Now sign in with your own Milestone account." From now on everybody
signs in with their own Milestone user, from any computer: `https://<computer of the service>:5290`. See
[Signing in](../signing-in/).

What can go wrong is said in a sentence:

| The page says | |
| --- | --- |
| "The name in … does not resolve to an address." | Check the spelling, and whether this computer finds the server by that name. |
| "The computer at … refused the connection: nothing listens at this address and port." | The address or the port is wrong, or the management server is not running. |
| "… did not answer in time." | A firewall stands between the two computers, or the address is wrong. |
| "Its certificate is not trusted by this computer" | Switch **Accept untrusted certificates** on, or make this computer trust the certificate. |
| "This address sends on to …. Type that address." | The server answers with a redirect. OpenXClient follows none: type the address it names. |
| "No Milestone management server answers at …" | Something answers there, but it is not a management server. |

An account that is not in the Administrators role is refused, and nothing is stored. An address that starts with
`http://` is taken, with a warning: passwords then go to the management server unencrypted.

To change the service account or the server later: **System > OpenXClient > General** (administrators only).

:::caution
Before you change to **another** management server: users who are off shift on a [work schedule](../../guide/work-schedules/)
at that moment stay deactivated on the old one, as OpenXClient no longer reaches it. Switch the schedules off first and
wait a minute, or activate the users in Management Client.
:::

## Certificate and HTTPS

The page is served over HTTPS only. At the first start the service makes a certificate of its own (self-signed)
for `localhost`, the names of the computer and the IPv4 addresses it has at that moment. It is valid for a bit more than two years; the service renews it
a month before it runs out, also while it runs.

A browser does not trust a self-signed certificate, so it warns. Two ways to end the warning:

### Use your own certificate (recommended)

Use a certificate from your organisation's certificate authority, issued for the name under which people open
the page.

1. **System > OpenXClient > General**, section **Certificate**, **Use your own certificate…**.
2. Choose what you have:
   - **A certificate and its key (PEM)**: the certificate file (followed by any intermediate certificates) and
     the private key, not protected by a password.
   - **One file with both (PFX or P12)** and the password of the file.
3. **Check** shows whom the certificate is issued to, for which names and until when. Then confirm.

The service uses the new certificate at once, without a restart; connections that are open keep the old one
until they close. The certificate that was in use is kept beside it as `cert.pem.bak` and `key.pem.bak` for 30
days. **Back to self-signed…** makes a new certificate of the service's own.

You renew your own certificate yourself, the same way. The service never renews or replaces a certificate that
is yours.

### Without the page: a PFX file in the data folder

When you cannot reach the page (for example because the old certificate ran out and the browser refuses it):

1. Put the file, named `<anything>.pfx` or `.p12`, into `C:\ProgramData\OpenXClient\tls`.
2. Put its password as the first line of a text file `pfx-password.txt` beside it.
3. Restart the service **OpenXClient**.

At the start the service takes the file. `pfx-password.txt` is deleted whatever came of it. A file that could
not be taken is renamed to `<name>.rejected`, and `openxclient.log` says why.

### Trust the self-signed certificate

1. Copy `C:\ProgramData\OpenXClient\tls\cert.pem` to the computer of the browser and name it `openxclient.cer`.
2. Double-click it, *Install Certificate*, **Local Machine**, *Place all certificates in the following store*:
   **Trusted Root Certification Authorities**.
3. Open the page with the name of the computer or one of its IP addresses.

Repeat this after the service renewed the certificate (about every two years).

- **After an update from version 1.5.0 or older** the service replaces its self-signed certificate once, because the
  earlier one did not name the IP addresses. Trust the new one on each computer that trusted the old one. A certificate
  of your own is not touched.
- **When the IP address of the computer changes**, the certificate stays as it is: open the page with the name. For a
  new certificate with the new address, stop the service, delete `cert.pem` and `key.pem` in
  `C:\ProgramData\OpenXClient\tls` and start it again.

A certificate the browser trusts is also what [Install as app](../install-as-app/) needs.

## Firewall and port

- The installer opens the Windows firewall of the computer of the service for the port, in every network
  profile (Domain, Private and Public). Version 1.5.0 and older left out Public unless asked; an update adds it. To
  keep the page off public networks, change the rule **OpenXClient** in the Windows firewall; an update opens it again.
- A firewall between a browser and the service must let TCP 5290 (or your port) through.
- The browser only talks to the service. The service needs to reach the management server (HTTPS, 443 unless
  changed) and every recording server (7563 unless changed).

### Change the port

**System > OpenXClient > General**, **Web page**, **Port** (administrators only). The service listens on the new port at
once, without a restart, and your page moves there by itself.

- A port another program uses is refused, and so is one that browsers do not open (6000, for example). Nothing is
  changed then.
- **Everybody else has to open the new address**: bookmarks, links and an [installed app](../install-as-app/) lead to the
  old one. Live pictures that are open run on until they are closed.
- The Windows firewall of the computer needs no change. A firewall between a browser and the service does.
- With an [external identity provider](../external-identity-provider/), add the new address to the redirect URIs at
  Milestone first; the question before the change names it.
- Behind a reverse proxy the page stays where it is: change the port in the proxy too.
- What a browser keeps for the page, such as the theme, starts anew at the new port.

An update keeps the port. Another `PORT=<number>` than the one you installed with wins over it.

When the port is taken at a start of the service, the page is served on the port it was installed with, and
administrators see a warning. If you cannot reach the page at all, see
[Troubleshooting](../../help/troubleshooting/#the-page-does-not-open).

## Update

Run the newer `.msi`. It replaces the program and keeps everything else: the data folder, the certificate, the
port, the folder of the program, the choice about the desktop entry (unless you give another
value on the command line) and the stored service
account. Everybody is signed out once, because the service
restarts ([why](../signing-in/#when-you-are-signed-out)).

OpenXClient looks once a day whether there is a new version. Administrators see a notice after they sign in:

- **See what's new** shows the changes and the button **Download installer**. Run the installer on the computer of the
  service.
- **Maybe later** hides the notice for a week.
- **Don't notify me** switches the daily check off for all administrators.

The switch is under **System > OpenXClient > General**, card **Version**. The service asks
GitHub for this and sends nothing about your system. Without a way to the internet nobody is notified.

After an update from a version without terms of use, the first administrator who signs in is asked to accept them.

- An older version cannot be installed over a newer one.
- The [changelog](../../project/changelog/) says what changed.

### Coming from a build under the earlier name

A build under the earlier name ("Milestone Commander") was never released. If you ran one from the sources:
uninstall it first, because the installer of OpenXClient does not replace it. At a start without anything of its
own (no stored connection, no user group, no work schedule, no view), OpenXClient takes over the database, the
certificate and the reports from `C:\ProgramData\MilestoneCommander`. It looks at every start until it has
something of its own.

- **Only from a folder that is the system's.** The old folder and every file taken from it must belong to
  SYSTEM, the Administrators or the account of the service, and nobody else may be allowed to write there. A
  folder that still has the rights Windows gives under `C:\ProgramData` (Users may create files) is refused, and
  the log says why. Restrict it in an administrator command line, then start the service again:

  ```powershell
  icacls "C:\ProgramData\MilestoneCommander" /inheritance:r /grant:r "*S-1-5-18:(OI)(CI)F" "*S-1-5-32-544:(OI)(CI)F"
  ```

  That leaves the folder to SYSTEM and the Administrators.
- A PFX or P12 file that waits in the old `tls` folder, and its password file, are never taken. Put them into
  the [new one](#without-the-page-a-pfx-file-in-the-data-folder).
- Nothing is taken while a Windows service of the earlier name (`MilestoneCommander`) runs. Stop it or
  uninstall it; the next start looks again.
- A take-over that fails is taken away again, the log says why, and the next start of the service tries again.
- The old folder is only read and stays as it is; its log and exports are not copied. Delete it when you no
  longer need it.
- When the stored connection cannot be read by the account the service runs as now, the log says so and the
  [first setup](#first-setup) is asked again, with the user groups, work schedules, views and Activity in
  place. Do it at once: until then anybody at that computer can.

The old folder is looked for only with the standard data folder. A data folder you chose yourself (`--data` or
`OXC_DATA`) that holds `commander.db` is taken over where it is: the database is copied to `openxclient.db`
beside it.

## The data folder, backup and move

Everything OpenXClient keeps is in `C:\ProgramData\OpenXClient`:

| | |
| --- | --- |
| `openxclient.db` (and files beside it) | User groups, work schedules, XRules, views, maps, dashboards, settings, Activity, the stored service account |
| `openxclient.db.before-restore` | The database as it was before a [restore](../../guide/backup/), for 30 days |
| `statistics.db` | The [statistics](../../guide/statistics/) |
| `tiles\` | The uploaded map file of the [Local tile server](../../guide/tile-servers/) |
| `objecttools\` | The model of [Object Tools](../../viewing/object-tools/) |
| `tls\` | The certificate and its key |
| `openxclient.log`, `openxclient-<day>-<time>.log` | The [log](../../guide/activity-log/#log) of the service |
| `reports\` | The reports, unless you chose another folder |
| `backups\` | The automatic [backups](../../guide/backup/), unless you chose another folder |
| `exports\` | [Exports](../../viewing/export/) of recordings, each until it is downloaded, 24 hours at most |
| `support\` | A [server report](../../guide/activity-log/#server-report) that waits for its download, for ten minutes at most |

To back up or to move to another computer, use [Backup and restore](../../guide/backup/). It works while the
service runs and takes the passwords and keys along.

You can also stop the service and copy the folder, and copy it back into the data folder of an installed OpenXClient
while the service is stopped. A folder you copy there before the installation is
[set aside](#a-data-folder-that-is-there-already).

Give no other account the right to write to the data folder: the next update would set it aside.

:::note
Passwords and keys (the service account, connectors, HTTP nodes, tile servers, AI assistants) are stored sealed for
the Windows account the service runs as, on this computer. A copied folder cannot use them on another computer or
under another account: the service then asks for the first setup again, and the others have to be entered again.
:::

A report folder outside the data folder must be writable for `NT SERVICE\OpenXClient`; see
[Reports](../../guide/reports/#the-folder).

## Uninstall

*Settings > Apps > OpenXClient > Uninstall*, or:

```powershell
msiexec /x OpenXClient-<version>-win-x64.msi
```

This removes the service, the firewall rule, the program and its entries in the Start menu and on the desktop. The **data folder stays**; delete
`C:\ProgramData\OpenXClient` yourself if you do not want it any more.

:::caution
Users that a work schedule deactivated stay deactivated in Milestone. Before you uninstall, switch your
[work schedules](../../guide/work-schedules/) off (or delete them) and wait until the users are activated again.
:::

## Command line

The service is one program, `openxclient.exe`. Started by hand it takes the arguments listed under
[Limits and settings](../../help/limits/#arguments-and-environment).
