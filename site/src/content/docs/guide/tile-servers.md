---
title: Tile servers
description: Where the pictures of a geographic map come from in OpenXClient, what to enter for OpenStreetMap, a server of your own or another provider, and what the service does and does not keep.
---

A **geographic map** in OpenXClient draws its ground from a **tile server** that an administrator sets under
**Visuals > Maps > Tile Servers**. Until one is set, a geographic map says "No tile server set. Add one to draw a
map." and still lets you place cameras on it.

Only the OpenXClient service talks to the tile server. Your browser asks the service for each tile, and the service
calls the provider with the address and the key you entered. The key is stored sealed and is never shown again.

## Add a tile server

**New tile server** opens a wizard:

1. **Source**: OpenStreetMap, your own server with raster tiles or with a vector style, a tile server named in one of
   your **Smart Client profiles**, or another one. It is a start only: a later change of the profile changes nothing here.
2. **Address**: the addresses this source needs. OpenStreetMap needs none, so the step is left out.
3. **Test**: OpenXClient asks the server and shows what came back, with the picture of a raster tile. You go on only when
   everything came back.
4. **Entry**: the name, the attribution and how the entry is used.

**Edit** opens an entry as one form.

## An entry

| Field | What to enter |
| --- | --- |
| **Raster address** | The address of one tile, with `{z}`, `{x}` and `{y}` where the zoom, column and row go: `https://tiles.example/{z}/{x}/{y}.png`. |
| **Vector style** | The address of the style (JSON). Its tiles use the tile address above (the vector tiles), its fonts the **Glyphs address** (with `{fontstack}` and `{range}`) and its icons the **Sprite address**. OpenXClient brings no fonts: your style's own are used. Sources of a style that are not vector tiles are left out. |
| **Allow untrusted certificate** | For a server of your own with a self-signed certificate. Off, the certificate must be one the computer of the service trusts. Leave it off for servers on the internet. |
| **Key** | Where the provider wants a key, write `{key}` in the address and type the key here. |
| **Attribution** | The text the map shows in its corner, as the provider asks. |
| **Dark theme uses** | Another entry for the dark theme. With none, the same entry is used for both themes. |
| **Search address** | Optional: a Nominatim-compatible address with `{q}` where the text goes, for example `https://geocoder.example/search?format=jsonv2&limit=8&q={q}`. The search box on a map looks for places with it when you press Enter. |
| **Active** | The entry the maps draw from. One entry is active. |

Addresses begin with `https://` or `http://`. With `http://` nothing is encrypted between the service and the tile
server, a key included: use it in your own network only. The server may be on the internet or in your own network; on
the computer of OpenXClient itself write `localhost` with the port of the
tile server. Redirects are not followed. PMTiles files are not supported.

An entry is saved only when the server answers: OpenXClient asks for the tile of the whole world (zoom 0), and for the
style, the sprite and the search if you gave them. If that fails, the dialog says why and nothing is saved.

A server that holds only a region may have no tile of the whole world. Then you are asked for **a place the server has a
map of**: latitude, longitude and zoom. It is used for the test only and is not kept.

## Cameras from Smart Map

If cameras are placed in Milestone's Smart Map already, open a geographic map under **Visuals > Maps**, move it to the
part you want, press the plus in the bar on its left and choose **Add cameras from Smart Map…**. It lists the cameras in sight that are not on your map yet;
those you leave ticked are added with their place and view cone. It is a copy: move them as you like, Smart Map stays as
it is, and a later change there changes nothing here.

## OpenStreetMap

The OpenStreetMap preset uses the public server at `tile.openstreetmap.org`. It is meant for **light use only**: read
the [tile usage policy](https://operations.osmfoundation.org/policies/tiles/) before you use it for more than a few
people. For a busy system use a provider that sells tiles or a server of your own.

## What the service keeps

Nothing. Each tile is fetched when your browser asks for it and passed on; the service stores no tile and fetches no
neighbouring tile or zoom level ahead. The provider's own caching headers are passed on, so your browser may keep a tile
as long as the provider allows.

Providers' terms differ, and some do not allow tiles to pass through a server. Whether yours does, and whether your use
is within them, is your own responsibility.
