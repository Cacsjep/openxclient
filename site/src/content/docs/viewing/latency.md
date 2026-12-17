---
title: Latency
description: How long a live picture takes from the camera to the screen in OpenXClient, measured glass to glass, and with what.
---

Glass-to-glass latency is the time from a change in front of the lens to that change on the screen. It covers
everything between: the camera's encoder, the network, the recording server, the OpenXClient service, the browser's
decoder and the monitor.

## Measured

**89 ms** median, 73 to 96 ms, average 88 ms, over 23 flashes.

![The G2G Latency Meter after the measurement: 89.1 ms median, 72.8 to 96.0 ms, average 88.4 ms, n = 23](../../../assets/latency/g2g-meter.png)

## How it was measured

With the [G2G Latency Meter](https://cacsjep.github.io/g2g-video-latency/), a shield for the Arduino Uno R3:

1. An LED of the meter sits in the camera's view; its light sensor is held on the monitor where the LED shows in
   the live cell.
2. A press of its button reads the dark and the bright level and sets the threshold.
3. For 20 seconds it fires the LED at random intervals and times each flash until the sensor sees it on the screen.
4. The display shows the median, the range, the average and the number of flashes.

## With what

| | |
| --- | --- |
| Camera | AXIS M3206, H.264, 60 frames a second, WDR off, low latency mode on |
| Stream | 1920 × 1080 at 60 frames a second, the camera's only live stream at the time |
| Milestone | XProtect 2026 R2 |
| Path | camera → recording server → OpenXClient service → browser, live view in the Viewing mode |
| Browser | Chrome on Windows 10 (version 1809), graphics card NVIDIA GeForce RTX 5070 Ti |
| Monitor | 1920 × 1080 at 240 Hz; Chrome painted at about 100 Hz on it, the rate of the main monitor (see below) |

## What changes the figure

- **The camera**: WDR and other image processing hold frames back; a low latency mode, as on this
  camera, sends them as soon as they are encoded. More frames a second also shorten the wait for the next frame.
- **The monitor**: a decoded frame waits for the next refresh of the screen, up to 10 ms at 100 Hz and up to about 4 ms
  at 240 Hz. On the computer of this measurement (Windows 10, version 1809) Chrome painted about 100 frames a second on
  the 240 Hz monitor, the rate of the 100 Hz main monitor beside it.
- **The network** between camera, recording server, OpenXClient and the browser.

OpenXClient passes the camera's video on as it is, without coding it anew; the browser decodes it.
