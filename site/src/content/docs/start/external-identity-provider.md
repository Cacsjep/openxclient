---
title: Sign in with an external identity provider
description: Let people sign in to OpenXClient with the account of your organisation (Microsoft Entra ID or another OpenID Connect provider), set the provider, its claims and roles up in OpenXClient, and find out what is wrong when it does not work.
---

Milestone XProtect can let an **external identity provider** check who somebody is: Microsoft Entra ID, or any other
provider that speaks OpenID Connect. People then sign in with the account of their organisation, with whatever it asks
for (two steps, a security key), and their roles in Milestone follow from what the provider says about them.

When Milestone has such a provider, the sign-in card has a second button. Your own Milestone login works beside it as before.

![The sign-in card with the button of an identity provider](../../../assets/screens/sign-in-external.png)

How it works: the button leads to Milestone's own sign-in page, and from there to the provider. The provider sends you
back to Milestone, and Milestone sends you back to OpenXClient. **OpenXClient never sees your password.**

## What you need

- The management server has an address that starts with `https://`, and its certificate is trusted by the browsers.
- OpenXClient is opened with `https://`.
- The management server reaches the provider.
- You are in the **Administrators** role of Milestone, and may register an application at the provider.
- For one step the **Management Client**: Milestone offers no other way to enter the address of a web client.

Open **Security > External identity provider**. **Redirect addresses** at the bottom shows the two addresses you
need in the steps below, each with **Copy**.

![The page External identity provider with the settings, the claims and the redirect addresses](../../../assets/screens/identity-provider.png)

## 1. At the provider

Register an application of the kind *web*. What every OpenID Connect provider needs or gives:

| | |
| --- | --- |
| Redirect address (callback) | The address under **At the identity provider**: the management server, `/idp`, and the callback path, such as `https://vms.example/idp/signin-oidc` |
| Way of signing in | Authorization code, with a client secret |
| You note down | The authority (issuer), the client ID and the client secret |
| Claims | What names the user, and what their roles in Milestone go by |

People must be able to open the redirect address in their browser. When they reach the management server under another
name than OpenXClient does, register that address as well.

### Example: Microsoft Entra ID

1. In the Entra admin center open **App registrations** and press **New registration**. Give it a name and choose who may sign in (usually only your organisation).
2. Under **Redirect URI** choose **Web** and paste the address under **At the identity provider**.
3. Note down **Application (client) ID** and **Directory (tenant) ID**.
4. Under **Certificates & secrets** make a **client secret** and copy its *value* at once. It is shown only now, and it has an end date: put it into your calendar.
5. Under **App roles** make a role for each group of people, for example with the value `vms-guards`. Then give users or groups these roles under **Enterprise applications > your application > Users and groups**.

The roles arrive at Milestone as the claim `roles`.

## 2. In OpenXClient

On **Security > External identity provider** press **Add identity provider**:

| Field | | With Entra ID |
| --- | --- | --- |
| **Name** | What the button of the sign-in card says after "Sign in with" | `Entra ID` |
| **Authority** | The address of the provider, with `https://` | `https://login.microsoftonline.com/<tenant ID>/v2.0` |
| **Client ID** | | Application (client) ID |
| **Client secret** | Goes to Milestone and is never shown again | The value of the secret |
| **Claim for the user name** | The claim Milestone makes the name of the user from | `preferred_username` |
| **Scopes** | What Milestone asks the provider for, with spaces between | `openid profile email` |

After that the page has three more settings: **Enabled**, **Callback path** (its end of the redirect address; change it
at the provider too) and **Ask for the login every time** (off: whoever is signed in at the provider already goes straight
through). To change the secret, type the new one; an empty field keeps the old one. Milestone takes one
identity provider.

### Claims

Under **Claims** press **Add claim…** for each claim a role shall go by, exactly as the provider names it: `roles` in the
example. The display name is only for you. With **Case-sensitive** on, `VMS-Guards` is not `vms-guards`.
The roles that go by a claim stand beside it.

### Roles

Open a role under **Security > Roles**, choose the tab **Claims**, press **Add claim…**, pick the claim and type its
value: `roles` and `vms-guards`. Everybody who comes with that value has the role.

![The tab Claims of a role](../../../assets/screens/role-claims.png)

Do this for every role, also for **Administrators** if somebody shall administer Milestone this way. Whoever comes
without a fitting claim has no role and cannot sign in. The role needs *Read* on cameras, or *Connect* and *Read* under Management Server, as
for [everybody else](../signing-in/#who-may-sign-in).

## 3. At Milestone, once

Milestone sends people back only to addresses it knows. This list is the one thing that can be changed in Management Client only:

1. Copy the address under **At Milestone**. It is the one you opened OpenXClient with, such as `https://oxc.example:5290/index.html`.
2. In Management Client open **Tools > Options > External IDP**.
3. Under **Redirect URIs for web clients** press **Add** and paste it. Leave the other entries as they are: Milestone's Web Client needs its own.
4. Open the page in OpenXClient again. It says **Entered** beside the address.

Do it for every address people open OpenXClient with: the name of the computer, its full name and its IP address
are three different addresses.

## 4. Try it

1. Open OpenXClient in a private window, at an address you entered.
2. Press **Sign in with …** and sign in at the provider.
3. You are back in OpenXClient, signed in. Your name has "(external)" behind it, so nobody is mistaken for a basic user
   or Windows account of the same name.

Keep the window you configure in open until it works, and keep at least one administrator with a Milestone login of their own.

## What to know

- **Roles follow the provider at the next sign-in.** Somebody who gets or loses an app role there has or loses the role
  in Milestone when they sign in again.
- **Remember me** works here too, as long as Milestone renews the sign-in. When it does not, the page says
  "Milestone no longer renews your sign-in through the identity provider. Sign in again."
- **Signing out** ends the session in OpenXClient, not the one at the provider.
- **Deleting the provider locks out everybody who signs in through it.** When you add it again they get new accounts:
  their private views and what was set for them do not come back. To stop it for a while, switch **Enabled** off.
  Milestone deletes a provider only when it has no claims, and removes a claim only when no role goes by it.

## When it does not work

| What you see | What to do |
| --- | --- |
| No second button on the sign-in card | Milestone has no provider, it is not **Enabled**, or the management server does not answer. A change can take a minute to show. |
| "Milestone does not send anybody back to this page yet. …" | The address in the sentence is missing in the list of [step 3](#3-at-milestone-once), or differs from it: another name, another port, `/index.html` missing. |
| "Signing in through an identity provider needs this page to be opened with https://" | The sign-in through a provider works over `https://` only. |
| An error page of the provider that names the redirect address (Entra ID: AADSTS50011) | The address at the provider is not the one under **At the identity provider**, letter by letter. |
| Milestone's own page says "An unexpected error has occurred." | The management server cannot reach the provider or does not trust its certificate, or the **Authority** is wrong. Open `<authority>/.well-known/openid-configuration` in a browser **on the management server**: it must show a text without a certificate warning. |
| The provider accepts you, then Milestone shows an error | Mostly the client secret: wrong, its ID copied instead of its value, or past its end date. Type a new one. |
| "You cannot sign in here: …" | No role goes by what the provider said about you. Compare the claim and its value with the tab **Claims** of the role, capital letters too, and check that the role allows *Read* on cameras, or *Connect* and *Read* under Management Server. |
| "This sign-in is not known here any more: …" | You took longer than ten minutes, went back in the browser, or began in another browser. Start again. |
| "The sign-in through … was cancelled." | You pressed Cancel at the provider. |
| "Milestone did not finish the sign-in through …" | An administrator finds more in the [log](../../guide/activity-log/#log), in the lines with `external sign-in`. |
| "The answer of Milestone's identity server could not be checked, so nobody was signed in. …" | The same. The line in the log says what did not fit; `it has expired` means that the clocks of the two computers differ. |
