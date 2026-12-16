# Security policy

OpenXClient sits beside Milestone XProtect and handles the logins of its users and a service account that is
in the Administrators role. We take its security seriously and are grateful for responsible disclosure.

## Supported versions

Only the **latest release** gets security fixes; there is no back-porting. Update to it before you report.

| Version | Supported |
| --- | --- |
| Latest release | Yes |
| Older releases | No |

## Report a vulnerability

**Do not open a public issue for a security problem.** Report it privately through GitHub's private
vulnerability reporting:

1. Open the repository's [Security tab](https://github.com/Cacsjep/openxclient/security).
2. Choose **Report a vulnerability**.
3. Describe the problem, the versions it affects and how to reproduce it.

Only the maintainers see that report. Do not post details anywhere public while it is open.

## What to include

- The OpenXClient version and the XProtect version (for example 2026 R2).
- What an attacker can do, and what they need for it (a signed-in user, the network, the computer of the
  service).
- Steps to reproduce, or a proof of concept.
- Lines of *System > OpenXClient > Log* or other details that help. Remove names, addresses and anything else of
  your system you do not want to share.

## What we do

- We **acknowledge** a report within **3 business days** and give a first assessment within **7 business days**.
- We practise **coordinated disclosure**: we fix the problem, publish a
  [GitHub security advisory](https://github.com/Cacsjep/openxclient/security/advisories) and credit you, unless
  you prefer not to be named.
- The fix ships in the next release, with a **Security** line in `CHANGELOG.md`.

## Scope

Anything that weakens how OpenXClient protects an XProtect system and the logins it handles, for example:

- the service accepting a request without a valid session, or a signed-in user doing what Milestone does not
  allow them (reading devices or video they may not read, changing what is reserved for administrators)
- a password, a token or the stored service account readable by someone who should not see it: in a response,
  in the log, in the activity log, in a server report, on disk
- the first setup or the service account being set from another computer
- a request from another site being taken as one of the page (cross-site request forgery), or script injected
  through a name or a value that comes from Milestone or a device
- the installer leaving the data folder readable for ordinary users

How OpenXClient handles logins and what it stores is described in the docs under *Security*
(`site/src/content/docs/help/security.md`).

Out of scope: problems in Milestone XProtect itself (report those to Milestone Systems), and attacks that need
administrative control of the computer of the service or of the management server already.

## Not signed yet

The installer is not code-signed. Every release has a `SHA256SUMS.txt`: check your download against it.
