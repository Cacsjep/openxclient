---
title: Security
description: How OpenXClient handles logins, passwords, sessions, permissions, its certificate and its data, in plain words.
---

## The short version

- Everybody signs in with their **own Milestone login**. Milestone decides what each person may do.
- Passwords of people are kept **in memory only**, never on disk.
- The page is served over **HTTPS only**.
- What is OpenXClient's own and not Milestone's is for **administrators only**, reading included.
- The service runs as a **Windows account of its own**, and only that account can read the stored password of
  the service account.
- Every change is **written down** with a name.

## Signing in

- A sign-in asks Milestone for a token with your user name and password. OpenXClient has no users and no
  passwords of its own.
- Your password stays in the memory of the service while you are signed in, because Milestone's token must be
  renewed every hour. It is never written to disk, to the log or to Activity, and never sent back to the
  browser. When your session ends, it is overwritten in memory. A restart of the service signs everybody out.
- The browser keeps a session cookie that scripts cannot read and that is sent to this service only. With
  **Remember me** the browser also keeps your user name.
- Sessions end by themselves: after 12 hours without use and after 24 hours at the latest; with **Remember me**
  after 30 days without use and 90 days at the latest. A user has at most 10 sessions.

### Guessing passwords

Wrong passwords are counted before Milestone is asked: 5 a minute for one user name from one address, 20 a
minute from one address, 100 a minute from everywhere. Beyond that the answer is "Too many wrong attempts. Wait
a minute". A right password is never counted, and the computer of the service itself is counted by user name
only, so an administrator at the console gets in while somebody floods the page from outside. A request that
came through a proxy is not taken for the computer of the service, as long as the proxy says so with a
forwarding header (`X-Forwarded-For`, `Forwarded`, `X-Real-IP`, `Via` or `X-Forwarded-Host`). A proxy on the
computer of the service that adds none of them cannot be told from the console: have it send one. Every wrong
password is answered slowly.

Milestone's own rules for locking accounts apply as well; OpenXClient never repeats a password Milestone
refused.

### Windows accounts

The password of a Windows account is never sent to Milestone. Windows itself proves it to the management server
(NTLM, or Kerberos where a domain offers it), only to the management server of the Configuration page, on a connection of its
own for each sign-in, bound to the certificate of that server. One account has one count of wrong passwords however its
name is written, and a login that failed as a Windows account is never tried as a basic user, or the other way round.

### External identity provider

- The sign-in through an [external identity provider](../../start/external-identity-provider/) happens on the pages of the
  provider and of Milestone. OpenXClient sees no password, and the browser gets no token: the service fetches it from Milestone itself.
- What comes back in the address of the page is a code that is good once, for this one sign-in, in the browser that began it,
  for ten minutes. The page takes it out of the address at once.
- The service checks who signed the answer, for whom, and that it belongs to this sign-in, before anybody is signed in.
- Before the sign-in the page learns only the name of the provider.
- The client secret goes to Milestone and is kept there; OpenXClient neither stores nor shows nor logs it.

## Who may do what

- What you read and change on Milestone's things goes to Milestone **with your login**. A refusal by Milestone
  is passed on to you as a sentence. Milestone's audit log shows your name.
- Recordings are played, looked up and exported **with your login** too: the recording server itself refuses what you
  may not play.
- What everybody shares (the tree, the status, live video) is read once with the service account and then **cut down
  to what you may see** in Milestone. Video permissions are checked again every 20 seconds while a picture
  runs.
- **Administrators only**: Activity, reports, user groups, work schedules, XVideo-Wall entries, the log, the connection, the
  certificate, the server report. Milestone cannot guard these, so the service does: they are refused to
  everybody who is not in the Administrators role, whatever a page asks.
- Whether you are an administrator is **asked again** from Milestone at the latest every five minutes of use.
  A refusal to answer counts as no. Only silence (Milestone not reachable) keeps the last answer, for 15
  minutes at most.
- The software licence code is shown in full to administrators only.

## The service account

- One Milestone basic user (or a Windows account) in the Administrators role, stored at the first setup, for what runs without a
  person: work schedules, reports, status, cleaning up.
- Its password is stored **sealed with Windows data protection for the account the service runs as**. Another
  account of the computer cannot unseal it; a copy of the database on another computer is worthless for it.
- The first setup is possible **only from the computer of the service** (`localhost`, not through a proxy).
  Until it is done, any user of that computer can do it: do it right after installing.
- Give the service account a long password of its own and use it for nothing else.

## The service

- It runs as `NT SERVICE\OpenXClient`, a virtual service account that Windows makes for this service: not
  Local System, no password, nobody can sign in with it.
- The data folder `C:\ProgramData\OpenXClient` is open to SYSTEM, the Administrators and that account only. The
  key of the certificate has these rights of its own. At its start the service writes a warning to its log when
  anybody else may read the folder. The installer does not use a folder of that name that somebody else could have
  made or changed: it [sets it aside](../../start/installation/#a-data-folder-that-is-there-already).
- The firewall rule is for the program, on the port it listens on, in the network profiles Domain and Private; Public only if you ask for it
  ([FIREWALLPUBLIC](../../start/installation/#options-on-the-command-line)).
- Data of a build under the earlier name is [taken over](../../start/installation/#coming-from-a-build-under-the-earlier-name)
  only after every folder and file was checked: each must belong to SYSTEM, the Administrators or the account
  of the service, and nobody else may be allowed to write there. A PFX file or its password is never taken,
  and nothing is taken while the old service runs.

## The page

- HTTPS only, with a [certificate](../../start/installation/#certificate-and-https) of the service's own or
  yours.
- A request that changes something is taken only when it comes from the page of this service. Other websites
  cannot read from it or act through it, and the page cannot be shown inside another page.
- The page loads nothing from the internet: no fonts, no scripts, no statistics.
- The service asks GitHub once a day for the newest version, unless you
  [switch it off](../../start/installation/#update). The request carries nothing about your system, and nothing is
  installed by itself.
- Answers of the service are never cached. The [installed app](../../start/install-as-app/) keeps nothing
  either.

## Towards Milestone

- The service checks the certificate of the management server and of the recording servers. **Accept untrusted
  certificates** on the Configuration page switches that off for systems with self-made certificates; prefer to
  make the computer of the service trust them.
- An address that starts with `http://` works, with a warning: passwords then travel unencrypted between the
  service and the management server.
- The service follows no redirect.
- It is careful with the management server: at most six requests at once for everybody together, permission
  changes one a second, and a pause when the server stops answering
  ([Limits](../limits/#towards-milestone)).

## Secrets

- Passwords, tokens, cookies, private keys and licence codes are removed from every line of the log and never
  appear in Activity or in an error message.
- Passwords of devices that you type when adding hardware are passed to Milestone and not kept. Milestone
  keeps a record of such a task with the password in it until the record is cleaned up; OpenXClient cleans up
  after every task it started, and again by a timer if that failed.
- The [server report](../../guide/activity-log/#server-report) carries none of these, and with **Anonymise** no
  names and addresses either.

## What is written down

- Milestone's audit log has every change with the name of who was signed in.
- [Activity](../../guide/activity-log/) has the same, in OpenXClient's words, and also who watched which camera
  live or in the archive, PTZ moves, snapshots and exports.
- The [log](../../guide/activity-log/#log) has every request.

## Exports

An export is written on the disk of the service and can be downloaded by the person who made it, within
24 hours, and only while Milestone still lets that person export the camera. Ten minutes after the download that took the whole
file the export is deleted from the service. The file itself is an ordinary video file,
not encrypted and not signed.

## The installer

The installer of this release is **not signed**. Check it against `SHA256SUMS.txt` of the release before you
run it; see [Download](../../start/installation/#download).

## Reporting a problem

Report a security problem privately, as `SECURITY.md` in the repository of the project describes, not as a
public issue.
