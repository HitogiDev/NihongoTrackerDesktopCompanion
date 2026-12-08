//! Matches the route hint of a session (`title_parser::RouteHint`) to a route
//! of the visual novel in NihongoTracker, for the `vnRoute` of its log.
//!
//! Order: an existing route with the same normalized name, then a character
//! by name (its route, or a new `main` route for that character), then the
//! common route. A hint that matches none of these gives no route: routes of
//! type `other` are never created automatically. A route never blocks or loses
//! a log: `sync::deliver` sends the log without it when anything fails.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use unicode_normalization::UnicodeNormalization;

use crate::title_parser::RouteHint;

/// Server name of an unnamed common route (`VN_COMMON_ROUTE_NAME`).
const COMMON_ROUTE_NAME: &str = "Common route";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct RouteView {
    #[serde(rename = "_id")]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub character_id: Option<String>,
    #[serde(default, rename = "type")]
    pub route_type: String,
    #[serde(default)]
    #[cfg_attr(test, ts(type = "number"))]
    pub score: i64,
}

/// What the route selector of Pending offers for one VN log.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct RouteChoices {
    pub routes: Vec<RouteView>,
    /// The existing route that the hint (or else the last log) points to.
    pub suggested_route_id: Option<String>,
    /// The name of a route that sending will create for the hint.
    pub suggested_new: Option<String>,
}

/// The selector state for a hint. Without a hint, the route of the user's
/// last log of the VN, like the web log form.
pub fn choices(hint: Option<&RouteHint>, data: RoutesResponse) -> RouteChoices {
    let (suggested_route_id, suggested_new) = match hint.map(|hint| (hint, resolve(hint, &data))) {
        Some((_, Resolution::Existing(id))) => (Some(id), None),
        Some((_, Resolution::ForCharacter { name, .. })) => (None, Some(name)),
        Some((_, Resolution::Common)) => (None, Some(COMMON_ROUTE_NAME.to_string())),
        Some((_, Resolution::None)) => (None, None),
        None => (data.my_last_route_id.clone(), None),
    };
    RouteChoices { routes: data.routes, suggested_route_id, suggested_new }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CharacterView {
    pub character_id: String,
    pub name: String,
    #[serde(default)]
    pub original: Option<String>,
}

/// `GET /api/vn-routes/media/:mediaId`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RoutesResponse {
    #[serde(default)]
    pub characters: Vec<CharacterView>,
    #[serde(default)]
    pub routes: Vec<RouteView>,
    #[serde(default)]
    pub my_last_route_id: Option<String>,
}

/// What to do with a hint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    Existing(String),
    /// Create (or reuse) a `main` route for this character.
    ForCharacter { character_id: String, name: String },
    /// Create (or reuse) the unnamed common route.
    Common,
    None,
}

/// The same rule as `normalizeVnRouteName` in the backend: NFKC, lower case,
/// single spaces.
pub fn normalize(name: &str) -> String {
    let lowered: String = name.nfkc().collect::<String>().to_lowercase();
    lowered.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A route name without the word for "route", so "Yoshino Route" and
/// "芳乃ルート" match the hint "Yoshino" and "芳乃".
fn bare(name: &str) -> String {
    let n = normalize(name);
    let n = n.strip_suffix(" route").or_else(|| n.strip_suffix("ルート")).or_else(|| n.strip_suffix("route")).unwrap_or(&n);
    n.trim().to_string()
}

/// A character answers to its full name, each part of it, and its original
/// name with or without spaces.
fn character_matches(character: &CharacterView, hint: &str) -> bool {
    let mut names: Vec<String> = vec![normalize(&character.name)];
    names.extend(normalize(&character.name).split(' ').map(str::to_string));
    if let Some(original) = character.original.as_deref() {
        let original = normalize(original);
        names.push(original.replace(' ', ""));
        names.extend(original.split(' ').map(str::to_string));
        names.push(original);
    }
    names.iter().any(|name| !name.is_empty() && *name == hint)
}

/// A disputed route (score of 0 or less) is never picked, and it also stops
/// the creation of a new route for the same name or character: users voted
/// against that route, so a copy of it would be wrong too.
fn pick(route: &RouteView) -> Resolution {
    if route.score > 0 { Resolution::Existing(route.id.clone()) } else { Resolution::None }
}

pub fn resolve(hint: &RouteHint, data: &RoutesResponse) -> Resolution {
    let by_type = |wanted: &str| data.routes.iter().filter(|r| r.route_type == wanted).max_by_key(|r| r.score);
    match hint {
        RouteHint::Common => by_type("common").map(pick).unwrap_or(Resolution::Common),
        RouteHint::True => by_type("true").map(pick).unwrap_or(Resolution::None),
        RouteHint::Named(name) => {
            let wanted = bare(name);
            if wanted.is_empty() {
                return Resolution::None;
            }
            if let Some(route) = data.routes.iter().filter(|r| bare(&r.name) == wanted).max_by_key(|r| r.score) {
                return pick(route);
            }
            let Some(character) = data.characters.iter().find(|c| character_matches(c, &wanted)) else {
                return Resolution::None;
            };
            let of_character = data
                .routes
                .iter()
                .filter(|r| r.character_id.as_deref() == Some(character.character_id.as_str()))
                .max_by_key(|r| r.score);
            match of_character {
                Some(route) => pick(route),
                None => Resolution::ForCharacter { character_id: character.character_id.clone(), name: name.trim().to_string() },
            }
        }
    }
}

/// The hint stored in a payload as `_route`, or `None`.
pub fn hint_from_payload(payload: &Value) -> Option<RouteHint> {
    let route = payload.get("_route")?;
    match route.get("kind").and_then(Value::as_str)? {
        "common" => Some(RouteHint::Common),
        "true" => Some(RouteHint::True),
        "named" => route.get("name").and_then(Value::as_str).filter(|n| !n.trim().is_empty()).map(|n| RouteHint::Named(n.to_string())),
        _ => None,
    }
}

/// The `_route` block for a payload.
pub fn hint_to_payload(hint: &RouteHint) -> Value {
    match hint {
        RouteHint::Common => json!({ "kind": "common" }),
        RouteHint::True => json!({ "kind": "true" }),
        RouteHint::Named(name) => json!({ "kind": "named", "name": name }),
    }
}

/// The body of `POST /api/vn-routes/media/:mediaId` for a resolution that
/// creates a route. `reuseExisting` links to a route of the same name.
pub fn create_body(resolution: &Resolution) -> Option<Value> {
    match resolution {
        Resolution::ForCharacter { character_id, name } => {
            Some(json!({ "name": name, "characterId": character_id, "type": "main", "spoiler": 0, "reuseExisting": true }))
        }
        Resolution::Common => Some(json!({ "name": COMMON_ROUTE_NAME, "type": "common", "spoiler": 0, "reuseExisting": true })),
        _ => None,
    }
}

/// Resolves the `_route` hint of a VN log to a route ID through the API.
/// `None` on any failure: the log then goes without a route.
pub async fn resolve_for_log(client: &crate::api::ApiClient, payload: &Value) -> Option<String> {
    if payload.get("type").and_then(Value::as_str) != Some("vn") {
        return None;
    }
    let media_id = payload.get("mediaId").and_then(Value::as_str)?;
    let hint = hint_from_payload(payload)?;
    let data: RoutesResponse = serde_json::from_value(client.vn_routes(media_id).await.ok()?).ok()?;
    let resolution = resolve(&hint, &data);
    if let Resolution::Existing(id) = resolution {
        return Some(id);
    }
    let body = create_body(&resolution)?;
    let created = client.create_vn_route(media_id, &body).await.ok()?;
    created.get("routeId").and_then(Value::as_str).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(id: &str, name: &str, character: Option<&str>, route_type: &str) -> RouteView {
        RouteView { id: id.into(), name: name.into(), character_id: character.map(str::to_string), route_type: route_type.into(), score: 1 }
    }

    fn data() -> RoutesResponse {
        RoutesResponse {
            characters: vec![
                CharacterView { character_id: "c1".into(), name: "Tomotake Yoshino".into(), original: Some("朝武 芳乃".into()) },
                CharacterView { character_id: "c2".into(), name: "Murasame".into(), original: Some("ムラサメ".into()) },
                CharacterView { character_id: "c3".into(), name: "Hitachi Mako".into(), original: Some("常陸 茉子".into()) },
            ],
            routes: vec![route("r1", "Murasame Route", Some("c2"), "main"), route("r2", "Common route", None, "common")],
            my_last_route_id: None,
        }
    }

    #[test]
    fn names_follow_the_backend_normalization() {
        assert_eq!(normalize("  Ｙｏｓｈｉｎｏ   Route "), "yoshino route");
        assert_eq!(bare("Yoshino Route"), "yoshino");
        assert_eq!(bare("芳乃ルート"), "芳乃");
    }

    #[test]
    fn an_existing_route_name_wins() {
        assert_eq!(resolve(&RouteHint::Named("Murasame".into()), &data()), Resolution::Existing("r1".into()));
        assert_eq!(resolve(&RouteHint::Named("ムラサメ".into()), &data()), Resolution::Existing("r1".into()));
    }

    #[test]
    fn a_character_name_gives_its_route_or_a_new_one() {
        assert_eq!(
            resolve(&RouteHint::Named("Yoshino".into()), &data()),
            Resolution::ForCharacter { character_id: "c1".into(), name: "Yoshino".into() }
        );
        assert_eq!(
            resolve(&RouteHint::Named("芳乃".into()), &data()),
            Resolution::ForCharacter { character_id: "c1".into(), name: "芳乃".into() }
        );
        let mut with_route = data();
        with_route.routes.push(route("r3", "Mako", Some("c3"), "main"));
        assert_eq!(resolve(&RouteHint::Named("茉子".into()), &with_route), Resolution::Existing("r3".into()));
    }

    #[test]
    fn common_and_true_routes_use_their_type() {
        assert_eq!(resolve(&RouteHint::Common, &data()), Resolution::Existing("r2".into()));
        assert_eq!(resolve(&RouteHint::Common, &RoutesResponse::default()), Resolution::Common);
        assert_eq!(resolve(&RouteHint::True, &data()), Resolution::None);
    }

    #[test]
    fn unknown_names_and_disputed_routes_give_nothing() {
        assert_eq!(resolve(&RouteHint::Named("Somebody".into()), &data()), Resolution::None);
        let mut disputed = data();
        disputed.routes[0].score = 0;
        disputed.routes[1].score = -1;
        assert_eq!(resolve(&RouteHint::Named("Murasame".into()), &disputed), Resolution::None);
        assert_eq!(resolve(&RouteHint::Common, &disputed), Resolution::None);
    }

    #[test]
    fn the_selector_suggests_the_resolved_route() {
        let yoshino = choices(Some(&RouteHint::Named("Yoshino".into())), data());
        assert_eq!((yoshino.suggested_route_id, yoshino.suggested_new.as_deref()), (None, Some("Yoshino")));
        let murasame = choices(Some(&RouteHint::Named("Murasame".into())), data());
        assert_eq!(murasame.suggested_route_id.as_deref(), Some("r1"));
        let mut last = data();
        last.my_last_route_id = Some("r2".into());
        assert_eq!(choices(None, last).suggested_route_id.as_deref(), Some("r2"));
    }

    #[test]
    fn hints_round_trip_through_the_payload() {
        for hint in [RouteHint::Common, RouteHint::True, RouteHint::Named("Yoshino".into())] {
            let payload = json!({ "_route": hint_to_payload(&hint) });
            assert_eq!(hint_from_payload(&payload), Some(hint));
        }
        assert_eq!(hint_from_payload(&json!({ "_route": null })), None);
        assert_eq!(create_body(&Resolution::None), None);
        assert_eq!(create_body(&Resolution::Common).unwrap()["type"], "common");
        assert_eq!(create_body(&Resolution::ForCharacter { character_id: "c1".into(), name: "Yoshino".into() }).unwrap()["reuseExisting"], true);
    }
}
