//! The warning on a user who is in several roles, and what an administrator has read and dismissed
//! (setting `warningsDismissed`: per SID the roles the user was in then). Dismissed is for every
//! administrator, and only for those roles: a user who gets another one has a warning again.

use super::{bad, kept, short_enough, App, AppState, Me, Sids, Who, R};
use crate::models::{cut, RoleMembership};
use axum::{extract::State, Extension, Json};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const KEY: &str = "warningsDismissed";

/// SID in capitals, ids of the roles in small letters.
type Dismissed = BTreeMap<String, BTreeSet<String>>;

pub fn dismissed(app: &AppState) -> Dismissed {
    app.store.setting(KEY).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// The roles of every user, by SID in capitals: id in small letters and name.
fn roles_of(memberships: &[RoleMembership]) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut all: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for m in memberships {
        all.entry(m.sid.to_uppercase()).or_default().insert(m.role_id.to_lowercase(), m.role_name.clone());
    }
    all
}

/// Whether a user in `roles` has a warning: in several, and not all of them were there when it was dismissed.
fn warned(roles: &BTreeMap<String, String>, read: Option<&BTreeSet<String>>) -> bool {
    roles.len() > 1 && !read.is_some_and(|read| roles.keys().all(|id| read.contains(id)))
}

/// Per SID (capitals): the roles a user is in, and a warning when there is more than one that nobody dismissed.
pub fn access(memberships: &[RoleMembership], dismissed: &Dismissed) -> BTreeMap<String, Value> {
    roles_of(memberships)
        .into_iter()
        .map(|(sid, roles)| {
            let warn = warned(&roles, dismissed.get(&sid));
            let mut names: Vec<String> = roles.into_values().collect();
            names.sort_by_key(|n| n.to_lowercase());
            let warnings = if warn { vec![json!({ "kind": "MultipleRoles", "text": format!("In {} roles: {}. Milestone adds up the permissions of all of them.", names.len(), names.join(", ")) })] } else { vec![] };
            (sid, json!({ "roles": names, "warnings": warnings }))
        })
        .collect()
}

pub async fn dismiss(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(req): Json<Sids>) -> R {
    short_enough(&req.sids, "users")?;
    let (users, memberships) = (me.users(&app).await?, me.memberships(&app).await?);
    let roles = roles_of(&memberships);
    let asked: BTreeSet<String> = req.sids.iter().map(|sid| sid.to_uppercase()).collect();
    if asked.is_empty() {
        return Err(bad("Choose at least one user."));
    }
    let names = {
        let _editing = app.store.editing();
        let mut all = dismissed(&app);
        // A user nobody lists any more is forgotten here.
        all.retain(|sid, _| roles.contains_key(sid));
        let now: Vec<&String> = asked.iter().filter(|sid| roles.get(*sid).is_some_and(|r| warned(r, all.get(*sid)))).collect();
        let names: Vec<String> = now.iter().map(|sid| users.iter().find(|u| u.sid.eq_ignore_ascii_case(sid)).map_or_else(|| sid.to_string(), |u| u.display_name.clone())).collect();
        for sid in now {
            all.insert(sid.clone(), roles[sid].keys().cloned().collect());
        }
        if !names.is_empty() {
            kept(app.store.try_set_setting(KEY, &json!(all).to_string()))?;
            app.store.changed();
        }
        names
    };
    if !names.is_empty() {
        app.store.audit(&who, if names.len() == 1 { "Warning dismissed" } else { "Warnings dismissed" }, &cut(&names.join(", "), 2000), true);
    }
    Ok(Json(json!({ "dismissed": names.len() })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(sid: &str, role: &str) -> RoleMembership {
        RoleMembership { sid: sid.into(), role_id: format!("ID-{role}"), role_name: role.into() }
    }

    #[test]
    fn a_dismissed_warning_comes_back_only_with_another_role() {
        let two = [member("s-a", "Guards"), member("s-a", "Night"), member("s-b", "Guards")];
        let warnings = |m: &[RoleMembership], d: &Dismissed, sid: &str| access(m, d)[sid]["warnings"].as_array().unwrap().len();
        let mut read = Dismissed::new();
        assert_eq!((warnings(&two, &read, "S-A"), warnings(&two, &read, "S-B")), (1, 0));
        read.insert("S-A".into(), ["id-guards".to_string(), "id-night".to_string()].into());
        assert_eq!(warnings(&two, &read, "S-A"), 0);
        assert_eq!(access(&two, &read)["S-A"]["roles"], json!(["Guards", "Night"]));
        let more = [two.to_vec(), vec![member("S-A", "Doors")]].concat();
        assert_eq!(warnings(&more, &read, "S-A"), 1);
        // One role less, or one swapped for another.
        read.insert("S-A".into(), ["id-guards", "id-night", "id-doors"].map(String::from).into());
        assert_eq!(warnings(&two, &read, "S-A"), 0);
        assert_eq!(warnings(&[member("S-A", "Guards"), member("S-A", "Gates")], &read, "S-A"), 1);
    }
}
