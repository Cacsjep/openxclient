---
title: Users
description: Milestone basic users and Windows users in OpenXClient. Create, change password, activate, deactivate, delete, and see their roles and warnings.
---

**Security › Users** in the tree has:

- **Basic users**: the basic users of Milestone.
- **Windows users**: Windows accounts OpenXClient knows of.
- **Not in any group**: users in none of OpenXClient's [user groups](../user-groups/).
- **User groups**: see [User groups](../user-groups/).

When users have a [warning](#warnings), **Security › Warnings** stands above Users and lists them; the groups and roles they are in do not repeat it.

Somebody who is not an administrator sees the folder as **Users**, with the first two entries, and can read.
Basic users are Milestone's own: what you change here is changed in Milestone, and Milestone lets only members
of the Administrators role create and change them.

## The list

A list of users is a directory: a card per user under the first letter of the name, with the letters at the side
to jump to. A card has the user's state with an icon and a word, and their roles and user groups as chips. The
search icon among the buttons of the page opens **Search users…**. Press a card for the user's page; **Ctrl** and
**Shift** choose several, and the right mouse button opens the menu of the chosen users.

## The page of a user

- Whether it is a **Basic user** or a **Windows user**, and its account name.
- Notes at the top: the user is in an administrator role; **Off shift** or **On shift now** when a
  [work schedule](../work-schedules/) decides; **Deactivated** when the user cannot sign in to Milestone.
- **User groups** with **Add to group** and **Remove**.
- **Roles**: every role of the user, each a link.

## New basic user

**New basic user…**: **User name**, **Description**, **Password** twice, whether the user has to set a **New password at the next sign-in**, and the user groups to put the user
into. **Create user** makes the user in Milestone.

What Milestone refuses is said in a sentence: a name that is taken, a password that is too simple.

To give the user permissions, put them into a role: drag the user onto a [role](../roles/) in the tree, or use
**Members** in the role editor.

## Edit user

**Edit user** on the page of a basic user:

- **Description**
- **New password** and **Repeat password**. Leave empty to keep the password.
- **New password at the next sign-in**. The user signs in with the old password once more, and the sign-in page of
  OpenXClient asks for a new one right there; Milestone's own clients ask for it too. A password that you type here does not switch it off.
- **Activated (can sign in to Milestone)**. Switched off, the user is locked in Milestone and cannot sign in
  with any client.
- **Delete user** deletes the basic user in Milestone, after a question.

What OpenXClient refuses:

- deactivating **yourself** or the **service account**, or asking either for a new password at the next sign-in,
- switching a user who is on a work schedule: the shifts decide when this user can sign in.

A user cannot be renamed: Milestone does not take another name for a basic user.

## Several users at once

In the tree, hold **Ctrl** or **Shift** to choose several users. Drag them onto a role, onto a user group, or
onto **User groups** to make a new group of them. The menu of the chosen users deletes them all, after one
question that names them. **Del** takes the chosen users out of the group or role they are shown under; in the
list of basic users it deletes them, after the same question.

## Warnings

A user in several roles gets a warning: "In N roles: …. Milestone adds up the permissions of all of them." This
is easy to overlook: a user in a restricted role and in a generous one has the generous permissions.

Where that is intended, an administrator takes the warning away: **Dismiss** on the page of the user, **Dismiss warning** in the
menu of one or several users, or **Dismiss all…** on **Security › Warnings**. It is then gone for every administrator, and comes back
only when the user gets another role.

## Users of an identity provider

Somebody who signs in through an [external identity provider](../../start/external-identity-provider/) has a user in Milestone from
the first sign-in on. Milestone makes it; its password and login belong to the provider, and its roles follow from the claims.

## Windows users

Windows (Active Directory) accounts are not read from Milestone as a list. A Windows user shows here when it is
a member of a role or of a user group.

**Add Windows accounts…** (administrators) lists the users and groups of the computer the service runs on and,
where that computer is in a domain, of the domain, each on a tab. Type to search and tick the accounts. An
account that is not listed (of another domain, for example) is typed whole, as `DOMAIN\user` or `user@domain`: it
shows as a row of its own to tick. Then choose the role or the user group they go into and press **Add**. A name
Windows does not know stays ticked. The same button stands in the **Members** dialog of a role: the accounts chosen
there are in the list, ticked, and join the role with **Save**.

The list is what Windows shows the account of the service; of a domain it holds users and global groups. Listing
the accounts of a domain has not been tested against a real domain yet.

A Windows user

- can be put into roles and user groups,
- cannot be activated or deactivated here, and is never deactivated by a work schedule,
- signs in to OpenXClient as `DOMAIN\name`; see [Signing in](../../start/signing-in/#windows-accounts).
