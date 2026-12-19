//! What a role may do on single things that are no devices: Smart Walls, view groups, user-defined
//! events, Matrix, access control and the items of plug-ins (the tab Items of the role editor).
//! The same task and the same reading as for devices (AGENTS.md 6.5), without groups above them.

use super::roles::{effective_on, save_on, Things};
use super::*;

/// One kind of things with permissions of their own.
struct Kind {
    /// In addresses of this service: the resource, or the id of the kind of a plug-in.
    key: String,
    name: String,
    /// The plug-in it comes from; empty for what XProtect has itself.
    plugin: String,
    resource: &'static str,
    namespace: String,
}

impl Kind {
    /// What its permissions are kept under: the items of all plug-ins are one resource.
    fn kept_as(&self) -> String {
        if self.plugin.is_empty() && self.key == self.resource { self.key.clone() } else { format!("{}/{}", self.resource, self.key) }
    }
}

fn built_in() -> impl Iterator<Item = Kind> {
    catalog::ITEM_KINDS.iter().map(|k| Kind { key: k.0.into(), name: k.1.into(), plugin: String::new(), resource: k.0, namespace: k.2.into() })
}

/// The kinds of plug-ins whose items take permissions.
async fn of_plugins(client: &Milestone) -> Result<Vec<Kind>, MsError> {
    Ok(client.mip_kinds().await?.iter().filter(|k| k.permissions).map(|k| Kind { key: k.id.clone(), name: k.name.clone(), plugin: k.plugin.clone(), resource: "mipItems", namespace: k.id.clone() }).collect())
}

async fn kind_of(client: &Milestone, key: &str) -> Result<Kind, ApiError> {
    if let Some(k) = built_in().find(|k| k.key == key) {
        return Ok(k);
    }
    of_plugins(client).await?.into_iter().find(|k| k.key.eq_ignore_ascii_case(key)).ok_or_else(|| not_found("This kind of item"))
}

/// What there is of one kind, by name.
async fn things_of(client: &Milestone, kind: &Kind) -> Result<Vec<NamedRef>, MsError> {
    let mut all = match kind.resource {
        // Only a group at the top takes permissions, and the private one of a user does not (measured on 2026 R2).
        "viewGroups" => client.view_groups().await?.into_iter().filter(|g| g.top && !g.private).map(|g| NamedRef { id: g.id, name: g.name }).collect(),
        "accessControlGroups" | "accessControlUnits" => client.access_control(kind.resource == "accessControlUnits").await?,
        "mipItems" => client.mip_items(Some(&kind.key)).await?.into_iter().map(|(_, x)| x).collect(),
        resource => client.named(resource).await?,
    };
    all.sort_by_key(|x| x.name.to_lowercase());
    Ok(all)
}

/// A Milestone without a part (no licence, no plug-in) answers 400 or 404: there is nothing of it.
/// Anything else is an error.
pub(super) fn nothing_of<T: Default>(what: &str, e: MsError) -> Result<T, MsError> {
    if !matches!(e.status, Some(400 | 404)) {
        return Err(e);
    }
    crate::info!("role editor: Milestone has nothing of {what} {}", crate::log::kv("reason", &e.message));
    Ok(T::default())
}

/// The kinds this Milestone has something of, with what there is: the tree of the tab Items.
pub(super) async fn kinds(Extension(me): Extension<Me>) -> R {
    let client = me.client.clone();
    let (own, plugins, items) = tokio::join!(join_all(built_in().map(|k| async { let all = things_of(&client, &k).await; (k, all) })), of_plugins(&client), client.mip_items(None));
    let mut out = vec![];
    let row = |k: &Kind, all: &[NamedRef]| json!({ "key": k.key, "name": k.name, "plugin": k.plugin, "items": all });
    for (k, all) in own {
        match all {
            Ok(all) if all.is_empty() => {}
            Ok(all) => out.push(row(&k, &all)),
            Err(e) => { nothing_of::<()>(&k.key, e)?; }
        }
    }
    let mut by: HashMap<String, Vec<NamedRef>> = HashMap::new();
    for (kind, item) in items.or_else(|e| nothing_of("mipItems", e))? {
        by.entry(kind).or_default().push(item);
    }
    for k in plugins.or_else(|e| nothing_of("mipKinds", e))? {
        if let Some(mut all) = by.remove(&k.key) {
            all.sort_by_key(|x| x.name.to_lowercase());
            out.push(row(&k, &all));
        }
    }
    Ok(Json(json!({ "kinds": out })))
}

/// What a role can do on everything of one kind, as for devices, and the names of the permissions.
pub(super) async fn get_effective(Extension(me): Extension<Me>, Path((id, kind)): Path<(String, String)>) -> R {
    let id = role_id(&id)?;
    let client = me.client.clone();
    let kind = kind_of(&client, &kind).await?;
    let (masks, all) = tokio::join!(client.effective_permissions(&kind.namespace, &id), things_of(&client, &kind));
    let namespace = namespace_of(&client, &kind).await?;
    let (namespace, mut answer) = effective_on(&client, &id, (&kind.kept_as(), kind.resource), masks.map(|m| (namespace, m)), &all?).await?;
    answer["labels"] = json!(namespace.shown.iter().map(|(k, name)| (k.to_uppercase(), name)).collect::<BTreeMap<_, _>>());
    Ok(Json(answer))
}

async fn namespace_of(client: &Milestone, kind: &Kind) -> Result<SecurityNamespace, ApiError> {
    client.security_namespaces().await?.iter().find(|n| n.id == kind.namespace).cloned().ok_or_else(|| MsError::new(format!("Milestone names no permissions for {}.", kind.name)).into())
}

/// What is set for a role on one item itself: one paced request.
pub(super) async fn get_own(Extension(me): Extension<Me>, Path((id, kind, item)): Path<(String, String, String)>) -> R {
    let (id, item) = (role_id(&id)?, devadmin::guid(&item, "This item")?);
    let kind = kind_of(&me.client, &kind).await?;
    Ok(Json(json!(me.client.permissions_on(&kind.kept_as(), kind.resource, &item, &id).await.map_err(gone("This item"))?)))
}

pub(super) async fn put_items(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path((id, kind)): Path<(String, String)>, Json(changes): Json<Vec<DevicePermissions>>) -> R {
    let id = role_id(&id)?;
    short_enough(&changes, "items")?;
    let ids: Vec<String> = changes.iter().map(|d| devadmin::guid(&d.device_id, "This item")).collect::<Result<_, _>>()?;
    let client = me.client.clone();
    let kind = kind_of(&client, &kind).await?;
    if ids.is_empty() {
        return Ok(Json(json!({ "saved": 0, "errors": [] })));
    }
    // All plug-ins share one resource: an item of another kind would be written with the permissions of this one.
    let named = things_of(&client, &kind).await?;
    if !ids.iter().all(|id| named.iter().any(|x| x.id.eq_ignore_ascii_case(id))) {
        return Err(not_found("This item"));
    }
    let shown = namespace_of(&client, &kind).await?.shown;
    let what = if kind.plugin.is_empty() { kind.name.clone() } else { format!("{}: {}", kind.plugin, kind.name) };
    save_on(&app, &who, &client, &id, &Things { kind: &kind.kept_as(), resource: kind.resource, action: "Item permissions changed", what: &|_| what.clone(), named: &named, shown: &shown }, &changes, &ids).await
}
