use std::collections::VecDeque;
use std::time::Duration;

use agent_types::LogicalRect;
use zbus::{Connection, OwnedObjectPath, OwnedVariant};

use crate::error::VisionError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AtspiElement {
    pub id: usize,
    pub role: String,
    pub name: String,
    pub rect: LogicalRect,
}

#[must_use]
pub fn is_protected_role(role_name: &str) -> bool {
    role_name.eq_ignore_ascii_case("password text")
}

#[must_use]
pub fn is_actionable_role(role_name: &str) -> bool {
    matches!(
        role_name.to_ascii_lowercase().as_str(),
        "push button"
            | "toggle button"
            | "button"
            | "text"
            | "entry"
            | "editbar"
            | "link"
            | "heading"
            | "page tab"
            | "menu item"
            | "check menu item"
            | "radio menu item"
            | "check box"
            | "radio button"
            | "combo box"
    )
}

pub async fn query_a11y_bus_address() -> Result<String, VisionError> {
    let session = Connection::session().await?;
    let reply = session
        .call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.a11y.Bus"),
            "GetAddress",
            &(),
        )
        .await?;
    let addr: String = reply.body().deserialize()?;
    Ok(addr)
}

/// Queries visible, actionable, non-password AT-SPI elements for the focused application.
/// Bounded by `max_elements` and a 350 ms timeout; degrades gracefully to `Vec::new()` on failure.
pub async fn query_focused_atspi_elements(
    focused_wm_class: &str,
    max_elements: usize,
) -> Vec<AtspiElement> {
    let fut = query_focused_atspi_inner(focused_wm_class, max_elements);
    match tokio::time::timeout(Duration::from_millis(1200), fut).await {
        Ok(elems) => elems,
        Err(_) => {
            tracing::debug!(%focused_wm_class, "AT-SPI query timed out");
            Vec::new()
        }
    }
}

async fn query_focused_atspi_inner(
    focused_wm_class: &str,
    max_elements: usize,
) -> Vec<AtspiElement> {
    let Ok(addr) = query_a11y_bus_address().await else {
        return Vec::new();
    };
    let builder = zbus::connection::Builder::address(addr.as_str());
    let Ok(conn) = builder.build().await else {
        return Vec::new();
    };

    let Ok(root_children) = get_atspi_children(
        &conn,
        "org.a11y.atspi.Registry",
        "/org/a11y/atspi/accessible/root",
    )
    .await
    else {
        return Vec::new();
    };

    let target_lower = focused_wm_class.trim().to_ascii_lowercase();
    let mut queue: VecDeque<(String, String, usize)> = VecDeque::new();
    let mut fallback_apps: Vec<(String, String)> = Vec::new();

    for (bus, path) in root_children {
        let name = get_atspi_name(&conn, &bus, &path).await.unwrap_or_default();
        let name_lower = name.to_ascii_lowercase();
        if !target_lower.is_empty()
            && !name_lower.is_empty()
            && (name_lower.contains(&target_lower)
                || target_lower.contains(&name_lower)
                || (target_lower.contains("edge") && name_lower.contains("edge"))
                || (target_lower.contains("chrome") && name_lower.contains("chrome")))
        {
            queue.push_back((bus, path, 0));
        } else if !name_lower.is_empty() && !name_lower.contains("gnome-shell") {
            fallback_apps.push((bus, path));
        }
    }

    if queue.is_empty() {
        for (bus, path) in fallback_apps.into_iter().take(4) {
            queue.push_back((bus, path, 0));
        }
    }

    let mut results = Vec::new();
    let mut visited = 0_usize;
    const MAX_NODES: usize = 500;
    const MAX_DEPTH: usize = 28;

    // DFS (pop from back) reaches browser toolbar (depth ~8) and web DOM (depth ~18-26)
    // without stalling at shallow breadth layers.
    while let Some((bus, path, depth)) = queue.pop_back() {
        if results.len() >= max_elements || visited >= MAX_NODES {
            break;
        }
        visited += 1;

        let (role_res, name_res) = tokio::join!(
            get_atspi_role_name(&conn, &bus, &path),
            get_atspi_name(&conn, &bus, &path),
        );
        let role = role_res.unwrap_or_default();
        if is_protected_role(&role)
            || matches!(
                role.to_ascii_lowercase().as_str(),
                "scroll bar" | "separator" | "status bar"
            )
        {
            continue;
        }

        let name = name_res.unwrap_or_default();
        if is_actionable_role(&role)
            && !name.trim().is_empty()
            && let Some(rect) = get_atspi_extents(&conn, &bus, &path).await
            && rect.width > 8
            && rect.height > 8
            && rect.y >= 0
            && rect.y < 1600
        {
            results.push(AtspiElement {
                id: results.len() + 1,
                role,
                name: name.trim().to_owned(),
                rect,
            });
        }

        if depth < MAX_DEPTH
            && let Ok(children) = get_atspi_children(&conn, &bus, &path).await
        {
            for (cbus, cpath) in children.into_iter().take(40).rev() {
                queue.push_back((cbus, cpath, depth + 1));
            }
        }
    }

    results
}

async fn get_atspi_children(
    conn: &Connection,
    bus: &str,
    path: &str,
) -> Result<Vec<(String, String)>, zbus::Error> {
    let reply = conn
        .call_method(
            Some(bus),
            path,
            Some("org.a11y.atspi.Accessible"),
            "GetChildren",
            &(),
        )
        .await?;
    let children: Vec<(String, OwnedObjectPath)> = reply.body().deserialize()?;
    Ok(children
        .into_iter()
        .map(|(b, p)| (b, p.as_str().to_owned()))
        .collect())
}

async fn get_atspi_name(conn: &Connection, bus: &str, path: &str) -> Result<String, zbus::Error> {
    let reply = conn
        .call_method(
            Some(bus),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.a11y.atspi.Accessible", "Name"),
        )
        .await?;
    let val: OwnedVariant = reply.body().deserialize()?;
    String::try_from(val).map_err(|_| zbus::Error::Failure("invalid atspi name".to_owned()))
}

async fn get_atspi_role_name(
    conn: &Connection,
    bus: &str,
    path: &str,
) -> Result<String, zbus::Error> {
    let reply = conn
        .call_method(
            Some(bus),
            path,
            Some("org.a11y.atspi.Accessible"),
            "GetRoleName",
            &(),
        )
        .await?;
    reply.body().deserialize()
}

async fn get_atspi_extents(conn: &Connection, bus: &str, path: &str) -> Option<LogicalRect> {
    // CoordType 0 = ATSPI_COORD_TYPE_SCREEN
    let reply = conn
        .call_method(
            Some(bus),
            path,
            Some("org.a11y.atspi.Component"),
            "GetExtents",
            &(0_u32,),
        )
        .await
        .ok()?;
    let (x, y, w, h): (i32, i32, i32, i32) = reply.body().deserialize().ok()?;
    if w <= 0 || h <= 0 || x < -100 || y < -100 {
        return None;
    }
    Some(LogicalRect {
        x,
        y,
        width: u32::try_from(w).ok()?,
        height: u32::try_from(h).ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_password_fields_and_identifies_actionable_roles() {
        assert!(is_protected_role("password text"));
        assert!(!is_protected_role("push button"));
        assert!(is_actionable_role("push button"));
        assert!(is_actionable_role("entry"));
        assert!(!is_actionable_role("panel"));
    }
}
