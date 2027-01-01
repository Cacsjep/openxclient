//! Roles: their members, the role editor (details, overall security, what a role may do on devices
//! and device groups), all with the login of who asks, so Milestone decides. Milestone's
//! permissions, how they are read and written and why the tasks are paced: AGENTS.md 6.5.

use std::collections::HashSet;

use super::*;

async fn find_role(app: &AppState, me: &Me, role_id: &str) -> Result<MilestoneRole, ApiError> {
    me.roles(app).await?.into_iter().find(|r| r.id.eq_ignore_ascii_case(role_id)).ok_or_else(|| not_found("The role"))
}

/// Users, roles and memberships as `GET /api/data` reads them, with the same rights: what Milestone does not
/// show who asks is empty here.
async fn shown_directory(app: &AppState, me: &Me) -> Result<(Vec<UserRef>, Vec<MilestoneRole>, Vec<RoleMembership>), ApiError> {
    Ok((as_far_as_shown(me.admin, me.users(app).await)?, as_far_as_shown(me.admin, me.roles(app).await)?, as_far_as_shown(me.admin, me.memberships(app).await)?))
}

/// The members of one role: for whom `GET /api/data` is too large.
pub(super) async fn role_members(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    let (users, roles, memberships) = shown_directory(&app, &me).await?;
    // By its id, or by its whole name when one role has it: a small model passes the name. It is only compared, never sent on.
    let asked = id.trim();
    let by_name = || {
        let mut named = roles.iter().filter(|r| r.name.to_lowercase() == asked.to_lowercase());
        named.next().filter(|_| named.next().is_none())
    };
    // Or the one role called nearly so: a name typed with a mistake (`find::near`).
    let nearly = || {
        let typed = asked.to_lowercase();
        let typed = find::tokens(&typed);
        let mut close: Vec<(usize, &_)> = roles.iter().filter_map(|r| Some((find::near(&r.name.to_lowercase(), &typed)?, r))).collect();
        close.sort_by_key(|c| c.0);
        match close.as_slice() {
            [one] => Some(one.1),
            [first, second, ..] if first.0 < second.0 => Some(first.1),
            _ => None,
        }
    };
    let role = roles.iter().find(|r| r.id.eq_ignore_ascii_case(asked)).or_else(by_name).or_else(nearly).ok_or_else(|| not_found("The role"))?;
    let in_it: HashSet<String> = memberships.into_iter().filter(|m| m.role_id.eq_ignore_ascii_case(&role.id)).map(|m| m.sid.to_uppercase()).collect();
    // The users come sorted by name.
    let members: Vec<Value> = users.into_iter().filter(|u| in_it.contains(&u.sid.to_uppercase())).map(|u| json!({ "sid": u.sid, "name": u.display_name, "account": u.account, "kind": u.kind })).collect();
    Ok(Json(json!({ "role": { "id": role.id, "name": role.name }, "count": members.len(), "members": members })))
}

/// The roles of one user. The SID is only compared, never sent to Milestone.
pub(super) async fn user_roles(State(app): State<App>, Extension(me): Extension<Me>, Path(sid): Path<String>) -> R {
    let (users, _, memberships) = shown_directory(&app, &me).await?;
    let user = users.into_iter().find(|u| u.sid.eq_ignore_ascii_case(&sid)).ok_or_else(|| not_found("The user"))?;
    let mut roles: Vec<RoleMembership> = memberships.into_iter().filter(|m| m.sid.eq_ignore_ascii_case(&user.sid)).collect();
    roles.sort_by_key(|m| m.role_name.to_lowercase());
    let roles: Vec<Value> = roles.into_iter().map(|m| json!({ "id": m.role_id, "name": m.role_name })).collect();
    Ok(Json(json!({ "user": { "sid": user.sid, "name": user.display_name }, "roles": roles })))
}

/// Adds users to a role in Milestone. They stay until someone takes them out.
pub(super) async fn add_role_members(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(req): Json<Sids>) -> R {
    let role_id = role_id(&id)?;
    short_enough(&req.sids, "users")?;
    let client = me.client.clone();
    let role = find_role(&app, &me, &role_id).await?;
    let present: Vec<String> = client.role_members(&role_id).await.map_err(gone("The role"))?.into_iter().map(|m| m.sid.to_uppercase()).collect();
    let names: HashMap<String, String> = me.users(&app).await?.into_iter().map(|u| (u.sid.to_uppercase(), u.display_name)).collect();
    let mut added = 0;
    let mut seen = vec![];
    for sid in req.sids.iter().map(|s| s.to_uppercase()) {
        if present.contains(&sid) || seen.contains(&sid) {
            continue;
        }
        if let Err(e) = client.add_role_member(&role_id, &sid).await {
            app.conn.invalidate(); // the ones added before this one are in the role
            let e = gone("The role or the user")(e);
            note_refused(&app, &who, "Added to role", &format!("{} → '{}'", names.get(&sid).unwrap_or(&sid), role.name), &e);
            return Err(e);
        }
        // A Windows account no role had is not among the users: Milestone names it once it is a member.
        let name = match names.get(&sid) {
            Some(name) => name.clone(),
            None => client.role_members(&role_id).await.ok().and_then(|all| all.into_iter().find(|m| m.sid.eq_ignore_ascii_case(&sid))).map(|m| m.display_name).filter(|n| !n.is_empty()).unwrap_or_else(|| sid.clone()),
        };
        app.store.audit(&who, "Added to role", &format!("{name} → '{}'", role.name), true);
        seen.push(sid);
        added += 1;
    }
    app.conn.invalidate();
    Ok(Json(json!({ "added": added })))
}

pub(super) async fn remove_role_member(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path((id, sid)): Path<(String, String)>) -> R {
    let role_id = role_id(&id)?;
    let client = me.client.clone();
    let role = find_role(&app, &me, &role_id).await?;
    if let Some(member) = client.role_members(&role_id).await.map_err(gone("The role"))?.into_iter().find(|m| m.sid.eq_ignore_ascii_case(&sid)) {
        // Without the rights of an administrator the service reads and writes only a part, and says nothing about the rest.
        if role.role_type != "UserDefined" && service_login(&app).await.is(&member.account, &member.sid) {
            let e = bad(format!("This is the login of the service itself. Outside the role '{}', OpenXClient could no longer work. Give the service another login under General first.", role.name));
            note_refused(&app, &who, "Removed from role", &format!("{} ← '{}'", member.display_name, role.name), &e);
            return Err(e);
        }
        let result = client.remove_role_member(&role_id, &member.id).await.map_err(gone("The role or the user"));
        note(&app, &who, "Removed from role", &format!("{} ← '{}'", member.display_name, role.name), &result);
        result?;
        app.conn.invalidate();
    }
    done()
}

// ---------- role editor

/// The areas of the overall security that the plug-ins of this Milestone brought, beside those of `catalog.rs`. Several plug-ins have an area "Jobs", so theirs are named with the plug-in.
async fn plugin_areas(client: &Milestone) -> Result<Vec<(String, String)>, MsError> {
    let (namespaces, kinds) = tokio::join!(client.security_namespaces(), client.mip_kinds());
    let namespaces = namespaces.or_else(|e| roleitems::nothing_of("securitynamespaces", e))?;
    let kinds = kinds.or_else(|e| roleitems::nothing_of("mipKinds", e))?;
    let mut all = vec![];
    for n in namespaces.iter().filter(|n| catalog::namespace_name(&n.id).is_none() && !n.name.is_empty()) {
        let plugin = kinds.iter().find(|k| k.id == n.id).map(|k| k.plugin.as_str()).filter(|p| !p.is_empty() && !p.eq_ignore_ascii_case(&n.name));
        all.push((n.id.clone(), plugin.map_or_else(|| n.name.clone(), |p| format!("{p}: {}", n.name))));
    }
    Ok(all)
}

async fn area_name(client: &Milestone, id: &str) -> Result<Option<String>, MsError> {
    Ok(match catalog::namespace_name(id) {
        Some(name) => Some(name.to_string()),
        None => plugin_areas(client).await?.into_iter().find(|a| a.0.eq_ignore_ascii_case(id)).map(|a| a.1),
    })
}

pub(super) async fn lookups(Extension(me): Extension<Me>) -> R {
    let client = me.client.clone();
    let (profiles, times) = tokio::join!(client.named("clientProfiles"), client.named("timeProfiles"));
    let mut all = catalog::lookups();
    // Without the areas of plug-ins the role editor still works, and says that they are missing.
    match plugin_areas(&client).await {
        Ok(more) => all["pluginAreas"] = json!(more.into_iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>()),
        Err(e) => {
            crate::warn!("role editor: the areas of the plug-ins could not be read {}", crate::log::kv("reason", &e.message));
            all["pluginAreasError"] = json!(said(&e));
        }
    }
    all["clientProfiles"] = json!(profiles?);
    all["timeProfiles"] = json!(times?);
    Ok(Json(all))
}

pub(super) async fn get_role(Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    let id = role_id(&id)?;
    Ok(Json(json!(me.client.role(&id).await.map_err(gone("The role"))?)))
}

/// A save of the tab General: the role as it is to be, and beside it as the page had read it.
#[derive(Deserialize)]
pub(super) struct RoleChange {
    #[serde(flatten)]
    wanted: RoleDetails,
    /// Without it (a page of before) the role is compared with what Milestone has now.
    read: Option<RoleDetails>,
}

/// What Activity says of a save of a role: each thing that is written, old to new; the profiles by their names.
async fn role_changes(client: &Milestone, write: &crate::milestone::RoleWrite, wanted: &RoleDetails, now: &RoleDetails) -> String {
    let word = |on: bool| if on { "on" } else { "off" };
    let mut said = vec![];
    for (key, label, was, is) in [("name", "name", &now.name, &wanted.name), ("description", "description", &now.description, &wanted.description)] {
        if write.patch.contains_key(key) {
            said.push(format!("{label}: {} -> {}", json!(crate::models::cut(was, 200)), json!(crate::models::cut(is, 200))));
        }
    }
    for (key, label, was, is) in [
        ("allowSmartClientLogOn", "sign-in with Smart Client", now.allow_smart_client_log_on, wanted.allow_smart_client_log_on),
        ("allowWebClientLogOn", "sign-in with Web Client", now.allow_web_client_log_on, wanted.allow_web_client_log_on),
        ("allowMobileClientLogOn", "sign-in with Mobile", now.allow_mobile_client_log_on, wanted.allow_mobile_client_log_on),
        ("dualAuthorizationRequired", "dual authorization", now.dual_authorization_required, wanted.dual_authorization_required),
        ("makeUsersAnonymousDuringPTZSession", "anonymous during PTZ sessions", now.make_users_anonymous_during_ptz_session, wanted.make_users_anonymous_during_ptz_session),
    ] {
        if write.patch.contains_key(key) {
            said.push(format!("{label}: {} -> {}", word(was), word(is)));
        }
    }
    let profiles = [(write.patch.contains_key("roleDefaultTimeProfile"), "default time profile", "timeProfiles", &now.default_time_profile_id, &wanted.default_time_profile_id), (write.log_on_time, "sign-in allowed during", "timeProfiles", &now.log_on_time_profile_id, &wanted.log_on_time_profile_id), (write.client_profile, "Smart Client profile", "clientProfiles", &now.client_profile_id, &wanted.client_profile_id)];
    for (_, label, resource, was, is) in profiles.into_iter().filter(|p| p.0) {
        let names = client.named(resource).await.unwrap_or_default();
        let name = |id: &str| if resource == "timeProfiles" && (id.is_empty() || [catalog::ALWAYS_TIME_PROFILE, catalog::NO_TIME_PROFILE].iter().any(|x| x.eq_ignore_ascii_case(id))) { Some("Always".to_string()) } else { names.iter().find(|n| n.id.eq_ignore_ascii_case(id)).map(|n| n.name.clone()) };
        said.push(match (name(was), name(is)) {
            (Some(was), Some(is)) => format!("{label}: {} -> {}", json!(was), json!(is)),
            _ => format!("{label}: (changed)"),
        });
    }
    said.join(", ")
}

pub(super) async fn update_role(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(RoleChange { wanted: mut r, read }): Json<RoleChange>) -> R {
    let id = role_id(&id)?;
    r.name = name_of(Some(&r.name), "A role", NAME_AT_MOST)?;
    let client = me.client.clone();
    let before = client.role(&id).await.map_err(gone("The role"))?;
    if before.is_administrators {
        return Err(bad("The Administrators role cannot be edited."));
    }
    r.id = id.clone();
    // Only what was changed in the page that saves: what somebody else set meanwhile stays.
    let write = crate::milestone::RoleWrite::of(&r, Some(read.as_ref().unwrap_or(&before)), &before);
    if write.is_empty() {
        return Ok(Json(json!(before)));
    }
    let changes = role_changes(&client, &write, &r, &before).await;
    // Several requests (the role, its profiles): one that fails leaves the ones before it done.
    let result = client.update_role(&r, &write).await.map_err(gone("The role"));
    note(&app, &who, "Role updated", &format!("{}: {changes}{}", before.name, if result.is_ok() { "" } else { "; not all of it was saved" }), &result);
    app.conn.invalidate();
    result?;
    Ok(Json(json!(client.role(&id).await.map_err(gone("The role"))?)))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct NewRole {
    name: String,
    description: String,
    copy_from_role_id: Option<String>,
    template_id: Option<String>,
}

pub(super) async fn create_role(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(req): Json<NewRole>) -> R {
    let name = name_of(Some(&req.name), "A role", NAME_AT_MOST)?;
    let client = me.client.clone();
    if client.roles().await?.iter().any(|r| r.name.eq_ignore_ascii_case(&name)) {
        return Err(conflict(format!("A role named '{name}' already exists")));
    }
    let copy = req.copy_from_role_id.as_deref().filter(|s| !s.is_empty()).map(role_id).transpose()?;
    let action = if copy.is_some() { "Role copied" } else { "Role created" };
    let made = match copy.as_deref() {
        Some(source) => client.copy_role(source, &name, &req.description).await.map_err(gone("The role to copy")),
        None => client.create_role(&name, &req.description).await.map_err(ApiError::from),
    };
    let id = match made {
        Ok(id) => id,
        Err(e) => {
            note_refused(&app, &who, action, &name, &e);
            return Err(e);
        }
    };
    let templates = catalog::templates();
    let template = templates.iter().find(|t| Some(t.id) == req.template_id.as_deref());
    // The role exists from here on: whatever fails after it, Activity says that it was made.
    let filled = async {
        let Some(t) = template else { return Ok(()) };
        // Allow the template's permissions on top of what the new role has, only where the key exists.
        for (ns, keys) in &t.allow {
            let Some(mut current) = client.overall(&id, ns).await else { continue };
            for key in keys {
                if let Some(value) = current.get_mut(*key) {
                    *value = "Allow".into();
                }
            }
            client.set_overall(&id, ns, &current).await?;
        }
        let mut details = client.role(&id).await?;
        details.allow_smart_client_log_on = true;
        client.update_role(&details, &crate::milestone::RoleWrite::of(&details, None, &details)).await
    }
    .await;
    let with = template.map(|t| format!(" (template: {}{})", t.name, if filled.is_ok() { "" } else { ", not applied completely: look at the role" })).unwrap_or_default();
    note(&app, &who, action, &format!("{name}{with}"), &filled);
    app.conn.invalidate();
    overall::READINGS.forget_role(&client, &id);
    filled?;
    Ok(Json(json!(client.role(&id).await?)))
}

pub(super) async fn delete_role(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    let id = role_id(&id)?;
    let client = me.client.clone();
    let role = client.role(&id).await.map_err(gone("The role"))?;
    if role.is_administrators {
        return Err(bad("The Administrators role cannot be deleted."));
    }
    let result = client.delete_role(&id).await.map_err(gone("The role"));
    note(&app, &who, "Role deleted", &role.name, &result);
    overall::READINGS.forget_role(&client, &id);
    result?;
    app.conn.invalidate();
    // Milestone made a view group with the role and leaves it behind (measured on 2026 R2).
    let (view_group, note) = viewing::delete_view_group_of(&app, &me, &who, &role.name).await;
    Ok(Json(json!({ "ok": true, "viewGroup": view_group, "viewGroupNote": note })))
}

/// The overall security of every role, for the Areas of the Roles page: what is known now, and
/// how far the reading in the background is (api/overall.rs). Milestone's own data read with the
/// user's own login, so Milestone decides (5.2): a role it does not let this login read is said
/// as such, the route does not fail for it. The page asks every few seconds while it fills; the
/// answer comes from the shared reading and costs Milestone nothing, so several tabs may ask.
pub(super) async fn get_overall_of_all(Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "overall security of the roles", 240)?;
    Ok(Json(overall::READINGS.answer(me.client.clone(), &me.user)))
}

/// One security area of a role: read one by one, so the page can show how far it is.
pub(super) async fn get_overall(Extension(me): Extension<Me>, Path((id, ns)): Path<(String, String)>) -> R {
    let id = role_id(&id)?;
    let Some(name) = area_name(&me.client, &ns).await? else { return Ok(Json(Value::Null)) };
    let plugin = catalog::namespace_name(&ns).is_none();
    if plugin {
        // A system may have more areas of plug-ins than of XProtect: in the line of the other long reading.
        overall::READINGS.turn().await;
    }
    let Some(values) = me.client.overall(&id, &ns).await else { return Ok(Json(Value::Null)) };
    let mut area = json!(OverallPermissions { namespace_id: ns.clone(), namespace_name: name, values, before: None });
    if plugin {
        // A plug-in names its permissions itself ("Manage" where a camera has "Edit").
        let shown = me.client.security_namespaces().await?.iter().find(|n| n.id.eq_ignore_ascii_case(&ns)).map(|n| n.shown.clone()).unwrap_or_default();
        area["labels"] = json!(shown.into_iter().map(|(k, name)| (k.to_uppercase(), name)).collect::<BTreeMap<_, _>>());
    }
    Ok(Json(area))
}

/// Sets the overall security of a role, area by area. Only areas this service knows (named by
/// it, never by the request), only the permissions the task or the namespace of this Milestone
/// names for the area (in their spelling), only Allow, Deny and None: all checked before the
/// first area is written.
pub(super) async fn put_overall(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(changes): Json<Vec<OverallPermissions>>) -> R {
    let id = role_id(&id)?;
    short_enough(&changes, "security areas")?;
    let client = me.client.clone();
    let mut checked: Vec<(String, &str, BTreeMap<String, String>)> = vec![];
    for o in &changes {
        let name = area_name(&client, &o.namespace_id).await?.ok_or_else(|| bad("This security area is not known."))?;
        let (keys, now) = client.overall_keys(&id, &o.namespace_id).await;
        if keys.is_empty() {
            return Err(fail(StatusCode::BAD_GATEWAY, NO_KEYS));
        }
        // The task takes an area with its permissions: what the area has at this moment, with only what was changed
        // in the page laid over it, so that what somebody else set meanwhile is not written back to what was shown.
        let mut values = now.unwrap_or_default();
        let was = |key: &str| o.before.as_ref().and_then(|b| b.iter().find(|(k, _)| k.eq_ignore_ascii_case(key))).map(|(_, v)| v.as_str());
        for (key, value) in &o.values {
            let key = keys.iter().find(|k| k.eq_ignore_ascii_case(key)).ok_or_else(|| bad(format!("Milestone has no permission \"{}\" under {name}.", key.chars().take(64).collect::<String>())))?;
            if !matches!(value.as_str(), "Allow" | "Deny" | "None") {
                return Err(bad("A permission is Allow, Deny or None."));
            }
            if was(key) != Some(value.as_str()) {
                values.insert(key.clone(), value.clone());
            }
        }
        checked.push((name, &o.namespace_id, values));
    }
    let mut errors = vec![];
    for (name, namespace, values) in &checked {
        if let Err(e) = client.set_overall(&id, namespace, values).await {
            errors.push(format!("{name}: {}", said(&e)));
        }
    }
    overall::READINGS.forget_role(&client, &id);
    let role = client.role(&id).await.map(|r| r.name).unwrap_or(id);
    let areas: Vec<&str> = checked.iter().map(|c| c.0.as_str()).collect();
    // What everybody may see was read with the permissions of before (also when only a part was saved).
    app.conn.invalidate();
    note(&app, &who, "Overall security changed", &format!("{role}: {}", areas.join(", ")), &all_saved(&errors));
    Ok(Json(json!({ "saved": checked.len() - errors.len(), "errors": errors })))
}

/// What Activity says of a write in parts: how many were not saved, and the first ones with why.
fn all_saved(errors: &[String]) -> Result<(), String> {
    const NAMED: usize = 3;
    if errors.is_empty() {
        return Ok(());
    }
    let more = if errors.len() > NAMED { format!("; and {} more", errors.len() - NAMED) } else { String::new() };
    Err(format!("{} not saved: {}{more}", errors.len(), errors.iter().take(NAMED).map(|e| crate::models::cut(e, 160)).collect::<Vec<_>>().join("; ")))
}

/// One device of a kind in a sentence: "camera", "input", "metadata channel".
fn device_word(resource: &str) -> &'static str {
    match resource {
        "cameras" => "camera",
        "microphones" => "microphone",
        "speakers" => "speaker",
        "metadata" => "metadata channel",
        "inputEvents" => "input",
        "outputs" => "output",
        _ => "device",
    }
}

/// A kind of device as the configuration API calls it: one of the list, in the words of the list.
pub(super) fn device_resource(resource: &str) -> Result<&'static str, ApiError> {
    catalog::DEVICE_KINDS.iter().find(|k| k.0 == resource).map(|k| k.0).ok_or_else(|| bad("This kind of device is not known."))
}

pub(super) async fn devices(Extension(me): Extension<Me>, Path(resource): Path<String>) -> R {
    let resource = device_resource(&resource)?;
    let group_resource = catalog::group_resource(resource).ok_or_else(|| bad("This kind of device is not known."))?;
    let client = me.client.clone();
    let (list, groups) = tokio::join!(client.named(resource), client.device_groups(group_resource, resource));
    let rows: Vec<DevicePermissions> = list?.into_iter().map(|d| DevicePermissions { groups: groups.get(&d.id.to_lowercase()).cloned().unwrap_or_default(), device_id: d.id, device_name: d.name, values: BTreeMap::new(), before: BTreeMap::new() }).collect();
    Ok(Json(json!(rows)))
}

/// What a role can do on every device of one kind: its effective permissions (what is set on the
/// device and what its overall security grants), by device id in small letters. One request to
/// Milestone for the masks and one for the devices, whatever their number. A Milestone that
/// cannot say (before 2025 R3, its 404) is told as that: nothing is read device by device instead.
/// Asked with the login of who looks, as all of the role editor. Milestone answers this for a
/// role only to administrators (measured on 2026 R2: 400 "Only administrators can query effective
/// permissions for other users or roles"): everyone else is told so, and reads and sets what a
/// role has on one device with the task, as far as Milestone lets them.
pub(super) async fn get_effective_device_permissions(Extension(me): Extension<Me>, Path((id, resource)): Path<(String, String)>) -> R {
    let resource = device_resource(&resource)?;
    let id = role_id(&id)?;
    let client = me.client.clone();
    let (read, list) = tokio::join!(client.effective_device_permissions(resource, &id), client.named(resource));
    Ok(Json(effective_on(&client, &id, (resource, resource), read, &list?).await?.1))
}

/// The answer about what a role can do on everything of one kind: `(kind, resource)` as
/// `Milestone::permissions_on` takes them, `read` what Milestone said, `list` what there is of it.
pub(super) async fn effective_on(client: &Milestone, id: &str, (kind, resource): (&str, &str), read: Result<(SecurityNamespace, HashMap<String, u64>), MsError>, list: &[NamedRef]) -> Result<(SecurityNamespace, Value), ApiError> {
    let (namespace, masks) = match read {
        Ok(read) => read,
        // A 404 is a Milestone without this route (before 2025 R3), or a role that is gone: the role is asked.
        Err(e) if e.status == Some(404) => return Err(match client.role(id).await {
            Err(gone) if gone.status == Some(404) => not_found("The role"),
            _ => fail(StatusCode::NOT_IMPLEMENTED, NO_EFFECTIVE),
        }),
        Err(e) if e.status == Some(400) && e.message.contains("Only administrators") => return Err(fail(StatusCode::FORBIDDEN, ADMINS_ONLY_EFFECTIVE)),
        Err(e) => return Err(e.into()),
    };
    let found = crate::milestone::masks_for(list.iter().map(|d| d.id.as_str()), &masks);
    // The columns are what the task takes for this kind of device. Nobody read it yet: it is read
    // for one device, once for as long as the connection lasts (one paced request).
    let some: Vec<&str> = list.iter().map(|d| d.id.as_str()).collect();
    let settable = settable(client, kind, resource, &some, id).await;
    let devices: serde_json::Map<String, Value> = list.iter().zip(found).map(|(d, mask)| (d.id.to_lowercase(), json!(namespace.granted_of(mask, settable.as_deref())))).collect();
    // What the role's overall security allows for this kind of device: one of the places a tick
    // can come from. One quick request that is not held back.
    let overall: Vec<String> = client.overall(id, &namespace.id).await.unwrap_or_default().into_iter().filter(|(_, v)| v == "Allow").map(|(k, _)| k).collect();
    Ok((namespace, json!({ "devices": devices, "overall": overall })))
}

/// What is written of the permissions of one device or one group: only the permissions whose
/// wanted value differs from what was set on the thing itself (`before`, as the page read it
/// with the task), in the spelling of the task. Milestone merges what it is sent, so everything
/// else stays as it is. Never built from what is effective: a tick that comes from a group or
/// from the overall security is not in `before` and is not written onto the device. A permission
/// the task does not take for this kind (`settable`, once it was read) is refused: Milestone
/// would ignore it without a word. Measured on 2026 R2 with "Edit" (GENERIC_WRITE) of a camera:
/// the namespace has it, the task does not, so a request that named it answered 200 and nothing
/// was set. Edit on cameras is given in the overall security only.
pub(super) fn permission_changes(before: &BTreeMap<String, bool>, wanted: &BTreeMap<String, bool>, settable: Option<&[String]>) -> Result<BTreeMap<String, bool>, String> {
    let was = |key: &str| before.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| *v);
    let mut out = BTreeMap::new();
    for (key, on) in wanted {
        if key.is_empty() || key.len() > 64 || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') || key.eq_ignore_ascii_case("userPath") {
            return Err("This is not a permission.".into());
        }
        let key = match settable {
            Some(keys) => keys.iter().find(|k| k.eq_ignore_ascii_case(key)).ok_or_else(|| format!("Milestone takes no permission \"{key}\" on a single device or group of this kind. What it does not take here can only be allowed in the role's overall security."))?.clone(),
            None => key.clone(),
        };
        if was(&key) != Some(*on) {
            out.insert(key, *on);
        }
    }
    Ok(out)
}

/// "Playback off → on, Export off → on" for Activity: each permission by the name the role
/// editor shows for it (`catalog::label`), not by the key of the task. What was not read before is "?".
fn changes_said(before: &BTreeMap<String, bool>, changes: &BTreeMap<String, bool>) -> String {
    changes_said_as(before, changes, &BTreeMap::new())
}

/// The same with the names Milestone shows for the permissions of this kind (`shown`) where it has some.
fn changes_said_as(before: &BTreeMap<String, bool>, changes: &BTreeMap<String, bool>, shown: &BTreeMap<String, String>) -> String {
    let label = |key: &str| shown.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map_or_else(|| catalog::label(key), |(_, name)| name.clone());
    let word = |on: Option<bool>| match on { Some(true) => "on", Some(false) => "off", None => "?" };
    changes.iter().map(|(k, on)| format!("{} {} → {}", label(k), word(before.iter().find(|(b, _)| b.eq_ignore_ascii_case(k)).map(|(_, v)| *v)), word(Some(*on)))).collect::<Vec<_>>().join(", ")
}

/// The permissions the task takes for this kind of device or group. Nobody read it yet: it is
/// read for one of `some`, once for as long as the connection lasts (one paced request). One
/// that cannot be read (it is gone, or not this user's to read) is not the end: the next two
/// are asked before it is given up.
async fn settable<S: AsRef<str>>(client: &Milestone, kind: &str, resource: &str, some: &[S], role: &str) -> Option<Vec<String>> {
    for one in some.iter().take(3) {
        if client.settable(kind).is_some() {
            break;
        }
        let _ = client.permissions_on(kind, resource, one.as_ref(), role).await;
    }
    client.settable(kind)
}

/// What roles have set on device groups, as it was read: (user, role, group) to the values. Each
/// reading is one paced request, and the role editor needs every group of a kind to say where a
/// tick comes from, so a reading is kept for five minutes, for the login that read it only. A
/// change through this service throws out what it touched.
static GROUP_VALUES: std::sync::LazyLock<Mutex<GroupValues>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
type GroupValues = HashMap<(String, String, String), (BTreeMap<String, bool>, Instant)>;
const GROUP_VALUES_FOR: Duration = Duration::from_secs(300);

/// Forgets what was read of one group for a role, or (without a group) of all groups for it.
pub(super) fn forget_group_values(role: &str, group: Option<&str>) {
    GROUP_VALUES.lock().unwrap_or_else(|e| e.into_inner()).retain(|(_, r, g), (_, at)| at.elapsed() < GROUP_VALUES_FOR && !(r == role && group.is_none_or(|group| g == group)));
}

fn kept_group_values(user: &str, role: &str, group: &str) -> Option<BTreeMap<String, bool>> {
    GROUP_VALUES.lock().unwrap_or_else(|e| e.into_inner()).get(&(user.to_string(), role.to_string(), group.to_string())).filter(|(_, at)| at.elapsed() < GROUP_VALUES_FOR).map(|(values, _)| values.clone())
}

/// The device groups of one kind for the Devices tab of a role: every group with its members
/// (one request to Milestone) and with what the role has set on it, where that was read lately.
pub(super) async fn get_groups(Extension(me): Extension<Me>, Path((id, resource)): Path<(String, String)>) -> R {
    let resource = device_resource(&resource)?;
    let group_resource = catalog::group_resource(resource).ok_or_else(|| bad("This kind of device is not known."))?;
    let id = role_id(&id)?;
    let groups = me.client.group_tree(group_resource, resource).await?;
    let rows: Vec<Value> = groups.iter().map(|g| {
        let mut row = json!(g);
        row["values"] = json!(kept_group_values(&me.user, &id, &g.id));
        row
    }).collect();
    Ok(Json(json!({ "groups": rows })))
}

/// What a role has set on one device group itself: the paced task, kept for a while.
pub(super) async fn get_group_permissions(Extension(me): Extension<Me>, Path((id, resource, group)): Path<(String, String, String)>) -> R {
    let group_resource = catalog::group_resource(device_resource(&resource)?).ok_or_else(|| bad("This kind of device is not known."))?;
    let (id, group) = (role_id(&id)?, devadmin::guid(&group, "This group")?);
    if let Some(values) = kept_group_values(&me.user, &id, &group) {
        return Ok(Json(json!(values)));
    }
    let values = me.client.device_permissions(group_resource, &group, &id).await.map_err(gone("This group"))?;
    let mut all = GROUP_VALUES.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|_, (_, at)| at.elapsed() < GROUP_VALUES_FOR);
    all.insert((me.user.clone(), id, group), (values.clone(), Instant::now()));
    drop(all);
    Ok(Json(json!(values)))
}

/// Sets what a role has on device groups themselves: one paced request per group, only what
/// was changed. It counts for every device in the group and under it.
pub(super) async fn put_group_permissions(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path((id, resource)): Path<(String, String)>, Json(changes): Json<Vec<GroupPermissions>>) -> R {
    let resource = device_resource(&resource)?;
    let group_resource = catalog::group_resource(resource).ok_or_else(|| bad("This kind of device is not known."))?;
    let id = role_id(&id)?;
    short_enough(&changes, "groups")?;
    let ids: Vec<String> = changes.iter().map(|g| devadmin::guid(&g.group_id, "This group")).collect::<Result<_, _>>()?;
    let client = me.client.clone();
    if ids.is_empty() {
        return Ok(Json(json!({ "saved": 0, "errors": [] })));
    }
    let keys = settable(&client, group_resource, group_resource, &ids, &id).await.ok_or_else(|| fail(StatusCode::BAD_GATEWAY, NO_KEYS))?;
    // All of it is checked before the first group is written: a request is taken whole or not at all.
    let send: Vec<BTreeMap<String, bool>> = changes.iter().map(|g| permission_changes(&g.before, &g.values, Some(&keys))).collect::<Result<_, _>>().map_err(bad)?;
    let role = client.role(&id).await.map(|r| r.name).unwrap_or(id.clone());
    let word = catalog::DEVICE_KINDS.iter().find(|k| k.0 == resource).map(|k| k.1.to_lowercase()).unwrap_or_default();
    // Activity names a group as Milestone does, not as the request does.
    let paths: HashMap<String, String> = client.group_tree(group_resource, resource).await.unwrap_or_default().into_iter().map(|g| (g.id, g.path)).collect();
    let mut errors = vec![];
    for ((g, group), send) in changes.iter().zip(&ids).zip(&send) {
        if send.is_empty() {
            continue;
        }
        let name = paths.get(group).cloned().unwrap_or_else(|| group.clone());
        let result = client.set_device_permissions(group_resource, group, &id, send).await;
        forget_group_values(&id, Some(group));
        // The devices in the group get or lose what the role may: what everybody sees is read anew.
        app.conn.invalidate();
        note(&app, &who, "Group permissions changed", &format!("{role}: group “{name}” ({word}): {}", changes_said(&g.before, send)), &result);
        if let Err(e) = result {
            errors.push(format!("{name}: {}", said(&e)));
        }
    }
    Ok(Json(json!({ "saved": changes.len() - errors.len(), "errors": errors })))
}

/// The kinds whose recordings can be limited, with the resource of their groups.
fn limited(resource: &str) -> Result<(&'static str, &'static str), ApiError> {
    catalog::DEVICE_KINDS.iter().filter(|k| matches!(k.0, "cameras" | "microphones" | "speakers" | "metadata")).find_map(|k| {
        let groups = catalog::group_resource(k.0)?;
        if resource == k.0 { Some((k.0, device_word(k.0))) } else { (resource == groups).then_some((groups, "group")) }
    }).ok_or_else(|| bad("This kind of device has no recordings."))
}

const NO_PLAYBACK_HERE: &str = "Playback is not set here for this role, so there is nothing to limit.";

/// `GET …/roles/{id}/playback/{resource}/{thing}`: when and how far back the role may play what a
/// device, or the devices of a group (`cameraGroups`), recorded. One paced request.
pub(super) async fn get_playback_limit(Extension(me): Extension<Me>, Path((id, resource, thing)): Path<(String, String, String)>) -> R {
    let (resource, _) = limited(&resource)?;
    let (id, thing) = (role_id(&id)?, devadmin::guid(&thing, "This device")?);
    let l = me.client.playback_limit(resource, &thing, &id).await.map_err(gone("This device"))?.ok_or_else(|| conflict(NO_PLAYBACK_HERE))?;
    Ok(Json(json!({ "profile": l.profile, "back": l.back, "profiles": l.profiles.iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>() })))
}

#[derive(Deserialize)]
pub(super) struct LimitAsked {
    profile: String,
    back: i64,
}

/// `PUT` of the same: both values, read back.
pub(super) async fn put_playback_limit(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path((id, resource, thing)): Path<(String, String, String)>, Json(asked): Json<LimitAsked>) -> R {
    let (resource, word) = limited(&resource)?;
    let (id, thing) = (role_id(&id)?, devadmin::guid(&thing, "This device")?);
    let client = me.client.clone();
    let was = client.playback_limit(resource, &thing, &id).await.map_err(gone("This device"))?.ok_or_else(|| conflict(NO_PLAYBACK_HERE))?;
    if !was.profiles.iter().any(|(id, _)| *id == asked.profile) {
        return Err(bad("This time profile is not one Milestone offers here."));
    }
    if !(0..=BACK_AT_MOST).contains(&asked.back) {
        return Err(bad("Playback can be limited to the last minute at least and the last ten years at most."));
    }
    let to = crate::milestone::PlaybackLimit { profile: asked.profile, back: asked.back, ..was.clone() };
    if to == was {
        return Ok(Json(json!({ "ok": true })));
    }
    let result = async {
        client.set_playback_limit(resource, &thing, &id, &to).await?;
        match client.playback_limit(resource, &thing, &id).await? {
            Some(now) if (&now.profile, now.back) == (&to.profile, to.back) => Ok(()),
            _ => Err(ApiError::from(crate::milestone::MsError::new("Milestone answered that the limit is set, but it is not."))),
        }
    }
    .await;
    let role = client.role(&id).await.map(|r| r.name).unwrap_or(id);
    let name = client.named(resource).await.ok().and_then(|all| all.into_iter().find(|x| x.id.eq_ignore_ascii_case(&thing))).map_or(thing, |x| x.name);
    note(&app, &who, "Playback limit changed", &format!("{role}: {word} “{name}”: {} → {}", limit_said(&was), limit_said(&to)), &result);
    result?;
    done()
}

/// "time profile “Day shift”, the last 4 hours" for Activity.
fn limit_said(l: &crate::milestone::PlaybackLimit) -> String {
    let when = match l.profile.as_str() {
        "Always" => "always".to_string(),
        "Default" => "the default time profile of the role".to_string(),
        id => format!("time profile “{}”", l.profiles.iter().find(|p| p.0 == id).map_or(id, |p| p.1.as_str())),
    };
    let (n, unit) = match l.back {
        0 => return when,
        n if n % 1440 == 0 => (n / 1440, "day"),
        n if n % 60 == 0 => (n / 60, "hour"),
        n => (n, "minute"),
    };
    format!("{when}, the last {n} {unit}{}", if n == 1 { "" } else { "s" })
}

/// Ten years, in minutes.
const BACK_AT_MOST: i64 = 5_256_000;

/// Without the names the task takes nothing is written: Milestone ignores a permission that is spelled otherwise.
const NO_KEYS: &str = "Milestone did not say which permissions can be set here, so nothing was changed.";
const NO_EFFECTIVE: &str = "Device permissions need Milestone XProtect 2025 R3 or newer.";
const ADMINS_ONLY_EFFECTIVE: &str = "Milestone does not allow you to do this: only administrators may read what a role is allowed on all devices";

/// What is set for a role on one device itself: the paced task, for the device about to be changed.
pub(super) async fn get_device_permissions(Extension(me): Extension<Me>, Path((id, resource, device_id)): Path<(String, String, String)>) -> R {
    let resource = device_resource(&resource)?;
    let (id, device_id) = (role_id(&id)?, devadmin::guid(&device_id, "This device")?);
    Ok(Json(json!(me.client.device_permissions(resource, &device_id, &id).await.map_err(gone("This device"))?)))
}

pub(super) async fn put_device_permissions(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path((id, resource)): Path<(String, String)>, Json(changes): Json<Vec<DevicePermissions>>) -> R {
    let resource = device_resource(&resource)?;
    let id = role_id(&id)?;
    // Each device is one paced request, a second apart, and the request runs to its end.
    short_enough(&changes, "devices")?;
    // The ids of the devices come in the body and go into addresses at Milestone: one that is no id stops all of it.
    let ids: Vec<String> = changes.iter().map(|d| devadmin::guid(&d.device_id, "This device")).collect::<Result<_, _>>()?;
    let client = me.client.clone();
    if ids.is_empty() {
        return Ok(Json(json!({ "saved": 0, "errors": [] })));
    }
    // Activity and the errors name a device as Milestone does, not as the request does.
    let named = client.named(resource).await.unwrap_or_default();
    save_on(&app, &who, &client, &id, &Things { kind: resource, resource, action: "Device permissions changed", what: &|n| crate::models::counted(n, device_word(resource)), named: &named, shown: &BTreeMap::new() }, &changes, &ids).await
}

/// What permissions are saved on, for `save_on`.
pub(super) struct Things<'a> {
    /// `kind` and `resource` as `Milestone::permissions_on` takes them.
    pub kind: &'a str,
    pub resource: &'a str,
    /// The entry in Activity, and what it calls so many of them ("2 cameras").
    pub action: &'a str,
    pub what: &'a (dyn Fn(usize) -> String + Send + Sync),
    pub named: &'a [NamedRef],
    /// The names of the permissions, where Milestone's own are shown.
    pub shown: &'a BTreeMap<String, String>,
}

/// Writes what was changed for a role on single things, one paced request each.
pub(super) async fn save_on(app: &App, who: &str, client: &Milestone, id: &str, on: &Things<'_>, changes: &[DevicePermissions], ids: &[String]) -> R {
    // Only what was changed goes out, in the spelling of the task: see `permission_changes`.
    let keys = settable(client, on.kind, on.resource, ids, id).await.ok_or_else(|| fail(StatusCode::BAD_GATEWAY, NO_KEYS))?;
    let send: Vec<BTreeMap<String, bool>> = changes.iter().map(|d| permission_changes(&d.before, &d.values, Some(&keys))).collect::<Result<_, _>>().map_err(bad)?;
    let results = join_all(send.iter().zip(ids).map(|(values, thing)| async move { if values.is_empty() { Ok(()) } else { client.set_device_permissions(on.resource, thing, id, values).await } })).await;
    let name = |thing: &String| on.named.iter().find(|x| x.id.eq_ignore_ascii_case(thing)).map_or_else(|| thing.clone(), |x| x.name.clone());
    let errors: Vec<String> = ids.iter().zip(results).filter_map(|(d, r)| r.err().map(|e| format!("{}: {}", name(d), said(&e)))).collect();
    let role = client.role(id).await.map(|r| r.name).unwrap_or(id.to_string());
    let names: Vec<String> = changes.iter().zip(ids).zip(&send).filter(|(_, values)| !values.is_empty()).take(5).map(|((d, thing), values)| format!("{}: {}", name(thing), changes_said_as(&d.before, values, on.shown))).collect();
    // Counted is what was sent: a device whose values are what they were is no change.
    let sent = send.iter().filter(|values| !values.is_empty()).count();
    if sent > 0 {
        // What the members of the role see (status, live view, recordings) is read anew, also when a part failed.
        app.conn.invalidate();
        note(app, who, on.action, &format!("{role}: {} ({}{})", (on.what)(sent), names.join("; "), if sent > 5 { " …" } else { "" }), &all_saved(&errors));
    }
    Ok(Json(json!({ "saved": sent - errors.len(), "errors": errors })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_was_changed_on_the_thing_itself_is_written() {
        let map = |list: &[(&str, bool)]| list.iter().map(|(k, v)| (k.to_string(), *v)).collect::<BTreeMap<String, bool>>();
        let task = ["GENERIC_READ", "VIEW_LIVE", "PLAYBACK", "ptz_CONTROL", "GENERIC_WRITE"].map(String::from);
        // Set on the camera itself: nothing. Its group gives Read and Live, so the page shows them
        // ticked; the user ticks Playback. Only Playback is written, never what is effective.
        let direct = map(&[("GENERIC_READ", false), ("VIEW_LIVE", false), ("PLAYBACK", false), ("ptz_CONTROL", false), ("GENERIC_WRITE", false)]);
        let mut wanted = direct.clone();
        wanted.insert("PLAYBACK".into(), true);
        assert_eq!(permission_changes(&direct, &wanted, Some(&task)).unwrap(), map(&[("PLAYBACK", true)]));
        // Nothing changed: nothing to write. Taking a direct value away is a change.
        assert!(permission_changes(&direct, &direct, Some(&task)).unwrap().is_empty());
        let had = map(&[("GENERIC_READ", true), ("VIEW_LIVE", true)]);
        assert_eq!(permission_changes(&had, &map(&[("GENERIC_READ", true), ("VIEW_LIVE", false)]), Some(&task)).unwrap(), map(&[("VIEW_LIVE", false)]));
        // The spelling of the task is what goes out, however the page spelled it; Edit is one of them.
        assert_eq!(permission_changes(&direct, &map(&[("PTZ_CONTROL", true), ("generic_write", true)]), Some(&task)).unwrap(), map(&[("ptz_CONTROL", true), ("GENERIC_WRITE", true)]));
        // Without what was there before, what is asked for is written as it is (Milestone merges).
        assert_eq!(permission_changes(&BTreeMap::new(), &map(&[("VIEW_LIVE", true)]), Some(&task)).unwrap(), map(&[("VIEW_LIVE", true)]));
        // What the task does not take, and what is no permission at all, is refused.
        assert!(permission_changes(&direct, &map(&[("DELETE_RECORDINGS", true)]), Some(&task)).unwrap_err().contains("DELETE_RECORDINGS"));
        for wrong in ["userPath", "", "a b", "x\"y", "confirm=1"] {
            assert!(permission_changes(&direct, &map(&[(wrong, true)]), None).is_err(), "{wrong:?}");
        }
        assert_eq!(changes_said(&had, &map(&[("VIEW_LIVE", false), ("PLAYBACK", true)])), "Playback ? → on, Live on → off");
    }

    #[test]
    fn a_playback_limit_is_read_by_its_kind_and_said_in_words() {
        let node = json!({ "params": { "PLAYBACK": true, "DEVICEMICRECORDEDBROWSE": "timeProfiles/7", "dEVICEMICRECORDEDBROWSETimeBackward": 240 },
            "definitions": { "DEVICEMICRECORDEDBROWSE": { "options": [{ "value": "Always", "displayName": "Always" }, { "value": "timeProfiles/7", "displayName": "Day shift" }] } } });
        let l = crate::milestone::PlaybackLimit::read(&node).unwrap();
        assert_eq!(limit_said(&l), "time profile “Day shift”, the last 4 hours");
        assert_eq!(limit_said(&crate::milestone::PlaybackLimit { profile: "Always".into(), back: 1440, ..l.clone() }), "always, the last 1 day");
        assert_eq!(limit_said(&crate::milestone::PlaybackLimit { profile: "Default".into(), back: 0, ..l }), "the default time profile of the role");
        // Without Playback on the thing itself Milestone names neither.
        assert_eq!(crate::milestone::PlaybackLimit::read(&json!({ "params": { "PLAYBACK": false } })), None);
    }
}
