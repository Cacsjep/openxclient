---
title: Tile servers
description: Where the pictures of a geographic map come from in OpenXClient, what to enter for OpenStreetMap, a server of your own or another provider, how to use a map file without any server, and what the service does and does not keep.
---

A **geographic map** in OpenXClient draws its ground from a **tile server** that an administrator sets under
**Visuals > Maps > Tile Servers**. Until one is set, a geographic map says "No tile server set. Add one to draw a
map." and still lets you place cameras on it.

Only the OpenXClient service talks to the tile server. Your browser asks the service for each tile, and the service
calls the provider with the address and the key you entered. The key is stored sealed and is never shown again.

## Add a tile server

**New tile server** opens a wizard:

1. **Source**: OpenStreetMap, OpenFreeMap (dark or streets), your own server with raster tiles or with a vector style, a tile server named in one of
   your **Smart Client profiles**, or another one. It is a start only: a later change of the profile changes nothing here.
2. **Address**: the addresses this source needs. OpenStreetMap and OpenFreeMap need none, so the step is left out.
3. **Test**: OpenXClient asks the server and shows what came back, with the picture of a raster tile. You go on only when
   everything came back.
4. **Entry**: the name, the attribution and how the entry is used.

**Edit** opens an entry as one form.

## An entry

![The page Tile Servers with three entries, one of them switched on](../../../assets/screens/tile-servers.png)

| Field | What to enter |
| --- | --- |
| **Raster address** | The address of one tile, with `{z}`, `{x}` and `{y}` where the zoom, column and row go: `https://tiles.example/{z}/{x}/{y}.png`. |
| **Vector style** | The address of the style (JSON). Its tiles use the tile address above (the vector tiles), its fonts the **Glyphs address** (with `{fontstack}` and `{range}`) and its icons the **Sprite address**. OpenXClient brings no fonts: your style's own are used. Sources of a style that are not vector tiles are left out. Where a style does not say how deep its tiles go, they are asked for up to zoom 14 and drawn larger from there on. |
| **Allow untrusted certificate** | For a server of your own with a self-signed certificate. Off, the certificate must be one the computer of the service trusts. Leave it off for servers on the internet. |
| **Key** | Where the provider wants a key, write `{key}` in the address and type the key here. |
| **Attribution** | The text the map shows in its corner, as the provider asks. |
| **Users can choose it as base map** | Users find it under **Base map** on a geographic map. |
| **Active** | The base map everybody starts with. One entry is active; without one no map is drawn. |

Addresses begin with `https://` or `http://`. With `http://` nothing is encrypted between the service and the tile
server, a key included: use it in your own network only. The server may be on the internet or in your own network; on
the computer of OpenXClient itself write `localhost` with the port of the
tile server. Redirects are not followed. PMTiles files are not supported; an MBTiles file is used through the entry [Local](#local-a-map-file-instead-of-a-server).

An entry is saved only when the server answers: OpenXClient asks for a tile of the whole world, or of Austria if
there is none, and for the style and the sprite if you gave them. If that fails, the dialog says why and nothing is saved.

## Local: a map file instead of a server

The entry **Local** is always in the list. With it OpenXClient is its own tile server: you upload one map file, and
geographic maps work without any way to the internet.

1. Get a map of your region as an **MBTiles** file. Vector files must be in the **OpenMapTiles** layout, which most
   providers of OpenStreetMap extracts use; raster files (PNG, JPEG or WebP tiles, for example satellite pictures) are
   taken as they are. OpenXClient was tested with a vector file of one country from
   [offlinetiles.com](https://offlinetiles.com/); it has no agreement with that site, and a file of another
   provider in the same layout works the same way.
2. Press **Upload…** on the row Local and choose the file. The page shows how far the upload is. OpenXClient then
   checks the file and says why if it cannot use it.
3. Switch Local on to make it the base map of everybody, or switch **Users can choose it** on to offer it under **Base map**.

| | |
| --- | --- |
| **Replace…** | Uploads another file in place of the one in use. If the new file is refused, the old one stays. |
| **Delete file…** | Deletes the file from the computer of the service and switches Local off. |
| **Size limit…** | How large a file may be: 20 GB at first, 1 to 1000 GB. An upload is also refused when it would leave less than 2 GB free on the disk. |

- **One file.** A new upload takes the place of the earlier one. A larger region comes as one file from its provider.
- **Vector files are drawn in a dark and a light style of OpenXClient**, which follows the theme of the page: land,
  water, green, roads, railways, borders, buildings and the names of places, roads and waters. There are no icons of
  shops and the like.
- **Names are written with a font of your computer** (Segoe UI on Windows). OpenXClient brings no font, so the names
  can look slightly different from one computer to another.
- **Deeper than the file.** A file has tiles down to a zoom level its provider chose. Zoomed in further, the map
  shows the deepest tiles larger: a file that ends at zoom 12 shows roads and names but no single buildings.
- **Outside the region of the file.** A file of one region holds the whole world only coarsely. Outside its region the
  map shows the coarsest tiles larger, so it gets less detailed the further you zoom in, and a hatch where the file has
  nothing to show.
- **No search.** A map file holds no index of places, so the search box of a map finds nothing in it. With another
  entry that has a search address the search works as before.
- The file is kept as `tiles\local.mbtiles` in the data folder of the service. The text its provider wrote into it as
  attribution is shown in the corner of the map.

### Use it in Smart Client

The Smart Map of Milestone's Smart Client can draw its background from the same map file.

1. On the row **Local** press **Smart Client…** and switch **Allow use in Smart Client** on. It is off at first.
2. **Copy** the address. For a vector file choose the look, **Light** or **Dark**, first: each has its own address.
3. In the Management Client enter it under **Smart Client Profiles > Smart map > OpenStreetMap server**.

- **One address for everybody who has it.** Smart Client cannot sign in to the service, so the address carries a secret
  key, and whoever has it can load the map. It gives the uploaded file only, never a tile of another tile server.
  **New address…** makes the earlier one stop working.
- **The computer of the Smart Client must trust the certificate of the service.** If it does not, the map shows red
  crosses with "An error occurred while sending the request." Give the service a certificate your computers trust, or
  trust its own one on each of them, then start Smart Client again; see
  [Certificate and HTTPS](../../start/installation/#certificate-and-https). The name in the address has to be one the
  certificate is made for.
- Smart Client keeps tiles itself, so a new map file may show late.
- Switching off keeps the key: switched on again, the address is the same.
- A vector file is drawn by the service, so a part of the map that was not asked for lately takes a moment. While you
  look at a place, the next zoom levels around it are drawn ahead.

## Several base maps

Make one entry for each kind of map, for example streets, satellite and a dark one, and leave **Users can choose it as
base map** on. A geographic map then has a **Base map** button in the bar on its left. The choice is kept in the browser
and holds for all geographic maps; it does not depend on the light or dark theme of the page.

## OpenStreetMap

The OpenStreetMap preset uses the public server at `tile.openstreetmap.org`. It is meant for **light use only**: read
the [tile usage policy](https://operations.osmfoundation.org/policies/tiles/) before you use it for more than a few
people. For a busy system use a provider that sells tiles or a server of your own.

## OpenFreeMap, also dark

[OpenFreeMap](https://openfreemap.org) is a free public server with OpenStreetMap data. It needs no key and no
account, and allows commercial use. The wizard has two of its styles: **OpenFreeMap, dark** and **OpenFreeMap,
streets**. Add both, and users switch between them with the **Base map** button.

![A geographic map with cameras and areas over the dark style of OpenFreeMap](../../../assets/screens/map-dark.png)

For another of its styles choose **Own server with a vector style** and enter:

| Field | What to enter |
| --- | --- |
| **Tile address** | `https://tiles.openfreemap.org/planet/latest/{z}/{x}/{y}.pbf` |
| **Style address** | `https://tiles.openfreemap.org/styles/bright`, or `positron` (light grey) or `fiord` (dark blue) at the end |
| **Glyphs address** | `https://tiles.openfreemap.org/fonts/{fontstack}/{range}.pbf` |
| **Sprite address** | `https://tiles.openfreemap.org/sprites/ofm_f384/ofm` |
| **Attribution** | `OpenFreeMap © OpenMapTiles Data from OpenStreetMap` |

Maps are always seen from straight above: the tilted 3D view that OpenFreeMap shows on its website is not available.
The server comes without any promise that it stays reachable. For a system that depends on its maps use a provider that
gives one, or a server of your own.

## Other public servers, as examples

These are servers many people use. OpenXClient has no agreement with any of them and none is part of it: **each has
terms of its own, which decide whether you may use it, for what and how much. Read them first**, and write the
attribution they ask for into the entry. Choose **Own server with raster tiles** and enter the address as it is
written here, with `{z}`, `{x}` and `{y}`.

| Map | Tile address | Attribution | Terms |
| --- | --- | --- | --- |
| Satellite pictures (Esri World Imagery) | `https://server.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{z}/{y}/{x}` | `Source: Esri, Vantor, Earthstar Geographics, and the GIS User Community` | [World Imagery](https://goto.arcgisonline.com/maps/World_Imagery): Esri's terms of use say whether an ArcGIS account is needed for your use. |
| Dark streets (CARTO Dark Matter) | `https://basemaps.cartocdn.com/rastertiles/dark_all/{z}/{x}/{y}.png?key={key}` | `© OpenStreetMap contributors, © CARTO` | [CARTO basemaps](https://docs.carto.com/faqs/carto-basemaps): needs a key, free up to a number of requests a month. |
| Light streets (CARTO Voyager) | `https://basemaps.cartocdn.com/rastertiles/voyager/{z}/{x}/{y}.png?key={key}` | `© OpenStreetMap contributors, © CARTO` | as above |

- In the address of Esri `{y}` comes before `{x}`.
- CARTO serves these tiles only with a key: without one every tile is a grey picture that says "API KEY REQUIRED".
  Ask CARTO for a key, leave `{key}` in the address as it is and type the key into the field **Key**: the service
  puts it in, and no browser sees it.
- A server that changes its address or its terms shows as a map without ground, or with a notice in the tiles. The
  cameras stay on the map; choose another base map.

## What the service keeps

Of a tile server, nothing. Each tile is fetched when your browser asks for it and passed on; the service stores no tile and fetches no
neighbouring tile or zoom level ahead. The one thing it keeps is the map file you upload for **Local**. The provider's own caching headers are passed on, so your browser may keep a tile
as long as the provider allows.

Providers' terms differ, and some do not allow tiles to pass through a server. Whether yours does, and whether your use
is within them, is your own responsibility.
