---
title: Install as app
description: OpenXClient as an app in a window of its own, from Chrome or Edge. What it needs and what it does not do.
---

Chrome and Edge can install OpenXClient as an app: it then opens in a window of its own, with its own icon in
the taskbar and the Start menu.

## Install

When the browser offers it, **Client Settings**, in the menu of the round button at the top right of the Viewing mode, have **Install as app**. Press **Install** and confirm the browser's question. The row is gone
once the app is installed.

## When the button does not show

A browser offers installation only for a page it holds for secure:

- the page is opened with a **certificate the browser trusts**, or as `https://localhost:5290` on the computer
  of the service,
- the app is not installed yet,
- the browser is Chrome or Edge. Firefox and Safari do not offer it this way.

With the self-signed certificate that OpenXClient makes at the first start, the browser does not offer it from
another computer. Set up a trusted certificate first:
[Certificate and HTTPS](../installation/#certificate-and-https).

## What the app is

The same page in its own window. It needs the service and the network exactly as the browser does: nothing works
offline, and nothing of your system is kept on the computer of the app. You sign in as in the browser.

To remove it, use the menu of the app window (*Uninstall OpenXClient*) or *Settings > Apps* of Windows.
