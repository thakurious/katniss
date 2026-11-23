//! The project mind map as an Obsidian Canvas (JSON Canvas 1.0, PLAN §1.9): the project in the middle,
//! its features in a ring (green = active, purple = merged, no colour = stale), each linked to its
//! note. Nodes the user dragged keep their place: positions are read back from the file before every
//! rewrite, kept in `canvas_layout`, and only nodes that are new get a computed spot. Nodes and edges
//! the user added themselves (ids without the `alm:` prefix) are carried through.

use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::{params, Connection};
use serde_json::{json, Value};

const PREFIX: &str = "alm:";
const W: i64 = 320;
const H: i64 = 90;

/// One feature on the map.
#[derive(Debug, Clone)]
pub struct FeatureNode {
    pub id: i64,
    pub title: String,
    pub status: String,
    /// Vault-relative path of its note.
    pub file: String,
}

fn colour(status: &str) -> Option<&'static str> {
    match status {
        "active" => Some("4"),
        "merged" => Some("6"),
        _ => None,
    }
}

/// A spot on a ring around the centre; the radius grows with the number of nodes so they don't overlap.
pub fn ring(index: usize, total: usize) -> (i64, i64) {
    let r = 380.0 + 38.0 * total as f64;
    let a = std::f64::consts::TAU * index as f64 / total.max(1) as f64;
    ((r * a.cos()) as i64 - W / 2, (r * a.sin()) as i64 - H / 2)
}

fn saved(conn: &Connection, project: i64) -> rusqlite::Result<BTreeMap<String, (i64, i64)>> {
    let mut q = conn.prepare("SELECT node_id, x, y FROM canvas_layout WHERE project_id=?1")?;
    let rows = q.query_map([project], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
    rows.collect()
}

/// The canvas text for `project`, and nothing on disk is touched. `existing` is the file's current text.
pub fn render(
    conn: &Connection,
    project: i64,
    name: &str,
    features: &[FeatureNode],
    existing: Option<&str>,
) -> rusqlite::Result<String> {
    let mut layout = saved(conn, project)?;
    let mut keep_nodes: Vec<Value> = Vec::new();
    let mut keep_edges: Vec<Value> = Vec::new();
    if let Some(doc) = existing.and_then(|t| serde_json::from_str::<Value>(t).ok()) {
        for n in doc["nodes"].as_array().into_iter().flatten() {
            let id = n["id"].as_str().unwrap_or("");
            match id.strip_prefix(PREFIX) {
                // Where the user left an Almanac node wins over what we remembered.
                Some(rest) => {
                    if let (Some(x), Some(y)) = (n["x"].as_i64(), n["y"].as_i64()) {
                        layout.insert(rest.to_string(), (x, y));
                    }
                }
                None => keep_nodes.push(n.clone()),
            }
        }
        for e in doc["edges"].as_array().into_iter().flatten() {
            if !e["id"].as_str().unwrap_or("").starts_with(PREFIX) {
                keep_edges.push(e.clone());
            }
        }
    }
    for (node, (x, y)) in &layout {
        conn.execute(
            "INSERT INTO canvas_layout(project_id, node_id, x, y) VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(project_id, node_id) DO UPDATE SET x=?3, y=?4",
            params![project, node, x, y],
        )?;
    }

    let mut nodes = vec![json!({
        "id": format!("{PREFIX}project"), "type": "text", "text": format!("# {name}"),
        "x": layout.get("project").map_or(-W / 2, |p| p.0),
        "y": layout.get("project").map_or(-H / 2, |p| p.1), "width": W, "height": H, "color": "5",
    })];
    let mut edges = Vec::new();
    let total = features.len();
    for (i, f) in features.iter().enumerate() {
        let key = format!("feature-{}", f.id);
        let (x, y) = layout.get(&key).copied().unwrap_or_else(|| ring(i, total));
        conn.execute(
            "INSERT INTO canvas_layout(project_id, node_id, x, y) VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(project_id, node_id) DO NOTHING",
            params![project, key, x, y],
        )?;
        let mut node = json!({
            "id": format!("{PREFIX}{key}"), "type": "file", "file": f.file, "x": x, "y": y,
            "width": W, "height": H,
        });
        if let Some(c) = colour(&f.status) {
            node["color"] = json!(c);
        }
        nodes.push(node);
        edges.push(json!({
            "id": format!("{PREFIX}edge-{}", f.id), "fromNode": format!("{PREFIX}project"),
            "toNode": format!("{PREFIX}{key}"),
        }));
    }
    nodes.extend(keep_nodes);
    edges.extend(keep_edges);
    let mut text =
        serde_json::to_string_pretty(&json!({"nodes": nodes, "edges": edges})).unwrap_or_default();
    text.push('\n');
    Ok(text)
}

/// Writes `Canvas/<name>.canvas` atomically; unchanged text is not rewritten. Returns whether it changed.
pub fn write(
    conn: &Connection,
    vault_root: &Path,
    root: &str,
    project: i64,
    name: &str,
    features: &[FeatureNode],
) -> Result<bool, crate::Error> {
    let path = vault_root
        .join(root)
        .join("Canvas")
        .join(format!("{}.canvas", crate::names::sanitize(name)));
    let existing = std::fs::read_to_string(&path).ok();
    let text = render(conn, project, name, features, existing.as_deref())?;
    if existing.as_deref() == Some(text.as_str()) {
        return Ok(false);
    }
    std::fs::create_dir_all(path.parent().unwrap())
        .map_err(|e| crate::Error::Io(path.clone(), e))?;
    let tmp = path.with_extension("canvas.almanac-tmp");
    std::fs::write(&tmp, &text).map_err(|e| crate::Error::Io(tmp.clone(), e))?;
    std::fs::rename(&tmp, &path).map_err(|e| crate::Error::Io(path, e))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(id: i64, status: &str) -> FeatureNode {
        FeatureNode {
            id,
            title: format!("F{id}"),
            status: status.into(),
            file: format!("Almanac/Features/p/f{id}.md"),
        }
    }

    #[test]
    fn features_sit_on_a_ring_with_status_colours_and_an_edge_each() {
        let conn = almanac_core::db::open_in_memory().unwrap();
        let t = render(
            &conn,
            1,
            "plat",
            &[f(1, "active"), f(2, "merged"), f(3, "stale")],
            None,
        )
        .unwrap();
        let v: Value = serde_json::from_str(&t).unwrap();
        assert_eq!(v["nodes"].as_array().unwrap().len(), 4);
        assert_eq!(v["edges"].as_array().unwrap().len(), 3);
        assert_eq!(v["nodes"][1]["color"], "4");
        assert_eq!(v["nodes"][2]["color"], "6");
        assert!(v["nodes"][3].get("color").is_none());
        // Deterministic.
        assert_eq!(
            t,
            render(
                &conn,
                1,
                "plat",
                &[f(1, "active"), f(2, "merged"), f(3, "stale")],
                None
            )
            .unwrap()
        );
    }

    #[test]
    fn dragged_nodes_keep_their_place_new_ones_are_placed_and_the_users_own_nodes_survive() {
        let conn = almanac_core::db::open_in_memory().unwrap();
        let first = render(&conn, 1, "plat", &[f(1, "active")], None).unwrap();
        // The user drags feature 1 and adds a note node of their own.
        let mut doc: Value = serde_json::from_str(&first).unwrap();
        doc["nodes"][1]["x"] = json!(1234);
        doc["nodes"][1]["y"] = json!(-77);
        doc["nodes"].as_array_mut().unwrap().push(json!({"id": "mine", "type": "text", "text": "hi", "x": 0, "y": 900, "width": 100, "height": 50}));
        let edited = serde_json::to_string(&doc).unwrap();
        let second = render(
            &conn,
            1,
            "plat",
            &[f(1, "merged"), f(2, "active")],
            Some(&edited),
        )
        .unwrap();
        let v: Value = serde_json::from_str(&second).unwrap();
        let by_id = |id: &str| {
            v["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|n| n["id"] == id)
                .cloned()
                .unwrap()
        };
        assert_eq!(
            (
                by_id("alm:feature-1")["x"].clone(),
                by_id("alm:feature-1")["y"].clone()
            ),
            (json!(1234), json!(-77))
        );
        assert_eq!(
            by_id("alm:feature-1")["color"],
            "6",
            "status colour follows the data"
        );
        assert_eq!(by_id("mine")["text"], "hi");
        assert!(by_id("alm:feature-2")["x"].is_i64());
        // Even if the file is gone, the layout table remembers the drag.
        let third = render(&conn, 1, "plat", &[f(1, "merged")], None).unwrap();
        let v3: Value = serde_json::from_str(&third).unwrap();
        assert_eq!(v3["nodes"][1]["x"], 1234);
    }
}
