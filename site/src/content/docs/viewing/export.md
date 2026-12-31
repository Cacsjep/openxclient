---
title: Snapshot and export
description: Save the picture of a cell as a file, and export a span of recordings of one or more cameras as MP4, Matroska, still images or in the XProtect format from OpenXClient. Steps, limits and what the files hold.
---

## Snapshot

The tool **Save this picture as a file** on a cell saves the picture the cell shows right now, live or from the
archive, as a JPEG file in the download folder of your browser. The file is named after the camera and the
moment of the picture, `<camera>_<date>_<time>.jpg`.

A snapshot is written to Activity ("Snapshot taken") with your name, the camera and the moment.

## Export recordings

An export writes a span of the recordings of **one or more cameras** into files, in one of four formats:

| Format | What you get | Plays in |
| --- | --- | --- |
| **MP4** (`.mp4`) | The camera's own video in H.264, H.265 or AV1, exactly as it was recorded | Windows (Films & TV, Media Player), browsers, phones, VLC |
| **Matroska** (`.mkv`) | The same video in a Matroska file | VLC, Chrome, most players |
| **Still images** (`.jpg`) | One picture every 1, 5, 10, 30 or 60 seconds, converted to JPEG by the recording server | Any image viewer |
| **XProtect format** | Milestone's own database, written by Milestone's library, optionally signed and protected by a password | XProtect Smart Client – Player |

For MP4 and Matroska nothing is encoded again, so an export is fast and loses nothing. A gap in the recordings stays a gap
in the time of the file: the player shows the last picture before it until the recordings go on.

### Time-lapse

A [time-lapse](../archive/#time-lapse) is made in its own dialog in the Archive: an MP4 of one camera without sound, of up
to 31 days. It is not in the list of your exports while its dialog is open, and closing the dialog removes it; one that
was left behind (the page was reloaded while it was written) is in the list, where you can stop or delete it. While a
time-lapse is written no other export of yours starts. Permission, reason, the download and the other limits are those
of every export.

### Sound

When a camera has a [microphone](../live/#sound), the dialog has **With sound**: the recorded sound goes into the same
MP4 or Matroska file. Sound in AAC stays as it was recorded; G.711 and PCM are stored as FLAC, which loses nothing.
Where the microphone recorded nothing, the file is silent.

You need the *Export* permission in Milestone for the microphone too. When the sound of a camera cannot be exported, its
video is exported without it, and the row of the export and `export.txt` say why. Still images have no sound, and sound is
not exported on its own.

### XProtect format

The XProtect format is the one Milestone's Smart Client exports: a database of the recordings as the recording server
keeps them, opened with **XProtect Smart Client – Player**. It is written by Milestone's own library, signed in to
Milestone **as you**, so it holds what Milestone lets you export. Choosing it shows **Protection**:

| | |
| --- | --- |
| **Password** | Optional, up to 64 characters. The export is encrypted (AES-256) and the Player asks for the password. OpenXClient keeps it nowhere: nobody can tell it to you later. |
| **Signature** | The export gets Milestone's digital signature. The Player can then check whether the recordings were changed after the export. |
| **Prevent re-export** | The Player does not export these recordings again. |
| **Include the Smart Client Player** | The download also holds the Player, so the recipient needs no Milestone software: unpack the ZIP and start `SmartClient-Player.exe`. Offered when OpenXClient found a Smart Client to take it from, see [below](#the-smart-client-player). |

What is different from the other formats:

- **A camera with a [privacy mask](../live/#privacy-masks) is exported**, with the mask (the permanent and the liftable
  one) burnt into the video. The row of the export and `export.txt` say so.
- **With sound** puts the recordings of the camera's microphone into the same database.
- All cameras are written in one go. A camera without recordings in the span is left out and named; when none has
  any, the export fails with that sentence.
- The ZIP has the layout of a Smart Client export: `Client Files\Exported Project.scp` (open this one in a Player
  that is installed) and `Client Files\Data`. The limit of 2 GB for one file does not apply; the other limits do.
- It cannot be played in the page, and a [time-lapse](#time-lapse) is not written in it.
- The format is offered when the computer of OpenXClient has .NET Framework 4.7.2 or newer.

#### The Smart Client Player

OpenXClient does not carry the Player. It takes it, at the moment of a download, from an **XProtect Smart Client
installed on the computer of OpenXClient**: the Player is the Smart Client's own program, without its two plug-in
folders. It adds about 400 MB to the download and nothing to the room of the exports.

- A Smart Client in its usual place (`C:\Program Files\Milestone\XProtect Smart Client`) is found by itself.
- Installed elsewhere, or copied from another computer: an administrator writes the folder into
  **System > OpenXClient > General**, card **Export**, **Smart Client folder**. It is a folder on a drive of the
  computer of OpenXClient that holds `Client.exe` and `Player\SmartClient-Player.exe`, and the service must be
  able to read it. To copy one, take the whole folder `XProtect Smart Client` of a computer that has it. An empty
  field looks in the usual place again. Use a Smart Client of the version of your Milestone system.
- Without a Smart Client the tick is not offered, and the export is opened with a Player the recipient has.

The Player is Milestone's program and asks of the recipient's computer what that version of Smart Client asks: for
2026 R2 a current Windows with .NET Framework 4.8.1.

### The files

**Every export comes as one ZIP file**, also one video of one camera. The ZIP holds `export.txt` with the
cameras, the span, the format, who exported it and when, and the SHA-256 checksum of every file in the form
`sha256sum -c` reads, so a recipient can check that nothing was changed. Each camera has its own file (or its
own folder of pictures), named after the camera; a camera whose video passed 2 GB has its parts,
`<camera> part 1.mp4`, `part 2`, ….

For video the checksums are also in the entry "Export created" of
[Activity](../../guide/activity-log/#activity), which stays when the export is deleted. An administrator who is
given a file can put its SHA-256 into the search there and see who exported it and when, with the reason if one
was asked for. Two people who exported the same recordings can have the same file: both entries are found. The
checksums of still images are only in `export.txt`.

You need the *Export* permission in Milestone for every camera of the export.

![The dialog Export recordings](../../../assets/screens/export.png)

1. In [Archive](../archive/), choose the camera (press its cell) and go to the start of the span.
2. Press **Start of the export here** (key **I**), go to the end and press **End of the export here**
   (key **O**). The span is tinted on the timeline; the **×** beside the export button (the save icon) clears the marks.
3. Press the export button (the save icon). **From** and **To** stand first and can be corrected. When the view shows more cameras
   you may export, the dialog lists them under **Cameras**, one a line, with the chosen one ticked: tick the
   others you want in the same export. Choose the **Format** (for still images also the interval, for the XProtect format its [protection](#xprotect-format)), and **With sound** when a camera has a microphone.
   When a [user group](../../guide/user-groups/#ask-for-a-reason) of yours asks for one, write the
   **Reason**: it goes into the entry "Export created" and into `export.txt`. **Export** starts it. The dialog remembers the format and the sound for the next time.
4. The export is written by the service, one camera after the other; you can go on working or close the
   page. A toast says when it is ready.
5. Open **Exports** (the button with the arrow down in the control row) and press **Download**.

When a camera of several cannot be exported (it has no recordings in the span, its recording server does not
answer, it has a privacy mask or records JPEG and MP4 or Matroska was asked for), the others are exported and the row
of the export says which camera was left out and why. With one camera the export fails with that sentence.

### The list of your exports

Each row shows the cameras, the span, the format, the codec (or the number of pictures) and the size. An export
that is being written has a bar and **Stop…**; a finished one **Download** and **Delete…**; a failed one says
why. Only you see, download and delete your exports; an administrator too sees only their own. A downloaded
export stays in the list for 10 minutes, in case the download went wrong, and is then deleted; its row says when.

A download is handed out only while you may still export every camera of it. When the permission was taken
away, the export stays in your list so you can delete it.

### Limits

| | |
| --- | --- |
| Length of one export | 24 hours; a [time-lapse](#time-lapse) 31 days |
| Cameras in one export | 16 |
| Size of one file | 2 GB. A camera's video that is larger is split into parts of at most 2 GB. |
| Still images in one export | 10,000 |
| At once | One export per person, two for the whole service |
| In your list | 10 exports |
| Kept | For 10 minutes after you downloaded it, so that a download that went wrong can be repeated, and for 24 hours at most; then the files are deleted |
| All exports of everybody together | 20 GB, one room shared by all users (an administrator who needs more [raises the setting](../../help/limits/#video)). An export leaves it 10 minutes after it was downloaded, when it is deleted, or after its 24 hours. An export that reaches it ends there and says up to which moment it has the recordings. |
| Free space on the disk of the service | Nothing is exported while less than 2 GB are free |

When a limit stands in the way, the page says which, for example "An export of yours is being written already.
Wait until it is done, or stop it."

### What an export cannot hold, and what Milestone's Smart Client offers beside it

- **A proof of origin for MP4, Matroska and still images**: the SHA-256 checksums of `export.txt` show that a file was
  not changed since the export; they do not prove where it came from. Signature and password are in the
  [XProtect format](#xprotect-format).
- **Bookmarks inside an export in the XProtect format, and the Player's plug-ins.**
- **AVI** (Milestone's library writes it uncompressed only), **timestamps or texts burnt into the picture, a lower frame rate or resolution, several cameras in one
  picture**: each would mean encoding the video again.
- A span in which the camera changed its codec: "Export the two parts one by one."
- Video of cameras that record JPEG pictures: export them as still images.
- Cameras with a [privacy mask](../live/#privacy-masks) as MP4, Matroska or still images: export them in the
  [XProtect format](#xprotect-format).

- A span that lies, whole or in part, outside the
  [time limit for playback](../../guide/roles/#time-limits-for-playback) of your role.

### What is written down

Activity has one entry per export with your name, the cameras, the format, the span and the size: "Export
created" (it also says what `export.txt` says under "Note", such as an export that stopped before the end of the
span or a signature fault in the recordings), "Export failed" or "Export cancelled", and later "Export downloaded" (it says that the export is
deleted 10 minutes after its first download, or that the download stopped before
the end and the export is kept) or "Export deleted"
(deleted without a download).
