use super::*;
use crate::connectors::{Connector, Email, Kind, Mqtt};
use crate::models::{Assistant, ConnectionSettings, TileServer, UserGroup};
use crate::store::KeyChange;
use crate::xhttp::Secret;

const PASSWORD: &str = "a long password";
const ITERATIONS: u32 = 100_000;

fn folder(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("oxc-backup-{name}-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&path).unwrap();
    path
}

/// A service of its own: its connection, and a port set in the page.
fn service(data: &Path, password: &str, port: &str) -> Store {
    let store = Store::open(&data.join(DB)).unwrap();
    store.save_connection(&ConnectionSettings { server_url: "https://vms.example".into(), username: "svc".into(), password: Some(password.into()), ..Default::default() }).unwrap();
    store.set_setting("port", port);
    store
}

struct Ids {
    tile: Uuid,
    assistant: Uuid,
}

/// Something in every table that comes back, and every kind of secret.
fn fill(store: &Store) -> Ids {
    store.try_save_group(&mut UserGroup { name: "Night".into(), ..Default::default() }).unwrap();
    for table in ["work_schedules", "points", "walls", "dashboards", "alarm_views", "overlays", "maps", "open_tasks", "xrule_log"] {
        match table {
            "open_tasks" => store.task_opened("t-1", "Adding the hardware", "https://vms.example", "anna", "x"),
            "xrule_log" => store.run_sql("INSERT INTO xrule_log(time, rule, name, test, outcome, detail) VALUES(1, 'r', 'n', 0, 'ok', '{}')"),
            _ => store.run_sql(&format!("INSERT INTO {table}(id, json) VALUES('{}', '{{\"name\":\"one\"}}')", Uuid::new_v4())),
        }
    }
    store.run_sql("INSERT INTO map_pictures(id, mime, data) VALUES('p', 'image/png', x'89504e47')");
    store.try_add_sound(&crate::xsounds::Sound { id: Uuid::new_v4(), name: "Bell".into(), bytes: 4, modified: Utc::now() }, &[1, 0, 2, 0]).unwrap();
    let mut tile = TileServer { name: "Tiles".into(), ..Default::default() };
    store.try_change_tile_servers(None, &mut [(&mut tile, KeyChange::Set("Tile-Key-1".into()))]).unwrap();
    let mut assistant = Assistant { name: "Model".into(), ..Default::default() };
    store.try_save_assistant(&mut assistant, KeyChange::Set("Assistant-Key-2".into())).unwrap();
    let mut secret = Secret { value: "Mqtt-Pw-3".into(), ..Default::default() };
    secret.seal().unwrap();
    let mqtt = Mqtt { host: "vms.example".into(), port: 1883, user: "device".into(), secret, ..Default::default() };
    store.try_save_connector(&Connector { id: Uuid::new_v4(), name: "Broker".into(), enabled: true, modified: Utc::now(), kind: Kind::Mqtt(Box::new(mqtt)) }).unwrap();
    let mut secret = Secret { value: "Mail-Pw-6".into(), ..Default::default() };
    secret.seal().unwrap();
    let mail = Email { host: "vms.example".into(), port: 587, user: "device".into(), secret, from: "openxclient@vms.example".into(), per_hour: 60, ..Default::default() };
    store.try_save_connector(&Connector { id: Uuid::new_v4(), name: "Mail".into(), enabled: true, modified: Utc::now(), kind: Kind::Email(Box::new(mail)) }).unwrap();
    let mut secret = Secret { value: "Opc-Pw-7".into(), ..Default::default() };
    secret.seal().unwrap();
    let server = crate::connectors::OpcUa { address: "opc.tcp://vms.example:4840".into(), user: "device".into(), secret, ..Default::default() };
    store.try_save_connector(&Connector { id: Uuid::new_v4(), name: "Server".into(), enabled: true, modified: Utc::now(), kind: Kind::OpcUa(Box::new(server)) }).unwrap();
    let mut secret = Secret { value: "Community-8".into(), ..Default::default() };
    secret.seal().unwrap();
    let device = crate::connectors::Snmp { host: "vms.example".into(), port: 161, secret, ..Default::default() };
    store.try_save_connector(&Connector { id: Uuid::new_v4(), name: "Switch".into(), enabled: true, modified: Utc::now(), kind: Kind::Snmp(Box::new(device)) }).unwrap();
    let mut rule: crate::xrules::Rule = serde_json::from_value(serde_json::json!({ "name": "R", "enabled": true, "nodes": [
        { "id": "a", "x": 0, "y": 0, "kind": "hook", "auth": "basic", "user": "device", "secret": { "value": "Hook-Pw-4" } },
        { "id": "b", "x": 0, "y": 0, "kind": "http", "method": "POST", "url": "https://vms.example/a", "auth": "bearer", "secret": { "value": "Http-Token-5" } } ], "wires": [] })).unwrap();
    rule.seal_secrets().unwrap();
    store.try_save_xrule(&rule).unwrap();
    store.set_setting("shiftLocked", "[\"a\",\"b\"]");
    store.set_setting("statistics", "{\"on\":true}");
    store.audit("anna", "Group created", "Night", true);
    Ids { tile: tile.id, assistant: assistant.id }
}

fn wanted() -> Wanted {
    Wanted { password: Zeroizing::new(PASSWORD.into()), tiles: false, by: "anna".into(), site: None }
}

fn backup(store: &Store, data: &Path) -> PathBuf {
    let to = data.join("made.oxcbackup");
    make(store, data, &wanted(), ITERATIONS, &to, &Progress::default()).unwrap();
    to
}

fn staged(store: &Store, data: &Path, file: &Path) -> Staged {
    check(store, data, file, "made.oxcbackup", PASSWORD, None, &Progress::default()).unwrap()
}

fn rows(store: &Store) -> Vec<(&'static str, u64)> {
    TABLES.iter().filter(|(_, policy)| *policy == Policy::Back).map(|(table, _)| (*table, store.rows(table))).collect()
}

fn secrets_of(store: &Store, ids: &Ids) -> Vec<String> {
    let mut all = vec![store.tile_key(ids.tile).unwrap(), store.assistant_key(ids.assistant).unwrap()];
    for connector in store.connectors() {
        match connector.kind {
            Kind::Mqtt(m) => all.push(m.secret.open().unwrap()),
            Kind::Email(e) => all.push(e.secret.open().unwrap()),
            Kind::OpcUa(o) => all.push(o.secret.open().unwrap()),
            Kind::Snmp(s) => all.push(s.secret.open().unwrap()),
            Kind::Modbus { .. } => {}
        }
    }
    for node in store.xrules().into_iter().flat_map(|r| r.nodes) {
        match node.kind {
            crate::xrules::Kind::Hook(hook) => all.push(hook.secret.open().unwrap()),
            crate::xrules::Kind::Http(request) => all.push(request.secret.open().unwrap()),
            _ => {}
        }
    }
    all
}

const SECRETS: [&str; 8] = ["Tile-Key-1", "Assistant-Key-2", "Mqtt-Pw-3", "Mail-Pw-6", "Opc-Pw-7", "Community-8", "Hook-Pw-4", "Http-Token-5"];

fn holds(bytes: &[u8], text: &str) -> bool {
    bytes.windows(text.len()).any(|w| w == text.as_bytes())
}

#[test]
fn every_table_of_a_new_database_is_listed_with_what_happens_to_it() {
    let data = folder("tables");
    drop(Store::open(&data.join(DB)).unwrap());
    let db = Connection::open(data.join(DB)).unwrap();
    let mut q = db.prepare("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'").unwrap();
    let names: Vec<String> = q.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    assert!(!names.is_empty());
    for name in names.iter().filter(|n| *n != "settings") {
        assert!(TABLES.iter().any(|(table, _)| table == name), "the table {name} is not in TABLES: decide what a backup does with it");
    }
}

#[test]
fn a_backup_restored_on_another_computer_brings_everything_and_seals_the_secrets_anew() {
    let (first, second) = (folder("from"), folder("to"));
    let store = service(&first, "Service-Pw-9911", "6001");
    let ids = fill(&store);
    let file = backup(&store, &first);
    // Neither the backup nor the snapshot holds the service account's password, or any sealed secret.
    let snapshot_path = first.join("snapshot.db");
    let taken = snapshot(&store, &snapshot_path).unwrap();
    let bytes = std::fs::read(&snapshot_path).unwrap();
    let sealed = |key: &str| store.setting(key).unwrap();
    let connection: Value = serde_json::from_str(&sealed("connection")).unwrap();
    for text in [connection["password"].as_str().unwrap().to_string(), sealed(&format!("tilekey:{}", ids.tile)), "Service-Pw-9911".to_string()] {
        assert!(!holds(&bytes, &text) && !holds(&std::fs::read(&file).unwrap(), &text), "{text}");
    }
    assert_eq!((taken.secrets.len(), taken.missing), (SECRETS.len(), 0));
    assert!(SECRETS.iter().all(|s| !holds(&std::fs::read(&file).unwrap(), s)), "the file is encrypted");
    let before = rows(&store);

    let other = service(&second, "Other-Pw-7722", "7001");
    other.audit("bob", "Signed in", "new computer", true);
    let found = staged(&other, &second, &file);
    assert_eq!((found.same, found.same_server, found.locked, found.secrets_missing), (false, true, 2, 0));
    assert_eq!(found.counts.get("groups"), Some(&1));
    confirm(&second, &found, false, "anna").unwrap();
    assert!(waiting(&second));
    drop(other);
    let done = finish_restore(&second).unwrap().unwrap();
    assert!(done.ok && done.who == "anna", "{}", done.said);
    assert!(!second.join(RESTORE).exists() && second.join(BEFORE).is_file());

    let restored = Store::open(&second.join(DB)).unwrap();
    assert_eq!(rows(&restored), before);
    assert_eq!(restored.rows("open_tasks"), 1);
    assert_eq!(restored.rows("xrule_log"), 0);
    assert_eq!(restored.sounds().iter().map(|s| restored.sound_audio(s.id)).collect::<Vec<_>>(), [Some(("Bell".to_string(), vec![1, 0, 2, 0]))]);
    assert_eq!(secrets_of(&restored, &ids), SECRETS);
    assert_eq!(restored.connection().unwrap().password.as_deref(), Some("Other-Pw-7722"));
    assert_eq!(restored.setting("port").as_deref(), Some("7001"));
    assert_eq!(restored.setting("shiftLocked").as_deref(), Some("[\"a\",\"b\"]"));
    assert!(restored.xrules().iter().all(|r| !r.enabled) && restored.connectors().iter().all(|c| !c.enabled), "the old computer may still run them");
    let activity: Vec<String> = restored.audit_since("2000").into_iter().map(|a| a.action).collect();
    assert_eq!(activity, ["Signed in"], "Activity is a log: the current one stays, and that of the backup is not in it");
    assert_eq!(restored.setting("restoredFrom"), store.setting("vmsInstanceId"));
    // The same file again is one of this installation now.
    assert!(staged(&restored, &second, &file).same);
}

#[test]
fn a_restore_on_the_same_installation_keeps_the_current_locks_and_activity() {
    let data = folder("same");
    let store = service(&data, "Service-Pw-9911", "6001");
    fill(&store);
    let file = backup(&store, &data);
    store.set_setting("shiftLocked", "[\"now\"]");
    store.set_setting("report", "{\"folder\":\"D:\\\\Reports\"}");
    store.audit("anna", "After the backup", "x", true);
    store.try_delete_group(store.groups()[0].id).unwrap();
    let found = staged(&store, &data, &file);
    assert_eq!((found.same, found.locked), (true, 0));
    confirm(&data, &found, false, "anna").unwrap();
    drop(store);
    assert!(finish_restore(&data).unwrap().unwrap().ok);
    let store = Store::open(&data.join(DB)).unwrap();
    assert_eq!(store.groups().len(), 1, "the deleted group is back");
    assert_eq!(store.setting("shiftLocked").as_deref(), Some("[\"now\"]"));
    assert!(store.audit_since("2000").iter().any(|a| a.action == "After the backup"));
    assert!(store.xrules().iter().all(|r| r.enabled));
    assert!(store.setting("report").unwrap().contains("D:\\\\Reports"), "the folder of the reports is this computer's");
    assert_eq!(store.setting("restoredFrom"), None);
}

#[test]
fn a_restore_that_was_cut_off_at_any_step_ends_with_a_whole_database() {
    for step in ["not begun", "merged", "current aside", "in place", "nothing left", "unreadable"] {
        let data = folder("cut");
        let store = service(&data, "Service-Pw-9911", "6001");
        fill(&store);
        let file = backup(&store, &data);
        store.try_delete_group(store.groups()[0].id).unwrap();
        confirm(&data, &staged(&store, &data, &file), false, "anna").unwrap();
        drop(store);
        let (current, before, new) = (data.join(DB), data.join(BEFORE), data.join(RESTORE).join("staged").join(DB));
        let ready: Ready = serde_json::from_slice(&std::fs::read(data.join(RESTORE).join(READY)).unwrap()).unwrap();
        let aside = |current: &Path| {
            fold(current).unwrap();
            std::fs::rename(current, &before).unwrap();
            drop_side_files(current);
        };
        match step {
            "not begun" => {}
            "merged" => merge(&new, Some(&current), &ready).unwrap(),
            "current aside" => {
                merge(&new, Some(&current), &ready).unwrap();
                aside(&current);
            }
            "in place" => {
                merge(&new, Some(&current), &ready).unwrap();
                aside(&current);
                std::fs::rename(&new, &current).unwrap();
            }
            "nothing left" => {
                aside(&current);
                std::fs::remove_file(&new).unwrap();
            }
            _ => std::fs::write(&new, "no database").unwrap(),
        }
        let done = finish_restore(&data).unwrap().unwrap();
        let restored = !matches!(step, "nothing left" | "unreadable");
        assert_eq!(done.ok, restored, "{step}: {}", done.said);
        assert!(!waiting(&data) && current.is_file(), "{step}");
        assert_eq!(Store::open(&current).unwrap().groups().len(), usize::from(restored), "{step}");
        assert!(finish_restore(&data).unwrap().is_none(), "{step}");
    }
}

/// A file another program has open and lets nobody touch, as a virus scanner does.
fn held(path: &Path) -> File {
    use std::os::windows::fs::OpenOptionsExt;
    File::options().read(true).share_mode(0).open(path).unwrap()
}

#[test]
fn a_start_that_cannot_put_the_earlier_database_back_ends_and_the_next_one_does_it() {
    let data = folder("held");
    let store = service(&data, "Service-Pw-9911", "6001");
    fill(&store);
    let file = backup(&store, &data);
    confirm(&data, &staged(&store, &data, &file), false, "anna").unwrap();
    drop(store);
    let (current, before) = (data.join(DB), data.join(BEFORE));
    fold(&current).unwrap();
    std::fs::rename(&current, &before).unwrap();
    drop_side_files(&current);
    std::fs::remove_file(data.join(RESTORE).join("staged").join(DB)).unwrap();
    let scanner = held(&before);
    assert!(finish_restore(&data).is_err() && waiting(&data) && before.is_file(), "no start with an empty database, and nothing forgotten");
    drop(scanner);
    assert!(!finish_restore(&data).unwrap().unwrap().ok);
    assert_eq!(Store::open(&current).unwrap().groups().len(), 1);
    // A note that cannot be read now is no "nothing to do".
    let note = data.join(RESTORE).join(READY);
    std::fs::create_dir_all(data.join(RESTORE)).unwrap();
    std::fs::write(&note, "{}").unwrap();
    let scanner = held(&note);
    assert!(finish_restore(&data).is_err());
    drop(scanner);
}

#[test]
fn a_restore_that_fails_at_the_map_leaves_the_earlier_model_and_database() {
    let data = folder("model");
    let (model, map) = (data.join("objecttools").join(file::MODEL), data.join("tiles").join(file::MAP));
    for (path, text) in [(&model, "model then"), (&map, "map then")] {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let store = service(&data, "Service-Pw-9911", "6001");
    fill(&store);
    let file = data.join("made.oxcbackup");
    make(&store, &data, &Wanted { tiles: true, ..wanted() }, ITERATIONS, &file, &Progress::default()).unwrap();
    std::fs::write(&model, "model now").unwrap();
    store.try_delete_group(store.groups()[0].id).unwrap();
    confirm(&data, &staged(&store, &data, &file), false, "anna").unwrap();
    drop(store);
    let scanner = held(&map);
    let done = finish_restore(&data).unwrap().unwrap();
    drop(scanner);
    assert!(!done.ok && done.said.contains(file::MAP), "{}", done.said);
    assert_eq!(std::fs::read_to_string(&model).unwrap(), "model now");
    assert_eq!(std::fs::read_to_string(&map).unwrap(), "map then");
    let store = Store::open(&data.join(DB)).unwrap();
    assert!(store.groups().is_empty());
    // And once nothing is in the way, both come.
    confirm(&data, &staged(&store, &data, &file), false, "anna").unwrap();
    drop(store);
    assert!(finish_restore(&data).unwrap().unwrap().ok);
    assert_eq!((std::fs::read_to_string(&model).unwrap().as_str(), beside(&model, ".before-restore").exists()), ("model then", false));
}

#[test]
fn a_row_the_service_could_not_read_does_not_keep_the_backup_from_being_restored() {
    let data = folder("row");
    let store = service(&data, "Service-Pw-9911", "6001");
    store.try_save_group(&mut UserGroup { name: "Night".into(), ..Default::default() }).unwrap();
    store.run_sql("INSERT INTO groups(id, json) VALUES('odd', '{no json')");
    let file = backup(&store, &data);
    confirm(&data, &staged(&store, &data, &file), false, "anna").unwrap();
    drop(store);
    assert!(finish_restore(&data).unwrap().unwrap().ok);
    assert_eq!(Store::open(&data.join(DB)).unwrap().rows("groups"), 1);
}

#[test]
fn a_wrong_password_or_a_newer_version_leaves_nothing_staged() {
    let data = folder("wrong");
    let store = service(&data, "Service-Pw-9911", "6001");
    let file = backup(&store, &data);
    let said = check(&store, &data, &file, "x", "not the password", None, &Progress::default()).err().unwrap();
    assert_eq!(said, file::WRONG);
    assert!(!data.join(RESTORE).join("staged").exists() && !data.join(RESTORE).join("from.db").exists());
    assert!(newer("999.0.0").unwrap_err().contains("newer version") && newer("0.1.0").is_ok());
}

#[test]
fn the_same_milestone_system_is_told_by_its_site_and_not_by_its_address() {
    let site = |id: &str| Site { id: id.into(), name: "North".into() };
    let of = |id: Option<&str>| Manifest { server: "https://localhost".into(), site: id.map(site), ..Default::default() };
    assert!(same_system(&of(Some("AB")), Some(&site("ab")), "https://vms.example"));
    assert!(!same_system(&of(Some("ab")), Some(&site("cd")), "https://localhost"), "localhost is another computer there");
    assert!(same_system(&of(None), Some(&site("ab")), "https://localhost/") && !same_system(&of(Some("ab")), None, "https://vms.example"));
}

#[test]
fn the_automatic_backup_is_due_once_a_day_after_its_time_and_again_an_hour_after_a_failure() {
    let at = |text: &str| DateTime::parse_from_rfc3339(text).unwrap().with_timezone(&Local);
    let now = at("2026-12-30T12:00:00+00:00");
    let time = (now - chrono::Duration::minutes(5)).format("%H:%M").to_string();
    let auto = Auto { on: true, time: time.clone(), ..Default::default() };
    let today = now.date_naive().to_string();
    assert!(auto_due(now, &auto, None));
    assert!(!auto_due(now, &Auto { on: false, time, ..Default::default() }, None));
    assert!(!auto_due(now - chrono::Duration::minutes(10), &auto, None), "before its time");
    assert!(!auto_due(now, &auto, Some(&Last { ok: true, day: today, at: now.to_rfc3339(), ..Default::default() })));
    let failed = |ago: i64| Last { ok: false, at: (now - chrono::Duration::minutes(ago)).to_rfc3339(), ..Default::default() };
    assert!(!auto_due(now, &auto, Some(&failed(30))) && auto_due(now, &auto, Some(&failed(61))));
    assert!(auto_due(now, &auto, Some(&failed(-30))), "a clock that was put back does not hold it up");
    // Late in the evening, by the clock of this computer.
    let on = |day: u32, hour: u32| chrono::TimeZone::with_ymd_and_hms(&Local, 2026, 12, day, hour, 30, 0).unwrap();
    let late = Auto { time: "23:00".into(), ..auto };
    let made = |day: &str| Last { ok: true, day: day.into(), at: on(1, 0).to_rfc3339(), ..Default::default() };
    assert!(!auto_due(on(30, 0), &late, None), "the first of all waits for its time");
    assert!(auto_due(on(30, 0), &late, Some(&made("2026-12-28"))), "what was missed before midnight is made up for");
    assert_eq!(due_day(on(30, 0), &late.time), "2026-12-29");
    assert!(!auto_due(on(30, 12), &late, Some(&made("2026-12-29"))) && auto_due(on(30, 23), &late, Some(&made("2026-12-29"))));
    assert!(!auto_due(on(30, 12), &late, Some(&made("2026-12-30"))), "its time was changed after today's was made");
}

#[test]
fn only_the_seven_newest_of_our_own_are_kept_and_nothing_else_is_touched() {
    let data = folder("keep");
    let prefix = own_prefix("abcdef12-0000-4000-8000-000000000000");
    let own: Vec<String> = (1..=9).map(|day| format!("{prefix}2026120{day}-020000{EXTENSION}")).collect();
    let foreign = [format!("{}20261201-020000{EXTENSION}", own_prefix("99999999-0000")), format!("OpenXClient-20261201-020000{EXTENSION}"), format!("{prefix}copy{EXTENSION}"), "holiday.jpg".to_string()];
    for name in own.iter().chain(&foreign).chain([&format!("{prefix}20261210-020000{EXTENSION}.part")]) {
        std::fs::write(data.join(name), "x").unwrap();
    }
    keep_newest(&data, &prefix);
    let mut left: Vec<String> = std::fs::read_dir(&data).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    left.sort();
    let mut expected: Vec<String> = own[2..].iter().chain(&foreign).cloned().collect();
    expected.sort();
    assert_eq!(left, expected);
}

#[test]
fn an_automatic_backup_is_made_into_its_folder_and_says_so() {
    let data = folder("auto");
    let store = service(&data, "Service-Pw-9911", "6001");
    let mut auto = Auto { on: true, time: "00:00".into(), ..Default::default() };
    auto.set_password(PASSWORD).unwrap();
    store.set_setting("backup", &serde_json::to_string(&auto).unwrap());
    run_auto(&store, &data, ITERATIONS, &Progress::default(), Local::now(), None);
    let files = list(&default_folder(&data));
    let last = Last::read(&store).unwrap();
    assert_eq!((files.len(), last.ok, last.said.as_str()), (1, true, ""));
    assert!(staged(&store, &data, &default_folder(&data).join(&files[0].name)).same);
    // A password this account cannot read: said once a day.
    auto.password = "u1:bm90IHNlYWxlZA==".into();
    store.set_setting("backup", &serde_json::to_string(&auto).unwrap());
    for _ in 0..2 {
        run_auto(&store, &data, ITERATIONS, &Progress::default(), Local::now(), None);
    }
    assert!(!Last::read(&store).unwrap().ok);
    assert_eq!(store.audit_page("Automatic backup failed", 0, 10).1, 1);
}

#[test]
fn a_restore_brings_the_forums_and_never_gives_an_id_of_theirs_again() {
    let (first, second) = (folder("ids-from"), folder("ids-to"));
    let store = service(&first, "Service-Pw-9911", "6001");
    let forum = Uuid::new_v4();
    let text = || crate::forums::Written { author: "S-A".into(), name: "a".into(), now: 1, doc: "[]".into(), plain: String::new(), links: vec![], pictures: vec![] };
    let start = |store: &Store| {
        let (thread, post, notes) = store.forum_start(forum, "T", &[], &text(), &[("S-B".into(), "mention")]).unwrap();
        [thread, post, notes[0].1]
    };
    assert_eq!(start(&store), [1, 1, 1]);
    // The highest ids go before the backup is made: no row of it says they were given.
    assert_eq!(start(&store), [2, 2, 2]);
    store.forum_delete_thread(2).unwrap();
    let file = backup(&store, &first);
    let other = service(&second, "Other-Pw-7722", "7001");
    let found = staged(&other, &second, &file);
    confirm(&second, &found, false, "anna").unwrap();
    drop(other);
    assert!(finish_restore(&second).unwrap().unwrap().ok);
    let restored = Store::open(&second.join(DB)).unwrap();
    assert_eq!(restored.forum_thread(1).map(|t| t.title).as_deref(), Some("T"));
    assert_eq!(start(&restored), [3, 3, 3]);

    // The same installation gave ids after the backup was made: they are not given again either.
    assert_eq!(start(&store), [3, 3, 3]);
    let found = staged(&store, &first, &file);
    assert!(found.same);
    confirm(&first, &found, false, "anna").unwrap();
    drop(store);
    assert!(finish_restore(&first).unwrap().unwrap().ok);
    let restored = Store::open(&first.join(DB)).unwrap();
    assert!(restored.forum_thread(3).is_none());
    assert_eq!(start(&restored), [4, 4, 4]);
}
