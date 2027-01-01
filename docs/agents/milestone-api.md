> Part of the guide `AGENTS.md`: section 6, the Milestone API knowledge base. Read section 7 of `AGENTS.md` (safety rules) before anything touches a real system.

## 6. Milestone API knowledge base

Documentation (addresses from memory, verify before quoting): Config REST and OpenAPI at
`https://doc.developer.milestonesys.com/mipvmsapi/`; MIP SDK and protocols (ImageServer,
GenericByteData, ServerCommandService, recorder SOAP) at
`https://doc.developer.milestonesys.com/html/`. Examples use `https://vms.example`, `<recorder-id>`,
`<role-id>`.

### 6.1 Signing in to Milestone

- [M] Token: `POST https://vms.example/API/IDP/connect/token` (also `/IDP/connect/token`), form
  `grant_type=password&username=…&password=…&client_id=GrantValidatorClient`. About 150 ms; a JWT of
  about 1000 characters, `expires_in` 3600.
- [M] A wrong password and an unknown basic user: 400 `{"error":"invalid_grant","error_description":"invalid_username_or_password","error_code":"InvalidCredentials"}`.
- **Windows users** [M]: `POST https://vms.example/IDP/connect/token`, the management server and not the gateway,
  form `grant_type=windows_credentials&client_id=GrantValidatorClient` only; name and password go through NTLM or
  Negotiate on that request, both requests on one HTTP/1.1 connection, with `DOMAIN\name`, `.\name` or the
  bare name. 200 with `access_token`, `expires_in` 3600. `/API/IDP/connect/token` answers 401 to the same, and so does
  a name and password in the form (`invalid_client`). Source of the idea: `RestfulCommunicationPython/identity_provider.py`
  of `mipsdk-samples-protocol`.
  - [M] The token: `name` `domain\name`, `sub` the Windows SID, `amr` `wia` (a basic user: the bare name, a GUID,
    `pwd`). It works for Config REST, `effectivePermissions` (`isAdministrator`), alarms and the SOAP `Login`.
  - [M] A wrong login: 401 with the error page of the web server; **only to a request from its own computer** the page
    has the number of Windows, 0xc000006d for an unknown account (the product then says "Wrong user name or password").
    [U] the numbers of a locked, disabled or expired account (`why_refused`, Windows' documented ones).
  - [M] The handshake with the hash of the server's certificate in it (channel binding) is taken. [U] a server
    that demands it (Extended Protection).
  - [U] An account of a domain, Kerberos, a user known to Milestone only through a Windows group, what an account
    without a role gets (the product takes an `error` in JSON after a whole handshake for it), and a management server on the
    service's own computer reached by another name (Windows may refuse NTLM to itself there).
- [M] Recorder token: SOAP `Login` at `/ManagementServer/ServerCommandServiceOAuth.svc`, namespace
  `http://videoos.net/2/XProtectCSServerCommand`, with `instanceId` and `currentToken`, Bearer header.
  Answer in about 13 ms: a token starting `TOKEN#`, time to live 240 minutes. Renewal gives a new token.
  The service renews 60 s before the end.
- [M] **A new password at the next sign-in** (`forcePasswordChange` of a basic user, 2026 R2): the token is refused with
  400 `invalid_grant` and the same `error_description` as a wrong password, but with `error_code` `ChangePassword`, and
  only when the password is right (a wrong one: `InvalidCredentials`). The sign-in says so (403,
  `NEW_PASSWORD_FIRST`, `newPassword: true`), counts no wrong attempt and writes "Sign-in refused"; the page then shows two
  fields and sends `newPassword` with the old password again. **No token, so no request of the user's own can set it**: the
  service account does (`set_own_password`: `ChangePasswordBasicUser`, then the flag off with a `PATCH`), only right after Milestone
  itself answered `ChangePassword` to the old password, never for the login of the service or a deactivated user. Milestone's own way is a
  page of its identity server (`https://vms.example/IDP`, "Set password").
- **External identity provider** (2026 R2):
  - [M] `/idp/.well-known/openid-configuration`: the issuer is `http://<computer name>/IDP` whatever the address asked; one RSA key
    under `…/jwks`; the enabled providers (`loginProviderId`, `displayName`) under `…/externalproviders`, open to everybody.
  - [M] `GET /idp/connect/authorize` (code, S256, scope `openid profile managementserver offline_access`): 302 to
    `/idp/Error` when client and `redirect_uri` are not registered, to `/idp/Identity/Account/Login` when they are; with `acr_values=idp:<id>`
    that page goes on to the provider by itself, `prompt=login` beside it changes nothing in this. [U] a registered address of `VmsWebClient`: the answer was measured with `VmsAdminClient` and a loopback address.
  - [M] `POST /idp/connect/token` with the code and verifier: access token (1 h; like that of a password, with `idp`
    "local" for Milestone's own login), ID token (RS256, 5 min) and refresh token; a code is good once, a refresh token too
    (400 `invalid_grant`). The access token works for Config REST, alarms and the SOAP `Login`.
  - [M] Management server without a provider it can reach or trust: its page says "An unexpected error has occurred." (503).
  - [U] **A whole sign-in through a provider** (no provider with a trusted certificate at hand): the `idp` claim and name of such a user,
    the name of the private view group, Milestone's form of who an alarm is assigned to.
  - [M] Config REST `loginProviders` (list with `?disabled`): `POST`, `PATCH`, `DELETE` answer at once. `authority` must be https; the
    secret reads `""`, `clientSecretHasValue` says it is there; a second one with the same authority is refused ([D] only one can be added).
    `loginProviders/<id>/registeredClaims`: `POST {name, displayName, caseSensitive}`, the id is a number, no change. A name
    twice, a claim a role goes by and a provider that has claims cannot be deleted (400, with a sentence).
  - [M] `POST roles/<id>/claims?task=AddRoleClaim` / `RemoveRoleClaim` `{claimProvider, claimName, claimValue}`: at once, no task
    record; twice, not registered and not there are 400. `roles?includeChildren=claims` has them under the key `Claim`, left out where empty.
  - **The redirect addresses of `VmsWebClient` have no documented interface** ([M] no Config REST resource; the identity server's client API answers an
    administrator's token with 403): they are entered in the Management Client (Tools > Options > External IDP). Never write that client
    by another way: a wrong call could take the address of Milestone's Web Client away.
  - [D] The user becomes a basic user of Milestone at the first sign-in (`isExternal`). The redirect list is exact but for case, https only.
  - [M] `VmsAdminClient` with a loopback redirect (`http://127.0.0.1:<port>/`) is taken: for measuring by hand only, the product uses `VmsWebClient`.
- [M] An OAuth access token is **not** accepted by the recorder's image protocol ("Security token
  invalid"); the SOAP token is needed.

### 6.2 Config REST basics (`/api/rest/v1/`)

#### 6.2.1 Envelopes, errors, `?disabled`, `?definitions`, `?tasks`, things that do not exist

- [M] Envelopes: collection `{"array":[…]}`; item `{"data":{…}}`; create or task start
  `{"result":{…}}`; DELETE answers bare `{"state":"Success"}` or
  `{"state":"Idle","path":{"type":"tasks","id":"<n>"}}`. Every item has `relations.self` and
  `relations.parent` (`{type,id}`).
- [M] Errors: `{"error":{"httpCode":N,"details":[{"errorText","errorTextId","property"}]}}`. Examples:
  404 "Path not found"; 400 "Bad request: parameters missing". [C] 403 "You do not have sufficient
  permissions to complete the operation."
- [M] **A 400 is not always a failure**: it can carry a top-level `params` object, with or without
  `error`. That is how tasks hand out their parameter template and how permission reads and Clear
  previews answer.
- [M] `?disabled`: without it, switched-off items are left out. New hardware and all its devices are
  created switched off, so lists look empty without it. [C] The same holds for motion detection and
  privacy parts that are off.
- [M] `?definitions`: on an item an object keyed by property
  `{canSet, valueType (string|int|double|bool|enum|dateTime), translationId, hidden, MinValue, MaxValue, options:[{value,displayName}]}`;
  on a collection a list with one such object. Read-only is `canSet:false`.
- [M] `?resources`: names the parts of an item (a recorder: `hardware`, `hardwareDrivers`, `storages`,
  `recordingServerMulticasts`, `recordingServerFailovers`).
- [M] `?tasks`: the item plus `tasks:[{id,displayName}]`. **The list is not reliable**: a camera lists
  `ChangeRecordingStorage`, which answers "Task not found"; the working name is
  `ChangeDeviceRecordingStorage`. Live names can also differ from the OpenAPI text.
- Things that do not exist: [C] `fisheyeLenses` (404), `hardware/<id>/settings` (parts are
  `hardwareDriverSettings`, `hardwarePtzSettings`, `hardwareDeviceEvents`); [M] `mobileServers` (404), `storages` without a recorder (400),
  `storages/<id>/storageInformation` (400: use top-level `storageInformation/<storage-id>`).

#### 6.2.2 `includeChildren`: projections and traps

- `includeChildren`:
  - [C] Projection syntax `child(prop,prop)`:
    `hardware/<id>?includeChildren=cameras(id,name,enabled,channel),microphones(id,name)&disabled`
    answered in 75 ms instead of six requests.
  - [C] `cameraGroups?includeChildren=cameraGroups,cameras(id)` reads the whole device-group tree in
    one request.
  - [M] `recordingServers/<id>?includeChildren=storages,recordingServerFailovers,recordingServerMulticasts`
    in 0.16 s.
  - [M] `roles?includeChildren=users` gives every role with its members in one request (109 roles, 514
    members, 0.1 to 0.35 s). Do not go back to `roles/<id>/users` per role (110 requests per reading of
    the page's data).
  - [M] 2026 R2 (2026-12-21; 18 hardware, 207 cameras, 32 microphones, 14 speakers, 35 metadata):
    `hardware?disabled&includeChildren=cameras(id,name,enabled),microphones(id,name,enabled),speakers(id,name,enabled),metadata(id,name,enabled)`
    answers 200 with every hardware, the disabled ones too, each with the keys `cameras`, `microphones`, `speakers`,
    `metadata` holding those fields, its `enabled` and its `relations` (the parent recording server); the counts are
    those of the four full lists, 46 KB against 316 KB, about 280 ms against about 480 ms. The devices of a recording
    server are read so (`Milestone::hardware_with_recording_devices`, `api\servers.rs` `recording_devices`), with
    `failoverSetting` and `recordingStorage` asked as fields too: [M] the field list
    `(id,name,enabled,failoverSetting,recordingStorage)` gives exactly those five keys for every device of the four
    kinds, `recordingStorage` with its `id`, and all five equal to the full lists (84 KB).
  - **Trap** [M] 2026 R2: `recordingServers/<id>/hardware?disabled&includeChildren=…` answers 200 and **ignores
    `includeChildren`**: byte for byte the answer without it, with or without field lists.
  - **Trap** [M] 2026 R2: `recordingServers/<id>?includeChildren=hardware` gives the hardware **without the disabled
    ones** (16 of 18) and without devices.
  - **Trap** [C]: `recordingServers?includeChildren=hardware,cameras&disabled` answers 400 with a SQL
    error. Do not nest two levels from recorders.
  - **Trap** [M]: `failoverGroups?includeChildren=failoverRecorders` on the list gives empty children;
    ask per group.
  - **Trap** [C]: for licence parts it was slower than four parallel requests.

#### 6.2.3 Paging: a list is read whole

- Paging, ordering, filters (`page`, `size`, `orderBy`, `name=contains:…`): [U] not used by the code
  for configuration lists and not measured with kept results (alarms use them, 6.16). [M] The full
  camera list of a small system (66 items, 76 KB) took 55 ms without paging.
- **A list is read whole, in one place** (`Milestone::further_pages`, behind every GET of `call`, `get`, `call_again`
  and the task list). [U] whether Config REST ever cuts a configuration list into pages, at which size, and that it
  would name the rest as alarms and events do; the only form the client knows is theirs ([M] 6.14, 6.16):
  `_links.next`, null on the last page, [C] else a text; [U] whether that text is a whole address or a path (both are
  taken). So where an answer has an `array` and a `_links.next` that is not null, the client reads on: the next address
  is followed only when it is this server's `/api/rest/v1/` with the same list and the same query, `page` and `size`
  aside (compared decoded, without matter of case or order); each page is a request like any other (login, slots,
  breaker, time limit, tries). It ends at a null or an empty page. A page that fails, a next address elsewhere or in
  an unknown form, the same one named twice, more than 500 pages or 500,000 items (`PAGES_AT_MOST`, `LISTED_AT_MOST`):
  the caller gets an error ("Milestone gave only a part of the list (cameras), and the rest could not be read: …."),
  never a part as the whole, and the log an ERROR line with the list; a list that needed more than one page writes one
  INFO line (`a list of Milestone came in pages list= pages= items=`). **Who pages by itself** asks with
  `Milestone::page_of` (the alarm list, the alarm statistics, the event log) or `poll` (changes of alarms, the lookups
  of alarms): one page as Milestone gave it, with its `_links`. `look_up`, the reads of tasks with values and
  `effectivePermissions` are no lists and are not followed either.

#### 6.2.4 Load limit, breakers, polling, refused logins

- [C] **Load: at most 6 parallel calls** (`MAX_PARALLEL`), one limit for the whole service and every
  user together, served in the order of asking. A burst of hundreds emptied the management server's SQL
  pool. **No login holds more than 4 of the 6** (`PER_LOGIN`; the sessions of one user are one login),
  and a slot is given back while a call waits for its retry or its turn in the pacer. The SOAP `Login`
  for the recorder token takes a slot too and is not sent while the breaker holds. The calls of the
  `ServerCommandService` with a user's token (bookmarks, evidence locks: `recorders::server_command`) take
  a place of that login's four first and then one of the six (`Milestone::places`), as its REST requests do.
- **Breaker** (`milestone.rs`, per management server): after 5 requests in a row without an answer
  (5xx, timeout, no connection, also from the identity server when a token is fetched; a 4xx is an
  answer, a refused login too) nothing is sent for 5 s, then 10, 20, 40 and at most 60 s; then one
  request probes, and its answer closes the breaker or doubles the wait; a probe given up before its answer
  (a closed tab, a time limit) lets the next request probe. While it holds, callers get
  503 with `retryIn` at once and `GET /api/status` has `milestoneWait`. Its state and the client's
  figures (calls, failures, longest wait for a slot) are in the server report. Do not add retry loops
  around it.
- **Alarms and events have a breaker of their own** (the same rule, per management server): the requests whose path begins
  with `alarms` or `events` (`alarms_or_events` in `milestone.rs`, the one place that decides it; 6.16, 6.14) are counted by
  it, so five of them without an answer stop only them, and the faults of everything else do not count against them. While
  it holds they are answered at once with "Milestone is not answering requests for alarms and events, trying again in N s."
  (502 for the page, no `retryIn`: nothing else is held back); `milestoneWait` and the banner are the server's own breaker
  only. While the server's own breaker holds, nothing is sent for alarms and events either. The token is counted by the
  server's breaker whatever it is for. `alarmStates`, `alarmPriorities`, `alarmDefinitions`, `alarmCloseReasons`,
  `eventTypes` and the events socket are counted by the server's breaker: nothing measured says which service answers them.
  The server report lists both (`breakers`; that of alarms and events is named `<address> (alarms and events)`).
  [U] Whether the gateway answers 5xx for `alarms` and `events` while the Event Server is stopped or restarts.
- **What is polled is not sent again after a fault** (`Milestone::poll`: the changes of alarms and their shared lists, the
  state of a task that is followed or stopped): the next poll comes anyway. A token that ran out is renewed once as everywhere.
- **A refused login of the service is held** (`LoginHold` in `milestone.rs`, owned by `Conn`, so it holds for every client the
  service makes of its stored login): after the identity server refused it (`invalid_grant`: wrong name or password, an
  account that is locked, `ChangePassword`; a Windows account that is refused or has no role) it is not sent again for 1
  minute, then 2, 5 and at most 10; meanwhile every call that needs a token fails at once with the sentence of the refusal,
  and nothing is asked. After the hold one login goes out; one that is taken ends it. A fault of the server and no answer
  start no hold (the breaker's). Setting the connection (first setup, the General page: `Conn::connect`) starts without
  a hold; the tries of the worker with the stored settings (`connect_stored`) keep it. Said once when it starts and once
  when it works again (`log::trouble`, key `login <server>`). A user's session is over at its first refusal instead (`gave_up`).
- [M] A management server out of breath (its database connections used up) answers nothing for a minute
  per request and then HTTP 500 with an HTML page; `error_text` turns such a page into "the server
  answered with an error page: <its title>".

### 6.3 Writing items and parts

- [M] `PATCH <kind>/<id>` with only the changed keys answers 200 with the full item.
  `POST <collection>` answers 201.
- [C] A part has the id of its item: `PATCH cameras/<id>/streams/<id>`,
  `hardware/<id>/hardwareDriverSettings/<id>`, `recordingServers/<id>/recordingServerFailovers/<id>`
  ([M] for recorder parts). The body is the part's own key: `{"hardwareDriverSettings":{…}}`,
  `{"stream":[…]}`, `{"privacyMaskXml":"…"}`.
- [C] **Positional lists**: the nth entry addresses the nth element; earlier ones are sent as `{}`.
  Entries past the end are ignored silently.
- Silently ignored or cut [C]: names longer than the limit are cut (the service itself refuses names
  over 256, group names over 200); `clientSettings.related` accepts anything; `AddStream` ignores
  values.
- [M] Writes the OpenAPI text does not list but that work: recorder failover and multicast parts,
  `hardwareDriverSettings`; [C] PATCH of a MIP item (mobile server; measured with one harmless write).
- [M] Side effect: patching hardware `userName` changes `passwordLastModified`; this cannot be put
  back.
- [M] **Basic users** (2026 R2): settable are `description`, `status`, `forcePasswordChange` (in the `POST` too) and
  `canChangePassword` ([D] not used). **A rename is refused** (400 "property cannot be changed: Name"), so it is not
  offered. `forcePasswordChange` stays on when an administrator sets a password (`ChangePasswordBasicUser`) and goes with a
  `PATCH`; `without_secrets` takes the key out by its name, so it is read with `Milestone::basic_user`. Never set for
  the login of the service or of whoever asks.
- [M] Moving a device group by patching `relations.parent` answers 400 "Another item with the same name
  already exits": misleading, it simply is not possible.

### 6.4 Tasks

- [M] Start: `POST <item>?task=<Name>` with a JSON body. With parameters missing: 400 "parameters
  missing" plus `params` (the template). **Never use this to explore an unknown task: section 7.**
- [M] A started task answers `{"result":{…echo of the input, passwords included…,"state":"Idle","path":{"type":"tasks","id":"<n>"}}}`.
  Poll `GET tasks/<n>`: `progress`, `state`, `taskType`, the created item's `path`, task fields.
- States: [M] `Idle`, `Success`, `Completed` (after clean-up); [C] `InProgress`, `Error`. `Success` and
  `Completed` are both good. A 404 on the record means the outcome is unknown.
- [M] Clean up: `POST tasks/<n>?task=TaskCleanup {}`. Until then the record shows the submitted
  password. Follow-ups offered: `TaskCleanup` ("Finish"), `TaskStop` ("Stop"), also on a task that ended.
- [M] **Stop**: `POST tasks/<n>?task=TaskStop {}` (2026 R2, 2026-12-19, through the product, on a `StorageRetrieval` of an offline
  camera that had been `Idle` for a day): ended at once, `progress` 0, `taskEndTime` set, and **`state` is `Completed`**, as for one
  that went well; the record stays until `TaskCleanup`. So the service remembers what it stopped (`devadmin::STOPPED`) and says "was stopped";
  one stopped in the Management Client cannot be told from one that went well. [U] a task in the middle of its work, and what of
  it stays. **So the service stops only the types of `devadmin::STOPPABLE`, an allow-list** with the measurement beside each entry:
  `StorageRetrieval` (this one; 6.8). Every other type, one the service does not know and one started in the Management Client
  included, is refused by `POST /api/tasks/{id}/stop` with "This kind of task is not stopped from here…" (409, Activity "Task stopped"
  as refused) and has `stop: false` in `GET /api/tasks`, so the page offers no Stop (`may_not_be_stopped` decides both; a type that
  names firmware, a move or an encryption of a storage has its own sentence). A type is added only with its measurement here.
- In the code: poll every 400 ms for 10 s, then every second; remember open ids; clean by timer with
  the service account (2.6).
- [M] Durations: scan starts in about 0.3 s; `AddHardware` about 1 s; hardware removal about 6.6 s.
- `GET /api/tasks` of the service (`devadmin::running`, `Milestone::running_tasks`) hands over the records that are not
  cleaned up and whose state says nothing of an end (not `Success`, `Completed`, `Error`, …), with their `displayName`,
  `taskType`, `state`, `progress`, id and `stop` (whether the page offers it) only: a record repeats what it was started with, passwords included. A task this service started
  for the same user, at the same management server, also gets `about` (the thing and its detail as Activity says them, from `open_tasks`):
  Milestone's record names no camera or hardware [M] (two retrievals read only "Retrieving remote recordings", 2026-12-18). [U] how a
  running record looks: the product cleans up what it starts as soon as it ends, and none was seen running.
- [M] `GET tasks` lists the records still there (`taskType`, `state`, `progress`, `alreadyCleaned`; the
  id only under `relations.self.id`). **Deleting a basic user leaves a record `DeleteIdpUser` in state
  `Success`** although the DELETE answered at once; `TaskCleanup` by the service account removes it
  (200 in about 6 ms).
- **Answer at once, no task record**: [M] `ChangeSecurityPermissions`, both Clear tasks, device-group
  membership, the four calendar tasks of a time profile (6.17); [C] `AddStream`, `RemoveStream`. The
  calendar route still follows a task record should one come (`devadmin::follow`, which cleans it up).

| Item | Tasks | |
| --- | --- | --- |
| Recording server | `AddHardware`, `HardwareScan`, `HardwareScanExpress`, `ReadDrivesOnRecorder`, `ReadDirectoriesOnRecorder`, `CreateDirectoryOnRecorder`, `GetOtherWithMediaOnRecorder` | [M] names |
| Hardware | `ReadPasswordHardware`, `ChangePasswordHardware`, `MoveHardware`, `ReplaceHardware`, `UpdateFirmwareHardware`, `UpdateHardware` | [M] names |
| Camera | `ChangeDeviceRecordingStorage`, `ChangeSecurityPermissions`, `GetSequences`, `RetrieveEdgeStorage` ([D], 6.8); on streams `AddStream`, `RemoveStream`; **`TruncateStorage`** | see 7 |
| Device group | `ChangeSecurityPermissions`, `ClearDeviceMemberPermissions`, `ClearHierarchyMembersPermissions` | [M] |
| Storage | **`SetStorageAsDefault`** (no body), move and encryption tasks (6.10); mount tasks | [M]; mount [D] |
| Role | `AddRoleMember`, `RemoveRoleMember`, `CopyRole`, `SetClientProfile`, `SetClientTimeProfile`, `ChangeOverallSecurityPermissions` | [C] |
| Basic user | `ChangePasswordBasicUser` | [C] |
| Failover groups | `MoveFailoverGroup` | [D] and code |
| Time profile (Calendar) | `AddAppointment`, `AddRecurringAppointment`, `RemoveAppointment`, `RemoveRecurringAppointment` (a body that lacks keys runs with defaults; 6.17) | [M] |
| Licence | `ActivateLicense`, `RequestLicense`, `ChangeLicense`, `UpdateLicense`, `StopAutomaticLicenseActivation` | [D], built, never called (6.9) |

### 6.5 Permissions

#### 6.5.1 Namespaces, camera masks and `effectivePermissions`

**Namespaces.** [M] `GET securitynamespaces` lists every namespace with its actions
`{name, displayName, visible, securityMask}` and its `resourceType`. Edit, Delete and Admin actions are
`visible:false`. The ids of the built-in namespaces are product constants in `src\catalog.rs` (for
example Camera `623d03f8-c5d5-46bc-a2f4-4c03562d4f85`, Hardware `f97772d8-7b6d-4ea4-b6b5-ee4ea010fa2c`,
Recording server `9710735d-eb10-44ea-888d-fa8ab05a6433`, Management server
`e9914e39-a67a-496c-a3c1-5b4aaab28f15`). Masks are read from the server, never hard-coded:
[M] `GENERIC_WRITE` is 2 on Camera, Hardware and Recording server but 4 on Management server, where
`GENERIC_READ` is 2.

**Camera masks** [M]: GENERIC_READ 1, GENERIC_WRITE 2, VIEW_LIVE 4, VIEW_RESTRICTED_LIVE 8, PLAYBACK 16,
PLAYBACK_RESTRICTED_RECORDINGS 32, READ_REMOTE_RECORDINGS 64, READ_SEQUENCES 128, SMARTSEARCH 256,
EXPORT 512, bookmarks 1024 to 8192, evidence lock 16384 to 65536, restrictions 131072 to 524288, manual
recording 1048576 and 2097152, AUX_COMMANDS 4194304, PTZ_CONTROL 8388608, presets and PTZ sessions up to
268435456, DELETE_RECORDINGS 536870912, LIFT_PRIVACY_MASKING 1073741824, ADMIN_SECURITY 2147483648.
**The top one does not fit a signed 32-bit integer.** An action of several bits counts only with all of
them.

**`effectivePermissions`** (the way to read):

- [M] `GET effectivePermissions/<namespace-id>?roleId=<role-id>` →
  `{"data":{"id","isAdministrator","objectPermissions":[{id,mask}]}}`. [C] About 10 ms, harmless in any
  number (109 roles × 222 cameras in 0.4 s, six at a time).
- [C] Without `roleId` it answers for the caller, including `isAdministrator`. With `roleId` a
  non-administrator gets 400 "Only administrators can query effective permissions for other users or
  roles".
- [C] Ids come in mixed case: lower-case before comparing. A device not listed has nothing. The
  Administrators role gets an empty list although it may do everything. Filter by known device ids:
  whether groups or the namespace itself appear in the list is [U].
- [C] The route does not exist before 2025 R3 (404).

#### 6.5.2 `ChangeSecurityPermissions`: read, write, playback time limits, Edit

**`ChangeSecurityPermissions`** (the way to write, and to read what is set on one object):

- Called on the object: `POST cameras/<id>?task=ChangeSecurityPermissions` (or `cameraGroups/<id>`).
- [M] **Read**: body `{"userPath":{"type":"roles","id":"<role-id>"}}` only. The answer is **HTTP 400**
  with `params` holding the booleans. The 400 is the read.
- [M] **Write**: the same body plus boolean keys; 200. Milestone merges a single key with what is set,
  so the service sends **only changed keys**, built from what is set on the object and never from what
  is effective.
- [M] Keys for cameras: the namespace's action names without `GENERIC_WRITE`, `DELETE_RECORDINGS`,
  `LIFT_PRIVACY_MASKING`, `ADMIN_SECURITY`, plus `DEVICEPTZPRIORITY`. **Spelling quirk**: the task says
  `ptz_CONTROL` where the namespace says `PTZ_CONTROL`; write back the task's spelling.
- [M] **Time limits of playback** (2026 R2, 2026-12-17, on a throwaway role and user): where `PLAYBACK` is set on the device or
  group itself the task also has `DEVICERECORDEDBROWSE` ("Playback within time profile": `Always`, `Default` or
  `timeProfiles/<id>`) and `dEVICERECORDEDBROWSETimeBackward` ("Limit playback to last", in **minutes**, 0 is none); without it
  they are left out. The choices come with `&definitions`. For microphones, speakers and metadata the names differ
  (`DEVICEMICRECORDEDBROWSE`, …, by the translations [U]: found by their end, `PlaybackLimit::read`). Live has the same
  with `DEVICELIVEVIEW` [D], not built.
  - **The recording server keeps them, at once, for the token of the user**: a time outside is answered with the right times but,
    in place of the group of pictures, one JPEG of a lock and a clock (14,395 bytes, always the same, in a video packet of code
    1), one per recorded picture. Nothing names it, so `is_lock` (`imageserver.rs`) knows it by length and CRC; [U] other versions.
    **A picture that came is no proof that a recording came: compare what is in it.** With the service's token nothing is limited.
  - 2 minutes on a group held for a camera whose own Playback had no limit. [U] other combinations.
  - The timeline shows all recordings all the same. Without Playback the recording server closes the connection at `connect`.
- [C] **Edit cannot be set per device**: `GENERIC_WRITE` in the task answers 200 and sets nothing. Edit
  on devices comes only from the role's overall security (`ChangeOverallSecurityPermissions`). The
  service refuses such a key instead of pretending.

#### 6.5.3 Pacing of permission tasks, overall security of all roles

- **Pacing** [C] and [M]: each permission task keeps a SQL connection of the management server busy for
  about a minute after it answered; a hundred in a row empty the pool and the server answers nobody.
  **One a second holds, two a second do not** (`PERMISSION_EVERY` = 1000 ms, one pacer for the whole
  service; `ChangeSecurityPermissions`, `ChangeOverallSecurityPermissions` and both
  `Clear…Permissions` tasks wait for their turn; at most 600 of one login may wait, then 429
  `TOO_MANY_PACED`). Measured: 1/s for three minutes, 180 of 180 good, median 7 ms; 2/s: delays up to
  15 s and failures; the server recovered within seconds after stopping. Overall-security reads were
  harmless (900 in three minutes).
- **The overall security of all roles** (lens Areas of the Roles page, `api\overall.rs`): roles × areas
  readings of `ChangeOverallSecurityPermissions` without values, with the signed-in user's own login (a role
  Milestone refuses, 401 / 403, is a role that "cannot be read", not a failed route; when the first three roles
  are refused and nothing was read, no more is asked). One reading per login and management server, shared by
  every tab; **one at a time, 4 a second for the whole service** (`EVERY` 250 ms, beside the six slots and
  through the breaker); the Administrators role is not asked; an area that two roles of one reading answered
  without values (or with a 400) and none with values is left out for the others (`ABSENT_ENOUGH`); a 404 for a
  role is that role gone (deleted meanwhile), not the area. Kept 30 minutes, then read again with the old
  values showing, the roles that could not be read and the areas left out asked anew; paused when nobody asked for 2 minutes; after no answer of Milestone begun again at the
  earliest 30 s later. Saving a role's overall security, making, copying or deleting a role forgets that role
  for every login of the server (`forget_role`). Its Milestone calls are DEBUG lines; one INFO line when a
  reading begins and one when it ends (`ended=whole|paused|forgotten|refused|trouble|signed out`, counts, `ms`).
  `GET /api/roleeditor/overall` answers at once:
  `{roles: {<role id>: {<area id>: {<key>: "Allow"|"Deny"|"None"} | null}}, cannot: {<role id>: sentence}, areas: [{id, name}], labels, done, total, reading, error}`
  (an area missing under a role: not read yet; null: no overall security of it). [M] 2026 R2, 2026-12-16: 106
  roles × 31 areas, 3286 readings in 834 s, none refused or missing; plain reads of the management server
  (`sites`, `roles`) answered in 9 to 15 ms throughout.
- Who may authorise a sign-in for dual authorization is no field of a role but the action `AUTHORIZE_USER` [M] (mask 64, "Authorize
  users") of the Management Server area; who needs it is the role's `dualAuthorizationRequired`.
- The keys of a role's overall security are an allow-list too: the area must be known to `catalog.rs`,
  the keys are those Milestone names for it (written back in its spelling), the values `Allow`, `Deny`
  or `None`, and everything is checked before the first write.

#### 6.5.4 Permissions on items that are no devices (Smart Wall, view groups, plug-in items)

**Permissions on items that are no devices** (2026 R2, 2026-12-19, reads with an ordinary role; tab Items, `api\roleitems.rs`):

- [D] The public reference names `ChangeSecurityPermissions` for `videoWalls`, `viewGroups`, `userDefinedEvents`, `matrix`,
  `accessControlGroups`, `accessControlUnits`, `mipItems` and `childSites` too. [M] `?tasks` lists it on a Smart Wall, each
  user-defined event, an access control group and the view groups **at the top** (not on a user's private one, not on a group in
  another); not on recording servers, rules, alarm definitions, analytics events.
- [M] Of plug-ins the items of exactly those kinds take it whose `mipKinds` entry has `securityActionNames`; the id of the kind is
  then the id of its namespace. `mipItems` lists all, `mipKinds/<id>/mipItems` those of one kind (the same ones); the id is `Id`
  there and `relations.self.id`, the kind `relations.parent`. An item's `Payload` may hold secrets.
- [M] The reading is that of a device. The keys are the actions of the namespace, with `GENERIC_WRITE`, for plug-ins also
  `ADMIN_SECURITY`; the names shown are the `displayName` of the actions ("Manage" for `GENERIC_WRITE` of a plug-in).
  `effectivePermissions/<namespace>` answers for them (for view groups also for those inside others). For the Administrators role the
  task answers without any permission.
- [M] `ChangeOverallSecurityPermissions` reads the namespaces of plug-ins too (42 beyond the list of `catalog.rs`). Overall security
  of a role shows them, named with the plug-in, as several have an area "Jobs"; they are
  read after those of XProtect, in the line of `api\overall.rs` (4 a second). The lens Areas does not read them.
- [M] Saving works, `GENERIC_WRITE` too (unlike on cameras): set and taken back on a Smart Wall, a view group, a user-defined event and an
  item of a plug-in, each time read back and seen in `effectivePermissions`; an area of a plug-in set by the overall security as well
  (2026-12-19, a role of our own, deleted afterwards with its view group).
- [U] Saving on an access control group, and whether it passes on to its units.
- [D] Access control units: no system with units was there.
- [M] `DEVICEPTZPRIORITY` of a camera is a yes or no (`valueType` bool, false without it). [U] The number: presumably a second
  value that is named only while it is on, as the limits of Playback.

#### 6.5.5 Inheritance, the two Clear tasks, what a non-administrator needs

**Inheritance in 2026 R2** [M]: a device's effective mask is the OR of what is set on the device, on
every device group it is in, on all groups above those, and of the role's overall security. A camera in
two groups gets both. A value that is off on the device does not take away what a group gives.
[C] **Read gate**: after the union nothing works without Read (`GENERIC_READ`), wherever Read comes
from. The role editor shows the origin per cell (own, inherited with the group's name, both).

**The two Clear tasks** [M] (on a device group, per role; 2026 R2, alike on groups of all six kinds, a second role with the same rights untouched):

- `ClearDeviceMemberPermissions`: clears what is set directly on the devices that are direct members.
- `ClearHierarchyMembersPermissions`: clears the devices in the group and in all groups below, and what
  is set on the sub-groups. The group it is called on keeps its own.
- With `{"userPath":{…}}` only: 400 with `params` 
  `{clearedDeviceCount (and clearedGroupCount), "confirm":false}`. This is a **preview**; nothing changes.
- With `"confirm":true`: 200 at once, no task record. **It also runs without the counts: the count is
  no safeguard.** Wrong counts are refused and the real ones come back.
- Other roles, memberships and settings are untouched. In the product: preview, show the numbers, then
  confirm (409 `preview` from our own route).

**What Milestone asks of a non-administrator** [C]: reading roles, basic users and client profiles
needs Management Server Read (without it, [M] 2026 R1, 2026-12-28, a Windows user of a role for the Smart Client only: 403 for
roles, basic users, client profiles, alarm definitions, licence information, login providers and, as that role had no right to
them, alarms; 200 for sites, `securitynamespaces`, `cameras` (just those with Read), camera groups, view groups, their own
`effectivePermissions`, the SOAP `Login`, and **every** recording server and hardware, also of cameras they may not see);
device groups need Management Server Edit; adding hardware needs
Recording Server Read and "Manage hardware" ([M] in the recording-server namespace the action
`ADMIN_HARDWARE`, mask 8, beside `GENERIC_READ` 1, `GENERIC_WRITE` 2, Delete 4, `ADMIN_STORAGE` 16,
`ADMIN_SECURITY` 32; `may.addHardware` of `/api/session` is true when one recording server has both
bits, and not known when Milestone lists nothing); users and roles can only be changed by
Administrators; the camera list is filtered to what the caller may read.

### 6.6 Device groups [M]

- Kinds: `cameraGroups`, `microphoneGroups`, `speakerGroups`, `metadataGroups`, `inputEventGroups`,
  `outputGroups` (the page's "inputs" are `inputEvents` at Milestone).
- Create `POST cameraGroups {name,description}`; a child `POST cameraGroups/<parent>/cameraGroups`.
- Add a member: `POST cameraGroups/<g>/cameras {"itemSelection":{"type":"cameras","id":"<id>"}}`. A
  duplicate is 400 (`VMO60179`). A device may be in several groups.
- Remove a member: `DELETE cameraGroups/<g>/cameras/<id>`; a non-member is 400 (`VMO60182`).
- Delete: a group that is not empty answers 400 (`VMO60187`); `?removeMembers=true` removes the whole
  subtree (the devices themselves stay).

### 6.7 Hardware

#### 6.7.1 Scan, express scan, `AddHardware`, drivers

- [M] **Scan**: `POST recordingServers/<id>?task=HardwareScan {hardwareAddress, hardwareDriverIds, userName, password, useDefaultCredentials}`;
  driver numbers joined with ";". The record has `hardwareScanValidated`, `macAddress`,
  `macAddressExistsGlobal`, `macAddressExistsLocal`, `hardwareDriverPath`.
- [M] **Express scan**: `HardwareScanExpress` with up to three logins, `useDefaultCredentials`,
  `useSecurePort`; the found rows are in the task record.
- [M] 2026-12-19: an express scan may end after some seconds with "VMO60631: Unable to start scanning. Another scanning
  session is already running" although none is: the recording server's `DeviceDiscoveryProxySrv.exe` crashed in the middle
  of it (access violation in the Windows event log, "DiscoveryProxyServerUnavailableException" in `HardwareDiscovery.log`).
  The next scan starts the program again. `scan_express` tries once more, then says so.
- [M] An express scan finds Milestone's own ONVIF Bridge under an address of the recording server, without the port (580) it
  listens on; a scan of that address then asks port 80 and finds nothing.
  `own_addresses` (what the recording server's name resolves to) marks such a row (`ownAddress`).
- [M] **Add**: `AddHardware {hardwareAddress, hardwareDriverPath:{type:"hardwareDrivers",id}, userName, password}`.
  After about a second the record names the new hardware. It and all its devices are **switched off**
  and named "<driver> (<address>)"; the wizard enables and names them.
- [M] Drivers: `recordingServers/<id>/hardwareDrivers`.

#### 6.7.2 Device inventory, settings, password, replace, move, update, removal, factory login

- **Device inventory** (`report\devices.rs`): the hardware of `hardware?disabled&includeChildren=…` (6.2), `inputEvents` and
  `outputs` (their `relations.parent` is the hardware), the drivers of each recording server, and one
  `hardware/<id>/hardwareDriverSettings` a hardware, whose values `macAddress` and `firmwareVersion` the device page shows.
  [M] 2026 R2 (26.2), 2026-12-23, by the report written against 19 hardware: the list carries `model` and
  `hardwareDriverPath` of each hardware, and `passwordLastModified` only of hardware whose password was changed in Milestone
  (the others have an empty cell); the list of drivers carries `driverVersion` (a text such as "DevicePack: …, Build: …"); the
  part read without `?definitions` gives MAC address, firmware and serial number (`serialNumber`, read whatever its letter
  case) for every driver met: a vendor driver, the ONVIF driver, the Universal driver (firmware "NA") and two test drivers.
  [U] other vendors' drivers.
- [M] Settings: `hardware/<id>/hardwareDriverSettings?definitions`; password keys appear among them.
- [M] Changing the address to another device changes the MAC and the cameras become "unlicensed";
  changing the user name breaks the connection within 10 to 20 s.
- `ChangePasswordHardware {password, updatePasswordOnDevice}`: [U] "also set on the device" untested.
- `ReplaceHardware {address, port, useHttps, httpsPort, userName, password, driver, customDriverData, allowDeletingDisabledDevices}`:
  [U] template measured, not executed.
- `MoveHardware {destinationRecordingServer}`: [U] the value format is a guess
  (`RecordingServer[<ID>]`); only one recorder was available.
- `UpdateHardware {}`: [U] in the code, not exercised. [M] `hardware/<id>?tasks` offers it only for some
  drivers (not the Universal and simulated ones of the test system, where the menu rightly has no
  "Update hardware"). `UpdateFirmwareHardware`: not built on purpose.
- [M] **Removal**: `DELETE hardware/<id>` starts a task (about 6.6 s); afterwards hardware and devices
  answer 404. Recordings of its devices are lost with it.
- [U] Adding over HTTPS is untested. The factory-default login (`useDefaultCredentials`) is in the
  routes but **the page does not offer it** (owner's decision): the wizard asks for a typed login.

#### 6.7.3 Universal driver, ONVIF driver, a second hardware at one address

- [M] 2026 R2 (26.2), 2026-12-23: **the Universal driver** (RTSP sources). The recording server lists the drivers 421
  (1 channel, model `Universal1ChAdv`), 409 (16), 410 (64), 411 (512) and 402 "ONVIF Conformant Device". The 1 channel
  driver gives one camera with four video streams and one microphone.
- [M] 2026 R2, 2026-12-23: its settings (camera part `settings`). Stream: `codec` (`jpeg`, `mpeg4`, `h264`, `h265`),
  `connectionURI`, `rTSPPort`, `streamingMode` (`RTP (UDP)`, `RTP over RTSP (TCP)`, `HTTP`, `RTP (UDP) Multicast`,
  `RTP_RTSP_HTTP_TCP`, `SRTP (UDP)`, `SRTP (UDP) Multicast`, `SRTP (TCP)`), `FPS`, `SDP`, `multicastAddress`,
  `multicastPort`, `useRtsp`, `multicastForceSsm`. General: `deliveryMode` (`Multipart Stream`, `Non Multipart
  Stream`), `keepAliveType` (`Default`, `OPTIONS`, `OPTIONS_NO_URL`, `GET_PARAMETER`, `RTCP`, `NEVER`),
  `retrievalMode` (`Streaming`, `Snapshot`). Hardware driver settings: `includeOptionsOnRTSPPlay`, `httpSEnabled`,
  `httpSPort`, `httpSValidateCertificate`, `httpSValidateHostname`.
- [M] 2026 R2 (26.2), 2026-12-23: **a second hardware at the same address and port is taken and never started.**
  A Universal hardware added at `http://<host>:80/` while another hardware (ONVIF driver) was at that address
  answered as added, took its stream settings, and the recording server reported no status for its camera for
  minutes; removed and added at a port no hardware of that host used, its camera had a picture after 3 s with the
  same settings. The port of a Universal hardware's own address carries nothing for RTSP (the RTSP port is a setting
  of the stream), so the page takes the first port from 80 on that no hardware at that host uses. An ONVIF device's port is the
  device's own, so the page stops an ONVIF add when a hardware of that recording server is at the same host and
  port, and names it; nothing is sent. Hardware the user cannot see, and a host written once as a name and once as
  an address, are not found by either. Another matter:
  a device whose MAC address a hardware of the recording server has is refused at once (`VMO60276`, "The hardware is
  already defined on the recording server."), seen with the ONVIF driver against a hardware of the vendor's driver.
- [M] the same day, a camera with firmware of 2026: the ONVIF driver made 1 camera, 1 speaker, 1 metadata device,
  5 inputs and 1 output where the device's own ONVIF answers named 1 input and no audio output; the check's count is
  a forecast, and what Milestone made beyond it stays switched off. Its camera had a picture within a minute without
  a stream setting written. A path that does not exist is answered by that camera's RTSP server with 401, like a
  wrong login, also with the right one.
- [D] Of the Universal driver: nothing is checked when the hardware is added; the path is entered without the host;
  the codec is not detected; Milestone does not show streams with B-frames.
- [D] Of the ONVIF driver: it conforms to Profiles S, T, G and M, uses Media 2 when the device offers it (H.265 needs
  it), reads events by pull point, ignores the host of a stream address, and PTZ is switched on by hand after adding.
  No tolerance for the device's clock is documented.
- [M] 2026 R2 (26.2), 2026-12-23: both checks of 5.11 were tried through the page on one real camera (an AXIS dome,
  H.264, no PTZ, no audio). [U] A PTZ device, audio, H.265, `rtsps` and https, a device that takes only the user token,
  a device that gives its details without a login and asks for digest later, a sub-administrator.

#### 6.7.4 ONVIF driver and a device with metadata alone (`tools\onvif_sim.py`)

- [M] 2026 R2 (26.2), 2027-01-01, `tools\onvif_sim.py` at loopback, added through the product: **the ONVIF driver takes
  no media profile without a video source configuration, so no device with metadata alone.** Such a device is refused
  by `AddHardware` after a second (`VMO60281`, "It was not possible to connect to or receive information from the
  hardware"), and the driver's own log (`Logs\Drivers\ONVIF` of the recording server, one file an attempt) says
  "Profile (<name>) with no Video Source Configuration - skipping" for each profile and then "Failed retrieving media
  Profiles". The same with a relay output and a digital input beside the metadata (DeviceIO service), with a microphone
  in each profile, with both, and with the Media 2 service offered too (the driver found it and still read the profiles
  of Media 1). It had asked `GetServices`, `GetServiceCapabilities` of each service, `GetVideoSources`, the audio lists,
  `GetMetadataConfigurations` and `GetProfiles`, with `GetNetworkInterfaces` before each; an empty list of video
  sources it calls a failure and goes on. The same device with a video source, a video source configuration and an
  H.264 encoder configuration in each profile is taken in 2.5 s: as many cameras and as many metadata devices as video
  sources (2 and 2), nothing else, all switched off.
  With the hardware and the metadata devices switched on and the cameras left off, the recording server holds one RTSP
  connection a metadata device (`DESCRIBE`, `SETUP` of the metadata track alone, RTP over that connection, `PLAY`, an
  `OPTIONS` every 5 s) and asks for no picture. A device that asks for no login is never sent one. Licences, cameras
  off: "activated" and "used" stayed 13 of 25, "changes without activation" went from 0 to 1 of 10. [U] which of the
  three switches counted, whether it is one a hardware whatever its channels, what it reads after an activation,
  whether Milestone reads the boxes (`metadata_packets` gave none, nothing was looked at in Smart Client), and a device
  with no media service at all (an I/O module).

### 6.8 Cameras

#### 6.8.1 Camera page, streams, recording storage

- The page of several cameras needs 6 a camera (`?many`; [M] 2026 R2: 206 cameras in about 3.5 s, four at a time).
- [C] The camera page needs 13 requests; parts `streams`, `settings`, `motionDetections`,
  `privacyProtections`, `clientSettings`, `hardwareDeviceEvents`.
- [M] Streams: `cameras/<id>/streams` → one object with `stream:[{name, streamReferenceId, liveDefault, liveMode ("Always"|"Never"|"WhenNeeded"), recordTo, defaultPlayback, useEdge}]`.
  [C] `AddStream` takes no values and adds the first unused stream;
  `RemoveStream {"itemSelection":"<streamReferenceId>"}` refuses the last stream but not the default
  one (another becomes default).
  [M] 2026 R2 (2026-12-17, through the product, on an own camera of the Universal driver, which offers four): a `PATCH` is
  refused with 400 and a sentence unless there is exactly one `liveDefault`, live not `Never` on it, exactly one stream on
  the primary recording, at most one per recording, exactly one `defaultPlayback` on a recorded stream, and every stream is
  live or recorded. `useEdge` on a stream that is not recorded is **dropped without a word**; several recorded ones may
  have it. Defaults and recordings move between streams in one `PATCH`. The recordings offered are "Primary recording",
  "Secondary recording", "No recording". [U] `recordTo` holds a track id for primary or secondary recording;
  whether those ids are the same on every system is not proven.
- **The configured streams of many cameras** (`GET /api/streams`, `api\streams.rs`) cost two requests a camera,
  `cameras/<id>/streams?definitions` and `cameras/<id>/settings?definitions`; the settings of a stream are found by its
  `streamReferenceId`. [U] which setting keys other drivers use for frame rate, codec, resolution and bit rate (the
  service reads "codec", "fps" / "frameRate", "resolution", "compression", "controlMode", "targetBitrate", "maxBitrate",
  "bitrate", whatever their letter case; of these "codec", "resolution", "FPS" and the bit rates are names seen in the
  page, the rest are guesses); [U] whether one request could cover many cameras; [U] whether a disabled camera gives its
  settings.
- [C] Storage: `ChangeDeviceRecordingStorage {"itemSelection":"storages/<id>","moveData":bool}` starts a
  task. `moveData` does nothing: [D] documented as ignored, [M] with true the recordings stayed in the old storage (playable
  there) and were gone when that storage was removed (2026-12-19). So the product offers no such switch.

#### 6.8.2 Motion detection, privacy mask, failover setting, recordings on the camera's own storage

- [C] Motion detection: `excludeRegions` is a grid painted cell by cell, one character per cell, on
  grids of 8, 16, 32 or 64 (`regions.js`). Detection resolutions Fast / Optimized / Normal correspond to
  12 %, 25 %, 100 % in the Management Client.
- [M] Privacy mask: part `privacyProtections`, key `privacyMaskXml`:
  `<mask><methods><solid id="0" …/></methods><grid size="8x8"><cells><cell x="1" y="2" methodId="0"/>…`.
  [C] Blur is `<blur id level="1..10" …/>`; other levels are refused; `removable` is the liftable versus
  permanent switch. The page uses two brushes and shows solid as level 11.
- [M] `failoverSetting`: `FullSupport`, `LiveOnly`, `Disabled`.
- **Fetching recordings from the camera by itself** (the Record tab, `edgeStorageEnabled` of the camera): [M] 2026 R2, 2026-12-24:
  `?definitions` says `canSet` true for it on every camera of the test system, also on one whose driver says
  `edgeStorageSupported` False on every stream (`settings[0].stream[n]`, a text "True" / "False"); `PATCH cameras/<id>
  {"edgeStorageEnabled": true}` through the product was stored and read back, and back to false, the other recording
  properties untouched. The driver has a setting of the same name (`settings[0].generalSettings[0].edgeStorageEnabled`),
  which is another value. [U] that it is the box "Automatically retrieve remote recordings when connection is restored" of
  the Management Client (not looked at there), and that the Management Client shows the box only where a stream supports it.
  The page offers the switch only for a camera with a stream that says `edgeStorageSupported` True, not on the page of
  several cameras, and not for other kinds of devices; the service takes it for every camera.
- **Recordings on the camera's own storage** (`api\edge.rs`): [M] 2026 R2, 2026-12-17: `edgeStorageEnabled` and
  `edgeStoragePlaybackEnabled` are false on all 206 cameras of the test system, while `useEdge` reads true on the recorded
  stream of each enabled one (it counts only with edge storage on); `cameras/<id>?tasks` lists `RetrieveEdgeStorage`.
  [D] the OpenAPI: `POST cameras/<id>?task=RetrieveEdgeStorage {startTime, endTime, identifier (empty or a GUID),
  relatedTasks (GUIDs of related retrievals)}` ("Retrieve recordings from edge storage"), a task record of the same fields with
  `enabled`; the rule actions `RetrieveEdgeStorage` and `RetrieveEdgeStorageTimeOrMetadata` (6.17); the right "Retrieve remote
  recordings" (`READ_REMOTE_RECORDINGS` 64) and, in `ServerCommandService`, `RetrieveEdgeRecordings`, `EdgeStorageSupported`
  and `EdgeStoragePlayback` of a camera. [U] all of the call: never sent, as no camera records on its own storage.
  - What the product sends (`POST /api/cameras/{id}/retrieve {from, to, also}`, ms; `also` up to 15 more cameras, each started after
    the one before as its own task, the first refusal keeping none back, answered with `cameras: [{id, ok, said}]`, every camera counted (2.5); `GET` of the same says `may`; what the user sees read once a request), with the user's own
    login: only for a camera the user may read, that is enabled (read with that login right before), on which the user has
    `READ_REMOTE_RECORDINGS` (`Visible.retrieve`) and that runs: its recording server is asked right before (`SysStatus::not_running`);
    offline is a 409 "This camera is offline." and no task, a recording server that does not answer is no refusal.
    [C] 2026 R2, 2026-12-19: for a camera that is offline Milestone takes the task, and its record stays `Idle` until it is stopped (6.4). Not by `edgeStorageEnabled`: [M] 2026 R2, 2026-12-18, the Smart Client started the
    retrieval for a camera whose `edgeStorageEnabled` read false (its recorded stream had `useEdge`, "Fill gaps from the camera"); a span that begins before it ends, ends at
    most a minute ahead and is at most 24 hours. Then once, never again (`change_once`), the body
    `{"startTime": "<ISO UTC>", "endTime": "<ISO UTC>", "identifier": "<a new GUID>", "relatedTasks": []}` ([M] 2026 R2, 2026-12-18:
    an empty `identifier` is refused with 400 "identifier property must be valid GUID"). A task record is followed in the
    background with `devadmin::follow_paced` (30 minutes, asked about with the service account where the service is connected, else
    with the user's login; as any task for its first minute, then every 10 s; written into `open_tasks`, cleaned up; one that runs
    longer is told by the timer as "Task ended"; the Activity entry stays the user's); an answer without a record is taken at once, as 6.4 allows. No answer or a 5xx: "Milestone did not say
    whether it retrieves the recordings" (504). Nothing kept of the configuration changes, so no `invalidate()`.
  - [U] what the record holds while a retrieval runs, how long it takes, what Milestone says of a camera without recordings
    there, and whether a task left `Idle` goes on once its camera is online again.

#### 6.8.3 Microphones, speakers, metadata, inputs and outputs, outputs switched by hand

**Microphones, speakers, metadata, inputs and outputs** [M] (2026 R2, 2026-12-16; the writes through the product on the
devices of an own simulated hardware, each read back):

- All five, settable: `enabled`, `name`, `shortName`, `description`, `gisPoint` (6.19; not offered for metadata) (and `icon`, `coverage…`, not offered);
  read-only `channel`, `createdDate`, `lastModified`. Microphones, speakers and metadata also `recordingEnabled`,
  `prebufferEnabled`, `prebufferInMemory`, `prebufferSeconds`, `manualRecordingTimeoutEnabled`,
  `manualRecordingTimeoutMinutes`, `edgeStorageEnabled`, `edgeStoragePlaybackEnabled`, `failoverSetting`; `recordingStorage`
  is read-only. There is no frame rate and no `recordOnRelatedDevices`. `prebufferInMemory` is not offered and not taken by the service (9).
- Parts (`?resources`): `settings`, `hardwareDeviceEvents`, and for the three that record `clientSettings` (it answers 200
  for inputs and outputs too, though not listed); `customProperties` was empty everywhere.
  - `settings` depends on the driver and may hold only its name: audio source, gain and encoding of a microphone,
    `audioOutputGain`, `validTime` of metadata, `inputRiseTrigger`, `outputTriggerTime` (int, 500; `portName` read-only).
  - `clientSettings`: `shortcut` (a number, `null` is none), `multicastEnabled`. `related` is `canSet:false` here: the
    relation is set on the camera, so the product shows the cameras and refuses the key.
  - `hardwareDeviceEvents`: Input Rising / Falling of every input, Audio Rising / Falling of some microphones, else none.
- The allow-lists are `MICROPHONE`, `SPEAKER`, `METADATA`, `INPUT`, `OUTPUT` in `api.rs`. Edge storage, the storage and the
  failover setting are shown, not changed.
- Each of the five namespaces has `GENERIC_READ` 1 and `GENERIC_WRITE` 2; `may` has a key per kind from the latter. [U] that
  Milestone asks exactly that of who is no administrator: only tried as one.
- Their `?tasks` name `TruncateStorage` too (section 7).
- **Outputs switched by hand** (`switch_output`): `POST outputs/<id>?task=Activate`, `Deactivate` or `Trigger` with the user's
  own login and the body `{}`.
  - [M] `outputs/<id>?tasks` lists the three (beside `GetState`, `SendDriverCommand`, `ChangeSecurityPermissions`); the outputs'
    namespace has `ACTIVATE` 4 ("Activate").
  - [D] The route and the three tasks; the OpenAPI text names no parameters for them and answers with a task or at once.
  - [U] Everything about the call itself: it was never sent, as nobody knows what hangs on an output of a test system. So also
    unknown: whether it ends at once, what it says of a device that is away, how long Trigger holds (`outputTriggerTime` is
    the likely one), and whether Milestone asks for `ACTIVATE` itself.
  - The service asks `effectivePermissions` for Read and `ACTIVATE` on this output right before and sends nothing when the answer is
    no or does not come, nor for a disabled output. Sent once; no answer, or a 5xx, is "Milestone did not say whether …" (504).

### 6.9 Licences

- [M] `licenseInformations` (one item) with `slc`, `sku`, `careLevel`, `careId`, `activationAutomatic`, `licenseFeature`
  and nothing else ([M] 2026-12-18, with its `?definitions`): **which login of My Milestone automatic activation uses is
  not said**, so the page cannot show it.
  [C] Children `licenseOverviewAll`, `licenseDetails`, `licenseInstalledProducts`, about 130 ms each,
  asked in parallel. Values are text, totals can be "N/A".
- Device licence use: `/api/licenses/devices` of the service, by the service account, cached 60 s.
- [M] The lists also name add-ons by a short code (`XPIM`, `XPAC`, `XPT`) and list those nobody has
  ("0 out of N/A", "0 out of 1"); the Management Client writes the product's name ("XProtect Incident
  Manager 2026 R2") and leaves unused ones out. The licence page does the same (`add_on`, `shown`):
  **it shows no more than the Management Client**; an add-on row appears only when something of it is
  in use, in grace or without a licence. Rows the client adds from its own plug-ins (for example
  "Arcules Camera") are not in the API and not on the page.
- Never show the licence code to non-administrators (5.4).
- **Activation** (`POST /api/licenses/{what}`, administrators only, with their own login; owner's decision 2026-12-17: built
  from the OpenAPI text, tried by the owner in the page). [D] all five are tasks of `licenseInformations/<id>`:
  `ActivateLicense {activationAutomatic, userName, password}` (a login of My Milestone; the task's answer repeats the
  password, so it goes through `devadmin::follow`, which takes secrets out and cleans the record up), `RequestLicense` (no body),
  `UpdateLicense {license}` and `ChangeLicense {license}` (the file in base64), `StopAutomaticLicenseActivation`. Each is sent
  once and followed for 120 s; then the licence is read again. [U] everything about the calls: whether they answer at once or
  with a task, where RequestLicense puts the file (the service takes the longest base64 text of the answer, `request_file`, and
  writes the names of the keys to the log when there is none), which of `UpdateLicense` and `ChangeLicense` takes the file of
  a request, the name of a request file (the page writes `<code>.lrq`), and what Milestone needs of the computer for online
  activation.
- [M] An unlicensed camera is Enabled, not Started, with `ErrorNotLicensed`; [C] the recorder closes
  the video socket right after `live` for it.

### 6.10 Servers

#### 6.10.1 Recording server settings, storages, removing a storage

- [M] Recorder, settable: `enabled`, `name`, `description`, `synchronizationTime`,
  `publicAccessEnabled`, `publicWebserverHostName`, `publicWebserverPort`, `multicastServerAddress`,
  `shutdownOnStorageFailure`. Read-only: `hostName`, `portNumber`, `webServerUri`, `version`,
  `timeZoneName`.
- [M] Part `recordingServerFailovers`: `primaryFailoverGroup`, `secondaryFailoverGroup` (zero GUID path
  = not used), `hotStandby` (empty = not used), `failoverPort`. [U] The value format of a real hot
  standby.
- [M] Part `recordingServerMulticasts`: address and port ranges, `MTU` and `TTL` as text.
- [M] Storages: `recordingServers/<id>/storages` (`name`, `diskPath`, `retainMinutes`, `maxSize` in MB,
  `isDefault`, `signing`, `encryptionMethod`); fill level from `storageInformation/<storage-id>`
  (`usedSpace`, `lockedUsedSpace`, in MB; the second is what evidence locks keep and a part of the first: [M] 2026 R1, 2026-12-30,
  the page beside the Management Client; [U] 2026 R2 with evidence locks).
  [D] **Reducing size or retention archives or deletes recordings at once**; the product asks for a
  confirm (409 `needsConfirm`; also when the size or retention now cannot be read or compared; numeric
  text counts as a number). Removing the default or a used storage is refused by Milestone.
- **Removing a storage** [M] (2026 R2, empty ones): `DELETE` answers at once; Milestone removes **its archives with it,
  without a word**, and deletes the folder `<path>\<storage id>` (and those of the archives) within a minute; the
  folder above stays. So the product names the archives first (409 `needsConfirm`).

#### 6.10.2 Archives; storages moved and encrypted

- **Archives** [M] (2026 R2, measured through the product on an own storage without cameras):
  - `GET` / `POST storages/<id>/archiveStorages`, `GET` / `PATCH archiveStorages/<id>`,
    `DELETE storages/<id>/archiveStorages/<id>`, `archiveStorageInformation/<id>` (`anyTablesWithData`, `usedSpace`,
    `lockedUsedSpace`, `isAvailable`). All answer at once (`state` "Success"), no task record. The list has
    `definitions` only when there is an archive. `?includeChildren=archiveStorages` on one storage leaves the schedule out,
    on the list of storages the archives too.
  - Settable: `name` (unique on the recording server), `description`, `maxSize` (MB), `retainMinutes`,
    `framerateReductionEnabled`, `targetFramerate` (0.00028 to 100), `archiveSchedule`; `diskPath` only in the `POST`.
    A path that is not there: 400 "The path is invalid" for a missing drive; a missing folder is made.
  - **The schedule is `archiveSchedule`**; the OpenAPI calls it `archiveSchedules`, which is ignored without a word. **A
    `POST` ignores it under its right name too** and stores Daily, Once, 00:00. So the product sends it with a `PATCH`
    right after and reads it back; when that fails the answer (502, `made`) and the one Activity entry say that the
    archive exists without it.
  - Schedule: `frequencyType`, `frequencyInterval` (0 to 9), `frequencyRecurrenceFactor`, `frequencyRelativeInterval`,
    `frequencySubDayType` (Once, Hour), `frequencySubDayInterval` (hours), `activeStartTimeOfDay`, `activeEndTimeOfDay`
    (seconds of the day). The product writes Daily with `frequencyInterval` 1, Once or Hour, all eight values. [U] what
    `frequencyInterval` means for Weekly, Monthly and MonthlyRelative (neither the OpenAPI nor Milestone's
    `translations?language=en-US` says it): not offered, shown as "Schedule of the Management Client" and kept. [M] 2026-12-17,
    on a throwaway archive: its `?definitions` give `frequencyInterval` as an int from 0 to 9, "Recurrence pattern on days",
    "always interpreted relative to the value of the Recurrence pattern" (the wording of SQL Server Agent's property), so it
    cannot be SQL Server Agent's day mask (1 to 127) or day of the month (1 to 31); the tooltips name no value. Settling it
    needs a schedule made in the Management Client and read here.
  - The archives are a chain by `retainMinutes`: longer than the storage, no two alike, a change only between its
    neighbours, the storage's shorter than the first archive's; all refused with 400. A new one may be put between
    two. **Only the last one can be deleted** (400).
  - [D] The retention time counts from the recording; what passes the size goes to the next archive or is deleted.
  - [U] A run of the schedule, a reduced frame rate and what Milestone does with recordings (evidence locks too) in a
    deleted archive: no recordings were ever in the test archives.
- **Storages moved and encrypted** (`api\storagetasks.rs`; 2026 R2, 2026-12-19, through the product, on a storage of our own with one camera):
  - [D] `POST storages/<id>?task=MoveRecordingStorage` and `POST archiveStorages/<id>?task=MoveArchiveStorage` with `{"diskPath"}`: another
    folder of the same recording server; no other server can be named. On storages `EnableEncryption` and `ChangeEncryptionMethod`
    `{"encryptionMethod": "Light" | "Strong", "password"}`, `ChangePasswordStorageEncryption` `{"oldPassword","newPassword"}`,
    `DisableEncryption` `{"password"}`. An archive has no encryption of its own. Encryption needs XProtect Expert or Corporate.
  - [M] A move takes the recordings along and recording goes on: about 100 MB in 3 s, no gap on the timeline. `taskType`
    `MoveRecordingStorage` ("Moving storage"). An empty storage and an empty archive end at once.
  - [M] Encrypted, method changed, decrypted with recordings in it: each answered within 2 s, and the same 30 s exported before, between
    and after had the same pictures byte for byte. A task record `SetEncryptionPassword` ("Applying encryption password changes") shows
    for a moment when the password changes. The archive run (a storage encrypted with Strong) and the move of a filled archive
    (`taskType` `MoveArchive`, 191 MB in 4 s) left the same pictures too. A wrong password is refused at once (400 "Incorrect password specified").
  - [U] Whether recordings made before are encrypted too (the 2 s speak against it, the files were not looked at); a full target; a stop
    in the middle: so the product offers none, reads `diskPath` / `encryptionMethod` back, and leaves the storage alone meanwhile.
- Left out on purpose: truncating storages and archives.

#### 6.10.3 Registered services, failover groups and failover servers

- [M] 2026 R2: `GET registeredServices` answers `array` of `name`, `description`, `id`, `enabled`, `trusted`, `serviceType`,
  `customData`, `dataCollectorId`, `endpoints`, `uris`: API Gateway, Alarms Service, Incident Manager, Open Network Bridge (its
  `name` is only that of the computer). The management server, recording servers and mobile servers were not in it: Certificate
  Status (`certificates.rs`) takes them from the settings, `recordingServers` and `mipItems`. A failover server is not asked.
- [M] Failover: `failoverGroups` with child `failoverRecorders`; ungrouped servers in top-level
  `failoverRecorders` (use `?disabled`). A failover server does not name its group. [D] Order and
  membership through `MoveFailoverGroup {failoverGroup, failoverServer, position}`.
- **Whether a failover server is well** (`failover_service`, `reach`): [D] Milestone's port list (2024 R1) has the Failover
  Server service answer HTTP on **8990**, where the management server monitors it; the service asks there (any answer counts,
  3 s, no redirect; a server without an address is not asked, `asked: false`), never at its recording server port, where nothing needs to listen in standby. [M] 2026 R2: a failover server
  in standby has `activeWebServerUri` `""`, answers a GET on 8990 with 404 in 6 ms and nothing on 7563 (which the product asked
  before, and so showed every failover server in standby as not answering). **Standing in** [M] (2026 R2, 2026-12-17, the
  recording server's service stopped by the owner): within about a minute Milestone gives the **recording server** the failover
  server's `hostName` and `webServerUri` (`http://<failover>:7563/`); `activeWebServerUri` of both stays `""`, and the failover item
  does not change. So the service matches a failover server to the recording servers that carry its host name (`standing_in`,
  `standsInFor` of `GET /api/servers`). The page shows the recording server with a warning ("Failover <name> stands in") and the
  failover server at work, in blue ("Stands in for <name>"). A recording server that does not answer has its address asked of
  Milestone again within 30 s (`address_doubted` of `sysstatus.rs`), and one at a new address starts without the waits of before.
  [M] Milestone's failover item has no version, and its service on 8990 answers a bare 404, so no version is shown for it.

#### 6.10.4 Mobile server: settings, its own status, 2-step verification

- [M] **Mobile server** is not a REST resource but a MIP item:
  `mipKinds/9947f340-397c-483b-9e03-f27253f7f403/mipItems/<item-id>`, about 80 flat text properties,
  all `canSet:true` without types, two of them secrets (5.5). [M] A `PATCH` with a flat body of the
  changed properties works. The product edits an allow-list (`MOBILE`).
- **The mobile server's own status** (`mobilestatus.rs`): its communication channel `<mobile server>/XProtectMobile/Communication` (8081 http, 8082 https) takes XML commands `<Communication><ConnectionId/><Command SequenceId><Type>Request</Type><Name/><InputParams><Param Name Value/>…`, answers end with an empty line, `Processing` answers come before the `Response` [D] (Milestone's web SDK `mipsdkmobile-web`, MIT). `Connect` sends a Diffie-Hellman public key (2048-bit prime of the SDK, generator 2, a random secret of 160 bits, numbers as little-endian bytes and a 0 byte in base64) and gets `ConnectionId`, the server's key, `SecurityEnabled`, `CHAPSupported`; `LogIn` (`LoginType` `Basic`, `ActiveDirectory` or `External` with `IdpClientId`, `IdentityToken`, `AccessToken`, `RefreshToken` of the identity server) carries user name and password encrypted with AES-256-CBC (ISO 10126 padding), IV and key the hex characters 0 to 31 and 32 to 95 of the shared key; every later command carries a `Challenge` of those handed out (each answer hands out one more) and `ChalAnswer`, base64 of SHA-512 over both in capitals [D]. The product's code was checked against vectors made with the probe's functions.
  - [M] 2026 R2, 2026-12-18 (the owner ran `tools\probe-mobile.ps1` with a basic user): `Connect` OK with `Timeout` 30, `SecurityEnabled`, `CHAPSupported`, `ServerVersion`; `LogIn` OK with 100 challenges; `GetServerStatus` without parameters answered `<ServerStatus><ServerVersion><Major>26</Major><Minor>2</Minor><Build>…</Build><Revision>1</Revision><VersionString>26.2a (…)</VersionString></ServerVersion><UpSince>` (ms since 1970) `<CpuUsage>0</CpuUsage><ThreadsCount>16</ThreadsCount><MobileUsers><User Id="<zero GUID>" State="LoggedInXProtect"><Connections /></User></MobileUsers><Cameras /><EndpointsLastCheck>…</EndpointsLastCheck><ServerIp>…</ServerIp><HwAcceleratedCount>0</HwAcceleratedCount></ServerStatus>`, Result OK. The one user was the probe's own session: id the zero GUID, no `Name`, no connections.
  - [D] from the names in the assemblies of the Management Client's plug-in: a `User` has `Id`, `Name`, `State`, end points and `Connections`; a connection has `Type` (Live / Playback / Upload), `Stream` (Transcoded / fMP4), `StreamData` (Video / Audio), `CameraId`, `InBand` / `OutBand` with `BandWidthKb`, `BandWidthDecimalKb`, `FpsTousends`; the plug-in adds up the bandwidth per user itself.
  - [M] 2026 R2, 2026-12-18 (the probe while a Web Client user played four live streams; the service's own reading too): a `User` has the
    attributes `Id` and `State` (`LoggedInXProtect`) only, **no `Name`, and `Id` is the zero GUID for every user**; a `Connection` has the attributes
    `Type` (`Live`), `State` (`Running`), `Stream` (`fMP4`), `StreamData` (`Video`), `StreamId` and `CameraId` (**the zero GUID**), `HWDecodingStatus` (`""`),
    and the elements `InBand` and `OutBand` with the attributes `FpsTousends`, `BandWidthKb` (whole) and `BandWidthDecimalKb`; the stream that
    played had `OutBand` 18.66 and `FpsTousends` 2965 (about 3 pictures a second), `InBand` 1 / 0; idle ones 0. So the product numbers the users
    ("User 1", in the server's order) and shows no camera of a connection. [D] `BandWidthKb` / `BandWidthDecimalKb` are kilobytes of 1024 bytes a second and `FpsTousends` pictures a second × 1000
    (the server's `ConnectionQualityMeter`; the Management Client shows "kB/s" and "FPS"). [D] Names, user and camera ids are blanked by
    the server (`RemoveSecurityData`) for every session but one signed in with the mobile server's own system-info login (`SystemInfoUserName`, which the
    Management Client's plug-in uses); the product never reads it (a secret, 5.5); it asks for all users instead (below). [M] 2026-12-18: GetServerStatus with the parameter `UserId` = the
    zero GUID (`probe-mobile.ps1 -AskAllUsers`; in the server's code a status asked with a `UserId` is not blanked) came just as blank: no name, every id zero, **because it was asked within 3 s of one without**: [C] the server keeps one status for 3 s and blanks that copy itself for a session that asks without `UserId`, so whoever asks next within that time gets it blank, whatever it sends. [M] 2026-12-23: asked with `UserId` = the zero GUID only, every 15 s, by the service account (an administrator), the one user (the service's own session) came with `Name` and an id other than zero; so the product always asks that way and shows names, and "User 1" where a round came blank (somebody else, such as the Management Client, asked within those 3 s). [U] the same for a user who is no administrator, and the names and cameras of real mobile users (none was signed in). [M] 2026-12-23 (a trial that was not kept): the item gives `SystemInfoUserName` and `SystemInfoPassword` as two values in the form of a GUID, with `__Encrypt` true; a `LogIn` with them, as `Basic` and as `ActiveDirectory`, was refused (`InvalidCredentials`), so they are not the login as the item gives it, and the product does not use it (documented APIs only, section 9). [U] other `State` words.
    [U] a Windows account as `ActiveDirectory` with `DOMAIN\name`, and whether `ClientType` `WebClient` counts against a licence or a session limit.
  - In the product (`mobilestatus.rs`, owner's wish 2026-12-18): the service account signs in while an administrator looks (5.2, 2.6), at the addresses Milestone names, the https ones first and the next one only when nothing answers (a refused login is sent once); a session over http carries a `warning` that names the https address that did not answer, or says that Milestone names none, shown on the tab and in the card "Connected now" of the Overview (owner, 2026-12-23), over https the certificate as the connection says (5.6). Its own session is taken out of the users: the one named as the service account, else one without a name or connections whose id is none or the zero GUID (`without_own`; [U] whether other basic users have the zero GUID too: only one entry is ever taken out).
- **2-step verification** is of the mobile server, not of a role: [D] its method (no login, none, e-mail with an address) is set per
  user or group on the server's tab, Windows groups cannot have one, and it asks who signs in through the mobile server (Mobile,
  Web Client). [M] 2026 R2: while nobody has a method the item has the general keys only. [U] the form of the keys per user: the plug-in's files
  name `TwoStepsVerificationUserConfig.`, `…UsersConfigSid`, `…Type`, `…SelectedProvider`, `…ProviderData`; never written.

#### 6.10.5 Video Push channels of the mobile server

- **Video Push channels of the mobile server** (measured with Video Push switched off):
  - [M] No resource and no task for channels: `mipKinds` has one kind of the mobile plug-in (the mobile
    server), the item has no `?resources` and `?tasks` is empty (no "add channel", no "find cameras").
  - [M] The item carries `VideoUploadEnbled` (Milestone's spelling, `"True"` / `"False"`: the switch)
    and `VideoUploadCameraCount` (number of channels as text). A system without channels has only these
    two.
  - A channel is five flat text properties with a **zero-based index as suffix**:
    `VideoUploadConfigId<n>` (a GUID, the identity of the channel), `VideoUploadPort<n>` (40001 for the
    first, else the highest in use + 1), `VideoUploadMac<n>` (12 upper-case hex digits, no separators),
    `VideoUploadUsername<n>` (who may push; compared without a domain) and `VideoUploadCameraId<n>` (the
    camera, or the zero GUID). Only indices below the count are read. [M] the names and that the item
    takes them; [U] their meaning: read from how the Management Client's plug-in handles them; neither
    the Management Client nor the mobile server was seen working with a channel written through REST.
  - [M] **One `PATCH` of the item creates keys it did not have**, count and channel in one request (200
    in about 30 ms, the answer is the whole item, `?definitions` lists the new keys). Caution: a MIP
    item takes any key, so an accepted write proves the transport, not the meaning.
  - [M] **A `PATCH` cannot delete a key**: a key sent as JSON `null` stays, with the value `""`. Setting
    the count back leaves the channel's keys behind. So a channel is taken away by writing the later
    ones one index down, emptying the last five and lowering the count, in one request. (A `PUT` of the
    whole item was not tried: it would carry the two secrets.)
  - [U] `VideoUploadDriverPassword` (one password for all channels, stored encrypted; absent while the
    default is in force): never written, and to be stripped like the other two secrets if it shows.
  - [U] "Find cameras" is done by the Management Client itself (it gives a channel the camera whose
    hardware address has the channel's port on the mobile server's computer); whether the mobile server
    takes a changed list without a restart was not measured.
  - [M] The hardware side is the driver "Video Push Driver" (group "Milestone", driver number 637) in
    `recordingServers/<id>/hardwareDrivers`. [D] Each channel takes a device licence; the hardware is
    added by hand with the mobile server's address and the channel's port. [U] The exact
    `hardwareAddress` text and whether `AddHardware` takes an empty user name.
  - **In the product (owner's decision):** the tab Video Push offers the switch and shows the number of
    channels (`MOBILE`: `VideoUploadEnbled` as a switch, `VideoUploadCameraCount` shown, not editable).
    Adding, changing and removing channels and "Find cameras" are **not built**: no `VideoUpload…<n>`
    key is in the allow-list. Channels are made in the Management Client.

#### 6.10.6 The site, a recording server deleted

- **The site** [M] (2026 R2): `GET sites` lists one, the own; `sites/<id>?definitions` has `canSet` for `name` and `description`
  only; read only `version`, `computerName`, `domainName`, `timeZone` (a Windows zone id), `serviceAccount` (a SID; the
  product says Local System, Local Service, Network Service for Windows' own), `lastStatusHandshake`, `lastModified`,
  `masterSiteAddress` (empty without a parent site), `synchronizationStatus` (0; not shown, its meaning is not known),
  `physicalMemory`, `processors` (0) and `platform` ("[Not Available]"), which are left out. `?tasks`: `ClientLogOnSupported`,
  `UploadFileChunk`, never called. The product changes the name only (owner's decision, 2026-12-18: the Management Client
  shows no description), through `change_item` (`SITE`); [M] tried by the owner in the page, the name was taken. It
  shows version, computer and time zone and hands nothing else over.
- **A recording server deleted**: [D] `DELETE recordingServers/<id>`; its settings and all its hardware go with it, the login needs
  the delete right on the recording server (and on its hardware), and one whose devices have evidence locks can be deleted only while
  it is offline (Milestone's manual, "Remove a recording server"). [U] never executed (one recording server on the test system): whether
  it answers at once or with a task (`follow` takes both), and whether the recordings stay on the disk.

### 6.11 Recorder status (SOAP)

- [M] Recorder address: `activeWebServerUri`, else `webServerUri`, else `http://{hostName}:7563/`. A name this computer
  cannot resolve is reached at the management server's host; [M] Windows took 2.6 s to give up on such a name at every
  call until lookups were kept (2.9).
- [M] `RecorderStatusService2.asmx`, namespace `http://videoos.net/2/XProtectCSRecorderStatus2`, token
  in the body only: `GetRecorderStatus`, `GetRecordingStorageStatus`, `GetArchiveStorageStatus`,
  `GetCurrentDeviceStatus` (at most 500 ids per call), `GetVideoDeviceStatistics` (bit rate, frames per
  second, resolution, format per stream). [M] 2026 R2, 2026-12-18: its `BPS` is **bits** per second (eight times
  `ImageSizeInBytes` × `FPS` on all eleven recorded streams of the test system); the service keeps bytes and divides by 8.
  [M] 2026 R2, 2026-12-22: `UsedSpaceInBytes` of a device is what its recordings take in the recording storage: 183 cameras
  added up to 18.4 GB, `GetRecordingStorageStatus` said 18.34 GB. [U] whether it counts archives too (that system had none).
  The recordings report takes `RecordingStream` of a stream of `GetVideoDeviceStatistics` as "this stream is recorded";
  [M] 2026 R2 (26.2), 2026-12-23: it reads true for the stream set to be recorded also while nothing is recorded (cameras
  with no recordings and 0 bytes used had it, with their live FPS and BPS), and a camera that sends nothing has the
  stream with the format "Unknown" and no size, FPS or BPS (the report leaves the codec empty then).
- [M] 2026 R2, 2026-12-18 (one read with the service's recorder token): `GetCurrentDeviceStatus` with the ids of inputs and
  outputs answers `InputDeviceStatusArray` / `OutputDeviceStatusArray`, each `<InputDeviceStatus>` / `<OutputDeviceStatus>` with
  `Time`, `DeviceId`, `IsChange`, `Enabled`, `Started`, `Error`, `ErrorNotLicensed`, `ErrorNoConnection` and **`State`**. Seen:
  `Activated` (one enabled output), `NotAvailable` (every disabled one, and five enabled outputs and inputs of hardware without a
  connection); 13 of 15 inputs and 109 of 175 outputs were named. [U] the word for an output or input that is off (`Deactivated`
  is likely), and whether an input that is active reads `Activated`. Read by `iostatus.rs` (`read_io_status` of `recorders.rs`):
  `Activated` is active, `Deactivated` inactive, anything else not available.
- [C] The recorder leaves out devices it is not running. Back-off after failures 10, 20, 60, then 300 s. One that answered
  since the start is shown down only after three failures in a row (`SHOWN_DOWN_AFTER` of `sysstatus.rs`): a busy recording
  server (status calls of 2.7 s) once refused one connection and answered again 32 s later.
- [M] The events WebSocket `/api/ws/events/v1` is used by XVideo-Wall (6.18). Also measured but **not used by
  the code**: its `getState`, `alarmStatistics?include=byState`, `alarmStates`,
  `stateGroups`, `eventTypes` (the product reads `alarmStates` and `eventTypes/<id>` through Config REST,
  6.16, 6.17).

### 6.12 ImageServer live protocol (in the code)

#### 6.12.1 Live connection, `connect`, `transcode`, adaptive streaming

- [M] TCP to the recorder (port 7563, TLS when its address is https). Requests are XML `<methodcall>`
  blocks ended by an empty line.
- [M] `connect` with `<connectparam>id=<camera-id>&amp;connectiontoken=<TOKEN#…></connectparam>`,
  `<alwaysstdjpeg>`, optional `<transcode>`. Then `live` (compression rate, send initial image,
  adaptive-streaming hint). `connectupdate` carries a renewed token.
- `<transcode>` with a size larger than recorded enlarges the picture, `<allowupsizing>no` or not ([M] 2026 R2, 6.13 "Still images"):
  who wants a JPEG as large as it was recorded reads the size first (`live::recorded_size` of a raw answer) and asks for that
  (the still images of an export, the picture of a box of `metaboxes.js`).
- **Adaptive streaming**: the hint is `widthhint` × `heighthint`, and the recording server sends the camera's smallest live stream
  that covers it [M] (2026 R2, an AXIS camera with 640 × 480 at 15 fps and 1920 × 1080 at 60 fps: a grid cell got the first, the
  enlarged cell the second); without a hint (`full`) its **default** live stream, which may be the smaller one. A Live cell asks for its
  picture as shown, in device pixels and in the shape of the camera's first picture of a sized connection (16:9 before it; upright cameras
  taller than wide; learned of video only, never of `full` or JPEG, which come of the default stream and may have another shape), its longer side rounded up to
  `STEPS` of `live.rs` (480, 640, 960, 1280, 1920, 3840; beyond: full) and its shape to 16:9, 4:3 or 1:1 either way up (`shorter_sides`; the
  service takes no other), so that viewers share streams and nobody opens a stream per shape; one person holds at most 4 streams of
  one camera (`STREAMS_OF_A_CAMERA`); the largest of the cells that show a camera
  counts; with the Client Setting off, full. **Zoomed, the last step** (`sharpest` of `live.js`, 3840 in the camera's shape), never
  `full`: a camera whose default live stream is its smallest would stay on it however far it is zoomed (issue 12). [U] which stream comes
  for a hint that no stream covers (a camera whose largest stream is under 4K): measure before relying on it. A cell asks anew only when the step changes (`sameStep`): at once when it is enlarged or back, else once its size rested 700 ms. [M] 2026 R2, a camera turned to 90° with a
  9:16 and a 3:4 stream, asked in 9:16 got the 3:4 one and asked in 3:4 the 9:16 one, so a shape that followed each picture flapped
  between them every 0.7 s. A JPEG stream is keyed by its two picture sizes, not the step (`Size::for_mode`). The tiles of the
  Configuration and of the alarm dialog (`size: 'tile'`) ask the same way by their own element, whatever the Client Setting
  (`streamFor` of `live.js`, shared with the grid). [U] how the
  recording server chooses where no stream covers the hint, or where two do.

#### 6.12.2 Privacy masks on live and playback, lifting and approval

- **Privacy masks** (`privacy.rs`, `privacy.js`; owner's decisions 2026-12-18):
  - [M] 2026 R2 (`tools\probe-mask.ps1`, a simulated camera with a permanent solid area and a liftable blurred one):
    **without client capabilities** the reply to `connect` lists `<privacymask>no</privacymask><privacymaskversion>0</privacymaskversion>`
    and every picture of a masked camera is the 14,395-byte picture of a lock (the one `is_lock` knows), at the camera's frame rate,
    codec 0x0001, with `alwaysstdjpeg` yes and no alike, its header `PrivacyMask: none`. (So before this was built a masked camera
    showed the lock as if live.)
  - [M] With `<clientcapabilities><privacymask>yes</privacymask><privacymaskversion>2</privacymaskversion></clientcapabilities>`
    before `<connectparam>` (one element with `multipartdata` on a playback connection) the reply says yes and version 2 and the
    pictures come **unmasked**, the permanent area too, as JPEG (`alwaysstdjpeg` yes, 3840 × 2160) and as the camera's own H.265.
    With `alwaysstdjpeg` no one early picture (the first or the second) has the header `PrivacyMask: <base64>`:
    `<mask><methods><solid value="1" removable="false"><color><red>169</red><green>169</green><blue>169</blue></color></solid>
    <blurring value="2" removable="true"><level>10</level></blurring></methods><grid size="8x8"><row index="0" values="0101010100000000" />…`,
    two hex digits a cell naming the `value` of its method (00 free); [M] a row without a masked cell is not sent: it is free. As JPEG no such header comes. Version 1 says the liftable
    area as permanent solid, so version 2 is declared.
  - [M] The blurring of the header is not the level of Config REST and the Privacy tab: stored 3 is said as 10, stored 7 as 18,
    so header = 2 × stored + 4 (`privacy::stored_level`, the rest of the range taken to follow the line).
  - [U] the header on a playback connection with the capability, whether it comes again at a reconnect or when the mask changes,
    grids other than 8 × 8, what the recording server sends a user without the right to lift (live goes with the service's token).
  - In the product: live and playback connections declare version 2; an export does not (`Client::export`) and refuses a camera
    whose mask Config REST names, or cannot say (6.13). The header is read strictly (grids 8, 16, 32, 64 square, at least one row, none twice,
    each of its length, methods solid with a colour or blurring with a level, removable said; at most 15 methods): anything else is
    "masked" with `privacy::UNREADABLE`, never the plain picture. Where no header comes (JPEG, or none with the first three pictures
    or 2 s) the mask of Config REST (`cameras/<id>/privacyProtections?disabled`, service account, kept 2.9) decides; a header "none"
    with a mask in Config REST paints that one (rather too much than too little); neither known: nothing is shown (`NOT_KNOWN`,
    state `unavailable`). **No picture of a camera goes to a browser before its mask is known**: the first pictures of a
    connection wait (`HELD_PICTURES`, `HELD_FOR`, `HELD_BYTES`), and the mask is a word of its own (`{type: "mask", mask:
    {size, cells, methods}, may}`; archive with `cell`) before the decoder set-up and the kept pictures of every viewer, also of
    one who joins, and before the next picture when it changes. A connection reads the mask of Config REST again (`live::Stored`,
    `Live::reread`) as soon as `Conn::changes` moved (a number compared at each picture, live, and each group, archive) and at the
    latest after 60 s (`mask_recheck`, then anew past what is kept), settles it with the last header as at the start, and tells who
    watches before the next picture when what is painted differs: so a mask set or taken away meanwhile is followed also where no
    header comes. The page draws nothing before it and paints it over every picture (4.5).
  - Lifting: `{type: "lift", on}` (archive with `cell`; `again` for a lift a new connection carries on) is granted only after the
    user's own right `LIFT_PRIVACY_MASKING` was asked (`api::may_lift`, `Me::sees`), asked again at every ping, and ends after
    `LIFT_FOR` (30 minutes; Milestone sets it per Smart Client profile, [D]), when the right goes, at sign-out and with the socket.
    A socket acts on one lift a second (`lift_every`, `live::lift_taken`; the others are a DEBUG line); putting a mask back is always taken.
    The page stops painting only the removable areas, and only once the service said yes.
  - Approval (`api::approve_lift`, open to every signed-in user): the approver's login is tried as a sign-in is (5.1), then
    Milestone is asked with the approver's own token whether they may lift masks on this camera (`effectivePermissions` of the
    cameras without a role, or `isAdministrator`); the token and password are dropped at once. Granted: `privacy::Approvals` keeps
    the approver's name for this session and camera for `APPROVED_FOR` (31 minutes), and `may_lift` takes it in place of the
    user's own right. A wrong password is a 403 (the asking page stays signed in). Nobody approves their own lift: the name and SID
    the approver's token gives are compared with the session's user (so `CORP\anna` may approve for the basic user `anna`), never
    the name as typed. Each outcome is an Activity entry "Privacy mask lift approved" (4.4). [U] all of it against Milestone.

#### 6.12.3 Frames and codecs, status items, motion level, the relay

- [M] Frames: `ImageResponse` headers for JPEG; for video a 32-byte GenericByteData header with codec
  code 0x0001 JPEG, 0x000A H.264, 0x000E H.265, 0x000F AV1 [D].
  **AV1** [D]: a packet is one temporal unit in the low-overhead format, with a sequence header in every key frame; XProtect
  takes it from Axis cameras since 2025 R3 with Device Pack 13.9. [U] with a real camera: built and tested with video of Chrome's
  own encoder, which has just that form. Status packages carry items: 1 started, 2 motion,
  3 recording, 5 connection lost, 6 database failed, 7 disk low.
- **The amount of motion is not to be had**: Config REST has the settings only, the live status says motion yes or no. [D] The protocol
  names a header `MotionLevel` "if requested" without saying how; [M] 2026 R2: seven likely spellings in `connect` and `live` did not bring it.
- Relay (`live.rs`): one upstream per camera, mode and size; limits `liveMaxStreams` (512) and
  `liveMaxViewers` (64, counted in people: one person with the same camera in several cells or tabs
  counts once); browser protocol is JSON `state` / `config` / `status` plus binary frames with a 16-byte
  header; the browser may send `{"type":"mode","want":"jpeg"|"video"}`. The page decodes with WebCodecs
  and falls back to JPEG. A codec changed while somebody watches is a new `config` with the next generation. A view on JPEG
  because its browser cannot decode the codec asks every two minutes, on a short second connection, what the video is now
  (`lookAgain` in `live.js`) and goes back to it.

#### 6.12.4 Sound of a microphone, talking to speakers, sounds on several speakers

**Sound of a microphone (`sound.rs`)** [D] (Milestone's public pages "ImageServer - requests and responses" and "Audio
sub-formats"; built after them). [M] 2026 R2, 2026-12-19: live and recorded sound of a real microphone (8 kHz, 20 ms a packet live) was heard by the owner:

- The same protocol and port as video, with the id of the **microphone** in `connect`; `live` (asked here with
  `sendinitialimage` no only), `goto`, `connectupdate` as for a camera. The sound is a stream of its own, never inside the video.
- A packet: GenericByteData of type 0x0020 with a header of 42 bytes, big-endian: length (at 2), codec (6), sequence (8), flags (10),
  time of the first sample in ms (12, u64), samples per channel (20), channels (24), bits (25), samples a second (26), sub-type
  (30). Codecs: 1 PCM, 2 companded PCM, 3 G.711 (sub-type 1 µ-law, 2 A-law), 4 G.721, 7 G.723, 9 G.726, 0x11 / 0x12 AAC
  with ADTS headers. Played: PCM, companded PCM, G.711, AAC; the others are refused with a sentence.
- Recorded: every piece is asked with `goto` at the `Next` of the piece before, not with `next`: a thread of Milestone's developer
  forum reports that `next` fails on a microphone.
- Where a microphone recorded: `TimeLineInformationGet` with its id in place of the camera's (6.13) [U]. [U] how long a piece is, and what comes outside the time limit of a role.
- Which microphone belongs to a camera: `related` of `cameras/<id>/clientSettings`, entries of the type `microphones`.
- Which cameras another device belongs to: `related` of `<kind>/<id>/clientSettings`, entries of the type `cameras`; read so of
  microphones, speakers and metadata devices [C]; of inputs and outputs, and whether they name any, [U].
- **Talking to a speaker (`speak.rs`)** [D] (Milestone's public page "ImageServer - audio speaker requests and responses"; built after it).
  [M] 2026 R2, 2026-12-31: the owner talked through a real speaker (an intercom) from the page, at the first try: HTTP/1.1 `POST /imageserver?methodcall=<name>` on **one kept connection** to the recording
  server, the port of video, each with `X-RequestId`: `connect` (`<methodcall><token>…</token></methodcall>`, the user's own token),
  `initialize` and `beginspeak` (`<methodcall><action>speak</action><devices><device><id>…</id></device></devices></methodcall>`,
  `beginspeak` with `<exclusive>yes</exclusive>`, which the page says must be yes), one `speak` per piece of sound
  (`application/x-genericbytedata-octet-stream`: the audio packet above, codec 1 PCM, 8000 Hz, one channel, 16 bits little-endian,
  which is what Milestone's own client sends), `endspeak`, `uninitialize`. Answers: 200 with no body; 401 and 400 with `errorNumber`
  20001 are the token (`subErrorNumber` 4: later); 403; 409 with `<errorreason>`; 503. [U] whether every answer has `Content-Length`
  (one without is refused), how long `initialize` takes (it has the 5 s of a dial), how fast sound may be sent, what a rule's Play
  audio does to a talk. Which speaker: `related` of the camera's client settings, entries of the type `speakers`. [M] 2026 R2: the
  security namespace of speakers has the action `SPEAK` ("Speak"), asked with `GENERIC_READ`.
- **A sound on several speakers (`xsounds.rs`)**: `initialize` and `beginspeak` name every speaker of one recording server in
  `<devices>`, one `<device>` each ([D] the same page), with the token of the service account; the sound goes in pieces of 320
  samples, one each 40 ms. [M] 2026 R2, 2026-12-31: a rule of the owner played an uploaded sound on a real speaker. [U] several
  speakers in one request against a real recording server (seen against the stand-in of the tests only); whether after a 409
  that names one device the others are spoken to (the whole connection is taken as refused); how much sound a recording server
  buffers.

#### 6.12.5 Recorded and live metadata (`metadata.rs`)

**Recorded metadata (`metadata.rs`)** [M] 2026 R2, 2026-12-20, an AXIS camera:

- The same protocol with the id of the **metadata device** in `connect` (with `multipartdata`) and `goto`. An answer is a group
  of packets as for video: here 11 in 1.1 s while something moved, else one or two every 2 s. `Prev`, `Current`, `Next` as for
  video; at the newest group `Next` equals `Current`. `next` works too.
- A packet: GenericByteData of type 0x0030 with a header of 32 bytes, big-endian: length (at 2), 0x0003 (6), sequence (8),
  flags 0 (10), time in ms (12, u64), 12 zeros; then the ONVIF `MetadataStream` as UTF-8, 260 to 1100 bytes here. Frames without
  objects are recorded too. An object has a box and a polygon, and
  a class only when the camera recognised it: `Class/Type` `Human` or `HumanFace` with `Likelihood` (0.1 to 0.8 here), a `Human` also
  `HumanBody/Clothing` with the colours of `Tops` and `Bottoms`. Events are packets of their own.
- `TimeLineInformationGet` and `SequencesGetAround` answer for its id. A device without recordings: `Count` 0 and no marks.
- Two minutes of packets (266) were read in 0.1 s, so an hour takes a few seconds.
- For a device whose camera the recording server does not reach and that has no recordings, `connect` is closed after 5 s without
  an answer. A camera that is offline does the same.
- **Live** ([D] Milestone's pages "Image Server protocol" and "Introduction to metadata"; [M] 2026 R2, 2026-12-29, an AXIS camera, for a minute):
  `connect` with the id of the metadata device, without `multipartdata`, then `live` with `sendinitialimage` no, as for a microphone.
  The first packet came after about 10 ms, then one each 100 ms while something moved (441 in 60 s, 1 to 1.5 KB each), with the header above. A
  `livepackage` with a status comes every 4 s, also with no metadata: a connection that says nothing for longer is dead. Two
  connections to one device got the same packets.
- [M] the same day: an object keeps its `ObjectId` while the camera follows it (374 packets in a row); `ObjectTree/Delete` says that it is gone.
  Its `Likelihood` differs in nearly every packet, and its class is missing in some.
- [M] the same day: events (`NotificationMessage`) are recorded with topics such as `tns1:Device/tnsaxis:IO/VirtualInput`; 49 of 50 had
  `PropertyOperation="Initialized"`: how things stood when the stream began, not that something happened. An hour of that camera (9800 packets) was
  read and parsed in 1.7 s by a debug build. [U] events live: none came while it was watched.
- [U] metadata of other makers, an object with several frames in a packet, what comes outside the time limit of a role.

### 6.13 Playback, sequences, timeline, PTZ, export (in the code)

#### 6.13.1 Playback: `goto` and `next`, speed of searching key frames

**Playback (`imageserver.rs`, `archive.rs`)**

- [M] Playback is `connect` **with the multipart capability and never `live`** on that connection.
  `goto <time in ms>` answers one whole group of pictures (a key frame and what depends on it, about a
  second) with a 36-byte header (codec, length, start, end, width, height, picture count) and the times
  `Prev`, `Current`, `Next`. `next` / `previous` answer the group after / before; `begin` / `end` the
  first / last (only `goto` and `next` are used). **At the end of the recordings `Next == Current`.**
- [M] 2026 R2: `goto` is answered as fast as `next` (2 to 6 ms for a Full HD group on the same computer), with the
  group that holds the time: `goto Next + 1` gives the group at `Next`, `goto` of the start of the group after it
  gives that one. So groups are left out by going to the time of the one wanted (Object search with every second key
  frame, `objectsearch.rs`): half the groups took half the time.
- [M] 2026 R2, what a recording server gives for a search over key frames (same computer, Full HD H.264, 30 pictures a group, the
  key frame 64 % of the group's bytes): 740 groups a second on one connection and 1,850 over four at once. `<keyframesonly>yes</keyframesonly>`
  in `goto` (documented) changes nothing on a connection with `multipartdata`: the whole group comes. A connection with `alwaysstdjpeg`
  and `transcode` 416 wide gave 30 pictures a second, 17 each over four connections: the recording server is no place to make pictures small.
- [M] Edge headless, one current graphics card, what limits a search in the browser (`objects-worker.js`): the hardware decoder's speed
  falls with the weight of a key frame (Full HD: about 2,400 a second at 1 KB, 650 at 300 KB, 535 at 400 KB, 430 at 540 KB), more
  decoders at once give no more, and decoders on the processor gave 29 a second however many there were. YOLOX Tiny alone ran 750 to
  890 pictures a second in runs of 16 to 64, 1,100 with an input of 416 × 256 in place of the padded square, 1,600 with that in half
  precision; YOLOX Nano 2,000. Together they give less than each alone: decoder, cut and model go through the browser's one graphics
  process. Without the network, cut straight into the input of a run: about 500 a second with 400 KB key frames whatever the model,
  and 650 (Tiny) to 970 (Nano) with 1 KB ones. So the 86,400 key frames of a day take a browser 1.5 minutes at the very best and 3
  with heavy ones: a faster search has to look at fewer pictures, or to have looked before.

#### 6.13.2 Motion search (`SmartSearch`) and metadata search

- [D] Motion search in a part of the picture: `RecorderCommandService` has `SmartSearchStart`, `SmartSearchGetStatus`,
  `SmartSearchGetResult` and `SmartSearchCancel` (camera, period, sensitivity, interval, mask of the area; the result is a time and the
  areas with motion). Not tried. Milestone's forum: the mask names the area to leave out, and the areas of the result are in a grid of 64 × 64.
- [D] For people, vehicles and location there is no search command: Smart Client reads the recorded metadata from the recording
  servers and filters it itself (Milestone's "Metadata Search integration", which lists the fields and their categories). The
  metadata is ONVIF `MetadataStream` XML; ImageServer gives it (6.12).
  [M] One search for People without filters found exactly the four objects with `Type` `Human`, one of them never above 0.26: the
  likelihood is ignored, as the document says. Four objects with `HumanFace` only were not among the results, though the document
  puts that class under People ([U] why).
  Our search (`metasearch.rs`, `metatraits.rs`) takes every class, category and field of that document, with these differences: `Speed` or a colour alone makes
  no vehicle (cameras send them for everything that moves); faces are a kind of their own, and an object named as person and face is a person whose face was seen;
  an object counts for one kind, the surest, not for several; the position of an object with a class can be searched too. [U] Of the fields only class, sureness
  and clothing colours were seen from a camera; the rest is built from the document and tested with made-up packets.
  [D] Its traps: the height of `Property` is centimetres in its table and metres in its example (up to 3 is taken for metres); `Speed` is metres a second; the
  style of trousers is spelt `FornalPants`; clothes, vehicles and hair have each their own list of colours; a licence plate comes in three ways (`LicensePlateInfo`,
  `Property`, the AXIS event `ALPV.AllPlates`); `NavigationalData` is where the camera itself was. [M] 24 hours of one quiet camera were searched in 0.5 s. [U] busy scenes, several cameras with metadata at once, vehicles.
  `saveSearches` of Config REST (with `FindSaveSearches`, `GetSaveSearch`, `UpdateSaveSearch`) only keeps Smart Client's saved searches and runs none.

#### 6.13.3 Playback relay, `/api/archive`, WebCodecs decoder, session limits

- [M] The recorder does not pace: the relay does. Above 4×, in reverse and while the timeline is
  dragged only key frames are sent. A gap in the recordings is a jump in the times, not an error. A
  group is taken up to 128 MiB and 4096 pictures, then the connection is given up. A cell keeps the
  decoder set-ups of the group it holds, so a stream that changes inside a group shows on both sides.
- [C] Browser protocol of `/api/archive` (WebSocket): JSON commands and state, binary frames with a
  16-byte header: kind (u8), flags (u8; bit 0 key frame, bit 1 decode only, do not show), cell (u16),
  generation (u32, changes only when the decoder is set up anew; a seek is told by `epoch` in the JSON
  clock, and the page drops frames of an older one), time in ms (u64).
- [M] A WebCodecs decoder **holds its last frames**: when nothing follows (pause, one step) the page
  calls `flush()` and feeds the group again before the next picture. A stream of key frames alone (`objects-worker.js`)
  needs no `flush()` between them: later chunks bring the earlier pictures out, and `flush()` is asked only when nothing
  more comes (the next chunk must then be a key frame). [M] Edge headless: whether a single key frame comes out
  without it depends on the stream (those of an x264 clip did not, those of the browser's own encoder did). [M] Edge headless, H.264 key frames: **a decoder
  gives out only a few pictures while their `VideoFrame`s are open** (20 chunks in, 2 frames out), so a frame that is not
  used at once is copied or made small and closed. [M] Edge headless, one graphics card, H.264: a compute shader that
  samples such a frame as an external texture (linear) gives the numbers `createImageBitmap` (`resizeQuality: 'low'`)
  and a canvas give, to within one level of 255 (rounded with `floor(v * 255 + 0.47)`; `round` lies one level higher on more
  of them), for the whole picture and a rectangle of it. One level on a few values in a hundred can move a faint detection
  across the sureness (YOLOX Tiny: 0.38 became less than 0.1; D-FINE: up to 0.07).
- Limits: `archiveMaxSessions` 16, `archiveMaxPerUser` 4, `archiveMaxCells` 16 cameras per session. A
  layout may have 64 cells; cameras beyond the limit say "Not played: recordings are played for N
  cameras at once". Needs the user's Playback permission per camera; outside the time limits of their role
  a cell says so (state `locked`, asked again every second while it plays; 6.5) and an export fails with a sentence, also when
  only a part of its span is outside. The start time must lie between 2000-01-01 and a day ahead; the cameras are camera ids, at
  most 64. Live, archive and PTZ ask Milestone about the viewer's right **beside** the socket loop
  (`live::Recheck`): the last answer holds while Milestone is slow, and nothing waits for it.

#### 6.13.4 Timeline, sequences, manual recording, oldest and newest recording

**Timeline and sequences (`command.rs`)**

- [M] `RecorderCommandService/RecorderCommandService.asmx` on the recorder, namespace
  `http://videoos.net/2/XProtectCSRecorderCommand`, the `TOKEN#…` as first body element. In use:
  `TimeLineInformationGet` (a bitmap per interval: recorded, motion), `SequencesGet` /
  `SequencesGetAround` (previous and next recording), `PresetMoveTo`, `PTZMoveStart`,
  `PTZMoveStop`, `PTZMoveHome`, `PTZCenter`, `PTZGetAbsolutePosition`. Known but unused: `PresetGetList`, `JPEGGetAt*`,
  `PTZRectangle`, `PTZMoveAbsolute` / `Relative`, `PTZReserveSession`.
- **Manual recording** (`command.rs`; the XRules action `xrecord.rs` with the service account, the record button of a live
  camera in `api\viewing.rs` with the user's own token: [M] 2026 R2, 2026-12-31, a user with both rights starts and stops, one without "Stop manual recording" is refused by the product before anything is sent): `StartManualRecording`, `StopManualRecording` and `IsManualRecording`, each with
  `<deviceIds><guid>…</guid></deviceIds>`. [M] 2026 R2, 2026-12-29 (the shape from the recorder's own WSDL, the calls on a
  test camera with the service account): start and stop answer a `ManualRecordingResult` a device (`DeviceId`, `ResultCode`,
  `Message`), 0 when it was done, also a stop while none is on; `IsManualRecording` says true after a start and
  false after a stop. [U] what the other codes mean: any but 0 is taken as a refusal. [D] A start while it is on is
  ignored; a stop does not end what Milestone's rules record. `StartRecording` is for one family of devices only.
  [U] whether the camera's `manualRecordingTimeoutMinutes` ends one begun this way: the product says it does.
  The other way, `POST events` of REST with the fixed types of start and stop (2025 R1), says only that the event was taken.
- [M] 2026 R2, 2026-12-23: **the oldest recording** of a camera is the begin of the first sequence that
  `SequencesGetAround` answers for a centre far in the past (400 days) with sequences after it: 25 to 50 ms a camera,
  about 1 s for the first call to a recording server. A camera without recordings answers no sequence; cameras on a
  full storage reached back only minutes, another 5.5 days. [U] whether recordings in archives are included (the test
  system has none). [M] read through the product with a user's token. [M] 2026 R2, 2026-12-23: the sampler of the statistics
  read the recording spans of a test system with the service's own recorder token (the page showed "shortest 39 minutes" over
  all cameras, no WARN line).
- **The newest recording** (recordings report): the latest end of the sequences `SequencesGetAround` answers for a centre a
  minute ahead with 3 before and 0 after. [U] all of it: whether a recording that is going on is among them, and whether its
  end is its newest picture.
- Timeline and sequences need Playback **and** Read sequences (`READ_SEQUENCES`) of the camera for the
  signed-in user ([U] whether Milestone itself asks for it on `TimeLineInformationGet`). Limits per user
  and minute in 2.5.
- `GET /api/archive/timelines?cameras=id,id&from&to&count` answers the rows of a whole view in **one
  request** (`{begin, interval, lines:[{camera, recorded, motion} | {camera, said}]}`; at most 64
  cameras, up to 4000 marks each): it counts once for the limit however many cameras it names, and
  asks the recording servers for four cameras at a time. A camera that may not be looked up, is gone,
  or whose recording server did not answer is a line with `said` (an empty row), not a failed request.
  The page reads what is in sight and as much again on both sides, again only when another part or
  zoom comes into sight (120 ms after the last move) and every 30 s near the present ([M] ten seconds
  of dragging sixteen cameras: 0 to 1 request). There is no route for one camera.

#### 6.13.5 PTZ moves (`ptz.rs`)

**PTZ (`ptz.rs`)**

- [M] PTZ goes out **with the user's own VMS token**, so Milestone applies their PTZ permission and
  priority. Faults: 20001 token not valid; 40295 with sub-code 10 no PTZ permission, 20 somebody with a
  higher PTZ priority holds the camera, 21 too many requests. Seen while the recorder had no connection to the
  camera: 40295 with 2 for `PresetMoveTo`, 10000 for `PTZGetAbsolutePosition` (also of a camera without PTZ).
- [M] **Signs are per camera model, not a convention.** One AXIS PTZ dome measured: pan +1 right, tilt
  −1 up, zoom +1 in, `PTZCenter` not mirrored. Another AXIS PTZ model on the same system had pan and
  centre the other way. Never "fix" a sign globally.
- [C] Safety: a move is stopped 2 s after the last message of the page (dead man) and when the socket
  closes; at most 5 calls a second per user. **After a refusal (a fault) the gesture is over**: the
  service sends no further start until the page says stop (pointer released), and the page stops asking
  too (`refused` in the error message).
- [C] **A camera counts as moving until a stop succeeded or the recorder answered a Fault.** A stop that
  fails is tried again (0.5 s doubling to 4 s while the socket lives, five more times within 8 s after it closed,
  then an ERROR line). A start whose outcome is unknown (no answer, an unreadable answer) is followed by
  a stop **and one more when its own time to answer has passed** (the start may reach the camera behind
  the first stop; a preset, home or centre in between does not take that second stop away:
  `Steering::ordered`). While a stop is owed, a requested move, the same one included, waits behind it.
  The rights check never holds the dead man back. A PTZ call and its token get 4 s each. At the stop of
  the service every moving camera is stopped.
- No reserve.

#### 6.13.6 PTZ presets and patrolling profiles

**PTZ presets (`api\presets.rs`)** [M] 2026 R2 (2026-12-16, through the product, on an own preset):

- `GET cameras/<id>/ptzPresets`: 200 with an empty list on a PTZ camera without presets. A preset has `name`,
  `description`, `locked`, `pan` and `tilt` (−1 to 1), `zoom` (0 to 1), all `canSet:true`, and read-only
  `defaultPreset`, `devicePreset`, `devicePresetInternalId`.
- [M] On a camera without PTZ the `GET` answers 400 "The device does not support PTZ presets.". The product answers any
  400 to a reading of presets or patrolling profiles with 409 "This camera has no PTZ." ([U] what `patrollingProfiles`
  itself answers there).
- `POST` with all six answers at once with `result.id` and `state` "Success". **`PATCH cameras/<id>/ptzPresets/<id>`
  works although the OpenAPI text does not list it, and the id stays**, so rules keep the preset. `DELETE` answers at
  once. No task record. A name of 256 and a description of 1024 characters are kept whole.
- The default: `POST …/ptzPresets?task=DefaultPtzPreset {"itemSelection":{"type":"ptzPresets","id":…}}`, done at once;
  it takes it off the one before. Deleting the default leaves none; a first preset does not become it.
- **Milestone deletes a preset a rule names without a word**: the rule stays, readable, its link becomes
  `{"type":"unknown","id":…}`. So the question before a delete names the rules.
- Going to a preset goes by its name (`PresetMoveTo`), so the product takes no name twice on a camera ([U] whether
  Milestone does). A locked one is changed by an administrator all the same; the product asks for
  `MANAGE_LOCK_PTZ_PRESET` ([U] what Milestone does without it). Changing needs `MANAGE_PTZ_PRESET`.
- The position of a new preset is read when "Save this position…" is pressed, not when the name is confirmed: a rule
  may drive the camera home meanwhile. [U] reading a position and going to a preset made here were only tried while
  the camera was offline (a sentence came).
- `GetDevicePresets` ("Get presets from camera") takes over the presets stored in the camera (`import`). [D] The
  administrator guide ("Use preset positions from the camera (type 2)"): those defined before are deleted, which affects rules
  and patrolling profiles and takes them from the Smart Client; a preset of the camera can be renamed and deleted, its position is
  changed on the camera and then imported again. [D] Milestone's staff on its forum ("PtzPresetFolder.GetDevicePresets is
  not working"): two calls, `{"sessionDataId":0}` only fetches, the second with the `sessionDataId` the first task ended
  with puts them there; some cameras end with "Error". **[U] Never run here, the camera was offline**: how REST spells and types
  the id in what the task ends with (read in any spelling, as a number or text), whether a patrolling profile that uses a
  preset makes it refuse (as it does a delete), whether the presets taken over have `devicePreset`. An offline camera is
  refused first: its task would never end.
- Milestone refuses to delete a preset a patrolling profile goes to, at a stop or at the end: 400 "could not move the hardware
  … The preset is used by one or more patrolling profiles". The product says so first (409, and a toast instead of the question).

**Patrolling profiles (`api\patrols.rs`)** [M] 2026 R2 (2026-12-16, through the product, on an own profile of own presets;
every write answers at once, no task record):

- The rights are those of the presets: `ACTIVATE_PTZ_PRESET` is "Activate PTZ presets or patrolling profiles",
  `MANAGE_PTZ_PRESET` "Manage PTZ presets or patrolling profiles".
- `GET cameras/<id>/patrollingProfiles`, `GET patrollingProfiles/<id>` (a preset has no such address: 400). Fields: `name`,
  `description`, `customizeTransitions`, `initSpeed` (1), `initTransitionTime` (3), `endPresetId` ("" for none), `endSpeed`,
  `endTransitionTime`, and `patrollingEntry` (left out while empty): `order`, `presetId`, `waitTime`, with
  `customizeTransitions` also `speed` (1) and `transitionTime` (3), which the OpenAPI does not name.
- `POST cameras/<id>/patrollingProfiles` takes name and description; **with `patrollingEntry` it is a 404** "Element group not
  found" and nothing is made. A stop is added by `?task=AddPatrollingEntry {order, presetId, waitTime}` and taken away by
  `?task=RemovePatrollingEntry {"itemSelection": "PatrollingEntry[n]"}` (its place from 0); `?tasks` lists neither.
  `PATCH patrollingProfiles/<id>` changes all the rest at once, the nth of `patrollingEntry` the nth stop; the id stays.
- **Seconds must be written as whole numbers**: `waitTime` 7.5, and 7.0 too, is taken and stored as 0; a transition time of
  that form is refused. 0 to 86400 for the stay and 1 to 86400 for a movement were taken (the product offers 1 to 3600),
  speeds from 0 to 1 with decimals. `endPresetId` is refused without `endSpeed` and `endTransitionTime` (from 1). A preset may
  stand in a profile several times. Because of what is dropped silently the product reads back every write and compares.
- **A profile a rule names is deleted without a word**: the rule stays, readable, its link becomes `unknown`. So the question
  names the rules.
- [U] that speed and time of a stop are those of the movement to the next one (those of the first movement are `init…`).
- Start and stop go to the recording server with the user's own token, so with their own PTZ priority:
  `PTZActivatePatrollingSchema` / `PTZDeactivatePatrollingSchema` (`deviceId`, `patrollingSchemaId`) [D], never sent: the camera was offline.
  `PTZGetSessionInfo` says `IsPatrolling`, `ManualPatrollingProfileId` and `PatrollingProfileId` [D]; [M] it answered
  "does not patrol" in 6 ms with the camera offline. The Config REST tasks `PTZStartPatrolling` / `PTZStopPatrolling` are not used.

#### 6.13.7 Export: formats, the job, AV1, Matroska, MP4, still images, files, several cameras

**Export (`export.rs`)**

- **What Milestone's Smart Client offers** [D]: the XProtect format (database with the Smart Client
  Player, signature, AES-256 password, no re-export), the media player format (AVI or MKV per camera,
  video, audio or both, timestamps and texts burnt in, lower frame rate; a combined MKV / MP4 of several
  cameras side by side, coded anew), still images, privacy masks applied, comments. The MIP SDK makes
  these with its .NET exporters (`AVIExporter`, `MKVExporter`, `DBExporter`). **Built here**: MP4,
  Matroska, still images (JPEG), the XProtect format (by `DBExporter` in the sub service), up to 16 cameras,
  24 hours. **Not built**: AVI ([M] 2026 R2, MIP SDK 26.2.1: `AVIExporter` offers only Windows' uncompressed
  codecs, 30 s are 750 MB; owner's decision), anything burnt in or side by side by us (that means coding
  anew), sound on its own.
- **Formats** (`Format`): `mp4` (default), `mkv`, `jpeg` with `every` 1, 5, 10, 30 or 60 s, `xprotect`. A camera
  that records JPEG has no video for a file: "This camera records JPEG pictures. Export it as still
  images." The format chosen last is kept in the browser (`oxc.export.format`).
- **A job** opens its own playback connection per camera: `goto(from)`, then `next` until the span
  ends, the recordings end (`Next == Current`) or it is cancelled. When the recorder sends nothing for
  the first request, the job asks `SequencesGetAround` to tell "no recordings" from "busy". Video
  **without re-encoding**; timestamps are the pictures' own (1 ms scale); when the steps inside a group
  are erratic (≤ 0, or more than 3× / less than a third of the median) the group is spaced by the median
  step. A codec change inside the span ends the job with a sentence.
- **AV1**: `V_AV1` in Matroska, `av01` in MP4, both with the `av1C` record; without the temporal delimiters, every unit with its
  size. Chrome plays both files whole (made of video of its own encoder).
- **Matroska** (`Mkv`): H.264 as `V_MPEG4/ISO/AVC` with an `avcC`, H.265 as `V_MPEGH/ISO/HEVC` with an
  `hvcC`, NAL units with a 4-byte length; a cluster per group (split after 30 s), a cue per key frame,
  SeekHead, duration and sizes patched at the end.
- **MP4** (`Mp4`): fragmented, timescale 1 ms: `ftyp` (isom, iso6, mp41, avc1 / hev1), `moov` with
  `mvex` (mehd, trex), one `moof` + `mdat` per group of pictures (tfdt the time of its first picture,
  trun with sizes, durations and key-frame flags), `mfra` at the end; durations of mvhd, tkhd, mdhd and
  mehd patched at the end. H.264 as `avc1` with an `avcC`, H.265 as `hev1` with an `hvcC` (parameter
  sets also in the stream). The last picture of a group lasts until the next group begins, so a gap
  shows the last picture before it.
- **Still images**: a JPEG connection of the camera's own size (read first from the parameter sets of
  one group: [M] 2026 R2 enlarges to the size asked for), one `goto` per interval; [M] `goto` answers the
  picture at or just before the time asked (about 15 to 70 ms before, with `Prev`, `Current`, `Next` of
  the neighbours), so the picture just before the begin counts as the first; one more than a second
  before is of a gap and is left out, and where `Next` lies past the time asked the job goes on there.
  At most 10,000 pictures per export. Named "<camera>/<camera> <date> <time>.<ms> <offset>.jpg", a
  folder per camera in the ZIP (the offset of the service's clock, `+0100`, so the hour the clocks go
  back gives no two pictures one name).
- **Files.** One file per camera (every player plays a file of one camera, cameras may differ in codec,
  and a camera that fails does not take the others with it). A camera whose video passes 2 GiB is split
  into parts ("<camera> part N.mp4", each a whole file from a key frame, starting before the group that
  would pass the limit), named as each is closed. The next part's muxer starts with the codec and
  parameter sets seen so far (`Mux::follow`), for a camera that sends them only once. Whether a group
  still fits is reckoned by writing it and taking the muxer back (`Mux::mark` / `rewind`, leaving out
  cues and fragments, so the cost does not grow with the file). Names of cameras are made fit for a file
  and unique (" (2)"); one like a Windows device (AUX, COM1) gets a leading "_". SHA-256 and CRC are
  reckoned once when a file is closed and kept in the sidecar.
- **Several cameras**: every camera needs the Export permission at the start (403 naming the first that
  has not). One camera that cannot be read (recorder away, no recordings) does not end the export:
  `export.txt` names it with the reason; when none could be read the export fails. A camera that fails
  after it wrote something leaves nothing: its files go, it is named as not exported (`Status.missed`;
  Activity, 4.4), and its codec is taken out of the status again (`Status::before` / `back_to`).

#### 6.13.8 Export: time-lapse, XProtect format, Smart Client Player

- **Time-lapse** (`lapse.rs`; `lapse` in the body of `POST /api/exports`: `every`, `mode`, `most`, `daily`, `fps` 5, 10
  (default) or 25). *Moments*: the recorded marks of the timelines of all cameras, joined, in marks of `grain` ms
  (a second at least, at most 6 calls of 4000 marks a camera; four cameras at a time). `continuous` takes one every
  5, 10, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 14400, 28800 or 86400 s from the begin of each recorded stretch; `events` takes every stretch as an event, one every
  1, 2, 5, 10, 30 or 60 s from its begin, 5, 10 (default) or 20 at most. `daily` "<start>-<end>" (minutes of the day on the
  service's clock, over midnight when the end is not after the start) clips the stretches. At most 10,000 moments;
  the page's preview is `GET /api/archive/lapse?cameras&from&to&every&mode&most&daily` → `{times, cut, grain, lines}`
  (31 days, the cells of the archive, 30 a minute, rights as `timelines`, no reason asked: it shows no picture).
  *The export* (mp4 or mkv, no sound, 31 days): the moments once for all cameras, then per camera one `goto` a moment;
  the first key frame of the group answered goes into the file, not coded again, at `i × 1000 / fps` ms from the
  first. No new picture (the group taken before, or one that ends more than `grain` + 2 s before the moment: a gap)
  makes the picture before last longer; moments before the first picture show that one, so the files stay equally long.
  The pictures are written in fragments of up to 250 pictures or about 8 MiB (one by one where that does not fit the
  rest of a file). [M] Chrome asks for every fragment of an MP4 by itself before it plays it: 867 pictures in a
  fragment each took 2.5 s until the first picture, in such fragments 0.2 s.
  A mark begins up to `grain` before its recording: where the answered group ends more than 2 s before the moment
  and `Next` lies within `grain` after it, `goto Next`, and in `events` mode the following moments of that event move
  by as much (the preview does not). A sampling of more than 10,000 fails the export. Parts, masks, locked time (seen
  only at the moments asked) and the other limits as for any export; `export.txt`, the list (`lapse`) and Activity
  say what it takes. A camera whose timeline cannot be read is named as not exported. [U] not run against a real
  recording server: what `goto` answers before a camera's first recording, and whether marks and groups line up as
  taken here.
- **XProtect format** (`xprotect.rs`; `POST /api/exports` with `format: "xprotect"` and `password` (1 to 64 characters),
  `sign`, `noReExport`, `player`, all refused for another format; no time-lapse). *Flow*: the timelines of the recording
  servers say which cameras have recordings in the span (the library leaves one without out in silence); a sub service of
  its own (2.10) signs in with the user's access token and `export.start`s into `<id>.part\x`; it is asked every 500 ms how
  far it is, what it takes on the disk is booked every 2 s, a new token of the user is handed over every 20 s when there is
  one; ten minutes without getting further or larger ends it. The helper says it has ended at progress 100, below 0, or with `LastError` above 0 ([D] Milestone's ExportSample ends on that; [U] what `Progress` does after an error). Then `export.end` closes the library (`EndExport`, `Close`) with 10 minutes of its own ([U] how long a large export takes), while the running export says "Milestone's library is closing the export."; only its answer makes the files complete, and a close that fails or runs out fails the export with its log line. Its files are moved beside those of the other formats, each
  with its name in the ZIP, laid out as a Smart Client's own export: `Client Files/Exported Project.scp` (its `Project.scp`)
  and `Client Files/Data/…`. Nothing is taken when anything fails: a part of a database is of no use. Sound: the
  microphones as for video go along; a camera is said to have sound when its microphone was handed to the library ([U]
  whether that microphone recorded anything). No bookmarks. A camera the user does not see is named as not exported.
  `export.txt` and Activity say signed, password, re-export prevented, Player; no SHA-256 list in Activity. **A password is
  kept nowhere**: an export that lost its password cannot be opened.
- **The Smart Client Player** is never shipped. It is taken, when a download is put together, from an XProtect Smart Client
  on the computer of the service (`smartClientFolder`, else `%ProgramFiles%\Milestone\XProtect Smart Client`; it counts with
  `Client.exe` and `Player\SmartClient-Player.exe`): every file of that folder but its two top-level folders `MIPPlugins`
  and `plugin` (no list of single plug-ins: owner's decision) as `Client Files/Client/…`, `SmartClient-Player.exe` at the
  top and an `autorun.inf` of ours. Links and junctions are not followed; at most 20,000 files and 4 GiB. A download whose
  Smart Client is gone or unreadable has no Player, and its `export.txt` says so. They are read once when such an export is ready (their checksums take the reading of the whole folder), so its first download begins at once. Its files are not counted in the room of
  the exports. [D] That is how a Smart Client's own export with the Player is laid out. [U] **The Player opening an export
  made this way was never seen** (the Player 2026 R2 needs .NET Framework 4.8.1, which the test computer cannot have), so
  neither whether the Player asks for more files than these.

#### 6.13.9 Export: playing a video, download, deletion, privacy masks, limits

- **Playing a finished video**: `GET /api/exports/{id}/video` is the first video file of the caller's own finished
  export (`video/mp4` or `video/x-matroska`, `inline`), read from the disk in pieces, whole or one range (`bytes=a-b`,
  `a-`, `-n`; 206 with `Content-Range`, 416 outside the file, `Accept-Ranges: bytes`; several ranges or one not
  understood: the whole file). Who may have it is decided as for the download; **it is no download**: not "taken", no
  entry, the lifetime as before. Deleting the export does not wait for who plays it. The page plays time-lapses with it.
  [U] which browsers play the H.265 of a camera.
- **The download.** Every export, one video file too, is **one ZIP, stored, not compressed**, put
  together while it is sent (`package`: the headers of `support::stored_layout` between the files on
  disk, ZIP64 past 4 GiB), with `export.txt` first: cameras, span, format, who and when, the reason
  (`Order.reason`, 5.7), and the SHA-256 of every file in the form of `sha256sum -c`. The download is
  named "<camera> <from> to <to>.zip" or "N cameras … .zip", counted by the cameras in it
  (`Job::exported`: one of two left is named by its camera);
  `export.txt` names those too, the others in its note. Every camera in the export needs the Export
  permission **again at every download** (403 once it is gone; the export stays listed so it can be
  deleted). Whether the files are all there is asked of the disk once per download, away from the
  request workers (`spawn_blocking`); `file` only looks at the status. Only the owner lists, downloads
  and deletes an export.
- **An export is deleted ten minutes after the first download that took its whole file**
  (`Limits::after_download`; `export::Reading`, the body of the answer: it counts the bytes handed out, and
  when dropped writes the one entry "Export downloaded" and, when all bytes went out, the time of the first
  such download, `downloaded` in the list). Until then it stays in the list, counts against the user's 10 and
  the room of all, can be downloaded again (each whole download an entry; the time is not begun anew) and
  deleted by hand; the tidy of every half minute takes it off the list and deletes its files, after a download
  that is on its way then. Going so is no Activity entry, as going after 24 hours is none. A restart of the
  service forgets that it was downloaded (the note beside the files does not say it): it waits like one that
  never was, for its 24 hours or the next download. A download that stopped
  before the end leaves the export; a `HEAD` (the page asks first) counts for nothing; a `Range` is not
  looked at, the file is always sent whole. **"Went out" is "handed to the connection"**: a download given up inside what the
  connection had taken already (a small file, or the last few hundred KB of a large one) counts as
  whole; the service cannot see more. The page follows a download it began (the list, once a second)
  and says once "Downloaded the export of x. It stays here for 10 minutes, then it is deleted from the service."; the row
  says "Downloaded. Deleted from the service at 14:32."
- Otherwise an export is deleted 24 hours after it was written (taken off the list while the list is
  held, as a download counts itself in: a download that begins then finds it gone) or by its owner;
  files that cannot be deleted then (held open) go with the next tidy (2.4).
- **A camera with a privacy mask is not exported as MP4, Matroska or still images** ("This camera has a privacy mask. OpenXClient does not export masked
  cameras."): Config REST is asked first, and a camera whose mask it cannot say is refused too; the connection of an export
  declares no `privacymask` (6.12), so the recording server never sends it an unmasked picture. **In the XProtect format it
  is** (owner's decision): [M] 2026 R2, MIP SDK 26.2.1: the library burns the mask, permanent and liftable, into the video,
  which is coded anew as JPEG, about nine times slower and 1.5 times the size, with `LastWarning` 0; `export.txt` says of
  which cameras. [D] Milestone's own export with lifted masks leaves the liftable areas out; not built.
- **Limits**: 24 hours (a time-lapse 31 days) and 16 cameras per export, 2 GiB per file (then the next part), 10,000 still
  images, 2 writing at once and one per user, 10 kept per user, kept 24 hours at most; all exports
  together at most `exportsMaxTotalGb` (20); nothing starts, and a running job fails, while the disk
  has less than 2 GiB free (checked at the start and once a second). Needs the **Export** permission of
  the camera for the signed-in user.

#### 6.13.10 Export: sound, measured speeds, checks of the files

- **Sound** (`soundtrack.rs`; field `sound`, kept in the browser as `oxc.export.sound`): the microphone the user hears with the
  camera (6.12) is read over a connection of its own, `goto` by the time each answer names for the next piece, as far as the group of
  pictures at hand reaches, and goes into the file as track 2. AAC loses its ADTS headers and stays as it is (`mp4a` / `A_AAC`); G.711 and PCM
  become FLAC of 16 bits that is not compressed (`fLaC` / `A_FLAC`). **The track has no holes**: a packet up to 100 ms off its
  place goes right behind the one before, a larger gap is silence (a FLAC frame of one value, or a silent frame of AAC-LC; other AAC goes
  on at its time). Sound from before the first picture is cut off. Where the next pictures are far away (a camera on motion, a microphone that always records), the sound is read and written in pieces of a minute (`Mux::pause`: a fragment or cluster without pictures); one that finds no room is left out and said. In MP4 the track counts in samples, a second `traf` per fragment.
  Needs GENERIC_READ and EXPORT on the microphone (`effectivePermissions` of `microphones`, names of the rights [D]), asked at the start and at
  every download. What keeps the sound out (no right, no recordings, a format like G.726, the connection) is said in the text of
  the export (`Status.notes`) and the video is exported without it. Seen 2026-12-19 with made files (a tone, a pause, a tone): Chrome and VLC decode
  MP4 and Matroska with the tones at their times, Windows' media player opens all of them with sound. [M] 2026 R2, 2026-12-19: an export with the recordings of a real microphone was heard by the owner.
- [M] Test system: 1920×1080 H.264 at about 4 Mbit/s exports at roughly 85 MB/s (ten minutes, 291 MB,
  3.4 s). VLC 3 demuxes the Matroska file and Chrome plays it in a `video` element.
- [M] 2026-12-15, through the product: one minute of two cameras as MP4 (one H.264, one H.265,
  1920×1080) in 3.7 s, 62 MB, one ZIP that Windows unpacks and whose `export.txt` passes `sha256sum -c`;
  Chrome plays both MP4 files in a `video` element and seeks in them (H.264 and `hev1`). Still images
  every 5 s of a minute of a 1080p camera: 1920×1080 JPEG pictures in about 3 s. [U] whether QuickTime
  takes `hev1` (it prefers `hvc1`); no ffprobe was at hand, the files were checked by the own parsers
  of the tests.
- Verified by parsing back: the tests walk the EBML tree (`read_back`), the MP4 boxes (`read_mp4`) and
  the ZIP (`unzip`, with ZIP64).

#### 6.13.11 Bookmarks

**Bookmarks (`api\bookmarks.rs`)** [M] 2026 R2 (2026-12-17; three set by a throwaway rule with `SetBookmark` on a
user-defined event, one added, changed and deleted through the product):

- Config REST has none (`GET bookmarks` 400 "Bad request: Unknown request"). The management server's
  `ServerCommandServiceOAuth.svc` has `BookmarkSearchTime(2)`, `BookmarkSearchFromBookmark(2)`, `BookmarkGet`,
  `BookmarkGetNewReference`, `BookmarkCreate`, `BookmarkUpdate`, `BookmarkDelete`, each with the `TOKEN#…` of `Login` first.
- A bookmark: `Id`, `DeviceId`, `Header`, `Description`, `Reference` ("no.000181", numbered by Milestone),
  `TimeBegin` / `TimeTrigged` / `TimeEnd` (UTC, 100 ns), `User` (a rule's is "NT AUTHORITY\NETWORK SERVICE", a basic
  user's "[BASIC]\<name>"). A rule's default is 10 s before to 30 s after the event.
- `BookmarkSearchTime2`: `time`, `timeLimit` in microseconds (negative goes back), `countLimit`, `deviceTypes`
  (Camera), `optDeviceIds`; it finds a bookmark by its begin, so the service asks from the end of the range back to a
  day before it, and says `cut` when 1000 came (the page warns once). [M] 2026 R2 (2026-12-28; three throwaway
  bookmarks an hour apart on one camera, made in another order than their times, through the product, deleted again):
  with a `countLimit` below what there is, the ones whose begin is **nearest to `time`** come, forwards the earliest and
  backwards the latest; the answer itself is in ascending order of begin both ways; a bookmark whose begin is exactly
  `time` is inside both ways; `timeLimit` bounds by the begin. So the next or previous bookmark from a time is one
  question (`beside`: forwards from a day before the time, as the moment lies up to a day after the begin).
  `BookmarkCreate` takes the reference of `BookmarkGetNewReference` and answers the bookmark; `BookmarkUpdate` takes
  every field again; `BookmarkDelete` answers nothing. All within about 10 to 50 ms.
- Rights of the camera: `CREATE_BOOKMARKS` 1024, `READ_BOOKMARKS` 2048, `EDIT_BOOKMARKS` 4096, `DELETE_BOOKMARKS` 8192.
  [U] what Milestone itself refuses without them (measured as an administrator only), and the limits of a header and
  a description (the product takes 100 and 2000 characters).

#### 6.13.12 Evidence locks

**Evidence locks (`api\locks.rs`)** [M] 2026 R2 (2026-12-17; set and lifted through the product on test cameras, a minute
or two of their recordings each, one of two cameras, every one lifted again and none left):

- Config REST has none (`evidenceLocks` 400, `markedData` 404); `evidenceLockProfiles` lists the profiles of the roles (one,
  "Default evidence lock profile", with the retention choices Days, Weeks, Month, Years, Indefinite and UserDefined). The
  management server's `ServerCommandServiceOAuth.svc` has `MarkedDataSearch(2)`, `MarkedDataGet`, `MarkedDataGetNewReference`,
  `MarkedDataCreate`, `MarkedDataUpdate`, `MarkedDataDelete`. [D] Milestone's reference: `MarkedDataCreate` and `Update` are for
  evidence locks only (bookmarks have their own), the tag time equals the begin, and its sample sets `markedDataType` 2,
  `useRetention` true ("must be true to actually lock") and `DateTime.MaxValue` with `Indefinite` for a lock without end.
- What the product sends: `MarkedDataGetNewReference` (`deviceId` the cameras, `live` false; it answered the reference
  "MarkedDataRef"), then `MarkedDataCreate` with a new `markedDataId`, the cameras, begin, tag time = begin, end, that reference,
  header, description, type 2, `useRetention` true and `retentionExpire` 9999-12-31 with `Indefinite`, or a moment with
  `UserDefined` (`RetentionUnits` -1). The answer is a `MarkedDataResult`: `Status` ("Success", or `Failed`, `PartlySuccess`,
  `FeatureNotLicensed`, `Unauthorized`, `MarkedDataNotFound`, `RecorderNotFound`, … with `FaultDevices`) and the lock, whose
  `Created` reads 0001-01-01 there and is set in a reading. `MarkedDataDelete` takes a list of ids and answers a result each.
  All within a second.
- A change: `MarkedDataGet`, then one `MarkedDataUpdate`, never retried. [D] Milestone's reference of the service
  (`ServerCommandService` class reference) gives it the parameters of `MarkedDataCreate`, same names, types and order, and
  the same `MarkedDataResult`. The product sends the lock whole: its id, its cameras and its reference as read, begin, tag
  time = begin, end, header, description, type 2, `useRetention` true, and `retentionExpire` with `Indefinite` or `UserDefined`
  as at setting one. [M] 2026 R2 (2026-12-31, through the product on throwaway locks of a test camera, each lifted again): as an
  administrator and as a user with "Create and extend" and "Delete and reduce" every change is taken and read back so
  (header, description, begin earlier and later, end earlier and later, kept longer, shorter and until lifted). A user without
  "Delete and reduce" changes header and description, moves the end later and keeps it longer; an earlier end and a shorter
  keeping are refused by Milestone, the lock stays as it was. The product answers Milestone's `Unauthorized` with 403 (a
  change that shortens the lock: "Milestone does not allow you to shorten this evidence lock."; else, at setting and lifting
  too, "Milestone did not …: you may not do this."), every other status with 502. [U] a later begin without that right, and what becomes of a lock made elsewhere with Days, Weeks,
  Month or Years, whose end is sent back as `UserDefined`.
- `MarkedDataSearch` with the cameras, every time filter at 0001-01-01 (none), pages of 500 newest first find the locks of
  those cameras and no bookmark (three bookmarks of a camera stood beside none of its locks); `Indefinite` reads back as such,
  a `UserDefined` end as sent. The service reads further pages until one is not full or its last lock begins more than 31
  days (the longest span made here) before the range (with `all`: until one is not full), at most 10 (5000 locks), and says `cut` when it stopped at that end
  (the page warns once). [U] what the time filters compare, so they are not used.
- Rights of the camera: `CREATE_EVIDENCE_LOCK` 16384 ("Create and extend evidence locks"), `READ_EVIDENCE_LOCK` 32768,
  `DELETE_EVIDENCE_LOCK` 65536 ("Delete and reduce", not visible). [U] what Milestone refuses without them and what the
  evidence lock profile of a role limits (measured as an administrator only), and what an unlicensed system answers
  (`FeatureNotLicensed` [D]). The product takes 16 cameras, 31 days, a header of 100 and a description of 2000 characters.

#### 6.13.13 Views and view folders (view groups)

**Views**

- [M] `viewGroups?includeChildren=viewGroups,views,viewItems` and
  `cameraGroups?includeChildren=cameraGroups,cameras(id,name)` answer whole trees in one request.
  Their layouts are mapped to the grid model.
- [M] **Views directly in a top-level group are listed by no `includeChildren` reading** (neither the
  list nor the group read by its id): only `viewGroups/<id>/views` names them. The Smart Client keeps
  views only in groups inside a top group, but for the private group; so the service reads
  `viewGroups/<private>/views` besides the tree.
- [M] A view: `name`, `shortcut`, `viewLayoutType` (`…ViewLayoutCustom, …`, `…ViewLayout4x4, …`,
  `PlatformLayout`, …), `layoutCustomId`, `layoutIcon` (a 16 × 16 PNG, base64), `layoutViewItems` (XML
  of the cells in thousandths of the view), `clientId`, `lastModified`, `viewItem` (`viewItemPosition`,
  read-only, and `viewItemDefinitionXml` whose `id` is the item's id; kinds seen: camera, empty, map,
  plug-in). `views/<id>?tasks` offers `ApplyViewToView`, `ClearView`, `ClearViewItem`: never called.
- [M] A plug-in's cell is a `PlatformViewItem` (`VideoOS.RemoteClient.Application.MIP.PlatformViewItem, …`) whose
  `iteminfo` holds an inner `viewitem` with the type of the plug-in's view item manager and a `<properties>` list. **Milestone
  takes such a cell of a type no plug-in has** (2026-12-17, one view in a private group made with a script on the owner's
  word, read and deleted): `POST` 201, read back byte for byte, a JSON value in a property (quotes, `&`, `<`, letters beyond
  ASCII) whole, up to 3 MB of XML in one cell; the list and the tree read as before. [U] what the Smart Client shows for it.
  A cell of a map of ours is such an item of the type `OpenXClient.Map, OpenXClient` with the one property `mapId` (`maps.rs` `item`,
  `reference`; a cell asked as `{"map": "<id>"}`, the map must be shared with who saves, `put_in`; read back as `ownMap`).
  A cell of a dashboard is such an item with the one property `dashboardId` (4.5); one with the property `dashboard`
  (a whole dashboard, as a build of 2026-12-17 wrote it) is shown as gone and kept as it is.
- [M] `POST viewGroups/<id>/views` with the whole view, items included, answers 201 in about 10 to 40
  ms; `PATCH views/<id> {name}` 200; `DELETE views/<id>` 200 at once, no task record. **A group takes
  no second view of a name** (400 "View name already exists").
- In the product the views of XProtect are the only views, called Views: the Viewing tree shows them in their folders, the
  view groups ("Private" for the user's own group). A view in the user's private group (or any, for an administrator) is changed in
  the Viewing mode: cameras dropped in or taken out, layout, name. A rename is a `PATCH` in place; any other change makes the view
  anew (owner's decision): the new one is made in the same group under "<name> (saving …)", the old
  one deleted, then the new one given the name; when the old one cannot be deleted the answer (502,
  `made`) and Activity say both are there. A save names the `lastModified` it started from: when it
  differs, 409 and the view is shown as it is. Cells that are not cameras are kept as they were
  (`{"keep": n}`); a drawn layout is written as a custom layout with its own icon. New views go into
  the user's own private group or a group inside a top group: the group is read first, and any other
  top-level group is refused (400 "Views are made in the private group or in a group inside a top
  group."). A tab of a view made anew shows it under its new
  id. **Moving a view to another folder** (dragged onto it, or "Move to…") makes it anew there, whole (every cell as it was,
  each with an id of its own), then deletes the old one (`move_xview`); a name the folder has is refused before anything is sent,
  and when the old one cannot be deleted the answer (502, `made`) and Activity say both are there. Once the new view stands, the
  rules of XRules that show the old one are pointed at it, under `store.editing()` (`rules_follow`). The service keeps no view
  (2.9), so nothing is forgotten after a write.
- **Folders** (`create_folder`, `rename_folder`, `delete_folder`, with the user's own login): a new one goes into any group but the private
  group of somebody else, directly into a group at the top too (where the Smart Client keeps its views; a view directly there
  stays refused, as Milestone lists none such), with a name no folder beside it has (409 before anything is sent); `POST
  viewGroups/<id>/viewGroups {name, description}`, `PATCH viewGroups/<id> {name}` (sent once, `change_once`), each read back (a
  rename Milestone answered and did not keep is 502). A group at the top, the private one included, is not renamed or deleted here.
  A folder is deleted only while empty: its views are asked for by themselves too (`viewGroups/<id>/views`), and one that holds
  something is refused with what it holds. [M] 2026 R2, 2026-12-18, through the product as an administrator: the `POST` answered
  201 in 29 ms and the folder was read back; the `PATCH` of a rename 200 in 29 ms, kept; a view was moved twice (made anew,
  the old one deleted). [U] a name twice in one group, rights of a user who is no administrator; `DELETE viewGroups/<id>` is measured (below).
- [M] `GET viewGroups` lists the top level (`id`, `name`, `displayName`, `description`,
  `lastModified`, `viewGroupDataXml`; no `relations.parent`). [M] A top-level group read **by its id**
  (`viewGroups/<id>`, with or without `includeChildren`) has no `relations.parent` either, only
  `relations.self`; a group inside another names its parent in both readings. So "no parent" is "top
  level" wherever the group was read (`ViewGroup.top`). **Creating a role creates an empty top-level
  view group of the same name; deleting the role leaves it.** Nothing but the equal name links the two.
  A user's private group is named `[BASIC]\<user>`, of a Windows user `DOMAIN\<user>`, each with the display name
  "Private" (`is_private_group`); only a group at the top is taken for one, so a folder inside another may have such a name.
  `DELETE viewGroups/<id>` answers 200 in about 50 ms, no task record.
- In the product: deleting a role deletes its view group too when that is empty (no views, no
  sub-groups) and has exactly the role's name; **the group is read again by its id right before the
  DELETE** and stays when it has views by then ("The view group “x” was kept: it has 1 view."); the
  answer says `viewGroup: "deleted" | "kept" | "none"` and the toast says which. Administrators can list
  the top-level groups and delete an empty one (`/api/viewing/viewgroups`); one with views or
  sub-groups is refused with 409. A view the user may not change can be saved as another one ("Save as
  view…" saves the cells its viewer sees).

### 6.14 Milestone logs

- [C] Through the API Gateway (2026 R1 or newer): `POST` form to
  `/API/logs/v1/{audit|system|rule}/select/logsql/{query|facets}` (VictoriaLogs, LogsQL). Rows have
  `_time`, `_msg`, `severity` and named fields in the **server's language**; `mslog_names.rs` maps 13
  languages back to English.
- Limits of the product: 31 days, 500 rows, offset up to 50,000, two requests at a time. Filter field
  names are words of at most 100 characters and never a technical field; names and values travel as
  JSON (`extra_filters`), but for a field the server writes under several names (a server whose language changed
  writes records under both): JSON can only require every field, so that one is a LogsQL filter at the end of the
  query, every name and value through `quote` (`server_filters`, `and_also`). The filter list shows such a field once,
  its counts added (`parse_facets`). A CSV file is **one** request for up to 20,000 rows (and one
  for the count): [M] read in pages of 500, records of the same moment are lost and doubled where two pages meet (2 of
  2832, 4 of 4074), each request is an entry in Milestone's audit log, and 13,169 records in one answer took 0.2 s.
- **The event log** (Events REST API, `api\eventlog.rs`) [M] 2026 R2, 2026-12-17: `GET /api/rest/v1/events` with
  `time=gt:'<ISO>',lt:'<ISO>'` (only these two), `page` from 0, `size` 1 to 2000, `orderBy=desc:time` (else oldest first),
  `message` and `source.name` with `contains:` (no matter of case), `type` and `source.id` (`cameras/<id>`) with `equals:`; a
  value in apostrophes, an apostrophe in it doubled (a single one is 400); a `type` without an operator is 400. An answer is
  `{array, _links: {prev, next}}`, `next` null on the last page, **no total**; 2000 events in about 0.5 s. An event: `type`
  (id), `source`, `sourceName`, `message` (mostly the event's name), `time`, `id`, `localId`, `datatype`. [D] Milestone keeps
  only events of types whose retention is above 0 days (Management Client, Tools > Options > Alarms and Events), and that
  setting is no part of `toolOptions` [M]. On the test system the newest of 30 days were live feeds requested and ended (about
  two thirds), alarms changed, recordings deleted before their retention time, communication started and stopped, and no
  motion event of any of the ten motion types. [U] which types are kept by default. With the user's own login it names only
  sources the user may see [D]; the product reads it as an administrator.
- **The rule log** (`rule`, `Kind::Rule`): [D] 2026 R2 names `rule` as the third log type of the same path, kept 7 days
  by default (audit 30, system 7; `LogRetentionPeriod`), and the rule action "Make new <log entry>" writes into it. [M] 2026 R2,
  2026-12-26 (the owner, in the page): a rule on a user-defined event with that action wrote one record per trigger, read
  with an administrator's login: `severity` "Information", Description (the text, `$TriggerTime$` and `$RuleName$` filled in,
  `$DeviceName$` as "(?)" for an external event), Event type (the event's name), Source type and Resource name "External",
  Rule name, Service name and `service.name` (both shown as "Component"), Log entry ID "GenericRule", Generator ID. [U]
  the names of its fields in the other languages (`mslog_names.rs` knows those of the audit and system log), `facets` for
  it, which right a role needs, and whether 2026 R1 has it. The page and the routes treat it as the other two: fields the
  service does not know are shown under the name Milestone wrote.
- The legacy log API is not used. A refusal by Milestone comes back as 502 with the
  reason (`log_failed`).

### 6.15 Legacy, labelled as such

SOAP `ServerCommandService` and the recorder SOAP services are older interfaces that Milestone still
ships and that are the only way to the recorder token, recorder status, the timeline, sequences and
PTZ; the SOAP Configuration API is used only to remove an unreadable rule (6.17). Everything else goes
through Config REST and the API Gateway.

### 6.16 Alarms

Config REST `alarms` (needs the Alarm Manager), with the signed-in user's own login (`Me.client`).

#### 6.16.1 Alarm list and filters, states, changes, reading one alarm, definitions and close reasons

- [M] **Two filters of `time` do not work together**: `time=gt:…&time=lt:…` is a 400, `time=lt:…&time=gt:…` a 200 that keeps
  only the first **without a word**. So a range is read with `time=lt:'<end>'&orderBy=desc:time` and stops at its begin. `size` is at
  most 2000 (else 400), further pages by `page` from 0. The statistics read 10 pages (20,000 alarms) and say when there are more.
- [M] `GET alarms?state.level=lt:11&orderBy=desc:time&size=1000` lists the open alarms (287 in 59 to
  91 ms); `state.level=1|4|9|11` one state. Envelope `{"array":[…]}`, a further page is named in
  `_links.next`. An alarm has `id`, `localId` (the number), `name`, `message`, `source`, `sourceName`,
  `time`, `lastUpdatedTime`, `priority{id,level,name}`, `state{id,level,name}`, `assignedTo`
  (`{displayName}` or null), `cameraId`, `category`, `tag` and `data` (`description`, `references`,
  `rules` (`rules[0].id` is the alarm definition), `objects`, `startTime`, `endTime`, …). The product
  lists the newest 1000 of a state (also what the strip counts).
- [M] States of the test system: 1 New, 4 In progress, 9 On hold, 11 Closed (`alarmStates`; the product
  looks states up by level, never by a fixed id). Priorities from `alarmPriorities` (level 1 High,
  2 Medium, 3 Low; the page colours by level). [U] whether other systems have other levels.
- States, priorities, definitions and close reasons (`book`) are read with the service account (with
  the user's own login while the service is not connected) and kept 5 minutes; an old one is handed out
  while one reading renews it in the background (`kept_or_read`), no lock held across Milestone; a
  reading that was not whole is kept 15 s, then requests wait for the next reading.
- [M] What changed: `alarms?lastUpdatedTime=gt:'2026-12-15T17:00:00.000Z'&orderBy=asc:lastUpdatedTime`
  (35 ms). The moment is quoted; `ge:` answers 400 "The input was not valid." The service asks from the
  last `lastUpdatedTime` it saw minus 2 s, 500 at most. **The cursor always goes on**: a full reading
  whose changes all lie inside those 2 s is read again from the moment itself (`gt:` without the
  overlap); `more: true` says a reading was full and changes may have been passed over (many in one
  millisecond), and the page then reads the whole list again, keeping the later cursor.
- [M] **An alarm read alone differs from the same alarm in the list**: read by id
  (`alarms/<id>?include=data`) its `cameraId` is the zero GUID and `data.references` lists
  `cameras/<id>` (and things that are not cameras); in the list it has its own `cameraId` and
  `references` null. Its `lastUpdatedTime` stays as it was after a change. The cameras of an alarm in
  the product: its own `cameraId`, the `cameras/…` of its references and the `relatedCameraList` of its
  definition (cameras only), each only when the user may see it.
- [M] `alarmDefinitions` carry `requireReasonOnClose`, `requireCommentOnClose`, `autoClose`,
  `assignableToAdmins`, `relatedCameraList`, `relatedMap`, `sourceList`. `alarmCloseReasons` has
  `data.enabled` and the list. [M] With `requireReasonOnClose` true and reasons switched off Milestone
  closes without a reason (202): the product asks for a reason only when the definition wants one
  **and** reasons are on, and for a comment when the definition wants one.

#### 6.16.2 History, changing an alarm, accept and give back, who it may be assigned to

- [M] `GET alarms/<id>/history`: oldest first, each with `time`, `modifiedBy`
  (`"<user> ([basic]\<user>)"`, of a Windows user `"<user> (<domain>\<user>)"`, null for the system), `modifiedFields` (`state`, `priority`,
  `assignedTo.displayName`, `reasonForClosing`) and `comment`. A comment alone is an entry with empty
  `modifiedFields`.
- [M] **A change is one `PATCH alarms/<id>` that carries every key**: `state` and `priority` (ids),
  `comment`, `assignedTo.displayName`, `reasonForClosing` (null where nothing is said). Only
  `{"state":…}` is refused with 400 and a validation answer `{"errors":{"<field>":["…"]}}` (said by
  `error_text` as "field: sentence"). It answers 202 in about 34 ms and the list shows the change at
  once; the unchanged priority sent along records no change. Assigning writes `assignedTo.displayName`
  as sent; the product sends Milestone's own form (`assignee`, as in `modifiedBy`). [M] An empty string unassigns
  (`assignedTo` reads null at once); **the history then has an entry without `modifiedFields`**, so it does not say so, and
  the product does not guess it. [M] Another `priority` id is taken the same way, the list shows it at once and the history has
  `priority.level`. [D] any text is taken as a person. The PATCH is sent once, never retried (`change_once`). No deletion.
- **The definition of an alarm in the list**: `data.rules[0].id` ([M], 2026 R2, in the list; [U] that the reading of the
  changes carries `data` too). The service hands it to the page as `definition`, with no read per alarm.
- **Accept and give back** (`act`, 2.5): one `PATCH` with state and assignee together, the alarm read alone before and
  after it. [M] 2026 R2 (26.2), 2026-12-23, on a test alarm through the product: Milestone takes both of one body (one
  history entry "State: In progress, Assigned to: …"); a `state` goes back to New (level 1) with the assignee emptied (the
  history says "State: New" and nothing of the assignee); **the alarm read alone lags behind the PATCH**: read at once it
  was still as before, as changed after about 40 ms for an accept and after up to about a second for a give back, so the
  service reads again every 150 ms, twelve times at most, before it says that something did not take. An action sent
  within that time after another one can meet the old state. [U] how the Management Client or Smart
  Client writes `assignedTo` (`mine` compares it with Milestone's form of the user, case ignored). What did not take is sent
  once more, only when the alarm shows nobody changed that part meanwhile.
- **Who an alarm may be assigned to** (`api\assignees.rs`). [D] The list "Assigned to" of the Smart Client holds the users of
  the roles that may see the alarm and the item it came from (Milestone's staff in its developer forum: no interface hands out
  the list itself), administrators only where the definition has `assignableToAdmins`. [M] `GET alarms/<id>/authorizedRoles`
  answers `{"data":{"canRead":["roles/<id>"]}}` in about 10 ms, also to a user who is no administrator and may see the alarm
  (403 for one they may not see). So the product asks it with the user's own login, takes the members of these roles (basic and Windows users;
  a Windows group is left out, nobody says who is in it) from the service account's reading, and leaves every administrator
  out where the definition does not allow them or is not known. For several alarms: who may see all. `act` checks the person
  against that list for each alarm; free text is refused; oneself always goes.

#### 6.16.3 Rights of non-administrators, new roles, `Bulk`, making test alarms

- [M] **What a user who is no administrator needs to see an alarm**: View of the Alarms area, View of its definition **and** Read
  of the item it came from (a role with the first two saw none of the alarms of a user-defined event, with Read of User-defined
  Events all of them, about a second later). The other way is slow: with that right taken away again the alarm was still listed
  18 minutes later, also for a user made anew in the role; the page says the rule under an empty list.
- [M] **The alarm service learns of a new role late**: the user of a throwaway role with every right of the Alarms area read the
  alarms at once, but every change was 403 with an empty body (last seen 16 minutes after the role was made) and
  `authorizedRoles` did not name the role, also for an alarm raised after it. 25 minutes after it was made the role was named,
  and the same changes (comment, assign to somebody else and to nobody, priority) went through, with nothing else changed.
  [U] what sets that time (compare a new user-defined event, 6.17).
- [U] Which right a change needs. [D] Manage (`GENERIC_WRITE` of the Alarms area); but with it taken away again changes
  were still taken 64 s later, by the same lateness or because another right of the area is enough.
- [M] A user whose roles lack the Alarms area's Read gets **403 with an empty body** on the list, one
  alarm and its history (measured with a throwaway role and user, made and removed through the
  product). The page says "Milestone does not allow you to see alarms." (one alarm: "… this alarm.").
  [U] what a system without the Alarm Manager answers; the product takes 404 for it ("Milestone does not
  offer alarms here: …").
- [D] `PATCH alarms/Bulk` changes alarms chosen by filters (source, state), not by ids: not used.
  [D] `alarmSessions` and the events socket are not used.
- [M] The toast of a new alarm came 4 s after a test alarm raised as below; it is also tested with a
  stand-in.
- **Making alarms for a test** [M] (2026 R2, on throwaway "commander-test" objects; never through the
  product): `POST userDefinedEvents {"name":…}` → 201; its `?tasks` has no trigger. An alarm definition
  for it needs `eventTypeGroup` `5946b6fa-44d9-4f4c-82bb-46a17b924265` ("External Events"),
  `eventType` `0fcb1955-0e80-4fd4-a78a-db47ee89700c` ([U] both seen on the test system, assumed product
  constants) and `sourceList` `[{"type":"userDefinedEvents","id":…}]`; the groups of an alarm
  definition are the options of `alarmDefinitions/<id>?definitions`, not `eventTypeGroups` (that id:
  400 "EventTypeGroup not valid"); `POST alarmDefinitions` → 201. 
  `POST events {"type":"<user-defined event id>"}` (no source) triggers an event (202), but a newly made user-defined event is refused with
  400 "Unknown source…" for a while (6.17). `POST alarms` with `name`, `message`, `source`, `priority`,
  `tag`, `data{description, references:["cameras/<id>"], rules:[{id,type:"alarmDefinitions"}]}` → 202,
  New at once, linked to that definition by `rules[0].id` (its cameras are not checked).

### 6.17 Rules and events

Config REST, with the signed-in user's own login. Namespaces of the rights (`catalog.rs`): rules
`c24c91a7-7d89-459b-b78e-c4548c74640d`, alarm definitions `9807ca8a-46c2-45ed-9446-6423dae2cd88`,
user-defined events `d4ff31cd-d9ac-46df-8e92-5b545d191baf`; `may` of `/api/session` has `rules`,
`alarmDefinitions`, `userEvents` (their `GENERIC_WRITE`) and `trigger` (TRIGGER of user-defined
events). [U] what each right lets a user who is not an administrator do: measured as an administrator
only.

#### 6.17.1 Templates, look-aheads and the keys of a rule

**Templates and look-aheads.**

- [M] `POST <kind>?definitions` with what is known so far answers 400 "Bad request: parameters missing"
  with `params` (what it asks, with defaults) and `definitions`, and makes nothing, as long as something
  is missing. **With everything it asks it makes the item** (a look-ahead is a POST; section 7, rule
  11). An empty text counts as missing.
- [M] Kinds: `rules`, `alarmDefinitions`, `userDefinedEvents`, `timeProfiles`,
  `mailNotificationProfiles` (`notificationProfiles` is 404), `analyticsEvents`, `genericEvents`.
- [M] A rule look-ahead `{name, startRuleType: "Event", startEventGroup}` answers the events of that
  group as the options of `startEventType` and makes nothing. Plug-in actions are named
  "<plug-in>: <action>" for some plug-ins (Commend) and without a prefix for others.

**Rules** [M] unless said:

- A rule look-ahead without a name asks only name and description, so one always carries a name. Then,
  one at a time: `startRuleType` (`Event`, `TimeInterval`, `RecurringTime`); for an event
  `startEventGroup` (DevicePredefined, DeviceConfigurable, HardwarePredefined, RecordingServers,
  PredefinedEvents, GenericEvents, UserDefinedEvents, Analytics Events, plug-in groups by GUID, …),
  `startEventType`, `startEventSources` (a `pathList`; the source of a user-defined event is
  `{"type":"externals","id":"e8bd6cee-1119-4296-ba91-e3803e2c591e"}`, "external", the same in every rule
  of the test system, [U] assumed a product constant); then all conditions at once (booleans `always`,
  `withinTimeProfile`, `outsideTimeProfile`, `timeOfDayBetween`, `daysOfWeek`, `withinWindow` (event
  rules only), `failoverActive`, `failoverInactive`; a true one asks its keys
  `<condition>.TimeProfile`, `.StartTime` / `.EndTime`, `.Days`, `.Window`); then `startActions` (a
  `separator` of 32 to 36 choices, plug-in ones as `MIPAction:<id>`); then the keys of each action
  `start.<Action>.<Param>` (`SetBookmark`: Header, Description, TimeBefore 10, TimeAfter 30, DeviceIds;
  `CreateLogEntry`: Text); then `stopRuleType` (event rule: None, Event, Timer; interval rule: None,
  TimeInterval).
- [M] 2026-12-31: the `startActions` of a look-ahead (start: a user-defined event) are 36, and "Play audio <message> on
  <devices> with <priority>" and "Send notification to <profile>" of the Management Client are not among them, although the
  system has a notification profile. The page lists what the look-ahead offers, so it has neither. **A rule with these two
  actions is not in `GET rules` and `GET rules?disabled` at all**: one the owner made in the Management Client (both actions,
  switched on) was missing from both lists, read with an administrator's login, and nothing else said so. The product cannot
  see or count such rules. Of the 20 rules the Management Client showed that day, REST listed 16; among the four missing is
  Milestone's own "Default Play Audio on Request Rule", so Play audio alone hides a rule. Two of the missing have Send notification
  as their only action (and an event that was deleted, which does not hide a rule: listed rules have such events too), so that
  action alone hides one as well. Every missing rule has an action the look-ahead does not offer, and no listed rule has one.
  [U] why Milestone leaves them out, and whether other actions do the same.
- A recurring rule asks `schedule.Frequency` (Daily, Weekly, Monthly, MonthlyRelative), then
  `schedule.Frequency.<F>.Every` (int, default null), Weekly `.Days` (Sunday…Saturday, a `separator`),
  Monthly `.Day`, MonthlyRelative `.Day` (a weekday, Day, WeekDay, WeekendDay) and `.Offset`
  (First…Last); then `schedule.DailyFrequency` (Once: `.Once.StartTime`; Recurring: `.Recurring.Every`,
  `.StartTime`, `.EndTime`); then only `withinTimeProfile` and `outsideTimeProfile` as conditions. A
  time "07:00" is stored "07:00:00".
- A stored rule carries every key above, the conditions that are off with their keys too
  (`timeOfDayBetween.StartTime` "08:00:00"), and `stopActions`, `stop.<Action>.<Param>`, `timerTime`
  (Timer) or `stopEvent…` (Event). The default rules name "the device of the event" as a camera with the
  zero GUID.
- `POST rules` with a whole rule answers 201 `{"result":{"id"}}`. `PATCH` of name, description,
  `enabled` or the whole conditions block works. **A `PATCH` cannot add an action with devices that the
  rule does not have**: 404 "Element group not found"; the product offers to make the rule anew (409
  `replace`; a new id, after a question).

#### 6.17.2 Rules: partial writes, the unreadable rule, unknown events and links ([M] unless said)

- **A `PATCH` of a part of a rule's structure made every reading of the rules fail** (section 7, rule
  11); the SOAP `RemoveRule` removed it. So the product never sends a stop type in a look-ahead, sends a
  structure only whole and checked (`checked_rule`), and reads the rule back after each write
  (`read_back`): "Parameter name: source" then is an ERROR line, the Activity entry "Rule unreadable at
  Milestone", the id in `rules.unreadable` and, for administrators, "Remove the unreadable rule". Once
  one rule is unreadable **every** reading of the rules fails, whichever rule is asked for, so only a
  rule that was readable right before this service wrote it is named; the button is offered, and
  `remove-unreadable` accepts, only those. The SOAP requests of `RemoveRule` take the slots and pass the
  breaker like every request; afterwards `rules?disabled` is read, and the rule is forgotten only once
  the rules can be read again (still unreadable: another rule is the cause, and the rule stays named).
  **One exception to "administrators only"**: when Milestone takes a look-ahead as a whole rule and that
  rule cannot be read, `undo_look_ahead` removes it through SOAP `RemoveRule` for whoever asked, with
  their own login, naming only the id Milestone has just answered for that user's own look-ahead.
- [M] 2026 R2, 2026-12-18, through the import on throwaway rules made switched off and deleted: a camera of the zero id as the
  source of the start event is refused at the `POST` (400 "Error when calling AddRule: Invalid event source: 00000000-…"), nothing
  made; as a camera of an action (`start.StartRecording.DeviceIds`) it is taken and stored as sent, as Milestone's default rules
  write "the device of the event". So the import never puts the zero id in place of an id a system lacks.
- [M] A rule made in the Management Client can be stored with `startEventGroup` `""`, a
  `startEventType` that neither `eventTypes` nor any `eventTypeGroups/<id>/eventTypes` lists
  (`GET eventTypes/<id>` 404), and `startEventSources` `[{"type":"unknown","id":…}]` (the id other
  rules name as `externals`); its stop part was stored whole. The look-ahead of such a rule asks only
  `name`, `description`, `startRuleType`, `startEventGroup`, with no `errorText`.
  `GET /api/rules/{id}` hands the whole stored item over (`data` drops only `relations`) with `events`:
  the event of start and stop, by id in small letters, when the definitions offer no option for it:
  its `displayName` by `GET eventTypes/<id>`, else "Unknown event" (`{"<id>": "<name>" | "Unknown event"}`); `names` has "Unknown source" for a
  link of the type `unknown` (not when another link names the same id as something else: [M] a
  rule stored that way named the id of "All cameras" as `unknown`, and the page names the built-in
  ids, "All cameras" and "external", itself, before any name the service gives, `nameOf`). [M] 2026 R2:
  such `unknown` sources are plug-in kinds or items: the rules "Cert 15 / 30 / 90 Days" of the plug-in
  "Certificate Watchdog" name its kind (`mipKinds/<id>` 200) or its item (`mipItems/<id>` 200), so
  `plugin_things` names them; their events (ids next to the plug-in's own) are in neither `eventTypes`, any
  `eventTypeGroups/<id>/eventTypes`, nor `GET eventTypes/<id>` (404): Milestone's REST does not list the
  events of that plug-in, and the product cannot name them ("Unknown event", tip "Milestone does not list
  the events of the plug-in “…”, so it cannot name this one."). An event with an `external` source that no
  list names (a user-defined event deleted, most likely) is "Unknown event" with "Milestone lists no event
  of this id: it was deleted, or it belongs to a plug-in that does not offer its events." The names
  are read with the service account (5.2) and kept 5 minutes, a 404 too (`event_name`; its line is DEBUG,
  `Milestone::look_up`); another failure is not kept. [M] `GET eventTypes` lists every other event
  type of the rules of the test system (516 types, about 400 KB, 0.1 to 0.3 s); it is read once and
  kept 5 minutes, read with the service account (`event_types`), and `event_name` takes a name from it first.
- **What no longer exists** is a link of the type `unknown` that is neither a built-in id (`BUILT_IN`) nor a plug-in
  kind or item (`unknown_links`; a deleted device, preset, patrolling or time profile comes back so). A save of a rule
  (`PUT` with `{rule}`, `replace`) leaves it out of every list; a single link to it, or event sources with nothing left,
  refuses the save. Every other `unknown` link is written as stored and checked as one of the first kind its definition
  names. Nothing is taken for gone while the plug-in items cannot be read. What is gone is what the page was told has no name
  (`names_and_why`). Only the save of an administrator removes: to anybody else what they may not see reads the same, so
  their save is refused with a sentence. Create, copy and import remove nothing. [U]
  whether Milestone takes a kept `unknown` link in a write or a look-ahead; [U] a plug-in that was uninstalled while its
  rules stayed reads like a deleted item, so its sources would be removed.

#### 6.17.3 Rules: the list, export and import ([M] unless said)

- `GET /api/rules` (the list) hands every rule over as stored (without `relations` and keys named
  like a secret) with `names` (one `names_and_why` over the links of all rules), `events` (the start and
  stop event types of all rules from the kept `eventTypes`; one it does not list is "Unknown event",
  never asked by itself) and `why` (by id: why Milestone cannot name it; `GET /api/rules/{id}` and both
  alarm definition routes answer it too). Milestone's own "All cameras", "All microphones", "All speakers" and "All metadata"
  groups are in none of its lists and are named by the service (`all_group_name`). An id is said to be gone only when the list that would name it
  was read whole ("Milestone has no camera of this id: it was deleted, or you may not see it."), never
  for a reading that failed. Measured through the product on 2026 R2 (20 rules): 7 Milestone readings the
  first time (`rules?disabled`, four device group trees, `cameras?disabled`, `eventTypes`), 6 while
  the event types are kept; 0.6 s. A list that cannot be read answers `error` (and `unreadable`).
- **A file of rules** (owner's decisions 2026-12-18, GitHub issue 15; built against stand-ins only):
  - `GET /api/rules/export?ids=` (comma between, at most 500; none: all) answers
    `{"openxclient": "rules", "version": 2, "rules": [...], "names": {"<id>": {"kind": "<link type>", "name": "…"}}, "events":
    {"<id>": "<name>"}}`, each rule as the list hands it over, as "rules <date>.json". `names` holds what the rules link to, by id in
    small letters, as `names_and_why` names it for the list (what has no name is left out); `events` the names of the start and stop
    events from the kept `eventTypes`. A file of version 1 (no names) is read too. The main use (owner, 2026-12-18): rules exported
    on one system and imported on another, with other cameras, inputs, events and time profiles.
  - `POST /api/rules/import` takes such a file (at most 200 rules; another shape is 400 as a whole). Of each rule only its start
    and stop are taken, as a copy takes them of a stored rule (`values_of`: the keys of a condition that is off are left); its id,
    switch, Milestone's bookkeeping and keys named like a secret are not sent. A rule whose id is a rule of this system replaces
    it; one without an id, or with an id this system does not have, is new; an id twice in one file is refused the second time. A
    rule stored without an event group (6.17: of the Management Client or a plug-in) is refused, "Milestone stores this rule without
    an event group and does not take it back in that form."; one whose event this system does not offer, "This system has no event
    “<name of the file>”." (`NO_START_EVENT`; the event of a rule is no link and is not replaced). The rest is checked by
    `checked_rule`, whose refusals name a key in words (`key_words`: "The event group must be one of its choices."). What a rule
    links to that Milestone does not have (by `names_why_and_lists` over all links of the file, with the user's own login: deleted,
    of another system, or not to be seen by this user) is lacking, but what the stored rule it replaces names already is kept (a
    rule that already names a deleted item comes back as it was). `map` (`{"<id of the file>": "<id here>"}`) names what takes the
    place of a lacking thing: it must be an item of the same kind in the lists read for the file (a patrolling profile or monitor
    read by its id, Milestone's own "All …" groups for a kind of group), else 400 "What takes the place of the camera “<name>” is
    not a camera of this system."; an entry for what nothing lacks is ignored. Only link values are replaced (a link, a list of
    links: sources, action parameters, time profiles of conditions); **an unknown id is never replaced by the zero id**, which
    means "the device of the event" in an action. A rule that still lacks something is not written: "Nothing of this system was
    chosen for the camera “<name>”." Nothing is written for a refused rule.
  - With `?look` it answers what would become of each (`new`, `replaces` with `was`, `unchanged`: the same and off, `needs` with
    `missing`: checked, but lacking what `map` does not replace, `refused` with `said`) and `missing`, each lacking thing of a `needs`
    rule once (`{id, kind, what, name, said, rules, places, suggested, suggestedName}`: `name` from the file's `names`, `rules` by
    their place in the file, `places` the keys, `suggested` the one item of that kind here whose name equals it, case aside, when
    there is exactly one), and writes nothing. The page sends only the rules ticked, so a rule not chosen is not written and gets no
    Activity entry. Without, it checks the whole file again and then writes one rule after the other, never two writes
    at once, through the paths of the other routes, **every rule switched off**: new by `make` (made held back, switched off, given
    its own conditions); a replaced rule that is on is first switched off (`PATCH {"enabled": false}`, read back) so that its new
    shape is never live, then written whole (`patch_whole`); where Milestone does not take that in place (the 409 `replace` of the
    change route), it is made anew switched off (`make_anew`) and the old one deleted. Outcomes `created`, `changed`, `made anew`,
    `unchanged`, `refused`, `failed` (with the sentence and `made` as the routes give them), `not done`. A rule Milestone then
    cannot read stops the import (the rest `not done`), as does the stop of the service; what was written stays.
  - [U] the whole of it against Milestone: a file exported from one system and imported into another, and how many look-aheads a
    file of 200 rules costs a busy management server.

#### 6.17.4 Rule actions: stop actions, devices, video wall, Matrix ([M] unless said)

- Stop actions: a look-ahead with any start action and a stop action named the stop action's
  parameters for every stop action Milestone offers (no tie to the start action was seen); the 18
  built-in ones are kept in `rule_stops.json`. [U] whether a stop action that does not belong to the
  start (StopRecording without StartRecording) is refused when the rule is written.
- [M] 2026-12-16, through the product, 18 rules on an own user-defined event nobody triggers, each made switched
  off, read back with every value as sent and deleted: `StartRecording` (delay −3; stop by timer and by event),
  `PtzMoveToDefault`, `SetDeviceOutputState` (On, stop Off), `StartSetFramerate`, `StartSetRecordingFramerate`,
  `StartFeed`, `StartRecordAllFrames`, `PausePatrolling` (stop `ResumePatrolling`), `RetrieveEdgeStorage`,
  `VideoWallSetToPreset`, `VideoWallRemoveCameras`, `SendSNMPTrap`, `StartPluginOnDevices` (stop
  `StopPluginOnDevices`), and plug-in actions with an item, one of them as stop action too. They were not run.
  `PtzMoveToPreset` was written the same way with an own preset. `StartPatrolling` with an own profile (`DeviceId`,
  `PatrollingSchemaId`, `Priority` 10; stop `StopPatrolling` after 30 s) was read back as sent, and the picker lists the profiles of
  the camera. [U] never written: `TriggerEventOnRemoteSite` (nothing to name at hand),
  `DeviceChangeSettings` (`Settings`) and `RetrieveEdgeStorageTimeOrMetadata` (`StartTime`, `EndTime`): texts whose
  form the definitions do not say.
- [M] 2026-12-17: the look-ahead with `VideoWallSetToCameras`, `VideoWallSetToText`, `ActivateArchiving`, `SetMatrixView` asks
  `start.VideoWallSetTo….{VideoWallId (path videoWalls), MonitorId (path monitors), LayoutId (path layouts), Position (int 0 to
  998)}`, with `DeviceIds` (cameras, camera groups) or `Text`; `start.ActivateArchiving.ArchiveIds` (pathList archiveStorages);
  `start.SetMatrixView.{Header, Description, MatrixId (pathList matrix), DeviceIds}`. `GET layouts` and `GET archiveStorages`
  answer 400 and name the prefix they need (`layoutGroups/<id>/layouts`, `recordingServers/<id>/archiveStorages`, which itself
  answers 400 "Invalid archive storage folder path"); `layoutGroups?includeChildren=layouts(id,name)` names every layout in one
  request (4 groups, 44 layouts), `storages/<id>/archiveStorages` the archives of a storage (the list of a server's storages leaves them out, with
  `includeChildren=archiveStorages` too; one storage read with it names them); `GET
  matrix` answers a list (empty on the test system); `GET monitors/<id>` one monitor. So the picker lists layouts under their
  group and archives under "<recording server> › <storage>" (`nested`; its 1 + servers + storages readings kept a minute per
  login), and a monitor is named by its id. A rule with
  `VideoWallSetToCameras` and `VideoWallSetToText` (the video wall, monitor and layout of the test system) was made switched off
  through the product, read back with its names and deleted; `rules?disabled` answered 200 afterwards. The picker listed the
  archive of a throwaway storage made and removed through the product. [U] a rule with `ActivateArchiving` and `SetMatrixView`
  written (no Matrix recipient at hand; that list is tested with a stand-in).

#### 6.17.5 Rules: plug-in actions and items, sources of an event, made switched off ([M] unless said)

- **Plug-in actions** (`MIPAction:<id>`, `MIPAction2:<id>`): the 11 of the test system were offered at
  start and stop alike, with the same parameters and definitions (`start.<a>.Delay` / `stop.<a>.Delay`,
  `.Items`, `.Items2`). So the product offers as stop actions the plug-in actions the start offers, with
  the keys of a look-ahead of the start with that action (`plugin_stop`; still no stop in it). [M] a
  rule with a plug-in stop action was written and read back (above). Most
  of their `Items` are `pathList`s of `mipItems` / `mipKinds`, and nothing says of which kind: the picker
  lists every plug-in item under "<plug-in> › <kind>" (and every kind under its plug-in); an existing value
  passes the check (a link of an allowed kind). [M] An item of a kind the action does not take is refused at the `POST`,
  nothing made: 400 "… Object with id … does not match allowed item types of parameter Items2".
- **The sources of an event** [M] 2026 R2: `GET eventTypes` (604 types on the test system; `GET eventTypes/<id>` answers the
  same object) gives each with `generatorType` (seen: DriverDevice, Recorder, DriverHardware, Hardware, Server,
  SystemDashboard, System, Device, MIP, External, RecorderPlugin, MIPDevice), `generatorName` (a plug-in's name for its
  events), `generatorGroupName` / `generatorGroupId` (the look-ahead's `startEventGroup`), `sourceArray` (the kinds of source
  as words: Camera, CameraGroup, RecordingServer, Hardware, System, Microphone, MicrophoneGroup, Speaker, SpeakerGroup,
  Metadata, MetadataGroup, InputEvent, InputEventGroup, Output, OutputGroup, MIPItem, UserDefinedEvent) and
  `sourceFilterArray`. For a plug-in event (`generatorType` "MIP", 24 there) `sourceArray` is `["MIPItem"]` and
  `sourceFilterArray` holds the id of the plug-in kind (`mipKinds/<id>`) whose items can be the source, then an empty
  string. The rule look-ahead says only `type: ["mipItems","mipKinds"]` for the same event, so `rules/draft` adds `kinds`
  to `definitions.startEventSources` from the kept event types (`event_kinds`, also asked for the event that ends a rule)
  and the picker keeps to them (4.5). The service refuses no other source: [U] whether Milestone refuses a rule whose
  source is an item of another kind, whether `sourceFilterArray` can hold several kinds, and what it holds for events
  that are not a plug-in's.
- **Plug-in items and kinds** [M] 2026 R2: `GET mipItems` (no kind) lists the items of every kind (84 on the
  test system, 123 KB, 0.2 to 0.4 s; `?disabled` answered the same; each with `Id`, `Name`, `displayName`,
  `FQID.Kind`, plug-in fields and an encrypted `Payload`), `GET mipKinds` every kind (123, 14 ms; `name`,
  `pluginName`), `GET mipItems/<id>` and `GET mipKinds/<id>` one (about 8 ms; 404 "MIPItem not found" for an
  id that is gone). `mipKinds/<kind>/mipItems` per kind (123 readings, 82 items) is not needed.
  `plugin_things` reads the two lists with the user's own login and keeps ids and names only (5 minutes, and
  forgotten at a configuration change, 6.18), never the payload. Items not found anywhere on the test system:
  a plug-in action's item (rules "New Rule 001 / 002"), sources of alarm definitions of the group "External
  Events" ("Single Req 200", "High temp"; the same id as the event of the rule "10 sec record": a deleted
  user-defined event) and a related camera of "Input message 1" stored as `mipItems`: deleted things.
- `StartPluginOnDevices` / `StopPluginOnDevices`: the table names `PluginIds` as a `separator`
  **without choices** (it would take any text). So the product takes the plug-ins only from the
  look-ahead of the start with the same action as start action (or its counterpart):
  `start.<action>.PluginIds` and its options (`plugin_choices`); none offered is a refusal, and so is a
  start `PluginIds` without options. [U] whether Milestone gives options there on a system with such
  plug-ins.
- **Made switched off** (owner's rule: off means never live): `POST` with `failoverActive` and
  `failoverInactive` true and the other conditions false (for a recurring rule `withinTimeProfile` and
  `outsideTimeProfile` true with the same time profile), then `PATCH {"enabled":false}`, then `PATCH`
  of its own conditions; a time profile left by the last step reads `""`. Measured through the wizard:
  one Activity entry, three INFO lines, the rule read back off with its own conditions.
- [U] whether the Management Client shows rules made this way exactly as its own (not at hand).
  Written to the test system: `CreateLogEntry` (also through the wizard) and `SetBookmark` (a rule with
  it made, 201, and its header changed, 200). The other actions: above.

#### 6.17.6 Alarm definitions

**Alarm definitions** [M]:

- `GET /api/alarmdefs` (the list) hands every definition over as stored (without `relations` and
  keys named like a secret), its lists in their real kinds and no time profile (`""`) where it names
  the zero id, with `names` by id in small letters: what the lists name (the five kinds of
  `items_known`, read once for kinds and names, then `names_of` for the other kinds), the priorities
  (the alarm book's `alarmPriorities` and the template's options), the event groups (the options of
  `eventTypeGroup` of the template, one look-ahead without a name, kept 5 minutes) and the events
  (the kept `eventTypes`; [M] the event of "External Events", `0fcb1955-…`, is not in it, so the
  events of a group with such an event are one look-ahead with that group, kept 5 minutes, one that
  failed not asked again for a minute, at most 8 groups, each counted as an "alarm definition choice"
  of the user (2.5); one in neither is "Unknown event"). These shared readings go out with the
  service account (5.2); should Milestone make an item of one of these look-aheads, it is deleted
  with the service account too and written to Activity under the user who asked (4.4). Measured through the product on 2026 R2 (16
  definitions): 9 readings the first time besides the four of the alarm book (service account, kept
  5 minutes, shared with alarms), 7 while kept; 0.2 s. Plug-in sources (`mipItems` of no known kind)
  are named by `plugin_things` ("ControlDesk118 - ID5TD - 118", a Commend subscriber), on the list and
  the page alike; an event its group does not offer is named by the kept `eventTypes`, else "Unknown event"
  with why.
- [M] 2026 R2: `category` is the zero id on every definition of the test system (no category: "None");
  "MSCP QR Code" and "Bar code detected" (plug-in definitions) store `eventTypeGroup` as the zero id and
  `eventType` `""`: no event, their sources a plug-in item ("my access") or all `mipItems` (`{type}` without
  id, "All plug-in items"). The page shows "None" for the event and the sources read only.
- `POST alarmDefinitions?definitions {}`: the event groups (`eventTypeGroup`, 14 on the test system);
  with a group the events of it ("Triggering event type is out of range" while none is chosen); with a
  group and an event the kinds of source ("Sources is out of range": External: inputEvents,
  userDefinedEvents, genericEvents; Device Events: cameras; …), all with `allowAllItems`. Once
  `eventType` is set its options are empty in later answers.
- The template has no `enabled`, `requireReasonOnClose`, `requireCommentOnClose`: a new definition has
  `enabled` true and `requireReasonOnClose` true; the product writes them with a `PATCH` after the
  `POST` when they differ (4.4). `relatedMap` "" is not among its own options.
- `POST` answers 201. **Read back, the lists name user-defined events, inputs, outputs, generic and
  analytics events as `mipItems`**, and every `PATCH` is refused ("Sources is out of range", "Enabling
  events is out of range") until every list that holds a `mipItems` is sent with the real kind; then a
  single key changes. The product sends all lists, in their real kind, with every change.
- `managementTimeoutTime` is not kept without events after the time limit (reads 00:01:00); with them
  any `hh:mm:ss` was taken. The product offers the Management Client's choices, 30 s to 24 h
  (`TIME_LIMITS`; [U] that list is from the Management Client as remembered, not read from Milestone).
- The owner is stored as written; the product writes `"<user> ([basic]\<user>)"` for a basic user and
  `"<name> (<account>)"` for a Windows user (the form Milestone writes into the history of an alarm, 6.16).
- `requireCommentOnClose` true without `requireReasonOnClose` answers 400 "Require comment on close is
  out of range".
- `enableRule` has the options `0` "Always", `1` "TimeProfile", `2` "EventTriggered" (identifiers, not
  words: the product shows "Always", "Time profile", "Event triggered"). Other identifiers seen as
  `displayName`: configurable device events ("TemperatureDifference", "EarlyFireDetection") and built-in
  user-defined events of a rule ("RequestPlayAudio"): taken apart into words.
- A copy asks for its name. The "Instructions" of the Management Client are the `description` of a definition ([C] 2026 R2,
  2026-12-31: the Management Client shows Enable, Name and Instructions and no description); the product calls them so. The
  dialog of an alarm shows the alarm's `data.description` as "Instructions" when it is filled ([U] that Milestone copies the
  definition's text there for every kind of alarm).

#### 6.17.7 User-defined events, notification profiles, analytics and generic events

**User-defined events** [M]: `POST events {"type":"<id>"}` without a source triggers one (202). A new
event is refused with 400 "Unknown source…" for a long time: one made through REST was still refused 72
minutes after it was made (another after 25 minutes), while one made through the product on 2026-12-16 was taken 51 s
after it was made; [U] when the event service learns of it (perhaps when its configuration is read again). The Management Client refuses the same event meanwhile ("The management server is adding the event to the event server database. Please try again in a few minutes", seen 2026 R2), so the wait is Milestone's own. The product says "Milestone is still adding this event to its event server. Try again in a few minutes."
Built-in ones (`subtype` other than `UserDefined`, such as `RequestPlayAudioMessage`) are listed and can
be triggered, not changed or deleted.

**The other kinds** [M]: notification profiles (subject, message, recipients, images, AVI; sending
is Milestone's, the product sends nothing, no test e-mail), analytics events (name, description, a
read-only list of source kinds), generic events (`dataSource` an enum of
`genericEventDataSources/<id>` that the template leaves empty, `expression`, `expressionType` "0" Search
/ "1" Match / "2" Regular expression, `priority`; alarm definitions name a generic event by its
`shadowId`). **2026 R2 refuses every expression with the types Search and Match** ("Expression is out of
range"); a regular expression is taken.

#### 6.17.8 Time profiles

**Time profiles** [M] (2026 R2, measured on a throwaway profile; the raw answers were kept in the
working notes of the change):

- Name, description and `timeProfileType` (`Calendar` or `Sunclock`, chosen at creation, `canSet:false`
  after). A Sunclock profile also has `sunclockGPSCoordinate` (text, "0 0"), `sunclockSunRise` and
  `sunclockSunSet` (int) and `sunclockTimeZone` (an enum of Windows zone ids), all `canSet:true`: the
  page's sheet edits them like any property ([M] each change was taken alone and read back, negative minutes too; a
  coordinate that is none is refused: 400 "invalid GPS parsing of gpsCoordinateDisplayName"). `?resources` is empty; no child route exists.
- A Calendar profile carries its calendar **on the item**, and leaves a key out while it is empty:
  `timeProfileAppointmentRoot` (single appointments: `displayName`, `allDayEvent`,
  `originalStartDateTime`, `startDateTime`, `endDateTime`, `subject`; **no id**) and
  `timeProfileAppointmentRecur` (series: `appointmentRootId`, `startDateTime` / `endDateTime` of the
  first day it was made for, `subject`, an English `recurrenceDescription` in the server's date format
  that the product does not show, and the 14 pattern keys of the OpenAPI text).
- **Times are the management server's wall clock**: a time sent with an offset (`+01:00`, `Z`) is turned
  into it, one without is taken as it is, and every time reads back without an offset. The product
  sends and shows them without one (`wall` in the page).
- `?tasks` offers `AddAppointment`, `RemoveAppointment`, `AddRecurringAppointment`,
  `RemoveRecurringAppointment`. All answer **200 at once with `state` "Success" and no task record**.
- **A body that lacks keys is not refused**: `AddAppointment {"subject":…}` made an appointment from
  now to now, `AddRecurringAppointment {"subject":…}` a daily series from now (days 31, limit by date,
  start = end = now). So the product always sends every key, checked (`api\timeprofiles.rs`). A series
  whose `recurrenceRangeEndDate` lies before its start is refused (400 "RangeStartTime is after
  RangeEndTime", with `params` of every key) **also with `NoLimit`**: the product sends the first day
  as the last one then. Weekly Explicit with a day mask, Monthly Calculated (last Sunday, every 2 months,
  6 times), Yearly Explicit (1 May) and Daily until a date (22:00 for 8 hours) were each taken as sent.
  An all-day appointment is stored as sent: from midnight to the midnight after its last day.
- **Removing**: the selection is offered only by the remove task's template:
  `POST timeProfiles/<id>?task=RemoveAppointment&definitions {"itemSelection":""}` answers 400 "Invalid
  selection" with `definitions.itemSelection.options` (without `&definitions`: the same 400 without
  options); nothing is removed. An appointment's value is "<.NET ticks of its start>-<place from 1>",
  renumbered after a remove; a series' value is its `appointmentRootId`, which **Milestone makes anew at
  every save of the profile** (any add or remove). So the service reads the profile and the template
  right before a remove and takes the option of the entry with the values the page showed, whatever
  the order of the options: for an appointment its subject, its place and the ticks of its stored
  `startDateTime` (wall clock) must all match the option (`ticks_of`; 409 when none does, as when it
  is gone). Remove with a valid selection: 200 at once.
- A `PATCH` of the whole `timeProfileAppointmentRoot` list (every entry with its four settable keys, one
  subject changed) was taken in place (200; the list, the other profiles and `rules?disabled` read
  fine afterwards). The product does not use it: a change is an add and then a remove, and nothing at all when
  the old entry is gone by then.
- Deleting a profile that has appointments: 200. Exceptions of one occurrence of a series
  (`AddRecurringVariance`) exist in the SOAP Configuration API only and are not built.

### 6.18 The events socket (XRules, XVideo-Wall)

`wss://vms.example/api/ws/events/v1` of the management server, with an OAuth token in the `Authorization` header
(`events.rs`, `wall.rs`). Nothing is written to Milestone: a session and a subscription store nothing.

- [M] Commands are JSON `{command, commandId, …}`; every answer carries the same `commandId` and an HTTP-like
  `status`. `startSession {sessionId: "", eventId: ""}` answers 201 with a new `sessionId` and
  `inactiveTimeoutSeconds` 30; with the id of a session gone for less than that and the id of the last event seen it
  answers 200 and sends what was missed (measured through the product: a break of 4 s, `resumed=true`).
  `addSubscription {filters: [{modifier: "include", resourceTypes: ["*"], sourceIds: ["*"], eventTypes: [<ids>]}]}`
  answers a `subscriptionId`; `removeSubscription {subscriptionId}`. After taking a session up the service subscribes anew and
  removes the subscription of before ([M] it keeps it: the removal is taken, and events then come once). Events come as
  `{"events": [{specversion, type, source, id, time, …}]}`; the service compares `type` and the id in `source` in
  small letters.
- [M] **Configuration changes** (2026-12-16, through the product): the event type "System configuration
  changed" (`06c5010d-11f2-4d70-bd79-4cec3a20d589`, generator "Server", in `eventTypes`) came on the socket about
  1 s after a user-defined event "commander-test-config" was made (`POST /api/events/userevents`) and again after
  it was deleted, with `source` `sites/<site id>` and `data` `{"RelatedItem": {"RelatedItemRestResource":
  "userDefinedEvents/<id>", "Name": "commander-test-config"}, "Action": "created"}` (deleted: `"Name": ""`,
  `"Action": "deleted"`). The event read 404 afterwards. `eventTypes: ["*"]` in a subscription is taken too (every
  event: motion and recording events of the cameras came). [U] whether every kind of change is announced (plug-in
  items, event types of a new driver or plug-in, a rename): only make and delete of a user-defined event were
  measured; `changes.rs` forgets everything at any such event, and time stays the safety net (2.6).
- [M] **Views and their folders are not announced** (2026-12-20, 2026 R2): on a socket subscribed to every event type
  nothing came for a folder and a view made, renamed and deleted through the product, while a user-defined event made and
  deleted on the same socket came within 2 s. Nor did the count of changes move for a folder made and renamed in Smart Client.
  So the Viewing mode reads its tree again by itself (4.5.7).
- [M] 2026-12-16, through the product, a throwaway user-defined event triggered five times by its Trigger route:
  each came on the socket with `type` the event's id and `source` `userDefinedEvents/<the event's id>` (not
  `externals`, as a rule names its source), 6 to 8 ms after the event's own `time`, and before the trigger route had
  answered (that took 18 to 31 ms). The event was deleted through the product afterwards and reads 404.
- While a page wants the feed of XRules the subscription is `eventTypes: ["*"]`.
- [M] 2026 R2, 2026-12-28: what a rule of XRules does with the **service account** is taken by Milestone: a bookmark
  made with the token of the service's `Login` was there and was deleted through the product, a user-defined event
  was triggered, and an output was activated and deactivated (each run as one action of a rule that was off, by an
  administrator of the service account's role). The service account needs those rights in its role.
- The listener's events are matched by the event type and sources of the rules' "Event" nodes: no source, or `externals`, is any
  source; a kind without an id is all of that kind; the built-in "All cameras" groups and device groups (resolved to
  their members every 5 minutes; a reading that fails keeps those of before and is tried again after 30 s) count for their devices. [U] the `source` of other kinds of events (device
  events are expected as `cameras/<id>`, as the stand-in of the tests has them).

### 6.19 Smart Map (`api\smartmap.rs`; measured with `tools\probe-smartmap.ps1`)

Read only, 2026 R2, 2026-12-18, one run of the probe as an administrator by the contributor of pull request 16, on their system.

- [M] **Where a device stands is on the device**: a camera has `gisPoint`, `icon`, `coverageDirection`, `coverageDepth` and
  `coverageFieldOfView`. `gisPoint` is read as `POINT (<longitude> <latitude> 0)`, with a third number (`gis_point` takes it).
  Written as `POINT (<longitude> <latitude>)` by a save of a geographic map: taken, and read back as written (2026-12-19).
  A few dozen of several hundred cameras had a position; no input, output or microphone had one.
  [M] A microphone, a speaker, an input and an output take and keep `gisPoint` the same way, `POINT EMPTY` takes it away (2026-12-20).
- [M] **`coverageDirection` and `coverageFieldOfView` are not degrees**: values between −1 and 1 were read, `coverageDepth`
  a few hundred. [C] They are fractions of a whole turn and the depth is metres: another map of the site draws the same
  cameras with those values times 360 as degrees and the depth as metres. [M] Written through `PUT cameras/<id>` and read back
  as written (2026-12-20): direction −1, −0.25, 0.25, 0.75 and 1, field of view 0.1 to 1, depth 1 to 50 with fractions; 0 in
  all three is a camera without a cone. The allow-list of `CAMERA` takes −1 to 1 and 0 to 1; [U] what Milestone does with more.
- [M] `toolOptions` is a list of seven groups (recording server, server log, privacy, mail server, network ranges, AVI generation,
  bookmarks): **no Smart Map setting** is among them.
- [M] `gisMapLocations` (the Smart Map's saved locations): `name`, `scale` (a number, thousands to tens of thousands seen), `color` (`#AARRGGBB`),
  `positionX` (longitude), `positionY` (latitude); no parts (`?resources` empty), `?definitions` answers the plain list.
  [M] `POST`, `PATCH` of some of them and `DELETE` work, places and scale are read back as written; one that is gone is answered
  with **400 `ItemNotFound`**, not 404 (2026-12-20). [D] `scale`: 2 million show about 300 km, 2000 a city block. So it is taken as
  a scale 1 : N; our zoom is `log2(295828763.8 / scale)` (512 pixel tiles, 96 dpi, at the equator). [U] how near Smart Client's
  own picture comes to it, at other latitudes above all.
- [M] **The background is a setting of the Smart Client profile**, section `clientProfileGisMap` ("Smart map"), every value with
  a `…Locked` bool beside it, all `canSet:true`: `gisMapOpenStreetMapGeographicLayer` (enum `Available` / `Unavailable`),
  `gisMapOpenStreetMapAlternativeServer` (string, the tile server: an `https://…/` address), `gisMapCreateLayerLocation`
  (`Yes` / `No`), `gisMapCacheCleanUp` (`Never`, `OnScClose` "On exit", `OnScClose_IfFileNotUsed` "When not used for 30 days"),
  and the strings `gisMapBingMapKey`, `gisMapGoogleMapClientId`, `gisMapGoogleMapPrivateKey`, `gisMapGoogleMapSigningSecret`
  (secrets: never handed to a page). The profiles read were all alike. **Milestone Map Service has no key in the profile.**
  A profile carries all eleven sections inline (`clientProfileGeneral`, …, `clientProfileGisMap`, `clientProfileViewLayouts`);
  the list is about 230 KB with a custom logo in base64. `clientProfileSetup` (it seems) has `mapEditMaps` and `mapEditGisMap`
  (enum `Available` / `Unavailable`): whether the Smart Client may edit maps.
- [C] The tile server is a plain XYZ one: the site's server answered `<address>/0/0/0.png` and `<address>/14/…/….png` with
  PNG tiles, so the Smart Client asks `<address>{z}/{x}/{y}.png`. [U] whether Milestone writes the address in another form
  elsewhere ("{z}" templates).
- [D] A user in several roles gets the Smart Client profile with the **highest priority** (Milestone's documentation, Smart
  Client profiles). Nothing here needs it: an administrator sees the servers of all profiles and chooses.
- There is **one** Smart Map a system: a place is a property of the camera, the saved locations are the same for everybody.
- [D] Without an address, or with one that is not valid, OpenStreetMap is not offered in Smart Client.
- [C] `coverageDirection` is a compass bearing (clockwise from north) in turns, as the cones of our maps. A value
  beyond one turn is taken as degrees (`degrees`), as no such value was seen. [U] what a negative field of view means: its size is taken.
- [M] No plug-in kind of a map (`mipKinds`) holds items: [U] where custom overlays (images, shapefiles, CAD) are kept.
- [M] 2026 R2, one view read: **a Smart Map cell of a view** is `VideoOS.RemoteClient.Plugin.GisMap.GisMapViewItem, VideoOS.RemoteClient.Plugin.GisMap`,
  `displayname="GisMapViewItem"`, with no `iteminfo` and two properties, `HomeLocationId` (all zeros where none was chosen) and `MapId`.
  Any type that names `GisMap` is taken ([U] a plug-in cell with an inner `GisMap…` type): `viewing.rs` `is_smart_map` marks it `map`, and
  the page draws it from `GET viewing/smartmap` (`smartmap.rs` `view_cell`): the enabled cameras the user's own login may see with a
  place and their cone, and the locations as saved positions, over the active tile server of our maps (not that of the user's Smart
  Client profile). The cell's settings in the item (where it starts, which layers) are not read.
- [M] 2026 R1 (26.1) and 2026 R2, one view read each: **a hotspot cell** is `VideoOS.RemoteClient.Plugin.Hotspot.HotspotViewItem, VideoOS.RemoteClient.Plugin.Hotspot`
  (a small s), `displayname="HotspotViewItem"`, with the `iteminfo` of a camera item whose `cameraid` and `livestreamid` are all zeros
  and whose `lastknowncameradisplayname` is empty, and empty `properties`. `is_hotspot` takes any type that names Hotspot, in any case,
  and marks it `hotspot`. A view gets one written that way (`hotspot_item`, a cell asked as `{"hotspot": true}`; in the page a right
  click on an empty cell of a view the user may change, or a right click or H on a cell of the layout of a new view); a right click
  on a hotspot or a Smart Map cell takes it out (the cell is written empty). [U] whether the Smart Client takes a hotspot we wrote as its own.
  As in the Smart Client, the page shows in it the camera of the cell last clicked in the same view (a click without a drag, not on a
  tool and not while the camera is steered, or H on the cell; the grid is built again at the click, a steered camera stays steered;
  in Archive the recordings are opened anew at their time), or pressed on the view's Smart Map
  or on a map of ours in a cell (`chosen` of `mapShown`; no large picture opens then, and the picture over a camera that is rested on is a fifth smaller, `cardSize`);
  a tool of the cell empties it; that is never written into the view, and is kept per view while the Viewing mode is (`hotOf`: over a
  save and a change of tab). Several cameras dropped at once pass over a hotspot. The map of a Smart Map cell is kept when the grid is built again.
- [D] The pages about the "OpenStreetMap server" of a Smart Client profile name no sign-in, so the address the product gives
  for it carries a key (5.3). [M] 2026-12-29, Smart Client on the
  computer of the service: it takes `https://<host>:<port>/<path with a key>/` and draws the map from it. A certificate the
  computer does not trust: every tile is a red cross with "An error occurred while sending the request.", and `ClientLog.txt`
  says "OpenStreetMap drawing exception." with the same words and no more; once trusted, and after a new start, it works.
  [U] What it shows for a 404, and how long it keeps tiles.

### 6.20 MIP messaging: who is connected (`services\mip`, `mip.rs`)

- Measured with MIP SDK 26.2.1 (`MilestoneSystems.VideoOS.Platform.SDK`) against 2026 R2, in a process of its own (2.10).
- [M] Login with an access token of the identity server that somebody else asked for: `ManualMipTokenCache`, `Environment.AddServerOAuth`,
  `Login`. [D] It cannot renew the token: `UpdateAccessToken` before it ends. [M] With tokens handed over in time the list was read every
  minute for 75 minutes, past the end of the first one, without a fault, by one process whose memory stayed at 62 to 78 MB. [U] what the message channel does when a new one is late.
- [M] `Login(uri, masterOnly)` is marked obsolete; the newer one names an integration, which we do not want to register.
- [M] The Event Server answers `WhoAreOnlineRequest` in 9 to 14 ms with every client that uses MIP messaging: name with address in
  brackets (`name  (address)`, two spaces), the endpoint (not used), and `ServerId.ServerType`: `SmartClient`, `Administration` (Management Client),
  `Standalone` (programs with the MIP SDK, Milestone's own services too), `Service` (the Event Server itself), `ManagementServer` [D].
- [M] The address is the one the client came from, on one's own network often a link-local IPv6 one. The IPv4 address is asked of Windows
  (reverse lookup, then the addresses of that name; `Addresses.cs`, 2 s for all, kept 10 minutes); none found: the IPv6 one is shown.
- [M] Smart Client and Management Client are in it. [U] whether a Smart Client without any plug-in that uses messaging is
  (Milestone's forum, 2017: only once a plug-in does).
- [M] Who signed in with such a token has the name "Unknown OAuth user", ourselves too.
- [M] `EndPointTableChangedIndication` comes at once when somebody connects. Who leaves **stays in the list** for a while: a small
  program of ours for more than 110 s, after a clean end as after a crash ([U] for how long). [M] Closed by hand (to 5 s), a
  Smart Client was gone after about 4 s, a Management Client after about 80 s; the list was read ahead of its minute then, so the
  indication comes for who leaves too.
- Our own program is always in the list: an answer without any entry is a fault, not "nobody".
- [D] The WebSocket Messages API (`/api/ws/messages/v1`) carries topics of one's own only and has no such list.
- [M] Of the 180 files of the library 21 are used for who is connected (10 MB); `services\mip\files.txt`. [U] the library under the service's virtual account.
- **The export library** (`MilestoneSystems.VideoOS.Platform.SDK` 26.2.1, `DBExporter`), all [M] against 2026 R2: it works
  with a user's OAuth token; plain and with `SignExport`, AES-256 password, `PreventReExport`, `IncludeBookmarks`; 30 s of one
  camera took about 2 s, six cameras at once 3.8 s. The process takes about 74 MB after its sign-in and about 360 MB while it
  writes. A camera without recordings in the span is left out in silence when another has some; when none has:
  `NoVideoInTimeSpanMIPException`. Without `avcodec-62.dll` or `IMV1.dll` it says "Recorder offline". With them 37 files and
  129 MB are shipped, about 40 MB of an installer of about 57 MB. [M] through the product (a dev instance run by hand): three cameras asked, the one with recordings exported, signed and with a password; a masked camera with the Player: a ZIP of 988 files and 436 MB, sent in 18 s, unpacked without a fault. [U] the export under the service's virtual account, a long
  span, and what the role's time limits for playback do to it.

End of the guide.
