---
title: Troubleshooting
description: What to do when the page of OpenXClient does not open, a sign-in is refused, Milestone does not answer, a recording server shows Not connected, or there is no picture.
---

Start with the sentence the page shows: it says what happened and usually why. An error message that ends with
"(reference …)" names the request; an administrator finds its lines under **System > OpenXClient > Log** by
that reference.

## Where the log is

- In the page: **System > OpenXClient > Log** (administrators).
- On the computer of the service: `C:\ProgramData\OpenXClient\openxclient.log`, older files
  `openxclient-<day>-<time>.log` beside it. You need administrator rights to read the folder.

See [Log](../../guide/activity-log/#log) for how to read it, and [Server report](../../guide/activity-log/#server-report)
for one file to send to somebody who helps.

## The page does not open

- **On the computer of the service**, use **OpenXClient** in the Start menu: it opens the port the service listens on. If that does not open either, look at the
  service **OpenXClient** in *Services*: is it running? If it stops right after starting, the last lines of
  `openxclient.log` say why (often: the port is used by another program; uninstall, then install again with `PORT=<another>`: the data
  folder stays. Running the same installer again only repairs). Windows starts a service that could not start twice more, half a minute apart,
  and then leaves it stopped until it is started by hand. An installation onto a port that is taken ends with the message that the service
  could not be started and changes nothing: run it again with `PORT=<another>`.
- **After a [change of the port](../../start/installation/#change-the-port)** nobody gets to the page: a firewall on the
  way may block the new port. Change it back on the computer of the service. If that is not possible either, stop the
  service, run `openxclient.exe --reset-port` once in an administrator command line (it says "The port set in the page
  was removed." and ends) and start the service again: it listens on the port it was installed with.
- **It opens there but not from another computer**: a firewall. The installer opens the Windows firewall in the
  profiles Domain and Private only. If Windows holds the network of the server for **Public**, change that, or
  uninstall and install again with `FIREWALLPUBLIC=1` (the data folder stays); see [Firewall and port](../../start/installation/#firewall-and-port).
- **Use `https://`**, not `http://`. The service does not answer plain HTTP.
- **The browser warns about the certificate**: expected with the certificate the service made itself. See
  [Certificate and HTTPS](../../start/installation/#certificate-and-https).
- **The certificate ran out and the browser no longer lets you in**: put a
  [PFX file into the data folder](../../start/installation/#without-the-page-a-pfx-file-in-the-data-folder), or
  open the page on the computer of the service, continue past the warning and replace the certificate on the
  Configuration page.

## "The service does not answer"

The page could not reach the service ("The service does not answer. Is it running?"). While the service starts
or restarts this lasts a few seconds: load the page again. If it stays, the service is not running; see above.

## A sign-in is refused

The sentences are listed under [When a sign-in is refused](../../start/signing-in/#when-a-sign-in-is-refused).
In short:

- **"Wrong user name or password"**: try the login in Management Client. A Windows account is typed as
  `DOMAIN\name`, a local one of the management server as `.\name`.
- **"Too many wrong attempts. Wait a minute"**: wait a minute. Somebody, or some program, tried too many wrong
  passwords; the log shows from which address.
- **"You cannot sign in here: …"**: the role lacks *Connect* and *Read* under Management Server.
- **The user is off shift** on a work schedule: deactivated until the shift starts.
- **"The Milestone management server did not answer. The log of the service says more."**: see the next
  section. The page does not say more on purpose, because it is shown to people who are not signed in; the log
  has the cause.

## Milestone is not answering

The status at the bottom left says **Not answering** and "Milestone is not answering, trying again in N s".

After five requests in a row without an answer from the management server, OpenXClient stops asking: for 5
seconds, then 10, 20, 40 and at most 60. Then one request tries; when it is answered, everything goes on.
Meanwhile the page asks nothing by itself, and what you try is answered at once with the time to wait. This is
on purpose: a server that is out of breath recovers sooner when nobody hammers it.

What to check:

- Is the **Management Server** service running, and its SQL Server?
- Does the computer of the service reach it? **System > OpenXClient > Configuration** shows the address.
- A management server whose database connections are used up answers nothing for a minute and then with an
  error page. It recovers within seconds once the load stops. If this happens while many permissions are being
  saved somewhere else (a script, another tool), stop that.

The pictures of people who are watching go on meanwhile.

## The connection to Milestone cannot be saved

On the first-setup card and on the Configuration page the reason is said in a sentence:

| The page says | |
| --- | --- |
| "The name in … does not resolve to an address." | Spelling, DNS: does the computer of the service find the server by that name? |
| "The computer at … refused the connection: nothing listens at this address and port." | Wrong port, or the management server is not running |
| "… did not answer in time." | A firewall between the two, or a wrong address |
| "Its certificate is not trusted by this computer" | **Accept untrusted certificates**, or make the computer trust it |
| "This address sends on to …. Type that address." | The server redirects, for example from `http://` to `https://`. Type the address it names. |
| "No Milestone management server answers at …" | Something else answers there |

The service account must be a **basic user** or a Windows account in the **Administrators** role.

## The service account no longer works

Its password was changed, or the account was deactivated or deleted. Work schedules and reports stop, and the
status says **Not connected**.

- An administrator who can still sign in: **System > OpenXClient > Configuration**, type the new password, **Save
  and connect**.
- If nobody can sign in: on the computer of the service, in an administrator PowerShell, stop the service, start
  the program once by hand with `--reset-connection` (it says "The stored service account was removed." and ends)
  and start the service again:

  ```powershell
  Stop-Service OpenXClient
  & "C:\Program Files\OpenXClient\openxclient.exe" --reset-connection
  Start-Service OpenXClient
  ```

  `--reset-connection` forgets the stored service account and nothing else. The page then asks for the
  [first setup](../../start/installation/#first-setup) again. A service that was left running goes on with the
  account it had until it is restarted, while its page already asks for the first setup: restart it.

## The first setup is asked again by itself

The stored password of the service account can be read only by the Windows account that stored it, on that
computer. After the data folder was copied to another computer, or the service was made to run as another
account, the log has one error line about it and the page asks for the first setup. Do it again; everything
else is kept.

## A recording server shows Not connected

The service talks to every recording server directly, on its port (7563 unless changed). Without that there is
no status, no picture, no recording and no PTZ for its cameras.

- **System > OpenXClient > Configuration**, **Recording servers**, **Check** says which servers are reached.
- The service uses the address Milestone has for the recording server. From the computer of the service that
  name must resolve and the port must be open.
- A server that answered before is shown **Not connected** only after three failures in a row, so that one
  refused call of a busy server is no outage; one that has not answered since the service started is shown at once.
- After failures the service waits before it tries again: 10 and 20 seconds, a minute, then five minutes.

## No picture

A cell says why; see [When there is no picture](../../viewing/live/#when-there-is-no-picture). Besides:

- **The tag JPEG and a slow picture**: the browser cannot decode the camera's codec. H.265 needs a browser and
  a graphics card that decode it; Chrome and Edge on current hardware do.
- **Privacy mask**: the mask of the camera could not be read, so the camera is not shown, on purpose. A camera
  whose mask can be read is shown with the mask painted over it.
- **Too many live views / Too many viewers**: the [limits](../limits/#video).

## Recordings

- **The timeline is empty but pictures play**: your role lacks *Read sequences* for the camera.
- **"Not played: recordings are played for N cameras at once…"**: the [limit](../limits/#video) of cameras in
  one archive session.
- **An export fails with a sentence** about free space or the total size: the disk of the service is nearly
  full or the exports of everybody have reached their [limit](../limits/#exports). Exports are deleted after 24
  hours by themselves.

## "Too many requests of this kind. Wait a moment"

Some reads cost Milestone or a recording server more than others and are limited per person and minute. Wait a
moment. See [Limits](../limits/#per-person-and-minute).

## Saving permissions is slow

One device a second, on purpose; see [Roles](../../guide/roles/#devices).

## Work schedules do not switch users

- Is the schedule **Active**?
- Is the status **Connected**? The service account must work.
- Is the user a basic user and not in an administrator role?
- The clock that counts is the one of the computer of the service.

Activity shows every activation and deactivation with its reason.

## A report was not written

The Reports page says when the folder cannot be written. The folder must be on a drive of the computer of the
service and writable for `NT SERVICE\OpenXClient`; see [Reports](../../guide/reports/#the-folder).

## "Install as app" does not show

See [Install as app](../../start/install-as-app/#when-the-button-does-not-show).

## Still stuck

Download a [server report](../../guide/activity-log/#server-report), read it, and open an issue in the
repository of the project with what you did, what you expected and what the page said.
