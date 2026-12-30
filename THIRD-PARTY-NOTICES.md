# Third-party notices

OpenXClient itself is MIT-licensed (`LICENSE`). It ships the following third-party software. This file takes every
library, font or other work that is bundled later too.

## Milestone MIP SDK (not open source)

- Where: only in the installer and the folder `services\mip` it makes, not in this repository: the parts of the NuGet
  packages `MilestoneSystems.VideoOS.Platform` and `MilestoneSystems.VideoOS.Platform.SDK` 26.2.1 that `openxclient-mip.exe`
  uses (`services/mip/files.txt`), unchanged, with the libraries of others they need: Autofac, Newtonsoft.Json (MIT), and
  libraries of Microsoft (`System.*`, `Microsoft.*`, MIT).
- Copyright Milestone Systems A/S. **These files are not under the MIT licence of OpenXClient.** Their terms are in
  `MIPSDK_EULA.txt`, those of third parties in `3rd_party_software_terms_and_conditions.txt` and
  `microsoft-libraries-license.txt`, all in the same folder. They may be
  used with Milestone XProtect only.
- Used for: who is connected to the Event Server and exports in the XProtect format. Without the folder everything else of
  OpenXClient works.
- Among the files of Milestone's package are libraries of others, unchanged as Milestone ships them; their notices and
  licence texts are in `3rd_party_software_terms_and_conditions.txt`:
  - **FFmpeg** (`avcodec`, `avutil`, `swresample`; Milestone's build), LGPL 2.1. Source: https://github.com/FFmpeg/FFmpeg
  - **Xerces-C++** and **XQilla**, Apache-2.0.

## MapLibre GL JS 5.24.1

- Where: `web/vendor/maplibre/` (`maplibre-gl-csp.js`, `maplibre-gl-csp-worker.js`, `maplibre-gl.css`, `LICENSE`), the
  files of the npm package `maplibre-gl` unchanged. Used by the geographic map.
- Project: https://maplibre.org, source https://github.com/maplibre/maplibre-gl-js
- Licence: BSD-3-Clause
- Copyright (c) 2023, MapLibre contributors

```
Copyright (c) 2023, MapLibre contributors

All rights reserved.

Redistribution and use in source and binary forms, with or without modification,
are permitted provided that the following conditions are met:

* Redistributions of source code must retain the above copyright notice, this
  list of conditions and the following disclaimer.

* Redistributions in binary form must reproduce the above copyright notice,
  this list of conditions and the following disclaimer in the documentation
  and/or other materials provided with the distribution.

* Neither the name of the author nor the names of contributors may be used to
  endorse or promote products derived from this software without specific prior
  written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE LIABLE FOR
ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
(INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON
ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## async-opcua 0.20.1

- Where: compiled into `openxclient.exe`, the crates `async-opcua`, `async-opcua-client`, `async-opcua-core`,
  `async-opcua-crypto`, `async-opcua-macros`, `async-opcua-nodes` and `async-opcua-types` of crates.io, unchanged. Used
  by the OPC UA connectors of XRules.
- Source: https://github.com/freeopcua/async-opcua (the version is the tag `0.20.1`; crates.io holds the same files)
- Licence: MPL-2.0, https://www.mozilla.org/MPL/2.0/ . It covers these files only; OpenXClient's own code stays MIT.

## ONNX Runtime Web 1.31.1

- Where: `web/vendor/onnxruntime/` (`ort.webgpu.min.mjs`, `ort-wasm-simd-threaded.asyncify.mjs`,
  `ort-wasm-simd-threaded.asyncify.wasm`), unchanged files of the npm package `onnxruntime-web`. Used by Object search.
  No model ships with it.
- Project: https://onnxruntime.ai, source https://github.com/microsoft/onnxruntime
- Licence: MIT
- Copyright (c) Microsoft Corporation
- The libraries compiled into the `.wasm` file, with their licences (among them Eigen, MPL 2.0, source
  https://gitlab.com/libeigen/eigen), are listed in `ThirdPartyNotices.txt` in the same folder, as Microsoft publishes it
  with this version.

```
MIT License

Copyright (c) Microsoft Corporation

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
