# Plan: floor plans from CAD drawings (DXF)

State: built, 2026-12-22 (all five steps); DWG and PDF stay open, only if users ask. Decided by the owner so far: our own reader for DXF, no new dependency; Rust
reads, the page draws; an administrator adds a drawing like a floor plan and turns layers on or off, and each user may
change the layers afterwards for themselves.

**Goal.** A floor plan that stays sharp at every zoom, follows the dark and light theme, and shows only the layers one needs.

## What it is

A floor plan has a picture (PNG, JPEG) as today, **or a drawing**. Both are only the ground: cameras, view cones, areas, links
and other items lie over it unchanged, at fractions of its width and height.

- **Upload**: the same button in the editor takes a `.dxf` too. The content decides what it is, never the name.
- **The service** reads it once (`dxf.rs`), checks it, and keeps **our own drawing format**: layers, lines, texts, extent, unit.
  The DXF file itself is not kept and never sent to anybody.
- **The page** draws it on a canvas under the items, only the part in sight, again after each zoom.
- **Layers**: a list in the editor, saved with the map as the start for everybody; the same list in the Viewing mode, where a
  change is kept in the browser of the user, as the base map of a geographic map is. "As the administrator set it" goes back.

## What the reader takes

| Taken | Left out at first |
| --- | --- |
| Layers: name, colour, on, off, frozen | Hatching |
| LINE, LWPOLYLINE, POLYLINE, ARC, CIRCLE, ELLIPSE, SPLINE (as short lines) | 3D bodies |
| INSERT: blocks, nested, turned, scaled, mirrored, in rows | Linked files (XREF) and pictures |
| TEXT, MTEXT as plain text | Fonts of the file, line types and widths |
| DIMENSION (the block the CAD program drew for it), LEADER, SOLID as outline; unit (`$INSUNITS`), model space | Paper space (sheets) |

What was left out is counted and said once after the upload ("312 hatchings are not shown"), never silently dropped.
Text DXF only; binary DXF is refused with a sentence. Old files name a code page (`$DWGCODEPAGE`), new ones are UTF-8.

## Limits and safety

The file comes from outside: no `unwrap`, no index, no arithmetic that overflows, numbers that are not finite refused.
Upper ends for the size of the file, layers, lines, texts, the depth of nested blocks **and the lines after blocks are put
in** (a small file can make billions). Read in `spawn_blocking`, one at a time, with an end to its time. Administrators
only, as the picture; names of layers and texts are data and reach the page through `h()` or the canvas. Numbers of the
limits are chosen after real files were measured (step 1).

## What three real drawings showed (step 1)

- A house plan (1.1 MB, 24 layers, 147 blocks) and a traced sheet (0.5 MB, 2166 polylines on one layer) are read in about 10 ms
  each (small optimisation) and look right: walls, doors, fixtures, dimensions, wrapped notes. Only 13 hatchings were left out.
- **The unit of a file can be wrong**: the house plan says millimetres and is drawn in inches (58 feet are 696 units). So the unit is a
  proposal, and the administrator confirms it with a length they know (two points and the metres between them).
- Room names can lie on the same layer as building notes: hiding the notes hides the names too.
- An office building (converted from DWG, 2 MB, 19 layers, 59,535 points) is read in 16 ms (optimised) and looks right too. It says
  inches and is drawn in millimetres: the second of three files whose unit is wrong.
- **Several floors in one file are usual**: three floors and the roof, each on a sheet with a frame and a title block; another
  file has two floors on one sheet. The choice of a part belongs into step 2, and one upload should serve several maps.
- **Names of layers can say nothing** (`something_1` to `something_18`): the list has to show on the plan which lines a layer has
  while the pointer or the focus is on it.
- Old drawings with a font of their own for a language (here Vietnamese) give wrong letters. The lines are right; the
  administrator turns the layer of the texts off.

## Steps

1. **Reader and a rough picture.** `dxf.rs` with tests, tried on real drawings outside the repository. Shown to the owner
   before anything is polished. Here it is decided whether the quality is good enough to go on.
2. **Kept and drawn (built).** Upload, storage beside `map_pictures`, the route for the viewer, the choice of the part to show, the canvas, dark and light, a deeper zoom
   than the factor 4 of a picture.
3. **Layers (built).** The list in the editor and in the Viewing mode.
4. **Real scale (built).** A length that is known gives the scale; the plan gets a scale bar.
5. **Documentation (done)**, changelog, `features.json`, a screenshot with an invented drawing.

Later, only if users ask: DWG through a crate (acadrust, MPL-2.0, its origin to be checked) into the same drawing format; PDF.

## What can go wrong

- **Stray things far away**: one forgotten line a kilometre off makes the building a dot. The extent is taken from where most
  of the drawing is, and the administrator can choose the part to show.
- **A newer version of the same drawing** can have another extent, and cameras would shift. The frame of the first drawing is kept
  when the new one has the same unit and lies in the same place; otherwise the page says so before it replaces.
- **Everything on one layer**: layers are then of no use. Nothing we can do about it.
- **Several floors side by side in one file**: the same choice of a part, one map per floor.

## Settled while building

- The texts of a drawing are found by the search box of the map, those of the layers that show.
- The part to show is changed by choosing the file again: only what is drawn is kept, not the whole drawing. The part shown now is proposed.
- The range of a view cone is not typed (section 9: no number fields); the hint of the chosen camera says it in metres once the scale is set.

End of the plan.
