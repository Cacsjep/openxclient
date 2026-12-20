# Plan: recorded metadata on the page of a metadata device

State: the layout is decided by the owner and steps 0 to 2 are built, 2026-12-20; what was measured is in
`docs/agents/milestone-api.md`, 6.12. Open: step 3, which the owner decides after seeing real data.

**Goal.** See what cameras really send as metadata, as a first feeling for a later search for people and vehicles. Only
reading, only documented protocols.

Labels [M], [D], [U] as in `AGENTS.md`. The clickable draft is `metadata-viewer-draft.html` beside this file (open it in a
browser; all its data is made up, and its strip "Draft … Show:" is not part of the product).

## What it looks like (owner)

On the page of a metadata device (`devicepage.js`), on the left, where a camera has its preview picture. The properties
stay on the right.

- **Timeline**: a thin line of about 4 pixels, coloured where something was recorded, with a mark at the chosen time; the area
  that takes the click is higher. 24 hours or 3 days, and "Newest". A click goes to that time.
- **List of packets**, newest first: time, the classes of the objects with their number (`Human ×2`), "Event" or "No objects",
  size. "Load older" at the end. On opening, the newest packets are there without a click.
- **XML** of the chosen packet below: indented, wrapped, coloured, "Copy" and "Enlarge".
- **Filter** "Only with objects" and a search in the XML. Both look through the packets that are loaded only; the page says so.
- **Nothing recorded**: one sentence in place of the list.

Not now: a live view, frames drawn into the picture of the camera.

## What is known

- [D] XProtect's metadata is the ONVIF `MetadataStream` XML, whoever made it; the recording server keeps it beside the video
  and it is read as video is, live and playback. Details may still sit in different places (older ONVIF, a maker's
  extension), and Milestone maps them when it searches.
- [D] The ImageServer protocol gives metadata too; a packet is GenericByteData of type 0x0030.
- [D] Only metadata that was recorded can be found, and Smart Client's search takes only devices related to a camera.
- [U] **The header of a 0x0030 packet**: the public pages name the type and describe no header. Step 0 finds out.
- [U] Whether `TimeLineInformationGet` and `SequencesGetAround` answer for the id of a metadata device; how many packets one
  `goto` answers; how `Prev` and `Next` behave there (recorded sound is asked with `goto` at `Next`, 6.12).

## Steps

### 0. Reading test, before anything is built

Read only, nothing is switched on, against the test system; the owner named the device to begin with.

1. Is there a metadata device, is it enabled, is it recorded, is there something in the last 3 days? If not: look at the
   other devices; switching one on needs the owner's word.
2. `connect` with the id of the metadata device, `goto`, a few packets: the header, the encoding of the text, how many come
   at once, how far apart they are. What the raw packets say goes into the guide as [M] without names or ids.
3. The two timeline calls with its id.
4. The time that one hour of packets takes: it tells whether a search is realistic.

**If the packets cannot be read, the plan stops here** and the owner hears why.

### 1. Service

- `imageserver.rs`: an event for packets of type 0x0030, told only on a connection of a metadata device, as `Sound` is on
  that of a microphone. A size limit; a broken packet never panics the reader.
- One route that answers a page of packets up to a time, newest first (about 50), and one for where something was recorded.
  With the user's own token, so Milestone's rights hold; refused in our words without Playback. Limits: 3 days back, a
  ceiling of packets and bytes per answer, a time limit, `not_too_often`, calls at once per user.
- What a packet holds (classes, number of objects, event) is read in the service with `roxmltree`, by local names and with
  `Person` and `People` as `Human`. XML that cannot be read is still shown, as text.
- Tests: the packet cut anywhere, the sizes that cannot be, the kinds of content, the rights.

### 2. Page

- The left side of `devicePage` for the kind `metadata` only, with `split` of `device.js`; the other kinds stay as they are.
- The XML reaches the page as text through `h()`, never as markup. `stop()` ends what is asked; an answer for another time
  or device writes nothing.
- Dark and light, narrow window, keyboard (the timeline too).
- Documentation in `site\`, `features.json`, the guide, one line in `CHANGELOG.md`.

### 3. Later, the owner decides after seeing real data

- **Scan**: go through the whole range and sum up ("Human 412, Vehicle 96"), with progress and a stop.
- **Search for people and vehicles** in the Archive. `saveSearches` of Config REST does not help: it keeps the saved searches
  of Smart Client and runs none.
- **Search for motion in a part of the picture**: independent of this, done by the recorder itself (6.13).

End of the plan.
