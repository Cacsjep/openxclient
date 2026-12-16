//! Who an alarm may be assigned to: what Milestone's own client offers in its "Assigned to" list,
//! the users of the roles that may see the alarm and the item it came from. Which roles these are
//! Milestone says itself (`alarms/<id>/authorizedRoles`, asked with the user's own login);
//! administrators are among them only where the alarm's definition says so (`assignableToAdmins`).
//! The members of the roles are read with the service's login, as an operator may not read them.

use std::collections::{BTreeSet, HashMap, HashSet};

use axum::extract::{Query, State};
use axum::http::Method;
use axum::{Extension, Json};
use futures::future::join_all;
use serde_json::{json, Value};

use super::alarms::{alarm_ids, assignee, book, definition_of, not_this_one, Book, DETAILS_A_MINUTE};
use super::{not_too_often, ApiError, App, Me, R};
use crate::models::{MilestoneRole, RoleMember};

/// A member of a role as Milestone writes who an alarm is assigned to. A Windows group is nobody
/// an alarm can be assigned to, and Milestone does not say who is in it.
fn person(m: &RoleMember) -> Option<String> {
    match m.identity_type.as_str() {
        "BasicUser" => m.account.rsplit('\\').next().filter(|name| !name.is_empty()).map(assignee),
        "WindowsUser" if m.account.contains('\\') => Some(assignee(&m.account)),
        _ => None,
    }
}

/// The people of the roles of `authorizedRoles` (`{"data":{"canRead":["roles/<id>"]}}`). Where
/// administrators are not to be assigned, none is, whatever other role they are in.
fn among(authorized: &Value, roles: &[(MilestoneRole, Vec<RoleMember>)], admins: bool) -> BTreeSet<String> {
    let may: HashSet<String> = authorized["data"]["canRead"].as_array().into_iter().flatten().filter_map(|r| r.as_str()?.strip_prefix("roles/")).map(str::to_lowercase).collect();
    let of = |admin: bool| roles.iter().filter(move |(r, _)| (r.role_type != "UserDefined") == admin);
    let mut people: BTreeSet<String> = roles.iter().filter(|(r, _)| may.contains(&r.id.to_lowercase())).flat_map(|(_, members)| members.iter().filter_map(person)).collect();
    if !admins {
        for who in of(true).flat_map(|(_, members)| members.iter().filter_map(person)) {
            people.remove(&who);
        }
    }
    people
}

/// Who this alarm (as Milestone gave it to the user) may be assigned to, in Milestone's own form of a user.
pub(super) async fn whom(app: &App, me: &Me, book: &Book, id: &str, alarm: &Value) -> Result<BTreeSet<String>, ApiError> {
    let path = format!("alarms/{id}/authorizedRoles");
    let (authorized, roles) = tokio::join!(me.client.call(Method::GET, &path, None), app.conn.roles_with_members());
    Ok(among(&authorized.map_err(not_this_one)?, &roles?, book.assignable_to_admins(definition_of(alarm).as_deref())))
}

/// `GET /api/alarms/people?ids=<id>,<id>`: who every one of these alarms may be assigned to.
pub async fn people(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    let ids = alarm_ids(q.get("ids").map(String::as_str).unwrap_or("").split(','))?;
    not_too_often(&me.user, "alarm details", DETAILS_A_MINUTE)?;
    let book = book(&app, &me).await;
    let one = |id: String| {
        let (app, me, book) = (&app, &me, &book);
        async move {
            let alarm = me.client.call(Method::GET, &format!("alarms/{id}?include=data"), None).await.map_err(not_this_one)?;
            whom(app, me, book, &id, if alarm["data"].is_object() { &alarm["data"] } else { &alarm }).await
        }
    };
    let each: Vec<BTreeSet<String>> = join_all(ids.into_iter().map(one)).await.into_iter().collect::<Result<_, _>>()?;
    let all = each.into_iter().reduce(|all, some| all.intersection(&some).cloned().collect()).unwrap_or_default();
    Ok(Json(json!({ "people": all })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn role(id: &str, kind: &str, members: &[(&str, &str)]) -> (MilestoneRole, Vec<RoleMember>) {
        let member = |(kind, account): &(&str, &str)| RoleMember { id: String::new(), sid: String::new(), display_name: String::new(), account: account.to_string(), identity_type: kind.to_string() };
        (MilestoneRole { id: id.into(), name: id.into(), description: String::new(), role_type: kind.into() }, members.iter().map(member).collect())
    }

    #[test]
    fn an_alarm_is_assigned_to_members_of_the_roles_that_may_see_it_and_to_administrators_only_where_its_definition_says_so() {
        let roles = [
            role("r-admin", "Adminstrative", &[("BasicUser", "[BASIC]\\root"), ("BasicUser", "[BASIC]\\both")]),
            role("R-GUARDS", "UserDefined", &[("BasicUser", "[BASIC]\\anna"), ("BasicUser", "[BASIC]\\both"), ("WindowsUser", "EXAMPLE\\ben"), ("WindowsGroup", "EXAMPLE\\guards")]),
            role("r-office", "UserDefined", &[("BasicUser", "[BASIC]\\carla")]),
        ];
        let authorized = json!({ "data": { "canRead": ["roles/r-admin", "roles/r-guards", "roles/gone"] } });
        let of = |admins| among(&authorized, &roles, admins).into_iter().collect::<Vec<_>>();
        assert_eq!(of(true), ["anna ([basic]\\anna)", "ben (EXAMPLE\\ben)", "both ([basic]\\both)", "root ([basic]\\root)"]);
        assert_eq!(of(false), ["anna ([basic]\\anna)", "ben (EXAMPLE\\ben)"]);
        assert!(among(&json!({}), &roles, true).is_empty());
    }
}
