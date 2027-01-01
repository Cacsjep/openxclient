---
title: Data storage
description: Data points keep their values over time in OpenXClient. Which are stored and how often, the limits of size and time, and where the history is shown.
---

The data points you choose on **Data storage** keep their values over time. Without it a
[data point](../xrules/#data-points) has only the value of now. Only administrators see the page.

The history is shown:

- as [charts on a dashboard](../../viewing/dashboards/#charts),
- when you [look back at a dashboard](../../viewing/dashboards/#looking-back) or [at a map](../../viewing/maps/#looking-back),
- on [overlays over recordings](../../viewing/overlays/#over-recordings),
- as the [tail of a moving item](../../viewing/maps/#moving-items).

Whoever sees the dashboard, the overlay or the map sees the history of what it shows.

## Store data points

1. In the tree, open **XRules** under **Rules and events**, then **Data storage**.
2. Press **Add data points…**, tick the data points and press **Add**.
3. Set **Keep** of each in its row. It is stored at once.

| Keep | What is written |
| --- | --- |
| **On change** | Every change, at most one a second. What a switch, a text or a position has when it is added. |
| **Every 1, 5, 10 or 30 seconds**, **every 1, 5 or 15 minutes**, **every hour** | The value that holds at that time. A number has **Every minute** when it is added. |

A switch and a text are always stored on change: their **Keep** cannot be changed.

The table shows how many values each data point has stored and its oldest value, counted once a minute. In the list of
data points and in the table of a connector, a stored data point has the mark **Values are stored**.

## What is kept how long

Above the table stands how full the store is. **Limits…** sets its two limits. When either is reached, the oldest values
go first. A limit below what is stored deletes them at once and for good, and the page asks first.

| Limit | From | When not set |
| --- | --- | --- |
| **Size at most** | 100 MB to 100 GB | 2 GB |
| **Kept at most** | 1 to 3660 days | 365 days |

Within these limits, older values are kept less finely:

| | Kept |
| --- | --- |
| Every value as it was written | 30 days |
| A number as 5-minute values, with average, lowest and highest | 366 days |
| A number as hourly values | Until the limits |
| A change of a switch or a text | Until the limits |
| A position | 30 days |

## When nothing is known

A time in which the service did not run, or a value was not current (for example its connector lost the connection),
is shown as not known: a gap in a chart, a dash elsewhere. A stop of a few minutes may not show.

## Remove a data point

**Remove…** in its row asks what to do with its history: **Remove and keep values** leaves it until the limits remove
it, **Remove and delete values** deletes it at once. A data point that is deleted takes its history with it.

## Limits

- 200 data points.
- The history is in a file of its own, `datastorage.db`, in the
  [data folder](../../start/installation/#the-data-folder-backup-and-move). It is not in a
  [backup](../backup/); which data points are stored and the two limits are.

Changes on this page are written to [Activity](../activity-log/).
