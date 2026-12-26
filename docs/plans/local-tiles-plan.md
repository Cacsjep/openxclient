# Plan: a local tile server from an uploaded MBTiles file

Status: plan, nothing built. Written 2026-12-26 from the owner's answers of that day. This file goes when the feature is
built (as the other plans did); what stays goes into the guide.

## What the user gets

Under **Visuals > Tile Servers** there is always one entry **Local**. It is off and cannot be switched on until an
administrator uploads an MBTiles file in the page. From then on OpenXClient is its own tile server: geographic maps work
without any way to the internet.

## Decided by the owner (2026-12-26)

| # | Question | Decision |
| --- | --- | --- |
| 1 | Style and fonts of a vector file | **Bundled with OpenXClient.** Reverses "the product bundles no font" (2026-12-18). |
| 2 | "The service stores no tile" (2026-12-18) | Stays, with one exception: the service stores **only the file an administrator uploads**. Tiles of a provider are still passed through, never kept, never fetched ahead. |
| 3 | The Local entry and the test | Always listed, cannot be deleted, **off until a file is in**. The upload is checked by reading a tile the file itself says it has; a file of any region is taken. The world-then-Austria test is not used for it. |
| 4 | Size | A **cap the administrator sets** (20 GB at first), and an upload is refused when it would leave the disk nearly full. |
| 5 | How many files | **One.** A new upload replaces it. Several files may follow later. |
| 6 | Deleting the file | **Asked first**, the question says what loses its background. Replacing asks nothing. |
| 7 | Font licence | **Apache-2.0 only** (OFL-1.1 is not allowed). |
| 8 | Styles | **A dark and a light one, following the theme** of the page. |
| 9 | Raster files | **Taken too** (PNG, JPEG, WebP), shown as they are, without a style. |

A correction to question 6 as I asked it: maps do not name a tile server. The active entry is the ground of every
geographic map, and an entry marked "Users can choose it" can be picked per browser (`base_maps` in `tiles.rs`). So the
question before a delete says "Local is the base map of all geographic maps" or "Users can choose Local as their base
map", not a number of maps.

## Measured

The owner's file (Austria, a vector export of offlinetiles.com), read only, 2026-12-26:

- SQLite with the tables `metadata` and `tiles` and the index `tile_index`: plain MBTiles.
- `format = pbf`, tiles gzipped (they begin `1f 8b`), `scheme = tms` (rows counted from the south: `y` is turned round).
- Zoom 0 to 12, 2,959 tiles, 111 MB, bounds of Austria, a world tile at zoom 0 (46 kB).
- `vector_layers`: the 16 layers of the **OpenMapTiles schema** (`water`, `waterway`, `landcover`, `landuse`, `park`,
  `boundary`, `transportation`, `transportation_name`, `place`, `building`, `poi`, …). A style written for OpenMapTiles
  fits it.
- `attribution`: "© OpenStreetMap contributors". It is shown on the map as every entry's attribution is.

## Still open

Each is one question to the owner or one thing I verify before the phase that needs it.

1. **Which styles (owner).** Two ways:
   - **Our own two small styles (my recommendation):** a few dozen layers each (land, water, green, roads by class,
     borders, buildings, names of places and roads), in the colours of the product's dark and light theme. No licence
     to carry, no icons, so **no sprite to bundle**, and they are "a few lines of our own" in the sense of 0.4.
   - **Open-source styles** for OpenMapTiles (Positron, Dark Matter, OSM Bright and the like). As far as I remember
     their code is BSD-3-Clause but their design is CC-BY 4.0, which is not on the list of 0.4 and would need the
     owner's word; they also bring sprites. [U], to be read at the source before anything is taken.
2. **Which font, and how it becomes glyphs (owner, after I verify).** MapLibre does not read a font file: it asks for
   glyph ranges (`<fontstack>/<from>-<to>.pbf`, 256 files per weight). So what ships is glyph files made from the font.
   - Candidates under Apache-2.0: Roboto, Open Sans. [U]: the licence is read at each font's own repository first.
   - Ready-made glyph files of exactly these fonts are published by the OpenMapTiles project. [U]: where, under what
     licence, whether unchanged files can be vendored as MapLibre is (`web\vendor\`), and how many megabytes two weights
     are.
   - Otherwise the ranges are made once with a tool, outside the build, and committed; that tool would be a
     development dependency and comes to the owner as 0.4 says.
   - Limit to say in the docs: such a font covers Latin, Greek and Cyrillic. Names in other scripts show nothing.
     [U] whether MapLibre 5.24.1 can draw those with a font of the computer (`localIdeographFontFamily`).
3. **A vector file that is not OpenMapTiles.** Proposed: refused at the upload with one sentence ("This file has vector
   tiles in a layout OpenXClient has no style for (OpenMapTiles is needed)."). Decided by `vector_layers` naming at
   least `water`, `transportation` and `place`.
4. **Zoom past the file.** The source names the file's highest zoom as its `maxzoom`; MapLibre then enlarges those
   tiles when zoomed further in [D]. To be seen in the page with the owner's file (zoom 13 and more).
5. **The search box.** The geocoder of an entry is an address on the network. Local has none: on a map whose ground
   is Local the search box is not shown. (An MBTiles file has no search index.)

## How it is built

### Where things are

- **The file**: `<data folder>\tiles\local.mbtiles`. An upload is written beside it as `local.mbtiles.part`, checked,
  then renamed over it. A `.part` left by a stop of the service is deleted at the start.
- **The entry**: a row of `tile_servers` like the others, with a fixed id and `local: true` (a new field of
  `TileServer`, `models.rs`), made by the store when it is missing. `kind` (`raster` or `vector`), the zoom range, the
  bounds and the attribution are taken from the file's `metadata` at the upload and kept in the entry. `url`,
  `style_url`, `glyphs_url`, `sprite_url`, the key, "Allow untrusted certificate" and the geocoder stay empty and are
  refused in a change.
- **The setting**: `tilesLocalMaxGb` (20), on the Local row's dialog.
- **Styles and glyphs**: static files of the product (`web\vendor\…` or `web\map\…`, decided with open points 1
  and 2), embedded like the rest of `web\`.

### New module `src\api\localtiles.rs`

- `PUT /api/viewitems/tileservers/local/file`: the upload. Administrators only (`viewitems` is in `admin_only`).
  - Streamed to disk, never held in memory. The guard caps a body at 2 MiB today (`BODY_AT_MOST`, with one exception for
    drawings): this route gets its own exception, the cap of the setting, and a longer time limit; a declared
    `Content-Length` above the cap or above what the disk has free (less a reserve) is refused before a byte is read,
    and the count is enforced while writing.
  - One upload at a time (a second is refused with a sentence), `not_too_often`.
  - Then the check, in `spawn_blocking`: opened **read-only**, with SQLite's defensive settings for a file from outside
    (no trusted schema, no extensions, a limit on statement length and on what one row may give); the tables
    `metadata` and `tiles` as the MBTiles description names them; `format` one of `pbf`, `png`, `jpg`, `webp`; zoom
    range and bounds as numbers in range; one tile read at the lowest zoom, at most 2 MiB (`BYTES_AT_MOST`), and its
    first bytes are what `format` says. An SQLite file is hostile input: 0.4 says no parser of our own, and none is
    written; `rusqlite` reads it.
  - One Activity entry per outcome: "Local map file uploaded" (`<name of the file's metadata>, <size>, zoom a to b`),
    "Local map file refused" (why).
- `DELETE /api/viewitems/tileservers/local/file`: deletes the file, switches Local off and takes "Users can choose it"
  from it. Activity "Local map file deleted".
- Reading a tile: one read-only connection kept open while the file is in use (opened in `spawn_blocking`, closed
  before a replace or delete, so Windows lets the file go). `y` is turned round for `tms`. A tile that is not there is
  204. Vector tiles are sent as they are stored, with `Content-Encoding: gzip`; raster ones with their type. They may be
  kept by the browser for an hour, with an `ETag` of the file's upload time, so a new file shows at once.

### Changes to what is there

- `tiles.rs`, `tile`: an entry with `local` reads from `localtiles` instead of calling out. The rest of the route (who
  may ask, the limits per user, the coordinates check) is the same. No outbound call is added anywhere.
- `tiles.rs`, `asset`: for Local, `style` answers the bundled dark or light style (the page says which; `?theme=`
  from an allow-list of two), with the source's zoom range and bounds filled in from the entry; `glyphs/…` answers the
  bundled ranges; there is no sprite (with open point 1 as recommended).
- `tileservers.rs`: `list` gives the Local entry with what the file is (name, size, zoom, kind) or that there is none;
  `change` of Local takes only `active` and `offered`, and `active` only with a file; `remove` refuses Local; `create`
  and `test` are not for it. The upper end of 20 entries does not count it.
- `web\js\tileservers.js`: the Local row is always first: "Local · no file yet" with **Upload…**, or "Vector, Austria,
  zoom 0 to 12 · 111 MB" with the switch, "Users can choose it", **Replace…** and **Delete file…**. The upload shows
  how far it is (an `XMLHttpRequest`, because `fetch` reports no upload progress; ended in `stop()`), can be cancelled,
  and leaving the page while it runs asks.
- `web\js\geomap.js`: for Local the style is asked with the theme, and again when the theme changes.
- The assistant: the two new routes are listed in `NOT_TOOLS` with why (an upload of a file is nothing a model does;
  the delete loses the ground of every map).
- The server report says whether a local file is in, its size and zoom range, never its content.

### Tests (each fails without its part)

- Upload: a real small MBTiles made in the test (vector and raster) is taken; refused are a file over the cap, a file
  that is not SQLite, one without `tiles`, one with a wrong `format`, a vector file that is not OpenMapTiles, a second
  upload while one runs, and anybody who is no administrator. A refused upload leaves the earlier file in use.
- Tiles: the `tms` turn (a tile stored at the southern row is given for the right `y`), 204 for one that is not there,
  the gzip header, the same limits per user as for a provider.
- Local cannot be deleted, cannot be switched on without a file, and takes no address or key.
- The style: no address of a provider in it, the right one per theme, glyph ranges answered, a made-up font name or a
  path with dots refused.
- Delete: the file is gone from the folder, Local is off, the Activity entries are there.
- The guard's test finds the routes by itself; the test of secrets (2.7) is not touched (no secret is taken).

## Phases

Each is one commit that can be looked at in the page by itself.

1. **Raster, end to end.** The entry, the upload with its check and cap, tiles out of the file, the row in the page,
   delete and replace, Activity, tests. A raster file works after this phase; it needs no style and no font.
2. **Vector.** After open points 1 and 2 are decided: the two styles, the glyph files and their notices, the style
   route per theme, the check for OpenMapTiles, zoom past the file seen in the page. The owner's Austria file works
   after this phase.
3. **Docs and guide.** The documentation page of tile servers (how to get a file, the limits: one file, the scripts
   the font covers, no search), `features.json` and `features.md`, one line in `CHANGELOG.md`, and the guide:
   decisions (the three of the table above reworded, the new ones added), `architecture.md` (the module, the data
   folder, the limits), `security.md` (an uploaded SQLite file as hostile input), `THIRD-PARTY-NOTICES.md`.

## What it does not do

- No download of tiles from a provider into a file, no caching of a provider's tiles.
- No several files, no merging of files, no style editor, no upload of an own style.
- No PMTiles or other formats.
- No search in a local map.
