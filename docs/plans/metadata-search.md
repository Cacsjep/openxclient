# Plan: metadata search in the Archive

State: the look is shown in `metadata-search-draft.html` (open it in a browser, all its data is made up) and the owner said to
start, 2026-12-20. Steps 1 to 3 are built (2026-12-20), which is all of the search; step 4 is open, step 5 a question for the owner. It takes the place of step 3 of `metadata-viewer.md`.

**Goal.** Find people, vehicles and faces that the cameras recognised, drawn as bars on the timeline of the Archive: no list
of results. Only reading, only documented protocols. Labels [M], [D], [U] as in `AGENTS.md`.

## Decided by the owner

- The name is "Metadata search". Finds are drawn on the timeline, no sequence explorer.
- On opening, a short check says which cameras of the view cannot be searched and why.
- Where it was searched, motion and recordings are muted, so that the finds stand out.

## As in the draft (proposed, shown to the owner, no objection)

- **Button** left of Play, card above it: People, Vehicles, Faces; how sure the camera is at least (50 % at first); clothing colours.
- **Range**: what the timeline shows, said on the button of the search. Moving the timeline searches nothing by itself; a part
  not searched yet offers "Search here too". Finds stay while the timeline moves.
- **While it runs** finds appear one by one, with a way to stop. Sureness and filters change the bars at once, without a new search.
- **Jump buttons** become "Previous find" and "Next find"; a jump selects the camera. Ending the search brings everything back.
- **The pointer on a find** shows a small picture, class, sureness, camera, time, length.
- **Boxes** have a button of their own right of Play and work without a search: finds green, the rest thin white. A privacy
  mask stays over them.
- **Filters**: only those the cameras really sent. The owner had all of the document built, though no camera here sends most of it; the form stays lean, what is needed seldom is added by hand.

## The check

| Reason | Said |
| --- | --- |
| no metadata device related to the camera | No metadata device |
| the device is disabled | Metadata device is disabled |
| recording is off and nothing is recorded in the range | Metadata is not recorded |
| recording is on and nothing is recorded in the range | No metadata recorded in this time |
| no right | You may not play its metadata |

What is recorded in the range counts, not the setting: older recordings stay searchable. All fine: no message. Some: one
orange line that opens the list. None: one sentence, no search. Administrators get a link to the device; nothing is switched on
by itself. Rows that cannot be searched are hatched. Packets with objects but never a class are said after the search.

## What is known

- [D] Fields, classes and categories: Milestone's "Metadata Search integration" (guide, 6.13). Paths match any namespace or none.
- [M] Milestone's search ignores the likelihood; objects with `HumanFace` only did not come up under People. Here faces are a
  choice of their own.
- [M] Two minutes of packets (266) took 0.1 s: about 3 s for an hour of one quiet camera. [U] busy scenes, several cameras at once.
- [U] How one object is told apart over time (the same `ObjectId` again after a restart of the camera), boxes on rotated or
  cropped pictures, vehicles and licence plates (no camera here sends them), metadata while live.

## Steps

1. **Search.** Service: the check; a search per camera that reads the packets, joins an object's packets to one find (begin, end,
   highest likelihood, class, colours, a box) and sends finds as they come, with the user's own token; limits for range, time,
   memory and searches at once, an end at sign-out and when the page goes. Page: button, card, check, bars, jumps.
2. **Boxes in the Archive**, at the time of the picture shown, under the privacy mask.
3. **The other filters** of the document, shown only where sent.
4. **Boxes in Live**, after a reading test.
5. **A stored index** only if searching turns out too slow; a question for the owner.

Each step: tests, dark and light, narrow window, keyboard, documentation in `site\`, `features.json`, the guide, one line in
`CHANGELOG.md` for the whole feature.

End of the plan.
