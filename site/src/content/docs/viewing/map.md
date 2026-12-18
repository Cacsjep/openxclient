---
title: Map
description: The cameras of Milestone's Smart Map on a map in the Viewing mode of OpenXClient, on the tile server your Smart Client profile names.
---

The **Map** shows where your cameras stand and what each one covers, on the same map background as Smart Client. It
only shows: cameras are placed, and backgrounds are set up, in Milestone's own clients.

## Opening it

Press **Map** in the tree of the Viewing mode (under the cameras), choose **Map** in the smart bar, or open a link
that ends in `#viewing/map`. It opens in a tab of its own.

A view that has a Smart Map pane shows the same map in that pane.

## What it shows

- **The background** is the OpenStreetMap tile server of your Smart Client profile, the profile of your role in
  Milestone (Management Client: the profile's **Smart map** tab, **OpenStreetMap server**). When the profile offers
  none, the map has a plain background and says why in its corner. Only an `https` server is used: the browser loads
  the tiles itself.
- **Cameras** that Milestone places on its map and that you may see, as a dot in the colour of their state (green
  online, red offline, grey otherwise) with the area they cover. Rest the pointer on a dot to see the camera's live
  picture, name and state in a small card; a press opens it in a tab of its own.
- **Go to** lists all cameras and the locations saved in Smart Map.

Drag to move the map, use the wheel, a double click or **+** and **−** to zoom. With the focus on the map, the arrow
keys move it and **+** and **−** zoom.

## Limits

- Bing Maps and Google Maps are not offered: the keys Milestone keeps for them are for Smart Client and are never sent
  to a browser. Milestone Map Service and the basic world map are not offered either.
- Custom overlays (pictures, shapefiles, CAD drawings) and links of Smart Map are not shown.
- Cameras are not placed or turned here. Do that in Smart Client or the Management Client.
- A Smart Map pane of a view starts with all cameras in sight, not where it was left in Smart Client.
- A user in several roles gets the profile of the first of their roles by name; Milestone may choose another.
