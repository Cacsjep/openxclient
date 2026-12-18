---
title: Tile servers
description: Where the pictures of a geographic map come from in OpenXClient, what to enter for OpenStreetMap, a server of your own on a public address or another provider, and what the service does and does not keep.
---

A **geographic map** in OpenXClient draws its ground from a **tile server** that an administrator sets under
**Visuals > Maps > Tile Servers**. Until one is set, a geographic map says "No tile server set. Add one to draw a
map." and still lets you place cameras on it.

Only the OpenXClient service talks to the tile server. Your browser asks the service for each tile, and the service
calls the provider with the address and the key you entered. The key is stored sealed and is never shown again.

## An entry

| Field | What to enter |
| --- | --- |
| **Start from** | A preset only fills the form below: **OpenStreetMap**, **Own server** (raster tiles, or a vector style) or **Custom**. Nothing is called when you choose one. |
| **Raster address** | The address of one tile, with `{z}`, `{x}` and `{y}` where the zoom, column and row go: `https://tiles.example/{z}/{x}/{y}.png`. |
| **Vector style** | The address of the style (JSON). Its tiles use the tile address above (the vector tiles), its fonts the **Glyphs address** (with `{fontstack}` and `{range}`) and its icons the **Sprite address**. OpenXClient brings no fonts: your style's own are used. Sources of a style that are not vector tiles are left out. |
| **Key** | Where the provider wants a key, write `{key}` in the address and type the key here. |
| **Attribution** | The text the map shows in its corner, as the provider asks. |
| **Dark theme uses** | Another entry for the dark theme. With none, the same entry is used for both themes. |
| **Search address** | Optional: a Nominatim-compatible address with `{q}` where the text goes, for example `https://geocoder.example/search?format=jsonv2&limit=8&q={q}`. The search box on a map looks for places with it when you press Enter. |
| **Active** | The entry the maps draw from. One entry is active. |

Addresses begin with `https://` and the service calls only addresses that resolve to public internet addresses: never
this computer, a private network (a server that has only a name or an address inside your own network does not work)
or the service itself. Redirects are not followed. PMTiles files are not supported.

## OpenStreetMap

The OpenStreetMap preset uses the public server at `tile.openstreetmap.org`. It is meant for **light use only**: read
the [tile usage policy](https://operations.osmfoundation.org/policies/tiles/) before you use it for more than a few
people. For a busy system use a provider that sells tiles or a server of your own that has a public address.

## What the service keeps

Nothing. Each tile is fetched when your browser asks for it and passed on; the service stores no tile and fetches no
neighbouring tile or zoom level ahead. The provider's own caching headers are passed on, so your browser may keep a tile
as long as the provider allows.

Providers' terms differ, and some do not allow tiles to pass through a server. Whether yours does, and whether your use
is within them, is your own responsibility.
