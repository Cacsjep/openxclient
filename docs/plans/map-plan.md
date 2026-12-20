# Plan: geographic maps in sync with Smart Map

State: decided by the owner and built, 2026-12-20 (steps 0 to 6). Open: how near our zoom comes to Smart Client's picture of a
location (6.19). The steps below are the plan as it was decided.

**Goal.** Somebody who changes between OpenXClient and XProtect Smart Client, in either direction, finds the geographic
map as they left it. Only the documented Configuration REST API is used.

Labels [M], [D], [U] as in `AGENTS.md`. What is known of Smart Map: `docs/agents/milestone-api.md`, 6.19.

## Where we are

| What | Official way | Today |
| --- | --- | --- |
| Position of a camera | `gisPoint` | shared both ways |
| View cone of a camera | `coverageDirection`, `coverageFieldOfView`, `coverageDepth` | shared both ways |
| Position of microphones, speakers, inputs, outputs | `gisPoint` [M] | shared both ways |
| Saved positions | `gisMapLocations`: read, create, change, delete [M] | shared both ways |

## Steps

### 0. Limits that no real site meets

A large site has 1000 cameras and more on one map (owner, 2026-12-20). A limit stays only as a guard against a mistake
or a misuse (0.6: every list has an upper end), far above what somebody needs.

| On one map | Before | Now |
| --- | --- | --- |
| Cameras | 500 | 5000 |
| Other items | 200 | 2000 |
| Links | 50 | 500 |
| Areas | 100 | 500 |
| Saved positions | 50 | 500 |
| Size of the map in the database | 512 KiB | 1.5 MiB |

- The size is the real limit today: 512 KiB are about 2200 cameras with a cone. 5000 need about 1.2 MiB, which fits the
  2 MiB a request may have. A map at every limit at once may be refused as too large: the sentence says so.
- **Measure the page with 1000, 2000 and 5000 cameras before the numbers are fixed**, on a geographic map and on a floor
  plan: opening, moving, zooming, dragging one camera. Each camera is an element of the page today. What is slow is made
  faster (only what is in view is drawn); if 5000 stay slow, the owner hears the measured number.
- Saving stays as it is: a new map begins with cameras that have their place in Milestone already, so only the few that
  somebody placed or moved by hand are written (owner, 2026-12-20).
- The page takes the numbers from the service, so each stands in one place.
- Tests: each limit is taken and one more refused; a map of 5000 cameras is saved and read back.

### 1. Cone range (bug)

- `CAMERA` in `src/api.rs` takes 0 to 360 for direction and field of view. Milestone's values are fractions of a turn:
  between -1 and 1 were read [M].
- Expected: direction -1 to 1, field of view 0 to 1 [U]. Measure on one test camera what is taken and read back, then
  put the old values back.
- Correct the allow-list and its tests.

### 2. Write camera cones back

- Saving a geographic map sends new and changed cones with the position, in one `PUT cameras/<id>`.
- Opening a map shows the cone Milestone has now, as it does for positions.
- A camera without a cone on our map leaves Milestone's cone as it is.

### 3. Positions of other devices

- Microphones, speakers, inputs and outputs work as cameras do: read when a map opens, written when it is saved.
- Servers, events and plug-in items stay in our map only.
- Measure first: one device of each kind, moved and put back.

### 4. Saved positions and Smart Map locations

- Smart Map locations are offered as saved positions in every geographic map.
- Every saved position of a geographic map is a Smart Map location too, without a box or a question (owner,
  2026-12-20).
- One list: deleted in one product is gone in the other. OpenXClient asks before it deletes, as everybody who uses
  Smart Map is affected (owner, 2026-12-20).
- Our zoom is converted to their `scale`. The formula is not known [U]: measure it with one location named
  "commander-test", deleted afterwards.

The shared locations are Milestone's: they are read when the map opens, are not stored in the map and do not count towards
its saved positions. All are shown, up to 5000; beyond that the page says how many are left out.

- Nothing that is not shown is changed or deleted, and a missing location counts as deleted only after a complete answer.
- The list gets a search box once it is too long to look through.
- Tests: 5001 locations; an answer that breaks off.

### 5. With every step

- Tests that fail without the change, and an Activity entry for every write, refusals too.
- The guide (6.19, 4.5, decisions), `features.md`, `features.json` and one line in `CHANGELOG.md`.
- The user documentation (step 6) says in the same commit what the step made shared.

### 6. Documentation: "OpenXClient maps and Smart Client maps"

A section in `site/src/content/docs/viewing/maps.md`, after "Positions of cameras", so that a reader sees before a change
of product what comes along. **The first version is written** (2026-12-20) and says what is true today; steps 2 to 4 each
move their rows to "shared". The tables below are the state after all steps.

**Shared, both ways**

| What | In Smart Client | From |
| --- | --- | --- |
| Position of a camera | the camera on Smart Map | today |
| View cone of a camera: direction, angle, depth | its field of view on Smart Map | done (step 2) |
| Position of a microphone, speaker, input, output | the device on Smart Map | done (step 3) |
| Saved position | Smart Map location | done (step 4) |

**Taken over once, not kept the same**

| What | How |
| --- | --- |
| Tile server of a Smart Client profile | a start when a tile server is added |

**Not interchangeable: Milestone has no documented API for it**

| What | What to do instead |
| --- | --- |
| Floor plans here, classic maps in Smart Client: picture, items, hot zones | load the same picture in the other product and place the items again |
| Smart Map buildings and levels | a floor plan for each level, with links between them |
| Smart Map overlays (picture, CAD, shapefile) | none on a geographic map; a picture can be a floor plan |
| Smart Map links, links of our maps | set again in the other product |

**Only in OpenXClient**

| What | Why |
| --- | --- |
| Areas, own icons, the roles a map is shared with | kept with our map; Smart Map has no field for them that we can write |
| Servers, events and plug-in items on a map | their place is in our map only |

The section also says that Smart Map is **one** map for the whole system, so a shared change is seen by everybody who uses
it, and that Smart Client shows a change when the map is opened again.

Order: 0, then 1 and 2 together, then 3, then 4. One commit each.

## Tests allowed on the test system (owner, 2026-12-20)

Every value is read before, put back after, and the end state is compared with the start.

1. Cone: direction, field of view and depth of "Camera 1".
2. Positions: the microphone, speaker, input and output of the same hardware. A kind it does not have stays [U].
3. Scale: one location "commander-test", created, changed and deleted.

The login of the test user is in a file outside the repository and is never printed.
