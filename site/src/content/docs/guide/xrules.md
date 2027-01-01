---
title: XRules
description: Build your own rules from events, Modbus, MQTT, OPC UA, time, logic and actions on a canvas and watch them work.
---

**XRules** is a folder under **Rules and events** in the tree. It is OpenXClient's own rule engine: rules of boxes joined by
wires, run by the service. Only administrators see and use it. It is not Milestone's [rules](../rules-events/#rules),
which stay as they are.

![A rule on the canvas: a power reading starts it, two conditions follow, three actions at the end; below, the log of runs](../../../assets/screens/xrules-rule.png)

## The page

The folder holds **Data points**, [**Data storage**](../data-storage/), [**Connectors**](#connectors), [**Sounds**](#sounds) and your rules, data points and connectors with their own under them; a rule that is off is dimmed. Press a
rule to see its canvas; beside the name and the switch stand the number of nodes and the last run. Below is the [log](#the-log) of the events that come in from
Milestone and the runs of the rules; drag the line between to give one of the two more room. Right-click a rule, a data point or a connector in the tree
to change or delete it.

**New rule** (in the menu of the folder, or at the bottom of the start page) makes an empty rule that is switched on. **Add…** in the middle, the **+** at the top left of the canvas (or the key `A`) opens **Add a node**: type a
name or a word such as "webhook" or "delay", choose with the arrow keys and press Enter, or click a node. Point at a
node and press the small **+** below it, or drag from its dot into empty space: the same dialog offers what may follow
it, and adds it already wired. Right-click a node for its settings, to delete it, or to test a node that starts the rule. Right-click a wire to delete it, or click it and press Delete. **Undo** and **Redo** stand beside the **+**. A change is
kept with **Save** (Ctrl+S); the switch **On** of a stored rule is written at once. A rule that is off may have things
not chosen yet; switching it on says what is missing. A value that cannot be saved, such as an address without
`http://` or a port out of range, is marked below its field, and the node shows a warning. **Delete…** in the toolbar deletes the rule; **Duplicate** is in the
menu of the rule in the tree.

Drag the empty background to move the view, and turn the mouse wheel to zoom towards the pointer. While the zoom is not
100 %, a button beside **Redo** shows it and sets it back.

## Set a node

A press on a node chooses it. Its settings open in a dialog: press the icon at its left (a pencil under the pointer),
double-click the node, press Enter on it, or choose **Settings…** in its right-click menu. A drag that starts on the icon
moves the node. A node that still lacks something opens the dialog as soon as it is added. **Apply** puts the values into the rule, as one step for **Undo**; **Cancel** drops them. The rule is
stored by **Save** on the page. Ctrl+S in the dialog does both.

At the left of the dialog's foot are the node's own buttons: **Test**, **Run now** or **Press**. They act
on the stored rule, so apply and save first. What came of one is said beside it.

The **?** in the title shows help for this kind of node beside the form: what it does, how it is used or wired, and for
a request an example that follows what the form says. It stays open for the next node until you close it.

## Events and conditions

A wire carries one of two things:

- An **event** is a moment: something happened. It runs down the wire, from top to bottom.
- A **state** is true or false for as long as it lasts. Only **Only if** takes a state.

A rule reads from top to bottom: what starts it is at the top, what it does at the bottom.

Events and actions are the rounded boxes, one line each: point at one, or press it, to read what it is set to.
**Once in**, **Wait**, **Quiet for** and **Only if** sit on the wire as small labels, so a
simple rule reads as one column: "Motion started", "once in 30 s", "only if 22:00 to 06:00", "Add a bookmark". Point at a
wire and press **+** to put a node into it.

A condition stands inside its **only if**. Press the "only if" to see its conditions to the right of it: set one with its
icon or a double-click, remove it with its cross, or add one with **+ condition**. A state that several **only if** use, or none yet, is shown by
itself with a thin blue wire.

## The nodes

Events:

- **Event**: an event of Milestone, of chosen sources or of any.
- **Time**: every 3 to 59 seconds, every 1 to 1440 minutes, or at a time of day on chosen days. Seconds are counted from
  when the rule is saved or switched on, and from each start of the service. Every few seconds is often: put **Once in**,
  **Quiet for** or **Only if** before an action that should not run each time.
- **HTTP request arrives**: another program or a device calls the address of the node, see
  [HTTP requests](#http-requests).
- **MQTT message arrives**: a message of a topic at a broker, see [MQTT](#mqtt).
- **A trap arrives**: a device sends an SNMP trap, see [SNMP](#snmp).
- **Data point changes**: the value of a [data point](#data-points), also one of a [Modbus](#modbus) device, an [MQTT](#mqtt) topic, an [OPC UA](#opc-ua) server or an [SNMP](#snmp) device, changes, an on/off one goes on or off, or the value of
  a point of a connector is lost or there again. It gives the value under a name of your choice.
- **Metadata arrives**: follows a metadata device and starts when it sends an object or an event you chose, see
  [Metadata arrives](#metadata-arrives).
- **System health**: a recording server does not answer, a camera or a storage has a problem, or recordings are missing
  or kept too short, and when that is over, see [System health](#system-health).
- **Button**: starts the rule when you press **Press** on it, for example beside an event, both wired to **Any of**, to
  try the rule by hand. A press acts as the event would, so the rule must be saved and on. It counts among the 60 runs a
  minute, and in texts `{event}` is "Button" and `{source}` the name of the node.

States:

- **Schedule**: true between two times of day, on chosen days. One that passes midnight belongs to the day it begins on.
- **Compare a data point**: true while a [data point](#data-points) is above, below, equal to, at least or at most a
  number, is on or off, or is exactly a text. It can also compare a [value picked from an HTTP request](#values-from-a-request): a number,
  an exact text, or whether it is missing.
- **A certificate ends**: true while a server or service of [Certificate Status](../overview/#certificate-status) has a
  certificate that ends within the days you set (1 to 365, 30 at first), is over or cannot be read. The certificate of
  OpenXClient itself counts too; addresses without encryption do not. It gives `{certificates}` (a line for each one
  concerned) and `{certificateDays}` (the fewest days left) to what follows. The certificates are read once an hour while
  a rule that is on uses it. An example: **Time** at 06:00, **Only if** a certificate ends within 30 days, **Send an email**
  with `{certificates}` in its text.

Logic:

- **All within**: goes on when every wired event has come within the time.
- **Any of**: goes on at each of the wired events.
- **In order within**: goes on when the wired events come one after the other, from the left input to the right, within
  the time. One event fills one input of **All within** and **In order within**, so the same event wired twice means
  twice.
- **Once in**: lets one event through and then none for the time.
- **Wait**: passes an event on after the time. Each event waits on its own.
- **Quiet for**: holds an event until no other came for the time, then passes the last one on (a debounce). "Motion
  started" and "Motion stopped" into "Any of", then "Quiet for" 60 s and "Switch an output" off turn the light off a minute
  after the last motion.
- **Only if**: lets an event through while every wired condition is true.

Actions:

- **Show on the XVideo-Wall**: cameras, a view or nothing for chosen users and user groups, see
  [XVideo-Wall](../video-wall/).
- **Add a bookmark**: on a camera, from some seconds before to some seconds after.
- **Trigger an event**: a [user-defined event](../rules-events/#user-defined-events).
- **Switch an output**: on or off.
- **Play a sound**: plays one of your [sounds](#sounds) on one or several speakers.
- **Record a camera**: starts or stops its recording, or records for some seconds and stops by itself, see
  [Recording a camera](#recording-a-camera).
- **Change a data point**: counts a number up or down or sets it, switches an on/off data point on, off or over, sets a text, or sets a [position](#positions).
  It can set any of them from a value picked [from an HTTP request](#values-from-a-request) or
  [from metadata](#metadata-arrives). One of a [Modbus](#modbus) device, an [OPC UA](#opc-ua) server or an [SNMP](#snmp) device is written to it.
- **Send an HTTP request**: a GET or POST to an address, see [HTTP requests](#http-requests).
- **Send MQTT message**: sends a message to a broker, see [MQTT](#mqtt).
- **Send an email**: an email, with pictures of cameras if you like, see [Email](#email).

The actions at Milestone are carried out with the service account.

### Recording a camera

"Record a camera" is the manual recording of Milestone, as with the record button of a client.

- **Record for a while** stops after the seconds you set. When the rule runs again while it records, it goes on until
  the time of the last run is over. The stop is sent also when the service was restarted in between, and is tried for up
  to 24 hours while Milestone cannot be reached.
- **Start recording** goes on until something stops it, for example another node with **Stop recording**.
- **Stop recording** ends every manual recording of the camera, also one that somebody started by hand.
- A manual recording that is on already, started by hand or with **Start recording**, is left alone by **Record for a
  while**: it is not stopped.
- What Milestone's own rules record is not touched, so a camera may go on recording after a stop.
- A camera with **Stop a manual recording after** in its recording settings ends it by itself after that time, 5
  minutes unless changed, also when the rule asks for longer.

### Sounds

**Sounds** in the folder keeps short sounds that a rule plays on speakers: a doorbell, a siren, a spoken announcement.

- **Add sound…** asks for a file and then for its name. Any format your browser plays will do, such as WAV or MP3.
- A sound is kept in telephone quality (8 kHz, one channel), which is what a speaker takes. Speech and tones sound
  fine, music sounds thin.
- In the table you play a sound in the browser, rename it or delete it. It says which rules use a sound; one that a
  rule uses cannot be deleted.

The action **Play a sound** names one sound and up to 16 speakers. The speakers are chosen directly, not by camera.

- The sound is played with the service account, so its role needs to read the speakers and to speak through them.
- A speaker that is busy, because somebody talks through it or another sound plays on it, is skipped and not tried
  again. The others play, and the run fails with the reason and how many speakers took the sound.
- A speaker that is disabled is skipped in the same way.
- The rule goes on to its next action as soon as the speakers took the sound; it does not wait for its end.
- **Test** on the node plays the sound at once.

## System health

A "System health" node starts a rule when something of the system goes wrong, and when it is over, so you can send an
email, show cameras on the [XVideo-Wall](../video-wall/) or call another system. What is wrong right now is shown by
the system status page, as before; this node is for being told.

Choose what it watches first, then **Starts the rule when**: **The problem begins**, **It is over** or **Both**.

| What | Also to set | Counts when |
| --- | --- | --- |
| **A recording server does not answer** | Recording servers; **For**, 5 minutes at first | the server has not answered for that long. A server that is disabled does not count. |
| **A camera has a problem** | Cameras and camera groups; **For**, 5 minutes at first | the system status shows a problem (no connection, not running, media overflow, or the recorder cannot write its database) for that long without a break. Disabled cameras and cameras of unknown state do not count. |
| **A storage has a problem** | Recording servers; **For**, 5 minutes; **Free space under**, 10 % at first | a recording storage or archive is not available, or has less free space than that, for that long. |
| **Recordings are kept too short** | Cameras and camera groups; **Kept less than**, in days | a camera's recordings are deleted before their time: they reach back fewer days than that and the oldest one moves forward. Recordings that go after their time are not counted, also when nothing was recorded for a while after them. Left empty, it is what the storage keeps, less a tenth. |
| **No new recordings** | Cameras and camera groups; **No recording for**, 24 hours at first | an enabled camera of a recording server that answers has no recording newer than that. A camera that never recorded counts once it has been watched for that long. |

With nothing chosen under **Cameras** or **Recording servers**, all of them are watched.

- What newly counts in one reading starts **one run** with all the names, so 40 cameras behind a dead switch are one
  email and not 40. The same holds for what is over.
- What is wrong already when the rule is saved or switched on, or when the service starts, starts nothing, and its end
  starts nothing either.
- Cameras of a recording server that does not answer are not reported. Watch the recording server for that.
- The two checks of recordings look at every watched camera about once an hour, so they tell you later than the others.
- **Test** on the node carries what counts right now, which may be nothing.
- The node says **Watching**, with how many count right now, or why it does not watch.

What follows gets `{state}` (`problem` or `ok`), `{count}`, `{names}` (the first 20 names, then "and N more") and
`{first}`. `{event}` is a sentence such as "Camera has a problem" or "40 cameras have a problem", and `{source}` is the
same as `{names}`.

### An example: tell me when cameras go down and come back

Add **System health**, choose **A camera has a problem** and leave **Both**. Behind it put **Send an email** with
`{event}` as the subject and `{event}: {names}` as the text. The same mail then says "3 cameras have a problem" and
later "3 cameras are fine again". With a busy system put **Once in** between the two; note that it holds back the
message that it is over, too.

For maintenance, make an on/off [data point](#data-points) "Maintenance". Add **Only if** before the email with a
**Compare a data point** that says "Maintenance" is off, and switch it on by hand while you work.

## HTTP requests

### A request starts a rule

A "HTTP request arrives" node has an address of its own, shown in its settings once the rule is saved, with a button
that copies it. A GET or a POST
to it starts the rule, as an event would:

```sh
curl -X POST https://vms.example:5290/api/hook/0123456789abcdef0123456789abcdef
```

Whoever knows the address can call it, so hand it out like a password. For a new one, delete the node, add it again and
save: the old address is then useless. The node can ask for a sign-in on top: a user name and password (Basic or Digest), a Bearer token, or a key in
a header or in the address. A Digest sign-in works with MD5 and SHA-256.

```sh
curl --digest -u device:your-password -X POST https://vms.example:5290/api/hook/0123456789abcdef0123456789abcdef
```

The answer is `204` at once and says nothing about the rule. An address of a rule that is off answers like one that does
not exist. Of what is sent with the request only the [values the node picks](#values-from-a-request) are used; a body
may have up to 64 KB. Up to 120 requests a minute
are taken from one computer, and 120 to one address; where the node asks for a sign-in, only requests that passed it
count for the address, and wrong passwords at one address do not close another. With the certificate the service
made itself, a program must be told to accept it (`curl -k`) or be given that certificate. Without encryption, anything
sent can be read on the way.

### Values from a request

The node "HTTP request arrives" can pick up to 8 values from what arrives. Each has a name and a place to take it from:

- **JSON path**: a place in a JSON body, such as `sensors.temp` or `items[0].id`.
- **Field**: a parameter of the address, or a field of a form body.
- **Whole body**: all the text.

```sh
curl -X POST 'https://vms.example:5290/api/hook/0123456789abcdef0123456789abcdef?door=on' -d '{"sensors":{"temp":21.5}}'
```

A value is one line of up to 200 characters. A name begins with a letter, holds letters, digits and `_`, and has up to
24 characters. Write `{name}` where a text takes places, set a data point from it, or compare it. A number is written
with a decimal point; on is `on`, `true` or `1`, and off is `off`, `false` or `0`. What is not there is missing: an
action that names it, in a request, a headline or a text, is not carried out and says so in the run log, and so is one
that sets a data point from a value of the wrong kind. A value that is there but empty is not missing. The run log
shows the values of each run, each cut to 60 characters. A test by hand has no values, except that of **Data point
changes**, which has the value of its point, and that of [System health](#system-health), which has what counts right now.

After **All within** and **In order within** a rule has the values of the event that came last, the one that completed it.

In a JSON body write a place inside quotes, as in `{"temp":"{temp}"}`. Without quotes, whoever sends the value decides
what the body looks like.

### A rule sends a request

"Send an HTTP request" takes GET or POST, an `http` or `https` address, up to 10 headers, for a POST a body as JSON,
text, form or XML, and a sign-in: Basic, Digest (MD5 or SHA-256), Bearer token or an API key in a header. In the address, the headers
and the body these are filled in: `{rule}`, `{time}`, `{event}`, `{source}`, `{eventId}`, `{sourceId}`,
`{sourceType}`, the names of [picked values](#values-from-a-request) and `{point:Name}` for the value of the data point
with that name. The button **{ }** in such a field lists them all, with a search, and inserts the one you choose at the cursor. The same places work in the headline of a bookmark and in the text a data point is set to. The
server's name in the address is written out.

A request is sent once and has 10 seconds. A redirect is not followed. An answer of 200 to 299 counts as done, any
other as failed with its number, in the run log. **Allow untrusted certificate**, below the address, is for a device that signs its
own certificate; it also takes expired ones and ones made for another name, so whoever is on the way can read what is sent.

A password, token or key is stored encrypted and never shown again. It is kept when the rule is saved, but must be typed
again when the address is changed to another server, when the sign-in is changed and when "Allow untrusted certificate"
is switched on. **Undo** never brings a typed password back. A copy of a rule has none. Headers, address and body are no place
for secrets: every administrator can read them.

## Connectors

A **connector** is a connection to a device, an MQTT broker, an OPC UA server or a mail server that rules use: it is set up once, and the nodes choose it from a list.
**Connectors** in the folder lists them; **New connector** makes one, and so does **New connector…** in the list of a node.
It has a name, the **Host** (a name or an IP address) and the **Port**: for [Modbus](#modbus) usually 502, for
[SNMP](#snmp) 161, for
[MQTT](#connect-to-a-broker) 1883, or 8883 with encryption, for [Email](#connect-to-a-mail-server) 587, 465 or 25. An [OPC UA](#connect-to-a-server)
connector has an **Address** instead. A change of a connector holds for all rules at once.
A number above 1,000,000,000,000 that comes from a connector is refused with an error.

- **State** says whether the last exchange worked (**Connected**, else **Not connected**, for email **Failed**); point at it for why, and since when. In the tree its icon is
  green while it is connected and red while it is not. A Modbus or SNMP device nothing is read from is tried every 30 seconds.
- **Test** connects, for MQTT, OPC UA and email with the sign-in, and closes the connection again. Nothing is read, written or sent.
- The switch in the list, or **Enabled** under **Edit**, turns a connector off: nothing is read or arrives, its actions fail, and the nodes say so. The rules stay on.
- **Used by** says how many rules use it or one of its data points. Such a connector cannot be deleted.

Press the name of a connector, in the list or in the tree, for its own page with its data points and, under **Errors**, what went wrong last.
The [Overview](../overview/#connectors) shows the state of all connectors, too.

![The list of connectors: three are connected, one does not answer](../../../assets/screens/xrules-connectors.png)

### The table of data points

The data points of a connector are a table you edit in place. Point at a row to see which cells can be changed. Press a cell to change it: Enter saves, Escape gives the old value
back, Tab goes to the next cell. A value that does not fit is marked and not saved. "Connected" and "Last error" always stand on
top and can be neither changed nor deleted.

![The data points of an energy meter as a table](../../../assets/screens/xrules-modbus.png)

- **Add row** copies the last row with the next free address and the next name, such as "Temp 2" after "Temp 1"; **Add 10 rows** does it ten times.
  At a broker the topic and **Send to** are counted up instead; where that is not clear, **Send to** stays empty.
  At an OPC UA server the number at the end of the node id is counted up; where there is none, the node stays the same and
  the copy is not one that rules may write.
- Tick rows, or press them with Ctrl or Shift, and change one setting of all of them, such as the type or the factor, or delete them, with the buttons below the table or a right-click.
- Right-click one row for **Edit…**, the form with **Read now**, for **Duplicate** and for **Delete…**.

### Is it connected?

Every connector has two [data points](#data-points) of its own. Use them as any other: on a dashboard or a map, in
**Compare a data point**, or to start a rule with **Data point changes**. Nobody sets them by hand.

- **Connected** is on while the device or broker answers. It goes off after three failed tries in a row, or at once when a
  broker refuses the sign-in, and on again with the next real answer. With a broker that takes the sign-in and drops the connection
  again and again it is off until a connection held for 30 seconds. Starting the service or switching the
  connector yourself starts no rule.
- **Last error** is what went wrong last: connecting, reading, writing, listening or sending, and for which node. It is empty when everything
  works again, which starts no rule; **Errors** keeps it. An error that goes on counts as one.

**Errors** on the page of the connector lists the last 20 errors since the service started, each with how often it came. For an alarm
that does not come with every short break, put **Quiet for** between "Connected goes off" and the action.

## Modbus

XRules reads and writes devices that speak **Modbus TCP**, such as energy meters, relay boxes and controllers.

Modbus has no sign-in and no encryption: whoever reaches a device can read and switch it, and what is sent can be
read and changed on the way. Keep such devices on a network you trust.

### Read a value

Make a [connector](#connectors) for the device, open its page and press **Add row**, or right-click the connector and choose **New data point…** for a form. Each value is a
[data point](#data-points) of the connector, read as long as the connector is on. Show it on a dashboard or a map, ask for it in
**Compare a data point**, or start a rule with **Data point changes**.

Give it a name and choose the **Unit**, the **Table** (coil, discrete input, holding register or input register) and the
**Address**. The address is the one that is sent: the first is 0. Many manuals count from 1, or write 40001 for holding
register 0, so try one less if a value looks wrong. **Read now** reads it once and shows what it got, before you save.

For registers choose the **Type** (16 or 32 bits, with or without sign, or a floating-point number) and for 32 bits
the **Word order**, which differs from maker to maker. The number read is multiplied with the **Factor**: with 0.1,
a device that says 215 gives 21.5. A coil or discrete input is on or off: it needs only the unit and the address. A data point can change between
register and coil or input as long as no rule uses it.

**Every** says how often it is read. The first reading after the service starts, or after the connector or the data point is
changed, starts no rule. Values whose addresses lie side by side in the same table of a unit are read in one request, so many of them keep up
best without gaps. A device that does not take that is asked for each value by itself.

After three failed readings in a row a value is no longer current: it is dimmed, **Compare a data point** is not true for it, and
**Data point changes** can start a rule. When a unit of a device gives no answer, all its values are tried only every 30 seconds until it
answers again. When the device answers but says no, such as for an address it does not have, only that value is. A
float register that holds no number (NaN) counts as a failed reading.

### Write a value

Switch **Rules may write it** on for the data point, for a coil or a holding register. The action **Change a data point** then switches or sets it, with a
fixed or a picked value, or counts it up or down. Counting up or down and switching over read the device first. The value
goes to the device and is read again at once: what you see is what the device says.

The number is divided by the factor, so the same factor works for reading and writing. One that does not fit the type is not
written, and the run log says so. For the whole number types the run log says what was written after rounding, for a floating-point
number the number asked for. A write is sent once. [Activity](../activity-log/) does not list every write: a node is entered when its write
ends otherwise than before (it works, it fails, it fails for another reason) and else once an hour, with the number of
writes in between. A **Run now** and a test with actions are always entered. What a rule does in Milestone (events, outputs, recording,
bookmarks) is entered in the same way. While the connector is not connected, a write fails at once.

For example, an energy meter and a relay box: the data point "Power" reads input register 0 of the meter as `float32` every 10
seconds. "Data point changes" starts the rule, "Compare a data point" asks whether "Power" is above 3000, and "Only if" lets "Change a data point" switch
"Heater", coil 0 of the relay box, off.

## Metadata arrives

A camera that analyses its picture can send what it finds as **metadata**: the objects it sees, with their class and
colours, and events of its own, such as a licence plate it has read. A "Metadata arrives" node follows one metadata
device live and starts the rule when a packet matches what you chose.

Choose the **Device**, then **What** you wait for: an **Object** of the picture, or an **Event** with its **Topic**.
**Only when** holds up to four conditions, all of which must be true, each on a path of the item: **Is**, **Is not**,
**Contains** (all three ignore case), **Above**, **Below** (numbers with a decimal point) or **Is there**. **Values**
holds up to eight values the node takes from the item that matched. They are used like a
[value from a request](#values-from-a-request): as `{plate}` in a text, to set a data point, or in **Compare a data point**. A value
that is not in the item is missing.

### Pick from recordings

**Pick from recordings…** shows what the device sent in the last 10 minutes, hour, day or 3 days: at the left the kinds
of objects and the events, in the middle the packets, at the right the chosen packet as a tree (or its XML). Press a
value to **take it as a value** or to start only when it is what you pressed. **Use** puts what you picked into the node.
The pick icon beside a condition or a value opens the same list for that line alone: press a value and the line is filled.

### When it starts

- **When it begins**: at a match when the last one was more than 5 seconds ago. For objects, so a person who stays in
  the picture starts the rule once.
- **When a value changes**: when the picked values are not those of the last match. The first match after the rule is
  saved or switched on is no change.
- **At every match**: at each packet that matches. For events.

An event that only says how things stand (it is marked as initial) never starts a rule. **Try it** runs the node over
the recorded metadata of the last 10 minutes, hour or day and says when it would have started, with the values.

### An example

A camera reads licence plates. Choose its metadata device, **Event**, and pick from the recordings the text of the
plate as the value `plate`, with the topic of the plate event. Set **When** to **At every match**. Behind the node put
**Only if** with a **Compare a data point** that says `{plate}` is exactly `ABC123`, then **Switch an output** to
switch the gate relay on.

### What it needs

- The metadata device must be fed: a rule of Milestone has to start its feed.
- Recording is needed only to pick values and for **Try it**, which look at the last 3 days. Watching live needs none.
- The service account needs access to the device.
- Rules that are on follow at most 32 different metadata devices.
- Picked values stand in the run log.
- Counting objects, and areas and lines in the picture, are not part of this node.

## Watch a rule work

The chosen rule shows its state on the nodes: which inputs have been seen, how long a node still blocks or waits,
whether a condition is true, and the last result of each action. The nodes a run passed light up for a moment.

## Test

**Test** in the toolbar acts as if a node that starts the rule had fired. Without carrying out the actions it shows
what would happen now and changes nothing. With them it acts, so it asks first, as does **Run now** on an
action node, which carries out that one action. Both use the stored rule, so save first. What came of it is a line of
the log.

## The log

Below the canvas a table, built like [Activity](../activity-log/), shows, newest first, the events that come in from
Milestone and the runs of the rules. **Source / started by** gives an event's source, and for a run what started it,
such as **Its time**, **Button** or an event and its source. Point at a run whose event is listed and both rows are
marked. **All**, **Events** and **Runs** choose what is listed, **Only this rule** keeps the runs of the open rule and
the events that started them, and the search looks in events, sources, rule names and outcomes. Turn **Follow** off to
hold new rows back. **Columns** chooses what is shown.

The log shows while a rule is open. Press an event to see all that is known of it; **Use in a rule** there adds an "Event" node for that event and source to
the chosen rule. Events are not stored: the page lists those that came since it was opened.

Each run that reached an action, or that a node stopped, is a row with its outcome. Press it to read why it stopped
and what each action said. **Show** in the column **Canvas** shows the way it took on the canvas, and **Back to live**
returns. A run from before the rule was last saved may not match what is on the canvas, and the page says so. The table
shows the newest 100 runs and those that come in. **Delete** empties the events with **Events** chosen. With
**Runs** or **All** the button reads **Delete…** and deletes the runs of all rules for everybody, after asking.

## MQTT

XRules listens to and sends messages at an **MQTT** broker, such as Mosquitto, so sensors, gateways and home automation
can start rules and be told by them. It speaks MQTT 3.1.1; OpenXClient is no broker itself.

### Connect to a broker

An MQTT [connector](#connectors) names the broker:

- **Encryption (TLS)** encrypts the connection. Without it, the password and every message can be read on the way.
- **Allow untrusted certificate** is for a broker with a certificate of its own.
- **User** and **Password**, if the broker asks for them. The password is stored encrypted and never shown again; type
  it again when you change the host, the port or the user, switch the encryption off or allow an untrusted certificate.
- **Status topic**, if you like: `online` is kept there while OpenXClient is connected, and `offline` when it is not, also
  when the connection is lost.

One connection is held open for each connector that is on, and made again when it breaks. Its client id is `openxclient-`
and eight characters that stay the same.

### Values of topics

A value that comes with a topic, such as a temperature, is a [data point](#data-points) of the connector. Open the page of the
connector and press **Find topics**: it listens to the broker for 5 seconds and shows every value that came, of a JSON message each
one in it. Tick the ones you want and press **Add**. A device that sends seldom may need **Listen again**; what was found stays. On a big
broker type a part, such as `site/#`, in place of `#`, which is all topics.

![Find topics: the values that came, those already there locked](../../../assets/screens/xrules-find-topics.png)

For a topic nothing comes on yet, right-click the connector and choose **New data point…**, which asks for:

- **Holds**: a number, on or off, or a text. It can be changed as long as no rule uses the data point.
- **Topic**: one topic, without `+` and `#`.
- **JSON path**: where the value is in a JSON message, such as `battery`. Empty takes the whole message.
- **Factor**: a number is what the message says times this. With 0.1 a device that sends 215 shows 21.5.
- **Word for on** and **Word for off**: what the device says, such as `OPEN` and `CLOSED`. Empty takes `on`, `true` or `1` and `off`, `false` or `0`.
  Capital letters make no difference.
- **Send to**: the topic a rule's change goes to, see below. Empty means that it is only read.
- **Old after**: after so many minutes without a value it is no longer current. 0 is never. Set it for a sensor
  that sends regularly, or its last value looks current when its battery is empty.

**Read now** waits up to 8 seconds for a message and shows it, so you can see which path to use. The value is heard as long as the connector
is on. A message the broker kept (retained) fills it, but starts no rule. When the connection is lost, the values are
no longer current until their next message.

### A position from a topic

A device that sends its place in a JSON message gives a [position](#positions). Right-click the connector, choose **New data
point…**, set **Holds** to **Position** and fill in **Latitude path** and **Longitude path**. For this message:

```json
{"gps": {"lat": 48.2082, "lon": 16.3738}, "battery": 87}
```

the paths are `gps.lat` and `gps.lon`. A message changes the position only when both numbers are there and in range. Such a
position is only read: rules cannot change it. To change the paths, right-click its row and choose **Edit…**.

### Change a value

Give the data point the topic its device takes commands on under **Send to**, such as `site/lamp/set`. Most devices
report on one topic and take commands on another; the field offers likely ones, the manual of the device names the right one. For a device with one topic for both, choose the same. The action **Change a data point** then
switches or sets it, as it does with a value of a Modbus device. What is sent is the value alone: the number divided by the factor, the word for on or off (`on`
and `off` when there is none), or the text. A device that wants something else, such as JSON, gets it with [Send MQTT message](#a-rule-sends-a-message).

The table shows what the device says on its own topic, not what was sent. Counting up or down and switching over go on from that
last value, so they need one that is current. The message has the QoS of the data point and is not retained.

![The data points of a broker: topics, JSON paths, the words for on and off, and the topics changes are sent to](../../../assets/screens/xrules-mqtt.png)

### A message starts a rule

"MQTT message arrives" names the connector and the **Topic**, such as `site/north/door`. `+` stands for one level and
`#` at the end for everything below: `site/+/door` hears the door of every site. Use this node for a message that is an
event, or for many topics with `+` and `#`. For a value to show, compare or wait for, use a data point.

The node can pick up to 8 values, used like [values from a request](#values-from-a-request):

- **JSON path**: a place in a JSON message, such as `sensors.temp`.
- **Whole message**: all the text.
- **Topic level**: a level of the topic by its number. In `site/north/door` level 2 is `north`. Without a number it is the whole topic.

A message the broker kept (retained) starts nothing: it says how something was, not that it happened. What is sent
while the connection is down is missed. With **QoS** 1 the broker sends a message again when it is not
sure that it arrived, so a rule may then run twice.

### A rule sends a message

"Send MQTT message" sends text or JSON to a topic. In both the topic and the message
[places in braces](#a-rule-sends-a-request) are filled in, such as `{source}` or a picked value. In a topic `/`, `+` and
`#` of such a value become `_`.

- **QoS** 1 waits until the broker confirms the message. With 0 it is only sent.
- **Retain** lets the broker keep the message and give it to whoever listens later. An empty message
  that is kept deletes the one before.

A message is sent once and not kept for later: without a connection the action fails, and the run log says why. A rule
that sends what it waits for itself cannot be saved at all.

## OPC UA

XRules reads and writes values of an **OPC UA** server, such as a machine controller or a building system.

### Connect to a server

An OPC UA [connector](#connectors) names the server:

- **Address**: such as `opc.tcp://host:4840`, with a path where the server has one. It begins with `opc.tcp://`.
- **Security**: **None** sends everything as it is, the password too. **Sign** lets each side see that no message was
  changed on the way. **Sign and encrypt** also keeps others from reading the messages.
- With **Sign** or **Sign and encrypt** the server must accept the certificate of OpenXClient. Most servers put a client
  certificate they do not know into a list of **rejected** ones: their administrator moves it to the **trusted** ones, and
  then the connection works.
- **Allow untrusted certificate** is about the certificate of the server. While it is off, only a certificate is accepted
  that Windows trusts on the computer of OpenXClient and that names the host; Windows fetches nothing from the internet
  for that, so the root certificate has to be in its store. While it is on, any certificate is accepted,
  and whoever is on the way can read and change the values and the password.
- **User** and **Password**, if the server asks for them. The password is stored encrypted and never shown again; type it
  again when you change the address or the user, lower **Security** or allow an untrusted certificate.

### Values of nodes

A value of the server is a [data point](#data-points) of the connector. Open the page of the connector and press **Find
nodes**: it shows what the server has, level by level. Press a folder to open it, tick the values you want and press
**Add**. Each becomes a data point with the name the server gives it, which rules may not write yet. The search looks
through what you have opened. Of one folder the first 500 entries are shown.

For a node you know, right-click the connector and choose **New data point…**, which asks for:

- **Holds**: a number, on or off, or a text. It can be changed as long as no rule uses the data point.
- **Node id**: as the server writes it, such as `ns=2;s=Counter` or `i=2258`.
- **Factor**: a number is what the server says times this.
- **Rules may write it**: the action **Change a data point** then switches or sets it on the server.

**Read now** reads the node once and shows what it got, before you save.

## SNMP

**SNMP** is how network devices tell how they are: a UPS that runs on its battery, a port of a switch that went down, a
device that reports a fault by itself. XRules reads and writes values of such a device and starts rules at its traps.
It speaks versions 1 and 2c. Version 3 is not supported.

Versions 1 and 2c have no real sign-in and no encryption: the **community**, a word the device is set to, is sent in
clear, and so are the values. Whoever is on the way can read them. Keep such devices on a network you trust.

### Connect to a device

An SNMP [connector](#connectors) names the device:

- **Host** and **Port**: usually 161.
- **Version**: 2c, or 1 for an old device.
- **Community**: what the device is set to, such as the one it gives for reading, or for writing when rules may write. It
  is stored encrypted and never shown again; type it again when you change the host or the port.
- **Take traps at port**: the port of this computer the device sends its traps to, usually 162. Empty means that no traps
  are taken.

**Test** asks the device once how long it has been running.

### Values of a device

A value is a [data point](#data-points) of the connector. Open the page of the connector and press **Find values**: it
walks the device from the **Start OID** (`1.3.6.1.2.1` when it is empty) and shows what it finds. Tick the ones you want
and press **Add**. To see more, type another start, such as `1.3.6.1.2.1.33` for a UPS, and press **Read again**; what
was found stays. A walk shows at most 500 values and takes at most 10 seconds. A data point is named by its OID: rename
it to something you understand.

For a value you know, right-click the connector and choose **New data point…**, which asks for:

- **Holds**: a number or a text. It can be changed as long as no rule uses the data point.
- **OID**: numbers with dots, such as `1.3.6.1.2.1.1.3.0`, as the maker of the device names it.
- **Factor**: a number is what the device says times this. With 0.1 a device that says 2301 shows 230.1.
- **Every**: how often it is read, 1 to 3600 seconds, 30 at first.
- **Rules may write it**: see below.

**Read now** reads the value once and shows what it got, before you save. Times are numbers in hundredths of a second.
Values that are due together are asked for in one request.

### Change a value

Switch **Rules may write it** on for the data point. The action **Change a data point** then sets it, or counts it up or
down. The value goes to the device once and is read again at once. A counter or a time cannot be written. The community
needs the right to write.

### A trap arrives

A **trap** is a message a device sends by itself when something happens. "A trap arrives" names the connector, and the
**Trap OID**: empty takes every trap, else the trap with that OID or under it. The node can pick up to 8 values: give each
a name and an OID, and it takes the first variable of the trap whose OID is that one or lies under it. They are used like
[values from a request](#values-from-a-request). `{event}` is the OID of the trap, `{source}` the name of the connector. A
version 1 trap gets the OID the standard (RFC 3584) gives it. Informs are not answered and start nothing.

A trap starts a rule only when it comes from the address of the connector's host and carries its community. Set the device
to send its traps to this computer. The **firewall** of this computer must let that UDP port in. Where Windows' own
**SNMP Trap** service runs, it holds port 162: stop that service or take another port. The node says **Listening on port
162**, or why not.

An example, a UPS on battery: make a connector for the UPS with **Take traps at port** 162, and a mail server connector
(see [Email](#email)). Add "A trap arrives" with the OID of the "on battery" trap from the manual of the UPS (of the
standard UPS traps it is `1.3.6.1.2.1.33.2.1`), and behind it **Send an email** with the subject `{source}: on battery`.
Put **Once in** between them, so that a flickering supply does not fill a mailbox.

## Email

XRules sends emails through a mail server you have, such as the one of your company or of your provider.

### Connect to a mail server

An email [connector](#connectors) names the server:

- **SMTP server** (the one for outgoing mail, not IMAP or POP3), **Encryption** (STARTTLS, TLS or none) and **Port**: 587 with STARTTLS, 465 with TLS, 25 without encryption. Without encryption
  the password and every email can be read on the way.
- **Allow untrusted certificate** is for a server with a certificate of its own.
- **User** and **Password**, if the server asks for them. The password is stored encrypted and never shown again; type it
  again when you change the server, the port or the user, switch the encryption off or allow an untrusted certificate.
- **Sender**, the email address the emails come from, and **Sender name**, if you like.
- **Emails per hour at most**: 60 unless you set another number, up to 1000.

Microsoft 365 switches the password sign-in for SMTP off by default at the end of December 2026, and its own sign-in is
not supported yet: there a relay, or an exception set by your administrator, is needed. Gmail and similar services need an
app password, not the password of the account.

**Send test email…**, in the menu of the connector and on its page, sends one to the address you type; it counts towards the emails per hour, as does an email the server refuses. An email connector
says "Not used yet" until it is tested or has sent.

### A rule sends an email

"Send an email" names the connector, the recipients (**To**, separated by commas or semicolons), a **Subject** and a
**Text**. In the subject and the text [places in braces](#a-rule-sends-a-request) are filled in, such as `{source}` or a
picked value.

**Attach image** adds the live picture of up to 4 cameras, and **Event camera** that of the camera the event came from, also
for a metadata device by the camera it is related to. The pictures are taken when the action runs, so a **Wait** before it
delays them. A camera with a privacy mask gives no picture. The email is sent without a picture that could not be had, and says why.

Put **Once in** before the action, so that a busy event does not fill a mailbox. An email is never sent twice by itself.
All recipients see each other's address. An address the mail server refuses does not keep the email from the others.
Emails are sent after the other actions of the rule, because a mail server can be slow; the next run of the same rule waits for them.

The pictures leave your system by email: whoever gets or forwards it sees them, whatever their permissions in XProtect.

## Data points

**Data points** are values the service keeps. Its page lists them, with a search by name and
**New data point** at the bottom; a press on a column head sorts the list, and pressing a point in the tree marks it there. A data point is a **number** (with a unit if
you like), **on or off**, a **text** of one line with up to 200 characters, or a [**position**](#positions). Which of the four is chosen when it is made
and cannot be changed, but for a value of an [MQTT](#values-of-topics) or [OPC UA](#values-of-nodes) connector. Rules change and compare them (**Choose…** in a node opens a list with a search, grouped by connector), and you can set a value by hand: a number with **Set value…**, the
others in their row. A data point that a rule uses cannot be deleted. A rule cannot change a data point whose change starts it.
[Connectors](#is-it-connected) have data points too, named as `Meter room / Connected`. When the value of one is not current, dashboards
and maps show the last one dimmed with the time, and **Compare a data point** is never true for it. You can also show one on a
[dashboard](../../viewing/dashboards/) or a [map](../../viewing/maps/), where whoever sees it sees the live value;
deleting it says where it was shown. A position is not shown this way, see below.

A data point keeps only its latest value, unless it is in [Data storage](../data-storage/).

### Positions

A **position** is a latitude (-90 to 90) and a longitude (-180 to 180). A [map](../../viewing/maps/#moving-items) shows it as a
marker that moves. To make one, press **New data point**, choose **Position** and write both numbers, such as `48.2082` and
`16.3738`. Leave both empty and it has no position yet. **Edit…** changes the name and the position.

A position gets its value in one of these ways:

- **By hand**, with **Edit…**.
- **From an MQTT broker**, see [A position from a topic](#a-position-from-a-topic).
- **From a rule**, with **Change a data point**. It has one field for the latitude and one for the longitude. Each takes a
  number, a [value from a request](#values-from-a-request) such as `{lat}`, or a number data point such as
  `{point:Tracker / Latitude}`. The button **{ }** inserts them.

For example, a phone or a tracker calls a rule's address with `?lat=48.2082&lon=16.3738`. **HTTP request arrives** picks the
values `lat` and `lon`, and **Change a data point** sets the position from `{lat}` and `{lon}`. An OPC UA server gives two
numbers: make a data point for each, start the rule with **Data point changes** on one of them, and set the position from
both.

Both numbers are written together or not at all. When one is missing, is no number, is out of range or is not current, the
run log says which, and the position stays as it was.

A position is shown only on a geographic map. Dashboards, overlays and fixed data points of a map do not take it, and
**Compare a data point**, **Data point changes** and `{point:Name}` do not read it. A stored position has a
[tail and a track](../../viewing/maps/#moving-items) on the map.

## Limits

- 200 rules, 40 nodes in a rule, 500 data points of your own and 500 values of connectors.
- A position comes from a rule, from a hand or from MQTT, not directly from Modbus, OPC UA or SNMP. A map shows up to 50 moving items.
- 200 "MQTT message arrives" nodes in rules that are on; 32 Modbus, 32 MQTT, 32 OPC UA and 32 SNMP connectors.
- SNMP: versions 1 and 2c, no version 3, no informs, no MIB files or tables; a walk of 500 values and 10 seconds at most.
- MQTT: a topic of 300 characters, a sent message of 8 KB, an arriving one of 128 KB.
- OPC UA: only single values that are a number, on or off, or a text (no arrays, no structures). No events or alarms of
  the server, no method calls, no sign-in with a user certificate and no security policies with elliptic curves. The
  security policy is the strongest the server offers and cannot be chosen.
- Email: 20 recipients, 4 pictures, a subject of 200 characters and a text of 8 KB; each connector sends at most the emails an hour set on it; 32 email connectors.
- 50 sounds of at most 30 seconds each, from a file of at most 50 MB; 16 speakers in one action; 4 sounds play at once, a fifth action fails.
- 32 different metadata devices named by rules that are on.
- System health: up to 200 sources in a node; **For** 1 to 1440 minutes, free space 1 to 50 %, 1 to 3650 days, 1 to 720 hours.
- A rule that reaches its actions, or puts an event into a **Wait**, more than 60 times in a minute pauses for a minute. It stays switched on; beside the switch stands until when it is paused, and
  the log has one line for it. What comes out of a **Wait** or **Quiet for** is carried out also then.
- The run log keeps the newest 200 runs of each rule.
- What a rule remembers, such as an event that is waiting, is forgotten when the rule is saved and when the service
  restarts.
- The runs of one rule are carried out one after the other, in the order they came. Up to 64 wait; one that waited longer
  than 60 seconds is not carried out, and the log says so. 32 rules are carried out at once, others wait.
- At the change of the clocks a **Time** of day in the hour that comes twice strikes twice, and one in the hour that is
  skipped does not strike.
- 30 changes and 30 tests and runs by hand a minute for each person; of connectors 30 changes and 30 tests, of their data points 240 changes.

Making, changing, deleting and testing a rule, running an action, pressing a button, clearing the run log and
making, changing, switching and deleting a connector, adding, renaming and deleting a sound and playing one are written to [Activity](../activity-log/).
